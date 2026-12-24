//! Logging for a playtest (2026-12-24, build-20261224-f7e9276): after a
//! satellite bomb on the villa's cage, Carmona was above the cage that
//! should hold him. The cause isn't known: how the contract sets him and
//! the cage up is in the game's files. So every blast near a story
//! character ([`crate::npc::Npc::held`]) is followed for [`FOLLOW`]
//! seconds and written to the log, `held-watch:` lines. **Logging only**:
//! nothing here changes what a blast does.
//!
//! - The person: where their body is (the hips while limp), their health, what the scripts set on
//!   them, whether they are standing, knocked down or limp, and what is
//!   under and over them ([`crate::npc::Npc::watch_line`]).
//! - What stood or lay within [`AROUND`] metres when the blast went off,
//!   loose bodies too: each thing's template and model, and each change
//!   after (where it lies, knocked loose, taken off, which model is drawn,
//!   whether its fixed collision stands, health), and what comes within
//!   that reach after (a wreck put up in its place).
//!
//! Not listed: the collision of a terrain cell or of a merged batch of
//! buildings that is no placed object of its own.

use std::collections::{HashMap, HashSet};

use m2_engine::{Physics, StaticKey, World};
use m2_math::glam::Vec3;

use crate::destruct::Destruction;
use crate::props::Props;

/// How long after a blast it is followed, seconds (invented).
pub const FOLLOW: f32 = 20.0;
/// When the person is written down after a blast, seconds (invented).
const REPORTS: [f32; 6] = [0.0, 0.5, 1.5, 4.0, 10.0, FOLLOW];
/// How near a story character a thing is listed, metres (invented).
const AROUND: f32 = 6.0;

/// One story character followed after a blast.
#[derive(Debug)]
pub struct Followed {
    pub spawn: u32,
    /// Where they were when the blast went off.
    from: Vec3,
    since: f32,
    reported: usize,
    /// What stood round them, each as last written; `None` until listed.
    things: Option<Vec<(StaticKey, String)>>,
}

#[derive(Debug, Default)]
pub struct HeldWatch {
    pub followed: Vec<Followed>,
    /// Those the scripts have made invincible (`Object.SetInvincible`),
    /// kept only to be written down: the port does not apply it to
    /// people.
    invincible: HashSet<u32>,
    /// Every line written, for the tests.
    #[cfg(test)]
    pub lines: Vec<String>,
}

impl HeldWatch {
    pub fn say(&mut self, line: String) {
        eprintln!("held-watch: {line}");
        #[cfg(test)]
        self.lines.push(line);
    }

    pub fn note_invincible(&mut self, guid: u32, on: bool) {
        if on {
            self.invincible.insert(guid);
        } else {
            self.invincible.remove(&guid);
        }
        self.say(format!(
            "the scripts set {guid:#010x} invincible = {on} (applied to her alone, not to people or things)"
        ));
    }

    pub fn invincible(&self, guid: u32) -> bool {
        self.invincible.contains(&guid)
    }

    /// Follows `spawn`, at `at`, from now (again, if already followed).
    pub fn follow(&mut self, spawn: u32, at: Vec3) {
        match self.followed.iter_mut().find(|f| f.spawn == spawn) {
            Some(f) => (f.since, f.reported) = (0.0, 0),
            None => self.followed.push(Followed {
                spawn,
                from: at,
                since: 0.0,
                reported: 0,
                things: None,
            }),
        }
    }

    /// `dt` seconds on: those whose person is due to be written down,
    /// with how long since the blast and how far across and up their body
    /// (`at_now`) is from where the blast found it.
    pub fn due(&mut self, dt: f32, at_now: &HashMap<u32, Vec3>) -> Vec<(u32, f32, f32, f32)> {
        let mut due = Vec::new();
        for f in &mut self.followed {
            if REPORTS.get(f.reported).is_some_and(|&t| f.since >= t) {
                f.reported += 1;
                if let Some(&at) = at_now.get(&f.spawn) {
                    let way = at - f.from;
                    due.push((f.spawn, f.since, way.with_y(0.0).length(), way.y));
                }
            }
            f.since += dt;
        }
        self.followed.retain(|f| f.since <= FOLLOW + 1.0);
        due
    }

    /// Lists what stands and lies round each one newly followed (called
    /// before the blast knocks anything loose or breaks it), and writes
    /// down what has changed of it, and what has come within reach since.
    /// Without a `world` only the props are looked at (the tests).
    pub fn things(
        &mut self,
        world: Option<&World>,
        physics: &Physics,
        props: &Props,
        destruction: &Destruction,
    ) {
        let mut lines = Vec::new();
        for f in &mut self.followed {
            let (spawn, since) = (f.spawn, f.since);
            let first = f.things.is_none();
            let listed = f.things.get_or_insert_default();
            for (key, was) in listed.iter_mut() {
                let state = state_of(world, physics, props, destruction, *key);
                if state != *was {
                    lines.push(format!(
                        "by {spawn:#010x}: {}: now {state} (after {since:.1} s)",
                        name_of(world, props, *key)
                    ));
                    *was = state;
                }
            }
            let mut near: Vec<StaticKey> = Vec::new();
            if let Some(world) = world {
                near.extend(
                    world
                        .near(f.from, AROUND)
                        .into_iter()
                        .map(|(i, _)| i)
                        .chain(world.knocked_near(f.from, AROUND))
                        .map(StaticKey::Object),
                );
            }
            near.extend(
                props
                    .shown_near(physics, f.from, AROUND)
                    .map(StaticKey::Entity),
            );
            for key in near {
                if listed.iter().any(|(k, _)| *k == key) {
                    continue;
                }
                let state = state_of(world, physics, props, destruction, key);
                let came = if first {
                    String::new()
                } else {
                    format!(" (came within reach after {since:.1} s)")
                };
                lines.push(format!(
                    "by {spawn:#010x}: {}: {state}{came}",
                    name_of(world, props, key)
                ));
                listed.push((key, state));
            }
            if first && listed.is_empty() {
                lines.push(format!(
                    "by {spawn:#010x}: no placed object or prop within {AROUND} m"
                ));
            }
        }
        for line in lines {
            self.say(line);
        }
    }
}

/// Which thing `key` is: its template, its own model and, on the island,
/// its entity.
fn name_of(world: Option<&World>, props: &Props, key: StaticKey) -> String {
    let (what, template, model) = match (key, world) {
        (StaticKey::Object(i), Some(world)) => {
            let o = &world.index.objects[i];
            (
                format!("object {i} ({:#010x})", o.entity),
                o.template,
                o.model,
            )
        }
        (StaticKey::Entity(e), _) => {
            let (template, model) = props.get(e).map_or((0, 0), |(p, _)| (p.template, p.model));
            (format!("prop {e:#010x}"), template, model)
        }
        // Only the two above are listed.
        _ => (format!("{key:?}"), 0, 0),
    };
    let db = world.map(|w| &w.index.template_db);
    let name = db
        .and_then(|db| db.names.get(&template))
        .map_or("?", String::as_str);
    let heavy = db.and_then(|db| db.prop_physics.get(&template).map(|p| p.heavy));
    format!("{what} {name:?} template {template:#010x} model {model:#010x} heavy {heavy:?}")
}

/// How `key` stands, to a half metre (so a thing at rest is not written
/// down again): where it lies, the model drawn and whether it has fixed
/// collision (a loose body carries its own).
fn state_of(
    world: Option<&World>,
    physics: &Physics,
    props: &Props,
    destruction: &Destruction,
    key: StaticKey,
) -> String {
    let half = |v: Vec3| (v * 2.0).round() / 2.0;
    let health = world.and_then(|w| destruction.health_of(w, props, key));
    match (key, world) {
        (StaticKey::Object(i), Some(world)) => {
            let body = world.knocked_at(i);
            let at = body.unwrap_or(world.index.objects[i].position);
            let wrecked = world.destroyed.contains(&i);
            let drawn = if world.is_taken(i) {
                "not as this object (taken off)"
            } else if !wrecked {
                "intact"
            } else if world.object_model(i).is_some_and(|m| m.has_wreck()) {
                "wreck"
            } else {
                "nothing (destroyed)"
            };
            let fixed = physics.has_static(key)
                || world.member_key(i).is_some_and(|m| physics.has_static(m));
            format!(
                "at {:.1}, drawn {drawn}, fixed collision {fixed}, loose body {}, knocked loose {}, comes loose {}, health {health:?}",
                half(at),
                body.is_some(),
                world.knocked_loose(i).is_some(),
                world.loose_mass(i).is_some(),
            )
        }
        (StaticKey::Entity(e), _) => {
            let body = props.body_at(physics, e);
            let at = body.or_else(|| props.place_of(e)).unwrap_or_default();
            format!(
                "at {:.1}, drawn {}, fixed collision {}, loose body {}, knocked loose {}, health {health:?}",
                half(at),
                props.drawn_as(e),
                physics.has_static(key),
                body.is_some(),
                props.knocked_loose(e).is_some(),
            )
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A cage as a prop: listed as it stands, then written down again when
    // it is a loose body somewhere else, and found by a later follower
    // where it lies, not where it was put up.
    #[test]
    fn a_cage_is_followed_as_it_comes_loose_and_moves() {
        let mut physics = crate::npc::tests::ground();
        let mut props = Props::default();
        let destruction = Destruction::default();
        props.show_loose_for_test(&mut physics, 0x77, Vec3::new(2.0, 0.5, 0.0));
        let mut watch = HeldWatch::default();
        watch.follow(0x42, Vec3::ZERO);
        watch.things(None, &physics, &props, &destruction);
        let first = watch.lines.join("\n");
        assert!(first.contains("prop 0x00000077"), "{first}");
        assert!(first.contains("drawn intact, fixed collision true, loose body false"));
        assert!(props.knock(&mut physics, 0x77, Vec3::X * 40.0, Vec3::ZERO, true));
        for _ in 0..60 {
            physics.step(1.0 / 60.0);
        }
        let now = props.body_at(&physics, 0x77).expect("a loose body");
        assert!(now.x > 10.0, "it flew: {now}");
        watch.things(None, &physics, &props, &destruction);
        let last = watch.lines.last().unwrap();
        assert!(
            last.contains("fixed collision false, loose body true"),
            "{last}"
        );
        let mut later = HeldWatch::default();
        later.follow(0x43, now);
        later.things(None, &physics, &props, &destruction);
        assert!(
            later.lines[0].contains("loose body true"),
            "{:?}",
            later.lines
        );
    }
}
