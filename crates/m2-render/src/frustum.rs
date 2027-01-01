//! A view's sides, to leave out what lies outside them, and what outside
//! them still casts a shadow into view ([`Casters`]).

use m2_math::glam::{Mat4, Vec3, Vec4, Vec4Swizzles};

use crate::backend::View;

/// The four side planes of a view's frustum, facing in. Near and far are
/// left out: distance limits what is drawn already, and so the planes
/// hold for either depth convention.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frustum([Vec4; 4]);

impl Frustum {
    /// The frustum of `view_proj` (projection times view).
    pub fn from_view_proj(m: Mat4) -> Self {
        let (r0, r1, r3) = (m.row(0), m.row(1), m.row(3));
        Self([r3 + r0, r3 - r0, r3 + r1, r3 - r1].map(|p| p / p.xyz().length().max(1e-6)))
    }

    /// Everything is in view.
    pub fn everything() -> Self {
        Self([Vec4::new(0.0, 0.0, 0.0, 1.0); 4])
    }

    /// Whether any of the sphere at `centre` of `radius` may be in view.
    pub fn sees(&self, centre: Vec3, radius: f32) -> bool {
        self.0.iter().all(|p| p.xyz().dot(centre) + p.w >= -radius)
    }

    /// How far in front of the eye `p` is along the view (0 for
    /// [`everything`](Self::everything)).
    pub fn depth(&self, p: Vec3) -> f32 {
        // The left and right planes lean alike either side of the view.
        let ahead = self.0[0] + self.0[1];
        let length = ahead.xyz().length();
        if length < 1e-4 {
            return 0.0;
        }
        (ahead.xyz().dot(p) + ahead.w) / length
    }
}

/// The way the sunlight that casts shadows travels in `view`; `None` when
/// shadows are off or the sun is at or below the horizon.
pub(crate) fn casting_sun(sun: Vec3, distance: f32) -> Option<Vec3> {
    let way = sun.try_normalize()?;
    (way.y <= -0.02 && distance > 0.0).then_some(way)
}

/// What casts a shadow into a view, in the view or not: asked of what
/// [`Frustum::sees`] leaves out, so that a shadow doesn't go when what
/// casts it leaves the screen.
///
/// From the 360 code. Its frame gathers what is seen and what casts
/// apart, each with bounds of its own (0x821B6A98, `CollectVisibleObjects`
/// then `CollectShadowCasters`). A caster's bounds are its own and the same
/// moved along the sunlight as far as the light goes in coming down twice
/// its radius, and further by what its origin stands above ten metres under
/// the ground below the camera (0x821C57A8, that ground from a ray in
/// 0x821C0150). They are held against the camera's own sides, and the far
/// one where the shadows end (0x82569110, 0x82568EA0, 0x82568AC8).
///
/// Ours: a sphere and its sweep stand in for the 360's box and its sixteen
/// corners, and the light is followed from the higher of its origin and its
/// bounds' middle. Neither leaves out what the 360 takes, given the same
/// ground, shadows ending as far off, a box stored with its model that
/// reaches nowhere past the one worked out here from the model's meshes, and
/// a stored radius no larger than half that one's diagonal, ours.
#[derive(Clone, Copy, Debug)]
pub struct Casters(Taken);

#[derive(Clone, Copy, Debug)]
enum Taken {
    None,
    All,
    Sunlit(Sunlit),
}

#[derive(Clone, Copy, Debug)]
struct Sunlit {
    /// The view's four sides, its near side and where shadows end, facing
    /// in.
    sides: [Vec4; 6],
    /// The way the light travels.
    sun: Vec3,
    /// Ten metres under the ground below the camera.
    floor: f32,
}

/// How far under the ground below the camera shadows are followed, metres
/// (360 data, 0x820BAEEC, read in 0x821C57A8).
const UNDER_GROUND: f32 = 10.0;

impl Casters {
    /// The casters of `view`, over ground at height `ground` below its
    /// camera. None when nothing casts: shadows off, or no sun.
    pub fn of(view: &View, ground: f32) -> Self {
        let l = &view.lighting;
        let sun = casting_sun(
            l.shadow_direction.unwrap_or(l.sun_direction),
            l.shadow_distance,
        );
        let Some(sun) = sun else { return Self::none() };
        Self(Taken::Sunlit({
            let [a, b, c, d] = Frustum::from_view_proj(view.projection * view.view).0;
            let ahead = -view.view.inverse().z_axis.truncate().normalize_or_zero();
            let eye = ahead.dot(view.eye());
            let near = ahead.extend(-eye - view.near);
            let far = (-ahead).extend(eye + view.near + l.shadow_distance);
            Sunlit {
                sides: [a, b, c, d, near, far],
                sun,
                floor: ground - UNDER_GROUND,
            }
        }))
    }

    /// No casters: only what is seen is drawn.
    pub fn none() -> Self {
        Self(Taken::None)
    }

    /// Everything, wherever its shadow falls: to compare with.
    pub fn all() -> Self {
        Self(Taken::All)
    }

    /// Whether the shadow of the sphere at `centre` of `radius` may fall
    /// in the view, its model's origin standing at the height `origin`.
    pub fn reach(&self, centre: Vec3, radius: f32, origin: f32) -> bool {
        let s = match &self.0 {
            Taken::None => return false,
            Taken::All => return true,
            Taken::Sunlit(s) => s,
        };
        let down = 2.0 * radius + (centre.y.max(origin) - s.floor).max(0.0);
        let swept = s.sun * (down / -s.sun.y);
        (s.sides.iter()).all(|p| {
            let n = p.xyz();
            n.dot(centre) + p.w + n.dot(swept).max(0.0) >= -radius
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Looking along -z from 2 m up, 90 degrees wide and high, the light
    /// falling at 45 degrees towards +x.
    fn view() -> View {
        let eye = Vec3::Y * 2.0;
        let mut v = View::perspective(eye, Vec3::NEG_Z, 90f32.to_radians(), 1.0, 0.1, 1000.0);
        v.lighting.sun_direction = Vec3::new(1.0, -1.0, 0.0);
        v.lighting.shadow_distance = 200.0;
        v
    }

    /// 0x821C57A8: what stands off to the side the sun is on shades the
    /// ground in view; the same on the other side does not.
    #[test]
    fn what_is_out_of_view_casts_into_it_down_the_sunlight() {
        let v = view();
        let seen = Frustum::from_view_proj(v.projection * v.view);
        let casts = Casters::of(&v, 0.0);
        let (sunward, lee) = (Vec3::new(-16.0, 5.0, -10.0), Vec3::new(16.0, 5.0, -10.0));
        for at in [sunward, lee] {
            assert!(!seen.sees(at, 2.0), "{at} is out of view");
        }
        assert!(casts.reach(sunward, 2.0, sunward.y));
        assert!(!casts.reach(lee, 2.0, lee.y));
        // Behind the camera the light goes past, unless it is low and falls
        // ahead.
        let behind = Vec3::new(0.0, 5.0, 10.0);
        assert!(!casts.reach(behind, 2.0, behind.y));
        let mut ahead = v;
        ahead.lighting.shadow_direction = Some(Vec3::new(0.0, -0.2, -1.0));
        assert!(Casters::of(&ahead, 0.0).reach(behind, 2.0, behind.y));
    }

    /// The light is followed down twice the radius, and on to ten metres
    /// under the ground below the camera from what stands higher.
    #[test]
    fn a_shadow_is_followed_to_under_the_ground() {
        let v = view();
        // 40 m to the side at 10 m ahead: 28 m short of the view's edge
        // (slanted by the 45 degrees, its 2 m radius reaches 2.8).
        let at = |up: f32| Vec3::new(-40.0, up, -10.0);
        let casts = Casters::of(&v, 0.0);
        assert!(!casts.reach(at(12.0), 2.0, 12.0), "down 26 m");
        assert!(casts.reach(at(14.0), 2.0, 14.0), "down 28 m");
        // Over higher ground it stops sooner, over lower it goes on.
        assert!(!Casters::of(&v, 10.0).reach(at(14.0), 2.0, 14.0));
        assert!(Casters::of(&v, -10.0).reach(at(4.0), 2.0, 4.0));
        // Under that ground, twice the radius still.
        let low = Vec3::new(-100.0, -50.0, -50.0);
        assert!(casts.reach(low, 20.0, low.y));
        assert!(!casts.reach(low - Vec3::X * 50.0, 20.0, low.y));
    }

    /// 0x821C57A8 goes by the height of a model's origin: what hangs from
    /// it casts as far as that has it, 48 m down here where its middle alone
    /// gives 39. What stands on its origin still goes by its middle (ours).
    #[test]
    fn a_hanging_models_shadow_is_followed_from_its_origin() {
        let mut v = view();
        v.lighting.sun_direction = Vec3::new(1.0, -0.25, 0.0);
        let casts = Casters::of(&v, 0.0);
        // 2 m wide, from 2 m up to its origin at 20.
        let radius = Vec3::new(2.0, 18.0, 2.0).length() * 0.5;
        let middle = Vec3::new(-190.0, 11.0, -10.0);
        assert!(casts.reach(middle, radius, 20.0));
        assert!(!casts.reach(middle, radius, middle.y));
        // The other way up, no less than by its middle.
        let near = middle + Vec3::X * 30.0;
        assert!(casts.reach(near, radius, near.y));
        assert!(casts.reach(near, radius, 2.0));
    }

    /// 0x82569110: the far side stands where the shadows end.
    #[test]
    fn nothing_casts_past_the_shadows_or_without_them() {
        let mut v = view();
        let casts = |v: &View, at: Vec3| Casters::of(v, 0.0).reach(at, 2.0, at.y);
        assert!(casts(&v, Vec3::new(0.0, 2.0, -200.0)));
        assert!(!casts(&v, Vec3::new(0.0, 2.0, -203.0)));
        let near = Vec3::new(-16.0, 5.0, -10.0);
        assert!(casts(&v, near));
        assert!(!Casters::none().reach(near, 2.0, near.y));
        v.lighting.shadow_distance = 0.0;
        assert!(!casts(&v, near));
        v.lighting.shadow_distance = 200.0;
        v.lighting.sun_direction = Vec3::new(1.0, 0.1, 0.0);
        assert!(!casts(&v, near));
    }
}
