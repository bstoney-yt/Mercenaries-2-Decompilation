//! What a crash does to the goods loose on a vehicle's load bed: a hard one
//! throws them out (issue 1644, docs/fidelity/gaps/truck-cargo-crash.md).
//!
//! **Invented**, all of it. What the 360 does to a loaded truck's goods in a
//! crash is Unknown: nothing traced there reads or sets a good's velocity
//! for a crash, and no recording of one was made. Known of the 360, and
//! kept: goods are bodies of their own, added asleep (0x82165A18), on a bed
//! that is the truck's own body at friction 0.0 (Xenia cargo4). Inferred from
//! that: only the bed's walls and gravity hold them, and they keep their own
//! speed when the truck loses its. The port has them so too, but on Rapier
//! the bed's front wall then stopped them dead, or let them through where it
//! is thin.
//!
//! The rule: when what a vehicle hits changes its velocity across its bed by
//! [`CRASH_THROWS`] or more in one 360 update, each good aboard keeps the
//! speed it had: part of it lifts the good inside the bed's walls, slowing
//! under gravity, and once over them it goes on along the bed with the rest.
//! That is all against the bed, which may itself be rearing up under it, and
//! no speed against it is added. What is
//! under a roof stays. The update (1/30 s, two steps here) is how the 360's car
//! physics takes a crash's change for its riders (0x8218A138); that it does
//! so for goods is not known.

use super::*;

/// The least change of a vehicle's velocity across its bed in one update,
/// m/s, that throws its goods out. Invented: hard driving over ridges and
/// a gentle bump stay under it (the tests that drive a loaded truck), and it
/// lies under the one figure known for a rider, the 15 m/s of a Chopper's seat
/// (`TossSpeedChange`, [`crate::seats`]). No figure for goods is known.
pub const CRASH_THROWS: f32 = 10.0;

/// The least such change that is reported at all ([`CargoCrash`]), m/s.
/// Invented; for the log only.
pub const CRASH_NOTED: f32 = 5.0;

/// How long after a crash begins it is reported, seconds: what it does in
/// that time is one crash. Invented; for the log.
const CRASH_LASTS: f32 = 1.0;

/// How far over the top of the vehicle's own collision (its cab too) a
/// thrown good's bottom rises, metres, against the bed. Invented.
const CLEARANCE: f32 = 0.25;

/// How long a good may take to rise over the bed, seconds; one that hasn't
/// by then (a roof held it) stays. Invented: under a crash's report
/// ([`CRASH_LASTS`]).
const RISES_FOR: f32 = 0.9;

/// How many steps a rising good may be held up (it rises at under half its
/// speed) before it is left where it is: something is over it, and it would
/// push the vehicle up. Invented.
const HELD_STEPS: u32 = 3;

/// How far over the top of the bed's collision a good's middle may be and
/// still ride it, metres (a load stacked over its walls). Invented.
const RIDES_OVER: f32 = 1.0;

/// What a crash did to a vehicle's goods, once it is over
/// ([`Physics::take_cargo_crashes`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CargoCrash {
    pub vehicle: VehicleId,
    /// The vehicle's speed before it, m/s.
    pub speed: f32,
    /// The most its velocity changed across its bed in one update, m/s.
    pub change: f32,
    /// How many goods it had aboard, and how many of them slept.
    pub aboard: usize,
    pub asleep: usize,
    /// How many of those that slept are awake now.
    pub woken: usize,
    /// The goods thrown out, and how fast the fastest went as it left the bed,
    /// m/s.
    pub thrown: Vec<DebrisId>,
    pub thrown_at: f32,
}

/// A crash under way.
struct Open {
    chassis: r::RigidBodyHandle,
    left: f32,
    /// Its goods were lifted: once a crash.
    lifted: bool,
    /// What was aboard as it began, and whether it slept.
    load: Vec<(r::RigidBodyHandle, bool)>,
    report: CargoCrash,
}

/// A good's last two steps.
#[derive(Clone, Copy)]
struct Past {
    /// Its velocity at the end of the last step and of the one before.
    velocity: [Vec3; 2],
    asleep: bool,
}

/// A good lifted off its bed, not over it yet.
#[derive(Clone, Copy)]
struct Rising {
    good: r::RigidBodyHandle,
    chassis: r::RigidBodyHandle,
    /// How fast it rises off the bed now, m/s, along the bed's up, and what
    /// that loses a second.
    up: f32,
    gravity: f32,
    /// What it goes on with once over the bed, m/s, in the vehicle's space.
    on: Vec3,
    left: f32,
    /// The steps it was held up for ([`HELD_STEPS`]).
    held: u32,
}

/// A good sent off its bed that has touched nothing yet but other goods.
struct Flying {
    good: r::RigidBodyHandle,
    /// Continuous collision is on for it: not while it is in a bed's box.
    swept: bool,
}

#[derive(Default)]
pub(super) struct CargoCrashes {
    /// Each vehicle's change of velocity in the last step, by chassis.
    changes: HashMap<r::RigidBodyHandle, Vec3>,
    goods: HashMap<r::RigidBodyHandle, Past>,
    open: Vec<Open>,
    rising: Vec<Rising>,
    flying: Vec<Flying>,
    done: Vec<CargoCrash>,
}

/// How a good moving at `against` (m/s, along the bed) past its vehicle leaves it:
/// the speed upwards that lifts it `rise` metres under `gravity`, and what
/// is left to go on with, together as fast as it was. No more goes upwards
/// than would send it off at 45 degrees. Invented.
fn lift(against: Vec3, rise: f32, gravity: f32) -> (f32, Vec3) {
    let speed = against.length();
    let up = (2.0 * gravity * rise.max(0.0))
        .sqrt()
        .min(speed * std::f32::consts::FRAC_1_SQRT_2);
    let on = (speed * speed - up * up).max(0.0).sqrt();
    (up, against.normalize_or_zero() * on)
}

impl Physics {
    /// The crashes of loaded vehicles that have ended since the last call.
    pub fn take_cargo_crashes(&mut self) -> Vec<CargoCrash> {
        std::mem::take(&mut self.cargo_crashes.done)
    }

    /// The box of a vehicle's own collision ([`add_bed`](Self::add_bed)), in
    /// its space.
    fn bed_box(&self, chassis: r::RigidBodyHandle) -> Option<(Vec3, Vec3)> {
        let body = self.world.bodies.get(chassis)?;
        body.colliders().iter().find_map(|&h| {
            let c = self.world.colliders.get(h)?;
            if !c.collision_groups().memberships.contains(BED) {
                return None;
            }
            let place = c.position_wrt_parent().copied().unwrap_or_default();
            let b = c.shape().compute_aabb(&place);
            Some((vec3(b.mins), vec3(b.maxs)))
        })
    }

    /// The box of a good's shapes, in the space of `chassis`.
    fn good_box(
        &self,
        good: r::RigidBodyHandle,
        chassis: r::RigidBodyHandle,
    ) -> Option<(Vec3, Vec3)> {
        let truck = *self.world.bodies.get(chassis)?.position();
        let body = self.world.bodies.get(good)?;
        (body.colliders().iter())
            .filter_map(|&h| {
                let c = self.world.colliders.get(h)?;
                let b = c.shape().compute_aabb(&(truck.inverse() * *c.position()));
                Some((vec3(b.mins), vec3(b.maxs)))
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    /// Finds the loaded vehicles that crashed in the step just run, and
    /// throws out their goods where it was hard enough (the module's rule).
    pub(super) fn crash_cargo(&mut self, dt: f32) {
        if self.cargo_bodies.is_empty() {
            self.cargo_crashes.goods.clear();
            self.cargo_crashes.changes.clear();
            self.cargo_crashes.rising.clear();
            self.cargo_crashes.flying.clear();
            self.cargo_crashes.open.clear();
            return;
        }
        let mut crashes = std::mem::take(&mut self.cargo_crashes);

        // The vehicles with a bed: only what a step did to them counts (a
        // velocity the game sets, or a blast's push, comes between steps).
        let mut changes = HashMap::new();
        let mut hit = Vec::new();
        for (i, v) in self.vehicles.iter().enumerate() {
            let Some(v) = v.as_ref().filter(|v| v.bed && !v.held) else {
                continue;
            };
            let chassis = v.controller.chassis;
            let Some(b) = self.world.bodies.get(chassis) else {
                continue;
            };
            let step = vec3(b.linvel()) - v.before;
            changes.insert(chassis, step);
            let last = crashes.changes.get(&chassis).copied();
            let change = (step + last.unwrap_or_default()).reject_from_normalized(top(b));
            if change.length() >= CRASH_NOTED {
                let speed = (v.before - last.unwrap_or_default()).length();
                hit.push((VehicleId(i), chassis, change.length(), speed));
            }
        }
        crashes.changes = changes;

        for (vehicle, chassis, change, speed) in hit {
            let known = crashes.open.iter().position(|o| o.chassis == chassis);
            let at = match known {
                Some(at) => at,
                None => {
                    let load = self.load_of(chassis, &crashes);
                    if load.is_empty() {
                        continue;
                    }
                    crashes.open.push(Open {
                        chassis,
                        left: CRASH_LASTS,
                        lifted: false,
                        report: CargoCrash {
                            vehicle,
                            speed,
                            change,
                            aboard: load.len(),
                            asleep: load.iter().filter(|g| g.1).count(),
                            woken: 0,
                            thrown: Vec::new(),
                            thrown_at: 0.0,
                        },
                        load,
                    });
                    crashes.open.len() - 1
                }
            };
            let open = &mut crashes.open[at];
            open.report.change = open.report.change.max(change);
            if change < CRASH_THROWS {
                continue;
            }
            for &(good, _) in &open.load {
                if open.lifted {
                    break;
                }
                let kept = crashes.goods.get(&good).map(|p| p.velocity[1]);
                let rising = kept.and_then(|kept| self.lift_good(good, chassis, kept));
                crashes.rising.extend(rising);
            }
            open.lifted = true;
        }

        crashes.rising.retain_mut(|rise| {
            rise.left -= dt;
            rise.up -= rise.gravity * dt;
            let over = self.over_bed(rise);
            if !self.carry_off(rise, over) || !over {
                return rise.left > 0.0 && rise.up > 0.0 && rise.held <= HELD_STEPS;
            }
            crashes.flying.push(Flying {
                good: rise.good,
                swept: false,
            });
            if let Some(open) = (crashes.open.iter_mut()).find(|o| o.chassis == rise.chassis) {
                let left = self.world.bodies.get(rise.good);
                let speed = left.map_or(0.0, |b| vec3(b.linvel()).length());
                let id = self.debris.iter().position(|h| *h == Some(rise.good));
                open.report.thrown.extend(id.map(DebrisId));
                open.report.thrown_at = open.report.thrown_at.max(speed);
            }
            false
        });

        self.sweep_flying(&mut crashes.flying);

        let mut goods = HashMap::new();
        for &h in &self.cargo_bodies {
            if let Some(b) = self.world.bodies.get(h) {
                let now = vec3(b.linvel());
                let last = crashes.goods.get(&h).map_or(now, |p| p.velocity[0]);
                let past = Past {
                    velocity: [now, last],
                    asleep: b.is_sleeping(),
                };
                goods.insert(h, past);
            }
        }
        crashes.goods = goods;

        let (goods, done) = (&crashes.goods, &mut crashes.done);
        crashes.open.retain_mut(|open| {
            open.left -= dt;
            if open.left > 0.0 {
                return true;
            }
            let woken = (open.load.iter())
                .filter(|(h, slept)| *slept && goods.get(h).is_some_and(|p| !p.asleep));
            open.report.woken = woken.count();
            done.push(open.report.clone());
            false
        });
        self.cargo_crashes = crashes;
    }

    /// The goods on `chassis`'s bed, and whether each slept before this step.
    fn load_of(
        &self,
        chassis: r::RigidBodyHandle,
        crashes: &CargoCrashes,
    ) -> Vec<(r::RigidBodyHandle, bool)> {
        let Some((lo, hi)) = self.bed_box(chassis) else {
            return Vec::new();
        };
        let hi = hi + Vec3::Y * RIDES_OVER;
        (self.cargo_bodies.iter().copied())
            .filter(|h| !crashes.rising.iter().any(|t| t.good == *h))
            .filter_map(|h| {
                let slept = crashes.goods.get(&h)?.asleep;
                let (a, b) = self.good_box(h, chassis)?;
                let middle = (a + b) * 0.5;
                (middle.cmpge(lo).all() && middle.cmple(hi).all()).then_some((h, slept))
            })
            .collect()
    }

    /// Lifts `good`, which went at `kept` before the crash, off the bed of
    /// `chassis`, or leaves it (`None`) if it was slower against it than
    /// [`CRASH_THROWS`].
    fn lift_good(
        &mut self,
        good: r::RigidBodyHandle,
        chassis: r::RigidBodyHandle,
        kept: Vec3,
    ) -> Option<Rising> {
        let truck = self.world.bodies.get(chassis)?;
        let at = self.world.bodies.get(good)?.center_of_mass();
        let against = (kept - vec3(truck.velocity_at_point(at))).reject_from_normalized(top(truck));
        let turn = Quat::from_array(truck.position().rotation.to_array());
        if against.length() < CRASH_THROWS {
            return None;
        }
        let gravity = WORLD_GRAVITY * self.world.bodies.get(good)?.gravity_scale().max(0.0);
        let rise = self.bed_box(chassis)?.1.y - self.good_box(good, chassis)?.0.y + CLEARANCE;
        let (up, on) = lift(against, rise, gravity);
        // The game's own doing: it is not held asleep with a load just put on.
        self.let_go(good);
        let mut rising = Rising {
            good,
            chassis,
            up,
            gravity,
            on: turn.inverse() * on,
            left: RISES_FOR,
            held: 0,
        };
        self.carry_off(&mut rising, false);
        rising.held = 0;
        Some(rising)
    }

    /// Whether `rise`'s good is over its vehicle's bed, or off it to a side.
    fn over_bed(&self, rise: &Rising) -> bool {
        let boxes = self
            .good_box(rise.good, rise.chassis)
            .zip(self.bed_box(rise.chassis));
        boxes.is_some_and(|((lo, hi), (bed_lo, bed_hi))| {
            lo.y > bed_hi.y
                || hi.x < bed_lo.x
                || hi.z < bed_lo.z
                || lo.x > bed_hi.x
                || lo.z > bed_hi.z
        })
    }

    /// Has `rise`'s good rise with the bed under it, or, `over` it, go on its
    /// way. False if it or its vehicle is gone.
    fn carry_off(&mut self, rise: &mut Rising, over: bool) -> bool {
        let Some(truck) = self.world.bodies.get(rise.chassis) else {
            return false;
        };
        let up = top(truck);
        let turn = Quat::from_array(truck.position().rotation.to_array());
        let Some(b) = self.world.bodies.get(rise.good) else {
            return false;
        };
        let bed = vec3(truck.velocity_at_point(b.center_of_mass()));
        if (vec3(b.linvel()) - bed).dot(up) < rise.up * 0.5 {
            rise.held += 1;
        }
        let mut v = bed + up * rise.up;
        if over {
            v += turn * rise.on;
        }
        if let Some(b) = self.world.bodies.get_mut(rise.good) {
            b.set_linvel(vector(v), true);
        }
        true
    }

    /// Goods in the air are swept (Rapier's continuous collision), as any
    /// loose piece is, so they don't pass through what the vehicle hit. Never
    /// in a bed's box, and no more once they touch anything but other goods:
    /// swept, a good pressed on by a bed's walls goes through them
    /// ([`Physics::add_cargo`]), and one may come down on a bed again.
    fn sweep_flying(&mut self, flying: &mut Vec<Flying>) {
        if flying.is_empty() {
            return;
        }
        let beds: Vec<_> = (self.vehicles.iter().flatten())
            .filter(|v| v.bed)
            .filter_map(|v| Some((v.controller.chassis, self.bed_box(v.controller.chassis)?)))
            .collect();
        flying.retain_mut(|f| {
            let landed = self.touches_other_than_goods(f.good);
            let on_bed = beds.iter().any(|&(chassis, bed)| {
                self.good_box(f.good, chassis)
                    .is_some_and(|g| g.0.cmple(bed.1).all() && bed.0.cmple(g.1).all())
            });
            let sweep = !landed && !on_bed;
            if sweep != f.swept {
                f.swept = sweep;
                if let Some(b) = self.world.bodies.get_mut(f.good) {
                    b.enable_ccd(sweep);
                }
                // Without it the fast movers' sweep leaves it alone again.
                if !sweep {
                    self.sweeps.remove(&f.good);
                }
            }
            !landed
        });
    }

    /// Whether `good` touches anything but goods (or is gone).
    fn touches_other_than_goods(&self, good: r::RigidBodyHandle) -> bool {
        let Some(b) = self.world.bodies.get(good) else {
            return true;
        };
        b.colliders().iter().any(|&c| {
            self.world.narrow_phase.contact_pairs_with(c).any(|pair| {
                let other = if pair.collider1 == c {
                    pair.collider2
                } else {
                    pair.collider1
                };
                let other = self.world.colliders.get(other).and_then(|o| o.parent());
                pair.has_any_active_contact()
                    && !other.is_some_and(|o| self.cargo_bodies.contains(&o))
            })
        })
    }
}

/// A body's own up, in the world.
fn top(b: &r::RigidBody) -> Vec3 {
    Quat::from_array(b.position().rotation.to_array()) * Vec3::Y
}

#[cfg(test)]
mod tests {
    use super::*;

    // Part of the speed goes up, none is added.
    #[test]
    fn a_throw_turns_speed_upwards_and_adds_none() {
        for speed in [10.0, 15.0, 25.0] {
            for rise in [0.0, 0.7, 2.0, 9.0] {
                let (up, on) = lift(Vec3::Z * speed, rise, 9.81);
                let v = on + Vec3::Y * up;
                assert!((v.length() - speed).abs() < 1e-3, "{v}");
                assert!(v.z >= v.y - 1e-3 && v.x == 0.0, "{v}");
                let risen = v.y * v.y / (2.0 * 9.81);
                let most = speed * speed / (4.0 * 9.81);
                assert!((risen - rise.min(most)).abs() < 1e-3, "{v}: {risen}");
            }
        }
        assert_eq!(lift(Vec3::ZERO, 1.0, 9.81), (0.0, Vec3::ZERO));
    }
}
