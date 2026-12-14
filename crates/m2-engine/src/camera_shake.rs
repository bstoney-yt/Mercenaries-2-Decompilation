//! The camera's shake, as the 360 runs it (the shake block at camera
//! +0x74): timed shakes whose strength drives springs of random wobble,
//! kicks straight into those springs, and a rumble share for the pad.
//!
//! From the 360 code:
//!
//! - **A timed shake** (`CameraShake_Add` 0x824B8A80): its point, its
//!   duration and amplitude, an object it may belong to, whether it has a
//!   shake part (the rumble part it always has) and which bank it drives.
//!   It waits `distance / 340` s to arrive. Its fade is
//!   `min(0.9, 0.275 dur)`, or -1 for a shake of no duration. At most
//!   [`MAX_SHAKES`]: when full, the one farthest (300 m or more away) is
//!   dropped, else the first.
//! - **Each frame** (`CameraShake_EntryStep` 0x824B86D8): `a` runs 0 to 1
//!   over the arrival time and eases in as `1 - (1 - a)^2`; the shake
//!   part's strength is `amp (1 - t/dur) e / (1 + 0.0625 max(0, d - 16))`
//!   for `d` the camera's distance now. The rumble part, within 100 m,
//!   is `0.8 f e / (1 + 0.3 max(0, d - 10))` and `0.7 f e / (1 + 0.5
//!   max(0, d - 10))` with `f = min(1, exp(-2 t / fade))`.
//! - **The springs** (`CameraShake_Step` 0x824B8FA8, `CameraSpring_StepDecay`
//!   0x824B85E8): each bank's strongest shake kicks its yaw and roll
//!   springs by `(rand - 0.5) A dt 20` each frame; each spring decays by
//!   7 a second and wobbles by `(rand - 0.5) 0.2` of its value.
//! - **Kicks** (`CameraShake_Impulse` 0x824B8CC8): a strength faded to 0
//!   at 50 m, signed by where the source lies against the camera's side
//!   and forward, into a bank's pitch, yaw and roll springs (pitch half),
//!   and 7.5 times into its position springs when asked.
//! - **The view**: pitch, yaw and roll are the two banks' wobbles times
//!   the held item's `CameraShakeScale`, each held to +-0.1 rad; the
//!   offset sideways and up likewise, held to +-0.25 m.
//! - **The component** (`CameraShake`: `Type`, `Amplitude`, `Duration`,
//!   `Dormant`; 0x823FA8A0 and the camera's 0x824BE280): types 1 and 4
//!   kick (with the position springs) and add a 1 s shake; 2 and 5 kick
//!   the other way of one flag and add a 1 s shake; any other type adds a
//!   shake of its own duration with a shake part, on the second bank.
//!
//! Inferred or open: the third set of springs (other spring kinds, not
//! decoded) is left at rest; which bank types 2 and 5 kick is open (taken
//! as the first, without the position springs); that `CameraShakeScale`
//! is the scale (not traced into the block); the random numbers are this
//! module's own.

/// The most timed shakes a camera keeps.
pub const MAX_SHAKES: usize = 16;
/// The speed a shake travels at, m/s (0.0029411765 = 1/340).
pub const SOUND_SPEED: f32 = 340.0;
/// Beyond this (squared: 90,060), a full list drops the farthest.
pub const FAR_SQUARED: f32 = 90_060.0;
/// The rumble part is felt within this, metres.
pub const RUMBLE_REACH: f32 = 100.0;
/// A kick fades to nothing at this, metres.
pub const KICK_REACH: f32 = 50.0;
/// The view's limits: radians per axis, metres per axis.
pub const MAX_TURN: f32 = 0.1;
pub const MAX_SHIFT: f32 = 0.25;

/// A timed shake.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shake {
    pub at: [f32; 3],
    pub duration: f32,
    pub amplitude: f32,
    pub object: Option<u32>,
    /// Its shake part (flag 0x80); the second bank (flag 0x20); random
    /// rumble (a shake of no duration).
    pub shaking: bool,
    pub second: bool,
    t: f32,
    delay: f32,
    fade: f32,
    /// The shake part's strength now, and the rumble's two.
    pub strength: f32,
    pub rumble: [f32; 2],
}

/// A spring: its value (decaying) and its wobble this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub wobble: f32,
}

/// The camera's turn and shift from the shake: pitch, yaw, roll
/// (radians), sideways and up (metres).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShakeView {
    pub turn: [f32; 3],
    pub shift: [f32; 2],
}

/// The camera's shake.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraShake {
    pub shakes: Vec<Shake>,
    /// Two banks of five springs: pitch, yaw, roll, sideways, up.
    pub banks: [[Spring; 5]; 2],
    /// The strongest rumble this frame (block +0x384, +0x388).
    pub rumble: [f32; 2],
    seed: u32,
}

impl Default for CameraShake {
    fn default() -> Self {
        Self {
            shakes: Vec::new(),
            banks: [[Spring::default(); 5]; 2],
            rumble: [0.0; 2],
            seed: 0x1234_5678,
        }
    }
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

impl CameraShake {
    /// Zeroes the camera's modifiers, as a load does (from the 360 code:
    /// `Camera_ResetModifiers` 0x824BB868 zeroes each slot's values and
    /// flags): no shake runs, the springs rest, no rumble.
    pub fn reset(&mut self) {
        self.shakes.clear();
        self.banks = [[Spring::default(); 5]; 2];
        self.rumble = [0.0; 2];
    }

    fn rand(&mut self) -> f32 {
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Adds a timed shake at `at`, the camera at `camera`
    /// (`CameraShake_Add`). Refused for no object and a negative
    /// amplitude.
    #[allow(clippy::too_many_arguments)]
    pub fn add(
        &mut self,
        duration: f32,
        amplitude: f32,
        object: Option<u32>,
        at: [f32; 3],
        camera: [f32; 3],
        shaking: bool,
        second: bool,
    ) {
        if object.is_none() && amplitude < 0.0 {
            return;
        }
        if self.shakes.len() >= MAX_SHAKES {
            let mut index = None;
            let mut farthest = -1.0f32;
            let mut soonest = f32::INFINITY;
            for (i, s) in self.shakes.iter().enumerate() {
                let d2 = dist(s.at, at).powi(2);
                if d2 > farthest {
                    farthest = d2;
                    index = Some(i);
                }
                let left = s.duration - s.t;
                if left > -1e-4 && left < soonest {
                    soonest = left;
                    index = Some(i);
                }
            }
            let drop = match index {
                Some(i) if farthest >= FAR_SQUARED => i,
                _ => 0,
            };
            self.shakes.remove(drop);
        }
        self.shakes.push(Shake {
            at,
            duration,
            amplitude,
            object,
            shaking,
            second,
            t: 0.0,
            delay: dist(at, camera) / SOUND_SPEED,
            fade: if duration >= 0.0 {
                (0.275 * duration).min(0.9)
            } else {
                -1.0
            },
            strength: 0.0,
            rumble: [0.0; 2],
        });
    }

    /// Takes away the shakes of `object` (`CameraShake_RemoveForObject`).
    pub fn remove_for(&mut self, object: u32) {
        self.shakes.retain(|s| s.object != Some(object));
    }

    /// A kick (`CameraShake_Impulse`): `strength` from `source`, the camera
    /// at `camera` with its `side` and `forward` axes; into the second
    /// bank or the first, and its position springs too when `shift`.
    #[allow(clippy::too_many_arguments)]
    pub fn kick(
        &mut self,
        strength: f32,
        source: [f32; 3],
        camera: [f32; 3],
        side: [f32; 3],
        forward: [f32; 3],
        second: bool,
        shift: bool,
    ) {
        let to = [
            source[0] - camera[0],
            source[1] - camera[1],
            source[2] - camera[2],
        ];
        let d = dist(source, camera);
        let dir = if d == 0.0 {
            forward
        } else {
            [to[0] / d, to[1] / d, to[2] / d]
        };
        let fade = ((KICK_REACH - d) * 0.02).clamp(0.0, 1.0);
        let dot = |a: [f32; 3]| a[0] * dir[0] + a[1] * dir[1] + a[2] * dir[2];
        let (on_side, ahead) = (dot(side), dot(forward));
        let s_side = if on_side < 0.0 { 1.0 } else { -1.0 };
        let s_ahead = if ahead < 0.0 { 1.0 } else { -1.0 };
        let s_both = if on_side * ahead > 0.0 { 1.0 } else { -1.0 };
        let k = fade * strength;
        let (roll, yaw, pitch) = (s_side * k, s_ahead * k, s_both * k);
        let bank = &mut self.banks[usize::from(second)];
        bank[0].value += pitch * 0.5;
        bank[2].value += roll;
        bank[1].value += yaw;
        if shift {
            bank[3].value += roll * 7.5;
            bank[4].value += yaw * 7.5;
        }
    }

    /// One frame, the camera at `camera` (`CameraShake_Step`).
    pub fn step(&mut self, dt: f32, camera: [f32; 3]) {
        let mut strongest = [0.0f32; 2];
        let mut rumble = [0.0f32; 2];
        let mut kept = Vec::with_capacity(self.shakes.len());
        let shakes = std::mem::take(&mut self.shakes);
        for mut s in shakes {
            s.t += dt;
            let a = if s.delay > 0.0 {
                (s.t / s.delay).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let e = 1.0 - (1.0 - a) * (1.0 - a);
            let d = dist(s.at, camera);
            let mut keep = false;
            if s.shaking {
                let left = if s.duration > 0.0 {
                    1.0 - (s.t / s.duration).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                s.strength = s.amplitude * left * e / (1.0 + 0.0625 * (d - 16.0).max(0.0));
                keep |= s.t < s.duration || s.duration < 0.0;
            }
            if d <= RUMBLE_REACH {
                let f = if s.fade > 0.0 {
                    (-2.0 * s.t / s.fade).exp().min(1.0)
                } else {
                    1.0
                };
                let near = (d - 10.0).max(0.0);
                s.rumble = [
                    0.8 * f * e / (1.0 + 0.3 * near),
                    0.7 * f * e / (1.0 + 0.5 * near),
                ];
                if s.fade < 0.0 {
                    let (r1, r2) = (self.rand(), self.rand());
                    s.rumble[0] *= (r1 + 1.0) * 0.5;
                    s.rumble[1] *= r2;
                }
            } else {
                s.rumble = [0.0; 2];
            }
            keep |= s.t < s.fade || s.fade < 0.0;
            if keep || s.duration < 0.0 {
                let bank = usize::from(s.second);
                strongest[bank] = strongest[bank].max(s.strength);
                rumble = [rumble[0].max(s.rumble[0]), rumble[1].max(s.rumble[1])];
                kept.push(s);
            }
        }
        self.shakes = kept;
        self.rumble = rumble;
        for (bank, a) in strongest.into_iter().enumerate() {
            for spring in [1, 2] {
                let r = self.rand() - 0.5;
                self.banks[bank][spring].value += r * a * dt * 20.0;
            }
        }
        for bank in 0..2 {
            for i in 0..5 {
                let r = self.rand() - 0.5;
                let s = &mut self.banks[bank][i];
                if dt > 0.0 {
                    s.value -= s.value * 7.0 * dt;
                }
                s.wobble = r * s.value * 0.2;
            }
        }
    }

    /// The view's turn and shift now, at `scale` (the held item's
    /// `CameraShakeScale`).
    pub fn view(&self, scale: f32) -> ShakeView {
        let w = |i: usize| (self.banks[0][i].wobble + self.banks[1][i].wobble) * scale;
        ShakeView {
            turn: [0, 1, 2].map(|i| w(i).clamp(-MAX_TURN, MAX_TURN)),
            shift: [
                w(3).clamp(-MAX_SHIFT, MAX_SHIFT),
                w(4).clamp(-MAX_SHIFT, MAX_SHIFT),
            ],
        }
    }

    /// Whether anything still moves the view.
    pub fn quiet(&self) -> bool {
        self.shakes.is_empty() && self.banks.iter().flatten().all(|s| s.value.abs() < 1e-5)
    }

    /// A `CameraShake` component's event reaching the camera
    /// (0x823FA8A0, 0x824BE280): `kind` its `Type`, from `at`, the camera
    /// at `camera` with its axes. Dormant ones never get here.
    #[allow(clippy::too_many_arguments)]
    pub fn event(
        &mut self,
        kind: u32,
        amplitude: f32,
        duration: f32,
        at: [f32; 3],
        object: Option<u32>,
        camera: [f32; 3],
        side: [f32; 3],
        forward: [f32; 3],
    ) {
        match kind {
            1 | 4 => {
                self.kick(amplitude, at, camera, side, forward, false, true);
                self.add(1.0, amplitude, None, at, camera, false, false);
            }
            2 | 5 => {
                self.kick(amplitude, at, camera, side, forward, false, false);
                self.add(1.0, amplitude, None, at, camera, false, false);
            }
            _ => self.add(duration, amplitude, object, at, camera, true, true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAM: [f32; 3] = [0.0, 0.0, 0.0];

    // A shake 340 m off arrives in a second, easing in; its strength
    // falls with distance past 16 m and with its time.
    // A load zeroes the camera's modifiers (`Camera_ResetModifiers`
    // 0x824BB868): no shake left, the springs at rest, no rumble.
    #[test]
    fn a_reset_leaves_the_camera_still() {
        let mut c = CameraShake::default();
        c.add(5.0, 10.0, Some(1), [0.0, 0.0, 34.0], CAM, true, true);
        c.kick(
            3.0,
            [0.0, 0.0, 5.0],
            CAM,
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            false,
            true,
        );
        c.step(0.2, CAM);
        assert!(!c.quiet());
        c.reset();
        assert!(c.quiet());
        assert_eq!(c.view(1.0), ShakeView::default());
        assert_eq!(c.rumble, [0.0; 2]);
    }

    #[test]
    fn a_shake_arrives_at_the_speed_of_sound_and_fades() {
        let mut c = CameraShake::default();
        c.add(5.0, 10.0, Some(1), [0.0, 0.0, 340.0], CAM, true, true);
        c.step(0.5, CAM);
        // Half way there: e = 0.75; 0.9 of its time left; 1 + 0.0625 * 324.
        let want = 10.0 * 0.9 * 0.75 / (1.0 + 0.0625 * 324.0);
        assert!(
            (c.shakes[0].strength - want).abs() < 1e-4,
            "{}",
            c.shakes[0].strength
        );
        // Beyond 100 m, no rumble.
        assert_eq!(c.rumble, [0.0; 2]);
        let mut near = CameraShake::default();
        near.add(1.7, 10.0, None, [0.0, 0.0, 5.0], CAM, true, true);
        near.step(1.0 / 60.0, CAM);
        assert!(near.rumble[0] > 0.0 && near.rumble[1] > 0.0);
        for _ in 0..200 {
            near.step(1.0 / 60.0, CAM);
        }
        assert!(near.shakes.is_empty(), "gone after its 1.7 s");
    }

    // Sixteen at most; a full list drops one 300 m or more off before
    // the first.
    #[test]
    fn the_list_holds_sixteen_and_drops_the_farthest() {
        let mut c = CameraShake::default();
        for i in 0..16 {
            c.add(5.0, 1.0, Some(i), [i as f32, 0.0, 0.0], CAM, true, false);
        }
        c.add(5.0, 1.0, Some(99), [0.0; 3], CAM, true, false);
        assert_eq!(c.shakes.len(), MAX_SHAKES);
        assert!(
            c.shakes.iter().all(|s| s.object != Some(0)),
            "the first goes"
        );
        let mut c = CameraShake::default();
        for i in 0..16 {
            let x = if i == 7 { 400.0 } else { i as f32 };
            c.add(5.0, 1.0, Some(i), [x, 0.0, 0.0], CAM, true, false);
        }
        c.step(0.1, CAM);
        c.add(5.0, 1.0, Some(99), [0.0; 3], CAM, true, false);
        assert_eq!(c.shakes.len(), MAX_SHAKES);
        assert!(c.shakes.iter().any(|s| s.object == Some(0)));
        c.remove_for(99);
        assert_eq!(c.shakes.len(), MAX_SHAKES - 1);
    }

    // A kick fades to nothing at 50 m; the springs decay by 7 a second,
    // and the view stays within 0.1 rad and 0.25 m.
    #[test]
    fn kicks_decay_and_the_view_is_held_to_its_limits() {
        let side = [1.0, 0.0, 0.0];
        let forward = [0.0, 0.0, 1.0];
        let mut far = CameraShake::default();
        far.kick(5.0, [0.0, 0.0, 60.0], CAM, side, forward, false, true);
        assert!(far.quiet());
        let mut c = CameraShake::default();
        c.kick(100.0, [3.0, 0.0, 4.0], CAM, side, forward, false, true);
        let yaw = c.banks[0][1].value;
        assert!((yaw.abs() - 90.0).abs() < 1e-3, "{yaw}");
        assert!((c.banks[0][4].value.abs() - 675.0).abs() < 1e-2);
        c.step(0.1, CAM);
        assert!((c.banks[0][1].value.abs() - 90.0 * 0.3).abs() < 1e-2);
        let v = c.view(1.0);
        assert!(v.turn.iter().all(|t| t.abs() <= MAX_TURN));
        assert!(v.shift.iter().all(|s| s.abs() <= MAX_SHIFT));
        assert!(v.turn.iter().any(|t| t.abs() > 0.0));
        assert_eq!(c.view(0.0), ShakeView::default());
        for _ in 0..600 {
            c.step(1.0 / 60.0, CAM);
        }
        assert!(c.quiet());
    }
}
