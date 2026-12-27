//! `--traffic-log <file>`: one line per road car every 0.1 s of game time,
//! for measuring our traffic beside the original's (issue 1755). The
//! format is in `docs/fidelity/gaps/traffic-log.md`. Only a log: it reads
//! what [`crate::roads::RoadTraffic::drive`] worked out and changes
//! nothing, and without the flag there is none ([`TrafficLog`] is not made).
//!
//! The causes are the 360's own where the port has them: 0x822B9440 hands
//! back, with the speed it asks, why (1 a dead end, 2 the junction's flow
//! control, which the port has not, 3 something in the way, 4 a car
//! ahead). The rest ([`Held::Reaction`], [`Held::Wrecked`],
//! [`Held::Taken`]) are the log's own names.

use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use m2_engine::car_ahead::Order;
use m2_engine::road_driver;
use m2_math::glam::Vec3;

/// Lines a second of game time, for each car.
const A_SECOND: f64 = 10.0;
/// A tick this little short of its time counts as on it, seconds: six of
/// the game's ticks come to a hair under 0.1 s.
const SLACK: f64 = 0.0005;

/// What holds a car up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Held {
    #[default]
    Nothing,
    /// The 360's reason 1: near its road's end, which leads nowhere.
    DeadEnd,
    /// Reason 3: the box just ahead of it meets something.
    InTheWay,
    /// Reason 4: a car (or her) ahead in its lane slows or stops it.
    CarAhead,
    /// The reaction to a car close ahead that drives it instead
    /// ([`m2_engine::car_ahead`]), by its number.
    Reaction(u8),
    Wrecked,
    /// She has driven it: traffic no more.
    Taken,
}

impl fmt::Display for Held {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Nothing => "none",
            Self::DeadEnd => "dead_end",
            Self::InTheWay => "in_the_way",
            Self::CarAhead => "car_ahead",
            Self::Reaction(n) => return write!(f, "reaction_{n}"),
            Self::Wrecked => "wrecked",
            Self::Taken => "taken",
        })
    }
}

/// What holds the road driver up, of several at once the one 0x822B9440
/// names: something in the way; a car ahead that stops it or, off its
/// line, halves its speed; a dead end; a car ahead it only eases off for.
/// `ahead` is the gap to the car ahead and whether it is in line, `v` its
/// own speed, `base` the speed it would ask on a clear road.
pub fn held_by(
    in_the_way: bool,
    ahead: Option<(f32, bool)>,
    v: f32,
    base: f32,
    dead_end: bool,
) -> Held {
    let asked = ahead.and_then(|(gap, aligned)| road_driver::follow(gap, v, base, aligned));
    let off_line = ahead.is_some_and(|(_, aligned)| !aligned);
    match asked {
        _ if in_the_way => Held::InTheWay,
        Some(s) if off_line || s <= 0.0 => Held::CarAhead,
        _ if dead_end => Held::DeadEnd,
        Some(s) if s < base => Held::CarAhead,
        _ => Held::Nothing,
    }
}

/// What holds a car up with a reaction's `order` in charge, `driver` being
/// what holds the road driver up ([`held_by`]). A reaction that names no
/// speed (2, driving on) leaves the driver's, and so what holds that.
pub fn held_under(order: Option<Order>, reaction: u8, driver: Held) -> Held {
    match order {
        None => driver,
        Some(Order::Drive { speed: None, .. }) if driver != Held::Nothing => driver,
        Some(_) => Held::Reaction(reaction),
    }
}

/// One car at one moment.
#[derive(Clone, Copy, Debug)]
pub struct Car {
    pub entity: u32,
    /// Its road's entity.
    pub road: u32,
    /// Going from the road's first point to its last.
    pub forward: bool,
    pub lane: usize,
    pub at: Vec3,
    /// The way it faces (level).
    pub heading: Vec3,
    /// Speed ahead, m/s.
    pub speed: f32,
    /// Speed its driver wants, m/s; `None` when it was asked nothing new.
    pub want: Option<f32>,
    pub held: Held,
}

/// `x` to `places` decimals, never "-0.00".
fn tidy(x: f32, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (f64::from(x) * k).round() / k + 0.0
}

impl Car {
    /// Its line at game time `t`, held so for `held_for` seconds, wanting
    /// `want`.
    fn line(&self, t: f64, want: f32, held_for: f64) -> String {
        let [x, y, z] = self.at.to_array().map(|v| tidy(v, 2));
        let heading = f64::from(self.heading.x.atan2(self.heading.z)).to_degrees();
        let heading = (heading.rem_euclid(360.0) * 10.0).round() / 10.0 % 360.0;
        format!(
            "t={t:.3} car={:#010x} road={:#010x} dir={} lane={} at={x:.2},{y:.2},{z:.2} \
             heading={heading:.1} speed={:.2} want={:.2} held={} for={held_for:.2}",
            self.entity,
            self.road,
            if self.forward { "fwd" } else { "back" },
            self.lane,
            tidy(self.speed, 2),
            tidy(want, 2),
            self.held,
        )
    }
}

/// What a car was held by last tick and since when, and what it wanted.
#[derive(Clone, Copy, Debug)]
struct Past {
    held: Held,
    since: f64,
    want: f32,
    seen: u64,
}

#[derive(Debug, Default)]
pub struct TrafficLog {
    /// Where it writes, and the file, until writing to it fails.
    path: PathBuf,
    file: Option<File>,
    /// Game time since it was turned on, seconds, and ticks.
    t: f64,
    tick: u64,
    /// The next tenth due, and whether this tick writes it.
    next: u64,
    due: bool,
    cars: HashMap<u32, Past>,
    /// The lines of this tick.
    lines: String,
}

impl TrafficLog {
    /// A log to a new file at `path`.
    pub fn create(path: &Path) -> anyhow::Result<Self> {
        let file =
            File::create(path).with_context(|| format!("--traffic-log {}", path.display()))?;
        Ok(Self {
            path: path.to_owned(),
            file: Some(file),
            ..Self::default()
        })
    }

    /// Whether it is the log at `path`, one that failed there too: that
    /// file is not to be made anew.
    pub fn is_at(&self, path: &Path) -> bool {
        self.path == path
    }

    /// Another world starts: its time runs on, the old one's cars are gone.
    pub fn new_world(&mut self) {
        self.cars.clear();
    }

    /// A tick begins: its cars follow ([`Self::car`]), as they stand
    /// before it moves them.
    pub fn begin(&mut self) {
        let tenth = ((self.t + SLACK) * A_SECOND) as u64;
        self.due = tenth >= self.next;
        if self.due {
            self.next = tenth + 1;
        }
    }

    /// One car this tick.
    pub fn car(&mut self, car: &Car) {
        let (t, tick) = (self.t, self.tick);
        let past = self.cars.entry(car.entity).or_insert(Past {
            held: car.held,
            since: t,
            want: 0.0,
            seen: tick,
        });
        if past.held != car.held {
            (past.held, past.since) = (car.held, t);
        }
        past.want = car.want.unwrap_or(past.want);
        past.seen = tick;
        if self.due {
            let held_for = if car.held == Held::Nothing {
                0.0
            } else {
                t - past.since
            };
            let _ = writeln!(self.lines, "{}", car.line(t, past.want, held_for));
        }
    }

    /// The tick of `dt` seconds ends: its lines go out. A car no longer
    /// there is forgotten (its id may come again as another car).
    pub fn end(&mut self, dt: f32) {
        let tick = self.tick;
        self.cars.retain(|_, p| p.seen == tick);
        self.tick += 1;
        self.t += f64::from(dt);
        let Some(file) = &mut self.file else {
            return;
        };
        if self.lines.is_empty() {
            return;
        }
        // In one write, so a launch that ends itself loses none.
        if let Err(e) = file.write_all(self.lines.as_bytes()) {
            let path = self.path.display();
            eprintln!("traffic log: {path}: {e}; no more is written");
            self.file = None;
        }
        self.lines.clear();
    }

    /// What it would have written, for one without a file.
    #[cfg(test)]
    pub fn text(&self) -> &str {
        &self.lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car(held: Held) -> Car {
        Car {
            entity: 0xf200_0003,
            road: 0x12_b8fc,
            forward: true,
            lane: 1,
            at: Vec3::new(1234.567, -0.001, -987.654),
            heading: Vec3::NEG_X,
            speed: 12.345,
            want: Some(20.0),
            held,
        }
    }

    #[test]
    fn a_line_has_every_field() {
        assert_eq!(
            car(Held::CarAhead).line(12.3, 20.0, 1.25),
            "t=12.300 car=0xf2000003 road=0x0012b8fc dir=fwd lane=1 \
             at=1234.57,0.00,-987.65 heading=270.0 speed=12.35 want=20.00 \
             held=car_ahead for=1.25"
        );
        let back = Car {
            forward: false,
            // A hair short of a whole turn is written as 0, not 360.
            heading: Vec3::new(-1.0e-4, 0.0, 1.0),
            speed: -0.001,
            ..car(Held::Nothing)
        };
        let line = back.line(0.0, 0.0, 0.0);
        assert!(line.contains(" dir=back "), "{line}");
        assert!(line.contains(" heading=0.0 speed=0.00 "), "{line}");
        assert!(line.ends_with(" held=none for=0.00"), "{line}");
    }

    #[test]
    fn each_cause_has_its_name() {
        let names = [
            (Held::Nothing, "none"),
            (Held::DeadEnd, "dead_end"),
            (Held::InTheWay, "in_the_way"),
            (Held::CarAhead, "car_ahead"),
            (Held::Reaction(4), "reaction_4"),
            (Held::Wrecked, "wrecked"),
            (Held::Taken, "taken"),
        ];
        for (held, name) in names {
            assert_eq!(held.to_string(), name);
        }
    }

    // 0x822B9440's order: something in the way, a car ahead that stops or
    // halves it, a dead end, then a car it eases off for.
    #[test]
    fn of_several_causes_it_names_the_360s() {
        let near = Some((5.0, true));
        let easing = Some((25.0, true));
        let off_line = Some((25.0, false));
        assert_eq!(held_by(true, near, 0.0, 10.0, true), Held::InTheWay);
        assert_eq!(held_by(false, near, 0.0, 10.0, true), Held::CarAhead);
        assert_eq!(held_by(false, off_line, 0.0, 10.0, true), Held::CarAhead);
        assert_eq!(held_by(false, easing, 0.0, 10.0, true), Held::DeadEnd);
        assert_eq!(held_by(false, easing, 0.0, 10.0, false), Held::CarAhead);
        let far = Some((40.0, true));
        assert_eq!(held_by(false, far, 0.0, 10.0, false), Held::Nothing);
        assert_eq!(held_by(false, None, 0.0, 10.0, false), Held::Nothing);
    }

    // Reaction 2 may drive on at the road driver's own speed: what holds
    // that is named, not the reaction.
    #[test]
    fn a_reaction_without_a_speed_names_what_holds_the_driver() {
        let on = |speed| Some(Order::Drive { speed, side: 0.0 });
        for held in [Held::InTheWay, Held::DeadEnd, Held::CarAhead] {
            assert_eq!(held_under(None, 0, held), held);
            assert_eq!(held_under(on(None), 2, held), held);
            assert_eq!(held_under(on(Some(4.0)), 2, held), Held::Reaction(2));
            assert_eq!(held_under(Some(Order::Keep), 5, held), Held::Reaction(5));
        }
        assert_eq!(held_under(on(None), 2, Held::Nothing), Held::Reaction(2));
        assert_eq!(held_under(None, 0, Held::Nothing), Held::Nothing);
    }

    #[test]
    fn it_counts_how_long_the_same_thing_holds_it() {
        let mut log = TrafficLog::default();
        let mut tick = |held, want| {
            log.begin();
            log.car(&Car { want, ..car(held) });
            log.end(0.1);
        };
        tick(Held::InTheWay, Some(0.0));
        tick(Held::InTheWay, Some(0.0));
        tick(Held::CarAhead, Some(7.0));
        // Asked nothing new: it wants what it did.
        tick(Held::CarAhead, None);
        tick(Held::Nothing, Some(20.0));
        let ends: Vec<&str> = log
            .text()
            .lines()
            .map(|l| l.split_once("want=").unwrap().1)
            .collect();
        assert_eq!(
            ends,
            [
                "0.00 held=in_the_way for=0.00",
                "0.00 held=in_the_way for=0.10",
                "7.00 held=car_ahead for=0.00",
                "7.00 held=car_ahead for=0.10",
                "20.00 held=none for=0.00",
            ]
        );
    }

    // An id taken away and come again is another car: its time starts over.
    #[test]
    fn a_car_gone_is_forgotten() {
        let mut log = TrafficLog::default();
        for there in [true, true, false, true] {
            log.begin();
            if there {
                log.car(&car(Held::Wrecked));
            }
            log.end(0.1);
        }
        let last = log.text().lines().last().unwrap();
        assert!(last.ends_with("held=wrecked for=0.00"), "{last}");
    }

    #[test]
    fn it_writes_its_lines_to_the_file() {
        let path = std::env::temp_dir().join(format!("m2-traffic-log-{}.txt", std::process::id()));
        let mut log = TrafficLog::create(&path).unwrap();
        assert!(log.is_at(&path) && !log.is_at(Path::new("other")));
        for _ in 0..12 {
            log.begin();
            log.car(&car(Held::Nothing));
            log.end(1.0 / 60.0);
        }
        // Read while it is still open: nothing waits in a buffer.
        let text = std::fs::read_to_string(&path).unwrap();
        drop(log);
        std::fs::remove_file(&path).unwrap();
        let times: Vec<&str> = text.lines().map(|l| &l[..7]).collect();
        assert_eq!(times, ["t=0.000", "t=0.100"]);
    }
}
