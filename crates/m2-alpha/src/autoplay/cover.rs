//! Badly hurt and under fire, she breaks off, gets out of sight and comes
//! back once healed (28 deaths in 16 bot runs of 2026-12-28 to 31, 15 of
//! them after a long time badly hurt). Bot tuning, all its numbers
//! invented: the bot has no counterpart in the original.
//!
//! It relies on the game's own healing and changes nothing of it: the hero
//! script's (module 51728909, from samples). From 7.5 s after her last loss
//! of health, ticks of 3% of what she is missing, raised to 1 if that is
//! less; the next tick comes max(2.5 / that 3%, 0.3) s later, by the 3%
//! before it is raised: with 10 missing, 8.3 s
//! (`docs/fidelity/death.md`; without the scripts `Combat::heal` does the
//! same). From 20 of 100 to [`HEALED`] that takes some 40 s, the 7.5 s
//! with it.

use m2_engine::{Character, Physics};
use m2_math::glam::Vec3;

use super::{
    Autoplay, BUSY_NEAR, DESIGNATOR_WAIT, FOOT_CELL, Goal, Keep, ON_FOOT, RUN, crew_fights,
    vehicle_at,
};
use crate::game::Game;
use crate::mission::WATERLINE;
use crate::player::Intent;
use crate::route::{Mover, Route};

/// Badly hurt: this share of her whole health or less.
const HURT: f32 = 0.35;
/// Healed enough to go back: this share or more. (The last of it comes back
/// ever slower: from 60 to 90 of 100 takes some 110 s.)
const HEALED: f32 = 0.6;
/// Under fire: health lost within these seconds, or a soldier on to her
/// who sees her from within this far (metres).
const HIT_LATELY: f32 = 3.0;
const FIRE_FROM: f32 = 60.0;
/// She hides from those on to her within this far, metres, the nearest few.
const FOES_FROM: f32 = 120.0;
const FOES_MOST: usize = 8;
/// She hides at most this long at a time, and gives up when her health
/// hasn't risen for this long, from her last hit if that came later (the
/// walk, the 7.5 s before the healing begins and a tick). Seconds.
const HIDE_MOST: f32 = 75.0;
const NO_HEALING: f32 = 20.0;
/// Having given up she fights on this long before she may hide again; with
/// no cover found she looks again after this long. Seconds.
const FIGHT_ON: f32 = 30.0;
const LOOK_AGAIN: f32 = 3.0;
/// Hiding, she looks this often whether the spot is still out of sight.
const CHECK_EVERY: f32 = 1.0;
/// A spot not got to in this long is left for another (sooner than she
/// would hop, [`super::HOP_AFTER`]). Seconds.
const WALK_MOST: f32 = 10.0;
/// On the spot: within this of it, metres (flat, and up or down).
const ON_IT: (f32, f32) = (1.0, 2.0);
/// Where spots are looked for, metres round her, and in how many
/// directions; the ways of the best few are planned.
const RINGS: [f32; 6] = [3.0, 6.0, 10.0, 15.0, 20.0, 26.0];
const TURNS: u32 = 16;
const WAYS: usize = 6;
/// Not this near one given up, nor this near someone on to her, metres.
const OTHER: f32 = 3.0;
const FOE_CLEAR: f32 = 6.0;
/// What must be out of sight over a spot: her head and her middle, and her
/// middle this far to each side, as she stops short of the very spot.
const HEAD: f32 = 1.6;
const MIDDLE: f32 = 0.9;
const SIDE: f32 = 0.7;
/// The eyes of a vehicle's crew over where it stands, metres.
const CREW_EYES: f32 = 2.0;
/// The ground at a spot is looked for from this far over hers, metres.
const OVER: f32 = 4.0;

/// Her hiding: where, and since when.
#[derive(Debug)]
pub(super) struct Hide {
    /// Where she hides.
    spot: Vec3,
    /// Since when she hides at all, and when her health last rose (or that).
    since: f32,
    rose: f32,
    /// When she set out for the spot, and when she last looked whether it
    /// is out of sight.
    set_out: f32,
    checked: f32,
    /// Spots that turned out no good.
    tried: Vec<Vec3>,
}

/// What she minds her health by.
#[derive(Debug, Default)]
pub(super) struct Health {
    /// Her health last tick, and when she last lost any.
    seen: f32,
    hit: Option<f32>,
    /// Not hiding again before this.
    not_before: f32,
    /// She hid and did not heal: no hiding until her health rises.
    no_healing: bool,
    pub(super) hide: Option<Hide>,
}

/// Those on to her near `here`: where the nearest few look from, and
/// whether each is a soldier on foot (else a vehicle's crew).
fn foes(game: &Game, here: Vec3) -> Vec<(Vec3, bool)> {
    let soldiers = (game.scene.people.npcs.iter())
        .filter(|n| n.alive && n.soldier && n.alert)
        .map(|n| (n.character.position + Vec3::Y * HEAD, true));
    let fights = |f: &str| game.scene.people.fights_for(f);
    let crews = (game.scene.vehicles.iter().enumerate())
        .filter(|(_, v)| !v.wrecked && crew_fights(&v.crew, fights))
        .filter_map(|(j, _)| vehicle_at(game, j))
        .map(|m| (m.w_axis.truncate() + Vec3::Y * CREW_EYES, false));
    let mut all: Vec<(Vec3, bool)> = soldiers
        .chain(crews)
        .filter(|(at, _)| at.distance(here) < FOES_FROM)
        .collect();
    all.sort_by(|a, b| a.0.distance(here).total_cmp(&b.0.distance(here)));
    all.truncate(FOES_MOST);
    all
}

/// Whether none of `eyes` sees someone standing at `at`, by the line a
/// soldier sees along; `wide`: nor a step to either side of it.
fn hidden(physics: &Physics, eyes: &[Vec3], at: Vec3, wide: bool) -> bool {
    let up = |h: f32| at + Vec3::Y * h;
    eyes.iter().all(|&eye| {
        let side = (at - eye).with_y(0.0).normalize_or(Vec3::X).cross(Vec3::Y) * SIDE;
        physics.mind_sight_hit(eye, up(MIDDLE)).is_some()
            && physics.mind_sight_hit(eye, up(HEAD)).is_some()
            && (!wide
                || [side, -side]
                    .iter()
                    .all(|&s| physics.mind_sight_hit(eye, up(MIDDLE) + s).is_some()))
    })
}

/// Where `who` can get to, soon, and stand out of sight of all `eyes`: where
/// they are if that is, else the nearest spot found; not by one already
/// `tried`, nor by the eyes, and within the regions `keep` she stands in.
fn cover(
    physics: &Physics,
    who: &Character,
    eyes: &[Vec3],
    tried: &[Vec3],
    keep: &[Keep],
    sea: f32,
) -> Option<Vec3> {
    let here = who.position;
    let fresh = |at: Vec3| tried.iter().all(|t| t.distance(at) > OTHER);
    if fresh(here) && hidden(physics, eyes, here, false) {
        return Some(here);
    }
    let mut spots: Vec<(f32, Vec3)> = Vec::new();
    for r in RINGS {
        for k in 0..TURNS {
            let a = k as f32 * std::f32::consts::TAU / TURNS as f32;
            let top = here + Vec3::new(r * a.sin(), OVER, r * a.cos());
            let Some((d, n)) = physics.cast_ray(top, Vec3::NEG_Y, OVER * 3.0) else {
                continue;
            };
            let spot = top - Vec3::Y * d;
            let wet = (physics.water_at(spot.x, spot.z)).is_some_and(|y| y > spot.y);
            if n.y < 0.7
                || wet
                || spot.y < WATERLINE + 0.3
                || !fresh(spot)
                || eyes.iter().any(|e| e.distance(spot) < FOE_CLEAR)
                || keep.iter().any(|k| k.holds(here) && !k.holds(spot))
                || !hidden(physics, eyes, spot, true)
            {
                continue;
            }
            // Rather not towards them.
            let nearer = eyes
                .iter()
                .map(|e| e.distance(here) - e.distance(spot))
                .fold(0.0, f32::max);
            spots.push((r + nearer, spot));
        }
    }
    spots.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mover = Mover {
        cell: FOOT_CELL,
        steepest: ON_FOOT,
        wades: false,
        skip: None,
        afloat: None,
    };
    spots.into_iter().take(WAYS).map(|s| s.1).find(|&spot| {
        let there = Character {
            position: spot + Vec3::Y * 0.1,
            ..*who
        };
        physics.room_to_stand(&there, HEAD) && {
            let way = Route::plan_avoiding(physics, mover, (here, spot), sea, &[]);
            way.reaches && way.length() < WALK_MOST * RUN
        }
    })
}

/// Whether she, at `here`, is on `spot`.
fn on_it(here: Vec3, spot: Vec3) -> bool {
    here.with_y(0.0).distance(spot.with_y(0.0)) < ON_IT.0 && (here.y - spot.y).abs() < ON_IT.1
}

impl Autoplay {
    /// Starts and ends her hiding: each tick, before she chooses what to do.
    pub(super) fn mind_health(&mut self, game: &Game) {
        let (hp, most, now) = (game.combat.hp, game.combat.max_hp, self.clock);
        if hp < self.health.seen {
            self.health.hit = Some(now);
        }
        let rose = hp > self.health.seen;
        self.health.seen = hp;
        if rose {
            self.health.no_healing = false;
        }
        let Some(p) = game.scene.player.as_ref() else {
            self.health.hide = None;
            return;
        };
        // On foot and free to go. Not with a delivery's smoke in her hand,
        // a second's work (as in `choose`).
        let throwing = matches!(self.goal, Some(Goal::Deliver(_)))
            && (game.combat.to_throw || self.delivered.is_some_and(|t| now - t < DESIGNATOR_WAIT));
        let free = p.driving.is_none()
            && !p.swimming()
            && game.aboard.is_none()
            && !self.in_hq
            && !self.racing()
            && !throwing;
        let hit = self.health.hit;
        let here = p.character.position;
        if let Some(h) = &mut self.health.hide {
            if rose {
                h.rose = now;
            }
            // (what ends it, whether it was given up)
            let end = if hp >= most * HEALED {
                Some(("healed", false))
            } else if !free {
                Some(("no longer free to", false))
            } else if now - hit.map_or(h.rose, |t| t.max(h.rose)) > NO_HEALING {
                self.health.no_healing = true;
                Some(("no healing", true))
            } else if now - h.since > HIDE_MOST {
                Some(("long enough", true))
            } else {
                None
            };
            if let Some((why, gave_up)) = end {
                self.end_hiding(why, hp, gave_up);
                return;
            }
        }
        let Some(h) = &mut self.health.hide else {
            let hurt = hp > 0.0 && hp <= most * HURT;
            if !hurt || !free || self.health.no_healing || now < self.health.not_before {
                return;
            }
            let Some(w) = game.scene.world.as_ref() else {
                return;
            };
            let foes = foes(game, here);
            let struck = hit.is_some_and(|t| now - t < HIT_LATELY);
            let under_fire = !foes.is_empty()
                && (struck
                    || foes.iter().any(|&(eye, soldier)| {
                        soldier
                            && eye.distance(here) < FIRE_FROM
                            && !hidden(&w.physics, &[eye], here, false)
                    }));
            if !under_fire {
                return;
            }
            let eyes: Vec<Vec3> = foes.iter().map(|f| f.0).collect();
            let sea = w.settings.sea_level.max(WATERLINE);
            let spot = cover(&w.physics, &p.character, &eyes, &[], &self.keep, sea);
            let Some(spot) = spot else {
                self.health.not_before = now + LOOK_AGAIN;
                return;
            };
            eprintln!(
                "autoplay {now:.1} s: badly hurt (health {hp:.0} of {most:.0}) and under fire from {} near: hiding at {spot:.1}",
                foes.len()
            );
            self.health.hide = Some(Hide {
                spot,
                since: now,
                rose: now,
                set_out: now,
                checked: now,
                tried: Vec::new(),
            });
            return;
        };
        if !matches!(self.goal, Some(Goal::Cover(_))) {
            // Off for a health pickup.
            h.set_out = now;
        }
        if now - h.checked < CHECK_EVERY {
            return;
        }
        let Some(w) = game.scene.world.as_ref() else {
            return;
        };
        let there = on_it(here, h.spot);
        if there {
            h.set_out = now;
        }
        let eyes: Vec<Vec3> = foes(game, here).iter().map(|f| f.0).collect();
        let at = if there { here } else { h.spot };
        // Struck there, whoever it was sees her.
        let found = there && hit.is_some_and(|t| t > h.checked);
        h.checked = now;
        if !found && now - h.set_out < WALK_MOST && hidden(&w.physics, &eyes, at, false) {
            return;
        }
        h.tried.push(h.spot);
        let sea = w.settings.sea_level.max(WATERLINE);
        match cover(&w.physics, &p.character, &eyes, &h.tried, &self.keep, sea) {
            Some(spot) => {
                eprintln!("autoplay {now:.1} s: found at her cover: on to {spot:.1}");
                h.spot = spot;
                h.set_out = now;
            }
            None => self.end_hiding("no cover left", hp, true),
        }
    }

    /// No longer hiding, for `why`; `gave_up`: she fights on a while first
    /// ([`FIGHT_ON`]).
    fn end_hiding(&mut self, why: &str, hp: f32, gave_up: bool) {
        let Some(h) = self.health.hide.take() else {
            return;
        };
        let hid = self.clock - h.since;
        // What she was at before waited meanwhile.
        for since in [
            self.boarding.as_mut().map(|b| &mut b.1),
            self.opening.as_mut().map(|o| &mut o.1),
        ]
        .into_iter()
        .flatten()
        {
            *since += hid;
        }
        if gave_up {
            self.health.not_before = self.clock + FIGHT_ON;
        }
        eprintln!(
            "autoplay {:.1} s: hiding over after {hid:.0} s ({why}), health {hp:.0}",
            self.clock
        );
    }

    /// What she does while she hides: a health pickup close by is fetched,
    /// unless one on to her is nearer it; else she keeps to her cover. What
    /// she takes and what she leaves is as in `choose`, but never farther
    /// off than [`BUSY_NEAR`], and under a countdown too.
    pub(super) fn hiding(&self, game: &Game, here: Vec3) -> Option<(Goal, String)> {
        let h = self.health.hide.as_ref()?;
        let eyes = foes(game, here);
        let health = (game.scene.flights.pickups().iter())
            .filter(|p| p.what.health > 0.0 && p.at.distance(here) < BUSY_NEAR)
            .filter(|p| !game.placed.is_pickup(p.from))
            .filter(|p| {
                eyes.iter()
                    .all(|e| e.0.distance(p.at) > p.at.distance(here))
            })
            .filter(|p| self.can_take(game, here, p))
            .min_by(|a, b| a.at.distance(here).total_cmp(&b.at.distance(here)));
        if let Some(p) = health {
            let (key, d) = (p.key(), p.at.distance(here));
            return Some((
                Goal::Take(key),
                format!("badly hurt, taking the health {:#x}, {d:.1} m off", key.1),
            ));
        }
        Some((
            Goal::Cover(h.spot),
            format!("badly hurt, hiding at {:.1}", h.spot),
        ))
    }

    /// Hiding at `spot`: there at a run, then still.
    pub(super) fn hide_at(&mut self, game: &mut Game, spot: Vec3, dt: f32) -> Intent {
        let here = game.focus();
        if on_it(here, spot) {
            return Intent::default();
        }
        let intent = self.walk(game, spot, ON_IT.0 * 0.5, dt);
        Intent {
            sprint: intent.sprint || here.distance(spot) > 3.0,
            ..intent
        }
    }
}
