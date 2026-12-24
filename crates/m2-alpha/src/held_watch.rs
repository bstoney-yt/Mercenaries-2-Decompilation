//! Logging for a playtest (2026-12-24, build-20261224-f7e9276): after a
//! satellite bomb on the villa's cage, Carmona was above the cage that
//! should hold him. The cause isn't known: how the contract sets him and
//! the cage up is in the game's files. So every blast near a story
//! character ([`crate::npc::Npc::held`]) is followed for [`FOLLOW`]
//! seconds and written to the log, `held-watch:` lines. **Logging only**:
//! nothing here changes what a blast does.
//!
//! - The person: where they are, their health, what the scripts set on
//!   them, whether they are standing, knocked down or limp, and what is
//!   under and over them ([`crate::npc::Npc::watch_line`]).
//! - What stood within [`AROUND`] metres when the blast went off: each
//!   thing's template, whether a strike throws it, and each change after
//!   (knocked loose, taken off, broken, health), with where it then lies.

use std::collections::{HashMap, HashSet};

use m2_engine::{StaticKey, World};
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
    /// with how long since the blast and how far they were then from
    /// `at_now`.
    pub fn due(&mut self, dt: f32, at_now: &HashMap<u32, Vec3>) -> Vec<(u32, f32, f32)> {
        let mut due = Vec::new();
        for f in &mut self.followed {
            if REPORTS.get(f.reported).is_some_and(|&t| f.since >= t) {
                f.reported += 1;
                if let Some(&at) = at_now.get(&f.spawn) {
                    due.push((f.spawn, f.since, at.distance(f.from)));
                }
            }
            f.since += dt;
        }
        self.followed.retain(|f| f.since <= FOLLOW + 1.0);
        due
    }

    /// Lists what stands round each one newly followed (called before the
    /// blast knocks anything loose or breaks it), and writes down what has
    /// changed of what was listed.
    pub fn things(&mut self, world: &World, props: &Props, destruction: &Destruction) {
        let mut lines = Vec::new();
        for f in &mut self.followed {
            let spawn = f.spawn;
            match &mut f.things {
                None => {
                    let mut listed = Vec::new();
                    let objects = world.near(f.from, AROUND);
                    let keys = objects
                        .iter()
                        .map(|&(i, _)| StaticKey::Object(i))
                        .chain(props.shown_near(f.from, AROUND).map(StaticKey::Entity));
                    for key in keys {
                        let state = state_of(world, props, destruction, key);
                        lines.push(format!(
                            "by {spawn:#010x}: {}: {state}",
                            name_of(world, props, key)
                        ));
                        listed.push((key, state));
                    }
                    if listed.is_empty() {
                        lines.push(format!("by {spawn:#010x}: nothing within {AROUND} m"));
                    }
                    f.things = Some(listed);
                }
                Some(listed) => {
                    for (key, was) in listed {
                        let state = state_of(world, props, destruction, *key);
                        if state != *was {
                            lines.push(format!(
                                "by {spawn:#010x}: {}: now {state} (after {:.1} s)",
                                name_of(world, props, *key),
                                f.since
                            ));
                            *was = state;
                        }
                    }
                }
            }
        }
        for line in lines {
            self.say(line);
        }
    }
}

/// Which thing `key` is: its template and, on the island, its entity.
fn name_of(world: &World, props: &Props, key: StaticKey) -> String {
    let db = &world.index.template_db;
    let (what, template, model) = match key {
        StaticKey::Object(i) => {
            let o = &world.index.objects[i];
            (
                format!("object {i} ({:#010x})", o.entity),
                o.template,
                o.model,
            )
        }
        StaticKey::Entity(e) => {
            let (template, model) = props.get(e).map_or((0, 0), |(p, _)| (p.template, p.model));
            (format!("prop {e:#010x}"), template, model)
        }
        // Only the two above are listed.
        _ => (format!("{key:?}"), 0, 0),
    };
    let name = db.names.get(&template).map_or("?", String::as_str);
    let heavy = db.prop_physics.get(&template).map(|p| p.heavy);
    format!("{what} {name:?} template {template:#010x} model {model:#010x} heavy {heavy:?}")
}

/// How `key` stands, to a half metre (so a thing at rest is not written
/// down again).
fn state_of(world: &World, props: &Props, destruction: &Destruction, key: StaticKey) -> String {
    let half = |v: Vec3| (v * 2.0).round() / 2.0;
    let health = destruction.health_of(world, props, key);
    match key {
        StaticKey::Object(i) => {
            let at = world
                .knocked_at(i)
                .unwrap_or(world.index.objects[i].position);
            format!(
                "at {:.1}, knocked loose {}, taken off {}, comes loose {}, health {health:?}",
                half(at),
                world.knocked_loose(i).is_some(),
                world.is_taken(i),
                world.loose_mass(i).is_some(),
            )
        }
        StaticKey::Entity(e) => {
            let at = props
                .body_at(&world.physics, e)
                .or_else(|| props.place_of(e))
                .unwrap_or_default();
            format!(
                "at {:.1}, shown {}, knocked loose {}, wrecked {}, health {health:?}",
                half(at),
                props.get(e).is_some(),
                props.knocked_loose(e).is_some(),
                props.get(e).is_some_and(|(p, _)| p.wrecked),
            )
        }
        _ => format!("health {health:?}"),
    }
}
