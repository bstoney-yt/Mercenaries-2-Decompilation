//! A view's sides, to leave out what lies outside them, and what outside
//! them is drawn into the shadow maps all the same ([`Casters`]).

use m2_math::glam::{Mat4, Vec3, Vec4, Vec4Swizzles};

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

/// What out of view is drawn into the shadow maps.
#[derive(Clone, Copy, Debug)]
pub struct Casters(Taken);

#[derive(Clone, Copy, Debug)]
enum Taken {
    None,
    All,
}

impl Casters {
    /// No casters: only what is seen is drawn.
    pub fn none() -> Self {
        Self(Taken::None)
    }

    /// Everything, wherever its shadow falls: to compare with.
    pub fn all() -> Self {
        Self(Taken::All)
    }

    /// Whether the sphere at `_centre` of `_radius` is drawn for its shadow.
    pub fn reach(&self, _centre: Vec3, _radius: f32) -> bool {
        matches!(self.0, Taken::All)
    }
}
