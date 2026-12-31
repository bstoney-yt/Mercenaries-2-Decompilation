//! What shows of a gun's magazine as she changes it: gone from the gun,
//! the new one in her left hand, the old one falling.
//!
//! **From the 360 code** (`Weapon_OnAnimEvent` 0x8227E8E0, called for her
//! clips' events by `WeaponUser_OnMessage` 0x82280930), for a gun with a
//! magazine of its own ([`m2_engine::magazine`]):
//!
//! - `weaponejectmag` posts `WeaponEjectMag` to the gun's `magazineA` part:
//!   it leaves the gun and falls. Not while the magazine is out already
//!   (the gun's flag +0x32 bit 4).
//! - `weaponcreatemag` puts the gun's magazine object on her left hand's
//!   attach point (0xFA761573); `weapondestroymag` takes it back, unseen.
//! - `weaponshowmag` puts the magazine in the gun again; `weaponhidemag`
//!   takes it out with nothing falling.
//! - Leaving the reload before its end (`WeaponUser_OnState` 0x82280FF8)
//!   takes the one in her hand back, and shows the gun's if its clip is
//!   full. A reload broken off before `weaponshowmag` so leaves the gun
//!   without its magazine until the next one.
//!
//! What falls is an object of `WeaponMagDebrisTemplate`, a `_DebrisPhysics`
//! one: under 0.25 m along its longest side it gets no body (0x823FD540),
//! but falls as [`SMALL_PIECE_FALL`] has it, unturned and meeting nothing,
//! the ground included (0x8218B8D0). From samples: every rifle's falling
//! magazine is under 0.25 m (its node's box, 0.09 to 0.23 m), and the
//! template's timer removes it after 8 s ([`LIFE`]).
//!
//! **Inferred:** it starts at her own velocity. The 360 gives a piece its
//! parent's (0x8220A9A8), here the held gun's body, whose velocity was not
//! read.
//!
//! **The port's own:** the 360 looks for a full clip once, as the reload is
//! left; here it is looked for at every step out of a reload. The port's
//! change of clip runs on its own timer, so one whose clip was broken off
//! can still fill the gun a moment later, and a full gun, which cannot be
//! reloaded, would stay without its magazine.

use m2_engine::physics::SMALL_PIECE_FALL;
use m2_math::glam::{Mat4, Vec3};

/// Seconds a thrown out magazine lasts: `WeaponMagDebrisTemplate`'s
/// `TriggerOnTimer`, whose `TimerResponse` removes it. From samples.
const LIFE: f32 = 8.0;

/// The gun in her hands, as its magazine's events see it.
#[derive(Clone, Copy, Debug)]
pub struct Gun {
    pub template: u32,
    /// Its magazine's model.
    pub magazine: u32,
    /// Its clip holds as many rounds as it takes.
    pub full: bool,
}

/// The magazines that show, or do not, round the gun in her hands.
#[derive(Clone, Debug, Default)]
pub struct Magazines {
    /// The gun templates whose magazine is out: not drawn in the gun.
    out: Vec<u32>,
    /// The gun template whose magazine is in her left hand, and its model.
    in_hand: Option<(u32, u32)>,
    falling: Vec<Falling>,
}

/// A magazine thrown out of a gun.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Falling {
    /// Its gun's model (the magazine is a part of it).
    pub gun: u32,
    /// Where that gun's model is drawn for it, world space.
    pub at: Mat4,
    velocity: Vec3,
    age: f32,
}

impl Falling {
    /// One leaving the gun of model `gun`, held at `at`, moving at
    /// `velocity`.
    pub fn new(gun: u32, at: Mat4, velocity: Vec3) -> Self {
        Self {
            gun,
            at,
            velocity,
            age: 0.0,
        }
    }

    /// Falls `dt` on (0x8218B8D0: the speed first, then the move).
    fn step(&mut self, dt: f32) {
        self.age += dt;
        self.velocity.y -= SMALL_PIECE_FALL * dt;
        self.at.w_axis += (self.velocity * dt).extend(0.0);
    }
}

impl Magazines {
    /// `dt` seconds on: those falling fall, then her clips' events
    /// `posted` move the magazine of `gun`, the one in her hands
    /// (`None`: none, or one with no magazine of its own). `reloading`:
    /// her reload clip still plays. `thrown` gives the magazine leaving
    /// the gun where it is held now.
    pub fn step(
        &mut self,
        dt: f32,
        gun: Option<Gun>,
        reloading: bool,
        posted: &[String],
        thrown: impl Fn() -> Option<Falling>,
    ) {
        for f in &mut self.falling {
            f.step(dt);
        }
        self.falling.retain(|f| f.age < LIFE);
        let Some(g) = gun else {
            self.in_hand = None;
            return;
        };
        if self.in_hand.is_some_and(|(of, _)| of != g.template) {
            self.in_hand = None;
        }
        for event in posted {
            let is = |name: &str| event.eq_ignore_ascii_case(name);
            let out = self.out.contains(&g.template);
            if is("weaponcreatemag") {
                self.in_hand = Some((g.template, g.magazine));
            } else if is("weapondestroymag") {
                self.in_hand = None;
            } else if is("weaponshowmag") {
                self.out.retain(|&t| t != g.template);
            } else if (is("weaponejectmag") || is("weaponhidemag")) && !out {
                self.out.push(g.template);
                if is("weaponejectmag") {
                    self.falling.extend(thrown());
                }
            }
        }
        // Looked for at every step, not once: the port's own (see above).
        if !reloading {
            self.in_hand = None;
            if g.full {
                self.out.retain(|&t| t != g.template);
            }
        }
    }

    /// Whether gun `template`'s magazine is out of it.
    pub fn is_out(&self, template: Option<u32>) -> bool {
        template.is_some_and(|t| self.out.contains(&t))
    }

    /// The model of the magazine in her left hand, if one is there.
    pub fn in_hand(&self) -> Option<u32> {
        self.in_hand.map(|(_, model)| model)
    }

    /// Those falling.
    pub fn falling(&self) -> &[Falling] {
        &self.falling
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;
    const GUN: Gun = Gun {
        template: 1,
        magazine: 77,
        full: false,
    };

    fn thrown() -> Option<Falling> {
        let at = Mat4::from_translation(Vec3::Y * 1.3);
        Some(Falling::new(9, at, Vec3::X * 2.0))
    }

    fn step(m: &mut Magazines, gun: Option<Gun>, reloading: bool, posted: &[&str]) {
        let posted: Vec<String> = posted.iter().map(|&s| s.to_owned()).collect();
        m.step(DT, gun, reloading, &posted, thrown);
    }

    /// (out of the gun, in her hand, how many fall).
    fn shows(m: &Magazines) -> (bool, Option<u32>, usize) {
        (m.is_out(Some(1)), m.in_hand(), m.falling().len())
    }

    #[test]
    fn a_magazine_goes_out_and_the_new_one_through_her_hand_into_the_gun() {
        let mut m = Magazines::default();
        step(&mut m, Some(GUN), true, &["reload"]);
        assert_eq!(shows(&m), (false, None, 0));
        step(&mut m, Some(GUN), true, &["weaponejectmag"]);
        assert_eq!(shows(&m), (true, None, 1));
        // Out already, no second falls (the 360's flag).
        step(&mut m, Some(GUN), true, &["weaponejectmag"]);
        assert_eq!(shows(&m), (true, None, 1));
        step(&mut m, Some(GUN), true, &["weaponcreatemag"]);
        assert_eq!(shows(&m), (true, Some(77), 1));
        step(&mut m, Some(GUN), true, &["WeaponDestroyMag"]);
        assert_eq!(shows(&m), (true, None, 1));
        step(&mut m, Some(GUN), true, &["weaponshowmag"]);
        assert_eq!(shows(&m), (false, None, 1));
        // Hidden, nothing falls.
        step(&mut m, Some(GUN), true, &["weaponhidemag"]);
        assert_eq!(shows(&m), (true, None, 1));
    }

    #[test]
    fn a_reload_broken_off_leaves_the_gun_without_until_its_clip_is_full() {
        let mut m = Magazines::default();
        let out = ["weaponejectmag", "weaponcreatemag"];
        step(&mut m, Some(GUN), true, &out);
        assert_eq!(shows(&m), (true, Some(77), 1));
        step(&mut m, Some(GUN), false, &[]);
        assert_eq!(shows(&m), (true, None, 1));
        step(&mut m, Some(Gun { full: true, ..GUN }), false, &[]);
        assert_eq!(shows(&m), (false, None, 1));
        // The gun put away, or another taken up: none stays in her hand.
        step(&mut m, Some(GUN), true, &out);
        step(&mut m, None, true, &[]);
        assert_eq!(shows(&m), (true, None, 2));
        step(&mut m, Some(GUN), true, &out);
        let other = Gun { template: 2, ..GUN };
        step(&mut m, Some(other), true, &[]);
        assert_eq!(shows(&m), (true, None, 2));
    }

    /// As the 360's piece without a body: 9 m/s down a second, straight
    /// on through the ground, not turning, for 8 s.
    #[test]
    fn a_thrown_magazine_falls_straight_and_is_gone_after_its_timer() {
        let mut m = Magazines::default();
        step(&mut m, Some(GUN), true, &["weaponejectmag"]);
        let from = m.falling()[0].at;
        for _ in 0..60 {
            step(&mut m, None, false, &[]);
        }
        let now = m.falling()[0].at;
        let moved = (now.w_axis - from.w_axis).truncate();
        assert!((moved - Vec3::new(2.0, -4.575, 0.0)).length() < 0.01);
        assert_eq!(now.x_axis, from.x_axis);
        for _ in 60..478 {
            step(&mut m, None, false, &[]);
        }
        assert_eq!(m.falling().len(), 1);
        for _ in 478..482 {
            step(&mut m, None, false, &[]);
        }
        assert!(m.falling().is_empty());
    }
}
