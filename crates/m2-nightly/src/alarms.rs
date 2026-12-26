//! The log alarms: faults seen in play that leave a trace in m2-alpha's
//! log (its stderr) while the contract may still complete.
//!
//! Every limit is a tooling heuristic (invented), a field of
//! [`Thresholds`], and documented in docs/nightly-autoplay.md. Each alarm
//! says once a run what it found and where it was first seen. The wording
//! read here is that of the code that prints it, named at each prefix
//! below: change one, change the other.

use std::collections::{HashMap, VecDeque};

use crate::detect::{Failure, Kind, Thresholds, autoplay_line, between};

/// Natives the port leaves unported on purpose or knows of, that shipped
/// scripts call (docs/fidelity/lua-natives.md, the rows marked `stub`),
/// and the shell library's own state switch, which every briefing calls.
/// Any other one is new.
pub const KNOWN_UNPORTED: [&str; 19] = [
    "Net.ConnectToServer",
    "Gui.FindGuiLocation",
    "Net.EnterLobby",
    "Net.GetHostName",
    "Net.StartServer",
    "Net.Stop",
    "Gui.OnShellLoaded",
    "Net.ApplyCachedFactionRelations",
    "Net.EnterFriendsLobby",
    "Net.ExitFriendsLobby",
    "Net.SendEvent_TeleportPlayerToHardPoint",
    "Player.SetAvailableCostumes",
    "Sys.GetShellCode",
    "Sys.StartSingleplayer",
    "_GuiInternal.MinimapAnimateObjectiveAlpha",
    "_GuiInternal.MinimapAnimateObjectiveSize",
    "_GuiInternal.MinimapAnimateObjectiveSonar",
    "_GuiInternal.MinimapUnanimateObjective",
    "LTILibName.ChangeShellState",
];

/// Where a line was: seconds of play, when the log has told any by then,
/// and its number in the log.
pub type Place = (Option<f64>, usize);

/// Seconds of play as a log tells them: autoplay's `autoplay <t> s:`
/// lines, else (a player's log) the HUD's `hud events at <t>s:`, every
/// 30 s.
#[derive(Default)]
struct Clock {
    now: Option<f64>,
    autoplay: bool,
}

impl Clock {
    /// Reads `line`; whether play began again: the time went back, or a
    /// `start again:` line (crates/m2-alpha/src/main.rs), after which no
    /// time is known until the new world tells one.
    fn read(&mut self, line: &str) -> bool {
        if line.starts_with("start again: ") {
            self.now = None;
            return true;
        }
        let told = if let Some((t, _)) = autoplay_line(line) {
            self.autoplay = true;
            Some(t)
        } else if self.autoplay {
            None
        } else {
            line.strip_prefix("hud events at ")
                .and_then(|r| r.split_once("s:")?.0.parse::<f64>().ok())
        };
        let back = told.is_some_and(|t| self.now.is_some_and(|n| t < n));
        self.now = told.or(self.now);
        back
    }
}

/// What one alarm has met: how often, where first.
#[derive(Default)]
struct Seen {
    count: usize,
    first: Option<Place>,
}

impl Seen {
    fn add(&mut self, at: Place) {
        self.count += 1;
        self.first.get_or_insert(at);
    }
}

/// `at 780 s of play, log line 1234`.
pub fn place(at: Place) -> String {
    match at.0 {
        Some(t) => format!("at {t:.0} s of play, log line {}", at.1),
        None => format!("at log line {}", at.1),
    }
}

/// How often each spawner said something within a window of play.
#[derive(Default)]
struct Window(HashMap<String, VecDeque<Place>>);

impl Window {
    /// One more from `id`; its first place in the window and how many are
    /// in it.
    fn add(&mut self, id: &str, now: f64, line: usize, seconds: f64) -> (Place, usize) {
        let q = self.0.entry(id.to_owned()).or_default();
        q.push_back((Some(now), line));
        while q
            .front()
            .is_some_and(|p| p.0.is_some_and(|t| t < now - seconds))
        {
            q.pop_front();
        }
        (q[0], q.len())
    }
}

/// `traffic 0x<id>...`: the spawner's id and the rest of the line
/// (crates/m2-alpha/src/traffic.rs). Not `road traffic`, whose ids are
/// places in the road's own pool, used over and over.
fn spawner(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("traffic 0x")?;
    let n = rest.find(|c: char| !c.is_ascii_hexdigit())?;
    (n > 0).then(|| rest.split_at(n))
}

/// `spawner vehicle 0x<id> (<name>): keeps 1, asked for 0, made 0: <why>`:
/// the spawner's id and where it stands, told only when its tally or reason
/// changes, and once more after a load (crates/m2-alpha/src/spawn_log.rs; the
/// reasons are traffic.rs's). Logs from before PR 1721 have
/// `traffic 0x<id>: .. no room ..` in its place.
fn spawner_stands(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("spawner vehicle 0x")?;
    let (id, rest) = rest.split_once(' ')?;
    Some((id, rest.rsplit_once(": ")?.1))
}

/// Whether a spawner's line places a vehicle: `traffic 0x<id> (<name>):
/// <vehicle> as <model> at (x, y, z), crew [..]`.
fn places_vehicle(rest: &str) -> bool {
    rest.starts_with(" (")
        && !rest.contains(") in reach but not out: ")
        && rest.contains("): ")
        && rest.contains(" as ")
        && rest.contains(" at (")
}

/// The vehicles in a `pace:` line: `.., 6 vehicles ..`
/// (crates/m2-alpha/src/main.rs, windowed and autoplay).
fn vehicles(line: &str) -> Option<u32> {
    let before = line.strip_prefix("pace: ")?.split(" vehicles").next()?;
    before.rsplit(' ').next()?.parse().ok()
}

/// A support call's line, and whether the scripts took it: `mission: she
/// calls in <key>: <took> (..)` or `mission: support <key> called in:
/// <took>` (crates/m2-alpha/src/mission.rs).
fn support_call(line: &str) -> Option<bool> {
    let took = if let Some(rest) = line.strip_prefix("mission: she calls in ") {
        rest.split_once(": ")?.1
    } else {
        line.strip_prefix("mission: support ")?
            .split_once(" called in: ")?
            .1
    };
    match took.split(' ').next()? {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Whether the call's own line shows she can't pay for it:
/// `(she has cash 5, fuel 100; it costs Some((10.0, 0.0)))`.
fn cannot_pay(line: &str) -> bool {
    let number = |start, end| between(line, start, end)?.parse::<f64>().ok();
    let short = || {
        let (cash, fuel) = (
            number("(she has cash ", ",")?,
            number(", fuel ", "; it costs")?,
        );
        let (c, f) = between(line, "it costs Some((", ")")?.split_once(", ")?;
        Some(c.parse::<f64>().ok()? > cash || f.parse::<f64>().ok()? > fuel)
    };
    short().unwrap_or(false)
}

/// Whether the line after a refused call says a recruit it needs is out:
/// `mission: the call is refused, she is told ".. Crate: Copter unavailable"`
/// (crates/m2-alpha/src/mission.rs, `support::refusal`).
fn recruit_out(line: &str) -> bool {
    line.starts_with("mission: the call is refused, she is told ")
        && line.ends_with(" unavailable\"")
}

/// Whether the log ends in a quit that never finished: the scripts or the
/// pause menu went `back to the front end`, and no `start again:` line
/// came after (both crates/m2-alpha/src/main.rs; the old world gone and
/// the new one up). Where that quit is.
pub fn quit_pending(log: &str) -> Option<Place> {
    let mut quit = None;
    let mut clock = Clock::default();
    for (i, line) in log.lines().enumerate() {
        clock.read(line);
        if line.starts_with("pause: Quit: back to the front end")
            || line.starts_with("mission: the scripts leave play: back to the front end")
        {
            quit = Some((clock.now, i + 1));
        } else if line.starts_with("start again: ") {
            quit = None;
        }
    }
    quit
}

/// Every alarm the log sets off, each once. [`Kind::QuitHung`] is not
/// among them: it needs the exit too ([`crate::detect::analyse`]).
pub fn scan(log: &str, th: &Thresholds) -> Vec<Failure> {
    let mut out: Vec<Failure> = Vec::new();
    let mut raise = |kind: Kind, at: Place, detail: String| {
        if out.iter().all(|f| f.kind != kind) {
            out.push(Failure {
                kind,
                at: at.0,
                detail,
            });
        }
    };

    let mut clock = Clock::default();

    // Voice lines not found: those a bank read soon after may yet excuse,
    // and those of the worlds before this one, which none can.
    let mut missed: Vec<Place> = Vec::new();
    let mut voices = Seen::default();
    let mut throws = Seen::default();
    let mut boxes = Seen::default();
    // Support calls refused, and whether the last line about one may yet
    // say why.
    let mut refused: Vec<Place> = Vec::new();
    let mut unexplained = false;
    let mut unrevived = Seen::default();
    let mut died_held = Seen::default();
    // Lines in a row with the mix over full scale, and the loudest.
    let mut loud = Seen::default();
    let mut loudest = 0.0f64;
    // Clips asked of each character since they were last drawn.
    let mut undrawn: HashMap<String, Seen> = HashMap::new();
    // Delivery helicopters out, and the last call the scripts took.
    let mut helicopters: HashMap<String, Option<f64>> = HashMap::new();
    let mut last_call: Option<Option<f64>> = None;
    // When a recruit was last seen at work: a call taken, a helicopter
    // leaving or home.
    let mut last_work: Option<Option<f64>> = None;
    let mut placed = Window::default();
    let mut no_room = Window::default();
    // The spawners standing at `no room`, each since when.
    let mut standing: HashMap<String, (f64, usize)> = HashMap::new();
    // The climb of the vehicle count: where it began, and its top so far.
    let mut climb: Option<(u32, Place)> = None;
    let mut top = 0u32;
    // New unported natives not followed by a scene yet, by when.
    let mut natives: Vec<(String, Place)> = Vec::new();
    let mut scene = false;

    for (i, line) in log.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        let restarted = clock.read(line);
        let now = clock.now;
        let at: Place = (now, i + 1);
        let new_world = line.starts_with("start again: ");
        if restarted {
            missed.drain(..).for_each(|m| voices.add(m));
        }
        if restarted || line.starts_with("load reset") {
            placed = Window::default();
            no_room = Window::default();
            standing.clear();
            helicopters.clear();
            last_call = None;
            last_work = None;
            unexplained = false;
            undrawn.clear();
            if new_world {
                natives.clear();
                scene = false;
            }
        }
        // Whether `t` is within `seconds` of now; unknown counts as so.
        let since = |t: Option<f64>, seconds: f64| match (t, now) {
            (Some(t), Some(n)) => n - t <= seconds,
            _ => true,
        };

        // Each has said nothing else since; the first by its line, so that
        // the same log always tells the same one.
        if let Some(t) = now
            && let Some((id, &(from, n))) = standing
                .iter()
                .filter(|(_, s)| t - s.0 >= th.no_room_standing_seconds)
                .min_by_key(|(_, s)| s.1)
        {
            // Its own line may be the one that ends it.
            if spawner_stands(line).is_none_or(|(other, _)| other != id) {
                let first = (Some(from), n);
                raise(
                    Kind::TrafficNoRoom,
                    first,
                    format!(
                        "traffic spawner 0x{id} stood without room for {:.0}+ s of play, first {}",
                        th.no_room_standing_seconds,
                        place(first)
                    ),
                );
            }
        }

        // crates/m2-alpha/src/sound.rs, `line_not_found`.
        if line.starts_with("voice: line ") {
            if line.contains(" is in no voice set or bank read (") {
                missed.push(at);
            }
        // A bank is read on a thread of its own, by the wall clock, while an
        // offscreen run plays faster: a line asked for meanwhile is the
        // run's haste. A line asked for before the log told any time is
        // excused only by a bank read before it did.
        // crates/m2-alpha/src/sound.rs, `voice_banks`.
        } else if line.starts_with("voice bank: ") {
            if line.contains(" read: ") {
                missed.retain(|m| match (m.0, now) {
                    (Some(t), Some(n)) => !(0.0..=th.voice_bank_seconds).contains(&(n - t)),
                    (None, None) => false,
                    _ => true,
                });
            }
        // crates/m2-alpha/src/combat.rs, `ThrowWatch::line`.
        } else if line.starts_with("throw-check: FAIL") {
            throws.add(at);
        // crates/m2-alpha/src/main.rs (autoplay) and gamehud.rs.
        } else if line.starts_with("autoplay: only autoplay answers this ")
            || (line.starts_with("hud: dialog box ")
                && line.ends_with(": the HUD has no dialog box"))
        {
            boxes.add(at);
        // crates/m2-alpha/src/combat.rs, the alpha's own stand-up.
        } else if line.starts_with("death: no revive from the scripts in ") {
            unrevived.add(at);
        // crates/m2-alpha/src/mission.rs, `died_invincible`.
        } else if line.starts_with("death: FAULT: she died while the scripts hold her invincible") {
            died_held.add(at);
        // crates/m2-alpha/src/sound.rs, `watch_blasts` and `watch_fires`.
        } else if line.starts_with("sound: ") {
            // The figure before the mix's limiter, where the line has it:
            // the other can't pass 1.0 then.
            if let Some(peak) = between(line, "(over 1 clips), ", " before the limiter")
                .or_else(|| between(line, "mix peak ", " (over 1 clips)"))
                .and_then(|p| p.trim().parse::<f64>().ok())
            {
                if peak > 1.0 {
                    loud.add(at);
                    loudest = loudest.max(peak);
                    if loud.count >= th.loud_lines.max(1) {
                        let first = loud.first.unwrap_or(at);
                        raise(
                            Kind::MixClipping,
                            first,
                            format!(
                                "the mix peaked over 1.0 in {}+ sound lines in a row, first {} (to {loudest:.2} by then)",
                                th.loud_lines,
                                place(first)
                            ),
                        );
                    }
                } else {
                    loud = Seen::default();
                    loudest = 0.0;
                }
            }
        // crates/m2-alpha/src/flights.rs and mission.rs.
        } else if let Some(rest) = line.strip_prefix("delivery: ") {
            if let Some(pilot) = rest.strip_suffix(" flies its helicopter by its AI pilot") {
                helicopters.insert(pilot.to_owned(), now);
                last_work = Some(now);
            } else if let Some(pilot) = rest.strip_suffix(" flies out of sight on its way home") {
                helicopters.remove(pilot);
                last_work = Some(now);
            }
        // The recruit rests after a flight, with no helicopter out: normal,
        // unless none has been at work for so long that one is stuck.
        } else if recruit_out(line) {
            if std::mem::take(&mut unexplained)
                && last_work.is_some_and(|t| since(t, th.helicopter_seconds))
            {
                refused.pop();
            }
        } else if let Some(took) = support_call(line) {
            unexplained = false;
            if took {
                last_call = Some(now);
                last_work = Some(now);
            } else {
                let out = helicopters
                    .values()
                    .any(|&t| since(t, th.helicopter_seconds))
                    || last_call.is_some_and(|t| since(t, th.call_seconds));
                if !out && !cannot_pay(line) {
                    refused.push(at);
                    unexplained = true;
                }
            }
        } else if let Some((id, why)) = spawner_stands(line) {
            if !why.starts_with("no room") {
                standing.remove(id);
            } else if let Some(t) = now {
                standing.entry(id.to_owned()).or_insert((t, i + 1));
            }
        } else if let Some((id, rest)) = spawner(line) {
            // Without a clock nothing can be said of a window of play.
            if let Some(t) = now {
                if rest.contains("no room") {
                    let (first, n) = no_room.add(id, t, i + 1, th.no_room_seconds);
                    if n >= th.no_room_lines.max(1) {
                        raise(
                            Kind::TrafficNoRoom,
                            first,
                            format!(
                                "traffic spawner 0x{id} said no room {n} times within {:.0} s of play, first {}",
                                th.no_room_seconds,
                                place(first)
                            ),
                        );
                    }
                } else if places_vehicle(rest) {
                    let (first, n) = placed.add(id, t, i + 1, th.spawner_seconds);
                    if n > th.spawner_vehicles {
                        raise(
                            Kind::SpawnerRunaway,
                            first,
                            format!(
                                "traffic spawner 0x{id} placed over {} vehicles within {:.0} s of play, first {}",
                                th.spawner_vehicles,
                                th.spawner_seconds,
                                place(first)
                            ),
                        );
                    }
                }
            }
        } else if let Some(n) = vehicles(line) {
            // A real fall (she left the place, a load) ends the climb, and a
            // new low is where it begins.
            let (from, start) = match climb {
                Some(c) if n >= c.0 && n + th.vehicle_fall >= top => c,
                _ => {
                    top = n;
                    (n, at)
                }
            };
            climb = Some((from, start));
            top = top.max(n);
            if n >= th.vehicle_ceiling && n - from >= th.vehicle_climb {
                raise(
                    Kind::VehicleClimb,
                    at,
                    format!(
                        "the vehicle count climbed from {from} ({}) to {n} ({}) without falling",
                        place(start),
                        place(at)
                    ),
                );
            }
        // crates/m2-alpha/src/mission.rs (`Command::RawClip`) and raw.rs.
        } else if let Some(rest) = line.strip_prefix("raw-clip: 0x") {
            if let Some((id, what)) = rest.split_once(' ') {
                if what.starts_with("cannot play ") && what.contains(": no such character drawn")
                    || what.starts_with("plays ") && what.ends_with(", not drawn yet)")
                {
                    let s = undrawn.entry(id.to_owned()).or_default();
                    s.add(at);
                    if s.count >= th.undrawn_clips.max(1) {
                        let first = s.first.unwrap_or(at);
                        raise(
                            Kind::UndrawnCharacter,
                            first,
                            format!(
                                "character 0x{id} was asked for {}+ clips in a row without being drawn, first {}",
                                th.undrawn_clips,
                                place(first)
                            ),
                        );
                    }
                } else if what.starts_with("plays ") || what.starts_with("drawn ") {
                    undrawn.remove(id);
                }
            }
        // crates/m2-alpha/src/mission.rs (`Command::Cinematic`).
        } else if line.starts_with("mission: cinematic mode ") {
            scene = line.starts_with("mission: cinematic mode on");
        // crates/m2-game/src/script.rs, `tell_unported`.
        } else if let Some(name) = line
            .strip_prefix("script: unported native ")
            .and_then(|r| r.split(' ').next())
            && !KNOWN_UNPORTED.contains(&name)
            // The name goes into issues: a native's name and nothing else.
            && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.".contains(c))
        {
            natives.push((name.to_owned(), at));
        }
        if scene {
            for (name, first) in natives.drain(..) {
                if since(first.0, th.native_scene_seconds) {
                    raise(
                        Kind::NewUnportedNative,
                        first,
                        format!(
                            "a scene met the unported native {name}, not one of the known ones, first {}",
                            place(first)
                        ),
                    );
                }
            }
        }
    }

    missed.into_iter().for_each(|m| voices.add(m));
    let refused = Seen {
        count: refused.len(),
        first: refused.first().copied(),
    };
    let mut counted = |kind, seen: &Seen, limit: usize, what: &str| {
        if let Some(first) = seen.first.filter(|_| seen.count >= limit.max(1)) {
            raise(
                kind,
                first,
                format!("{} {what}, first {}", seen.count, place(first)),
            );
        }
    };
    counted(
        Kind::VoiceMissing,
        &voices,
        th.voice_lines,
        "voice line(s) in no voice set or bank read, not heard",
    );
    counted(
        Kind::ThrowCheck,
        &throws,
        th.throw_fails,
        "throw(s) failed throw-check (the item not in her hand as it should be)",
    );
    counted(
        Kind::UndrawnBox,
        &boxes,
        th.undrawn_boxes,
        "box(es) of the scripts the HUD never draws",
    );
    counted(
        Kind::SupportRefused,
        &refused,
        th.refused_calls,
        "support call(s) refused with no delivery helicopter out and the cost in hand",
    );
    counted(
        Kind::NoRevive,
        &unrevived,
        1,
        "death(s) the scripts did not revive her from",
    );
    counted(
        Kind::DiedInvincible,
        &died_held,
        1,
        "death(s) while the scripts held her invincible",
    );
    out.sort_by_key(|f| f.kind);
    out
}
