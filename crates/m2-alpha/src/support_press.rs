//! `--press-support-at <places>` (with `--mission --screenshot`): presses
//! the support key once at each place listed, when a player could, and
//! logs whether the support menu opened (`support-gate:` lines, ending in
//! `PASS` or `FAIL`; a place not reached fails by name, with what kept her
//! from it). The HQ takes the scripts' skip mode off, which `--movies`
//! does: with it on they skip her move to the villa and into its HQ. The
//! key goes down in an [`Input`] of its own, by the
//! default bindings, and reaches the game as a player's does, through
//! [`Intent::from_input`]. A test driver: nothing in play depends on it.

use crate::config::CameraConfig;
use crate::game::Game;
use crate::input::{Action, Bindings, Input};
use crate::player::Intent;
use crate::support::Phase;
use anyhow::bail;
use winit::keyboard::KeyCode;

/// The support key pressed: the default binding's (up).
const KEY: KeyCode = KeyCode::Digit1;
/// How long she must have been able to press before she does, seconds.
const STEADY: f32 = 0.5;
/// How long after the press the menu is watched for, seconds.
const WATCH: f32 = 0.5;
/// How long with no press made before it gives up, seconds.
const GIVE_UP: f32 = 240.0;

/// Where a press is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// On foot outdoors: the menu must open, which shows the press works.
    Outside,
    /// Inside an HQ, no scene on: it must stay shut.
    Hq,
    /// In cinematic mode inside an HQ, with her controls on: a talk there.
    /// Fiona's, where she is the only starter (no recruit has joined).
    Fiona,
    /// The same with her controls off, as the talk has them at times.
    FionaLocked,
}

impl Place {
    /// The places of a comma-separated list.
    pub fn list(text: &str) -> anyhow::Result<Vec<Self>> {
        let mut places = Vec::new();
        for p in text.split(',') {
            match p.trim() {
                "outside" => places.push(Self::Outside),
                "hq" => places.push(Self::Hq),
                "fiona" => places.extend([Self::FionaLocked, Self::Fiona]),
                p => bail!("--press-support-at expects outside, hq or fiona, not {p:?}"),
            }
        }
        Ok(places)
    }

    fn name(self) -> &'static str {
        match self {
            Self::Outside => "outside",
            Self::Hq => "hq",
            Self::Fiona => "fiona",
            Self::FionaLocked => "fiona (controls off)",
        }
    }

    /// What its press's line calls it.
    fn press(self) -> &'static str {
        match self {
            Self::Outside => "outside press",
            Self::Hq => "hq press",
            Self::Fiona => "fiona press",
            Self::FionaLocked => "fiona press (controls off)",
        }
    }
}

/// What the driver goes by this tick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Seen {
    /// What besides the place and her controls would keep a press from
    /// the menu, if anything does.
    pub held: Option<&'static str>,
    /// The scripts have her controls off.
    pub locked: bool,
    pub hq: bool,
    pub cinematic: bool,
    /// The lines the menu would show: with none it never opens.
    pub items: usize,
    /// The support menu is up.
    pub menu: bool,
}

impl Seen {
    pub fn of(game: &Game) -> Self {
        let held = match game.scene.player.as_ref() {
            None => Some("she isn't there"),
            Some(p) if !game.on_foot || p.driving.is_some() || game.boarding.is_some() => {
                Some("she is not on foot")
            }
            Some(p) if p.down => Some("she is down"),
            Some(p) if !p.landed || p.leaping() => Some("she is in the air"),
            Some(p) if p.carrying || p.subduing.is_some() => Some("her hands are full"),
            Some(_) if game.support.busy() => Some("a support call is under way"),
            Some(_) => None,
        };
        Self {
            held,
            locked: game.input_locked,
            hq: game.in_hq,
            cinematic: game.cinematic,
            items: game.support.entries().len(),
            menu: game.support.phase == Phase::Menu,
        }
    }

    fn place(self) -> Option<Place> {
        match (self.hq, self.cinematic) {
            (true, true) if self.locked => Some(Place::FionaLocked),
            (true, true) => Some(Place::Fiona),
            (true, false) => Some(Place::Hq),
            (false, false) => Some(Place::Outside),
            (false, true) => None,
        }
    }
}

/// A press under watch: where, seconds since, whether the menu came up.
#[derive(Clone, Copy, Debug)]
struct Watch {
    place: Place,
    since: f32,
    opened: bool,
}

#[derive(Debug, Default)]
pub struct SupportPress {
    left: Vec<Place>,
    input: Input,
    /// Where she has been able to press, and for how long.
    steady: Option<(Place, f32)>,
    watch: Option<Watch>,
    /// Each press judged: where, and whether the menu opened.
    judged: Vec<(Place, bool)>,
    /// Each thing that kept her from pressing at each place she has been
    /// at, as met.
    kept: Vec<(Place, &'static str)>,
    /// Seconds since the last press, or the start.
    idle: f32,
    /// The verdict is in.
    over: bool,
}

impl SupportPress {
    pub fn new(places: Vec<Place>) -> Self {
        Self {
            left: places,
            ..Self::default()
        }
    }

    /// Before the game's step: hers for this tick where a key goes down,
    /// in place of what else drives her.
    pub fn before(&mut self, seen: Seen, dt: f32) -> Option<Intent> {
        let bindings = Bindings::default();
        if let Some(w) = self.watch {
            // Seen open, it is put away as a player would: a weapon's key.
            if w.opened && seen.menu {
                self.input.button(Action::Rifle, true);
                self.input.button(Action::Rifle, false);
                return Some(self.take());
            }
            return Some(Intent::default());
        }
        if self.over {
            return None;
        }
        let place = seen.place().filter(|p| self.left.contains(p))?;
        let off = seen.locked && place != Place::FionaLocked;
        let held = off
            .then_some("her controls are off")
            .or(seen.held)
            .or((seen.items == 0).then_some("she has nothing to call in"));
        let kept = (place, held.unwrap_or("she was not free for long enough"));
        if !self.kept.contains(&kept) {
            self.kept.push(kept);
        }
        if held.is_some() {
            self.steady = None;
            return None;
        }
        let steady = match self.steady {
            Some((p, t)) if p == place => t + dt,
            _ => 0.0,
        };
        self.steady = Some((place, steady));
        if steady < STEADY {
            return None;
        }
        self.steady = None;
        self.left.retain(|&p| p != place);
        self.watch = Some(Watch {
            place,
            since: 0.0,
            opened: false,
        });
        self.input.key(&bindings, KEY, true, false);
        self.input.key(&bindings, KEY, false, false);
        Some(self.take())
    }

    fn take(&mut self) -> Intent {
        Intent::from_input(&mut self.input, &CameraConfig::default(), false)
    }

    /// After the game's step: the press's verdict once it is in, and the
    /// whole's with the last.
    pub fn after(&mut self, seen: Seen, dt: f32) -> Vec<String> {
        let Some(w) = &mut self.watch else {
            self.idle += dt;
            return if self.idle >= GIVE_UP {
                self.finish().into_iter().collect()
            } else {
                Vec::new()
            };
        };
        w.opened |= seen.menu;
        w.since += dt;
        if w.since < WATCH || seen.menu {
            return Vec::new();
        }
        let w = *w;
        self.watch = None;
        self.idle = 0.0;
        self.judged.push((w.place, w.opened));
        let mut lines = vec![format!(
            "support-gate: {} -> menu {} ({} to call in)",
            w.place.press(),
            if w.opened { "opened" } else { "shut" },
            seen.items
        )];
        if self.left.is_empty() {
            self.over = true;
            lines.push(self.verdict());
        }
        lines
    }

    /// Given up on, or the run is over: the places not pressed at and why,
    /// unless the verdict is in.
    pub fn finish(&mut self) -> Option<String> {
        if std::mem::replace(&mut self.over, true) {
            return None;
        }
        if let Some(w) = self.watch.take() {
            return Some(format!(
                "support-gate: FAIL: the {} press was still being watched",
                w.place.name()
            ));
        }
        let missed: Vec<String> = self
            .left
            .iter()
            .map(|&p| {
                let why: Vec<&str> = self.kept.iter().filter(|k| k.0 == p).map(|k| k.1).collect();
                if why.is_empty() {
                    format!("{}: never got there", p.name())
                } else {
                    format!("{}: was there, but {}", p.name(), why.join(", "))
                }
            })
            .collect();
        Some(format!(
            "support-gate: FAIL: no press made at {}",
            missed.join("; ")
        ))
    }

    fn verdict(&self) -> String {
        let wrong: Vec<&str> = self
            .judged
            .iter()
            .filter(|&&(p, opened)| opened != (p == Place::Outside))
            .map(|(p, _)| p.name())
            .collect();
        if !wrong.is_empty() {
            return format!("support-gate: FAIL at {}", wrong.join(", "));
        }
        let went = |p: Place| self.judged.iter().any(|j| j.0 == p);
        let shut: Vec<&str> = [(Place::Hq, "in HQ"), (Place::Fiona, "during Fiona's talk")]
            .into_iter()
            .filter(|&(p, _)| went(p))
            .map(|(_, words)| words)
            .collect();
        let mut said = Vec::new();
        if !shut.is_empty() {
            said.push(format!("menu stayed shut {}", shut.join(" and ")));
        }
        if went(Place::Outside) {
            said.push("menu opened outside".to_owned());
        }
        format!("support-gate: PASS: {}", said.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 0.1;

    fn at(hq: bool, cinematic: bool) -> Seen {
        Seen {
            held: None,
            locked: false,
            hq,
            cinematic,
            items: 1,
            menu: false,
        }
    }

    /// Runs `s` at `seen` for 3 s with a menu that opens on a press if
    /// `opens` and shuts on a weapon's key: presses made, lines logged.
    fn run(s: &mut SupportPress, seen: Seen, opens: bool) -> (usize, Vec<String>) {
        let (mut presses, mut lines, mut menu) = (0, Vec::new(), false);
        for _ in 0..30 {
            if let Some(i) = s.before(Seen { menu, ..seen }, DT) {
                presses += usize::from(i.trigger.support);
                menu = (menu || (i.trigger.support && opens)) && i.trigger.select.is_none();
            }
            lines.extend(s.after(Seen { menu, ..seen }, DT));
        }
        (presses, lines)
    }

    #[test]
    fn places_are_read_from_a_list() {
        assert_eq!(
            Place::list("outside, hq,fiona").unwrap(),
            [Place::Outside, Place::Hq, Place::FionaLocked, Place::Fiona]
        );
        assert!(Place::list("hq,shop").is_err());
        assert!(Place::list("").is_err());
    }

    #[test]
    fn each_place_gets_one_press_and_the_last_the_verdict() {
        let mut s = SupportPress::new(Place::list("hq,fiona,outside").unwrap());
        let (n, lines) = run(&mut s, at(false, false), true);
        assert_eq!(
            (n, lines),
            (
                1,
                vec!["support-gate: outside press -> menu opened (1 to call in)".to_owned()]
            )
        );
        let (n, lines) = run(&mut s, at(true, false), false);
        assert_eq!(n, 1);
        assert_eq!(
            lines,
            ["support-gate: hq press -> menu shut (1 to call in)"]
        );
        // The talk's press with her controls off is made all the same, and
        // is one of its own.
        let off = Seen {
            locked: true,
            ..at(true, true)
        };
        let (n, lines) = run(&mut s, off, false);
        assert_eq!(n, 1);
        assert_eq!(
            lines,
            ["support-gate: fiona press (controls off) -> menu shut (1 to call in)"]
        );
        let (n, lines) = run(&mut s, at(true, true), false);
        assert_eq!(n, 1);
        assert_eq!(
            lines,
            [
                "support-gate: fiona press -> menu shut (1 to call in)",
                "support-gate: PASS: menu stayed shut in HQ and during Fiona's talk; \
                 menu opened outside"
            ]
        );
        assert_eq!(run(&mut s, at(true, true), false).0, 0);
    }

    #[test]
    fn a_menu_opening_inside_or_staying_shut_outside_fails() {
        let mut s = SupportPress::new(vec![Place::Hq]);
        let (_, lines) = run(&mut s, at(true, false), true);
        assert_eq!(
            lines,
            [
                "support-gate: hq press -> menu opened (1 to call in)",
                "support-gate: FAIL at hq"
            ]
        );
        let mut s = SupportPress::new(vec![Place::Outside]);
        let (_, lines) = run(&mut s, at(false, false), false);
        assert_eq!(
            lines.last().map(String::as_str),
            Some("support-gate: FAIL at outside")
        );
    }

    /// A press that could show nothing isn't made: nothing to call in, or
    /// her input off.
    #[test]
    fn no_press_where_it_would_prove_nothing() {
        let mut s = SupportPress::new(vec![Place::Hq]);
        let none = Seen {
            items: 0,
            ..at(true, false)
        };
        let locked = Seen {
            locked: true,
            ..at(true, false)
        };
        for seen in [none, locked, at(false, false), at(false, true)] {
            assert_eq!(run(&mut s, seen, false), (0, Vec::new()));
        }
        assert_eq!(run(&mut s, at(true, false), false).0, 1);
    }

    /// The run that never reached the HQ ended without a word: each place
    /// missed is named, with what kept her from it, once.
    #[test]
    fn a_place_not_reached_fails_by_name() {
        let mut s = SupportPress::new(Place::list("outside,hq,fiona").unwrap());
        run(&mut s, at(false, false), true);
        let locked = Seen {
            locked: true,
            ..at(true, false)
        };
        let falling = Seen {
            held: Some("she is in the air"),
            ..at(true, false)
        };
        run(&mut s, falling, false);
        run(&mut s, locked, false);
        let failed = "support-gate: FAIL: no press made at \
                      hq: was there, but she is in the air, her controls are off; \
                      fiona (controls off): never got there; fiona: never got there";
        let mut given_up = SupportPress {
            left: s.left.clone(),
            kept: s.kept.clone(),
            ..SupportPress::default()
        };
        assert_eq!(s.finish().as_deref(), Some(failed));
        assert_eq!(s.finish(), None);
        assert_eq!(run(&mut s, at(true, false), false), (0, Vec::new()));
        given_up.idle = GIVE_UP - 1.0;
        assert_eq!(run(&mut given_up, at(false, false), true).1, [failed]);
    }

    /// One whose verdict is in has nothing to add at the run's end.
    #[test]
    fn a_verdict_is_given_once() {
        let mut s = SupportPress::new(vec![Place::Hq]);
        assert_eq!(run(&mut s, at(true, false), false).1.len(), 2);
        assert_eq!(s.finish(), None);
    }
}
