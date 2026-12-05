//! Decals: bullet marks and scorches cut from the world's own triangles.
//!
//! From the 360 code (the research thread's vfx map, `docs/fidelity/vfx.md`):
//!
//! - **The box** (`Decal_Project` 0x821E59A8): built from the hit point
//!   and the surface's normal. Nothing is cut where the struck object has
//!   a `DisableDecals` component; its parts' `DisableDecal`,
//!   `Disable3DDecal` and `DisableImpact` flags are read as well.
//! - **The kind** sets the box's depth and its list ([`kind_of`]): a
//!   `Rocket`, `Explosion`, `RocketLarge` or `ExplosionLarge` 3.0 m deep
//!   in the large list; kind 0x9620FEB7 0.9 m deep, then as a `Rocket`;
//!   anything else (a bullet) 0.2 m deep in the small list.
//! - **At most 2 small decals a frame** (counter 0x82C2A5C0).
//! - **At most 500 triangles a part** (`Decal_ClipToPart` 0x821E4F40).
//! - **Ground marks under a low blast** (`Explosion_GroundMarks`
//!   0x82292AE8): within its size of what is under it, three marks with
//!   `k = 1 - min(1, 0.25 height / size)`: 0.4 for 10 s over 8k m, 0.2
//!   for 5 s over 6k m, 0.1 for 2.5 s over 4k m ([`ground_marks`]).
//!   Higher, the explosion's own decal kind is cut where it struck.
//!
//! Inferred or invented here:
//!
//! - Which texture a decal shows: the game picks it through its decal
//!   table (`decaltable`, not decoded); here the generic bullet mark for
//!   the small list and the generic large mark for the large list.
//! - A decal's footprint: [`SMALL_SIZE`] and [`LARGE_SIZE`] metres across
//!   (the 360's box sizes are not read); a ground mark's is its radius.
//! - How long decals last and how many each list keeps: [`SMALL_KEPT`]
//!   and [`LARGE_KEPT`], the oldest going first (the lists' caps are open
//!   in the research). A ground mark's first number is taken as its
//!   opacity, fading out over its seconds.
//! - Only triangles facing the decal's normal are cut, and the cut lies
//!   [`LIFT`] off them.

use m2_math::glam::Vec3;

/// Triangles gathered from one part, at most.
pub const PER_PART: usize = 500;
/// Small decals started in one frame, at most.
pub const SMALL_PER_FRAME: u32 = 2;
/// Box depths: the large kinds, kind 0x9620FEB7's, and the small.
pub const LARGE_DEPTH: f32 = 3.0;
pub const ODD_DEPTH: f32 = 0.9;
pub const SMALL_DEPTH: f32 = 0.2;
/// Kind 0x9620FEB7 (its name isn't known).
pub const ODD_KIND: u32 = 0x9620_feb7;
/// Footprints across, metres (invented).
pub const SMALL_SIZE: f32 = 0.25;
pub const LARGE_SIZE: f32 = 3.0;
/// Decals each list keeps (invented).
pub const SMALL_KEPT: usize = 96;
pub const LARGE_KEPT: usize = 24;
/// How far a cut decal lies off its surface, metres (invented).
pub const LIFT: f32 = 0.01;

/// A decal's list and box depth.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kind {
    pub large: bool,
    pub depth: f32,
}

/// The decal kind of a damage key (name hash): see the module notes.
pub fn kind_of(key: u32) -> Kind {
    let large = ["Rocket", "Explosion", "RocketLarge", "ExplosionLarge"]
        .iter()
        .any(|k| m2_assets::name_hash(k) == key);
    if key == ODD_KIND {
        Kind {
            large: true,
            depth: ODD_DEPTH,
        }
    } else if large {
        Kind {
            large: true,
            depth: LARGE_DEPTH,
        }
    } else {
        Kind {
            large: false,
            depth: SMALL_DEPTH,
        }
    }
}

/// A ground mark under a blast: its opacity, seconds and radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundMark {
    pub strength: f32,
    pub seconds: f32,
    pub radius: f32,
}

/// The three ground marks of a blast `height` metres over what is under
/// it, of size `size`; none when it is as high as its size or higher.
pub fn ground_marks(height: f32, size: f32) -> Option<[GroundMark; 3]> {
    if size <= 0.0 || height >= size {
        return None;
    }
    let k = 1.0 - (0.25 * height.max(0.0) / size).min(1.0);
    let mark = |strength, seconds, r: f32| GroundMark {
        strength,
        seconds,
        radius: r * k,
    };
    Some([
        mark(0.4, 10.0, 8.0),
        mark(0.2, 5.0, 6.0),
        mark(0.1, 2.5, 4.0),
    ])
}

/// A vertex of a cut decal: where, and where on its texture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecalVertex {
    pub at: Vec3,
    pub uv: [f32; 2],
}

/// Cuts a decal from `triangles`: the box centred on `at`, facing
/// `normal`, `size` across and `depth` deep; triangles facing away are
/// left. A triangle list (three vertices a triangle).
pub fn cut(
    triangles: &[[Vec3; 3]],
    at: Vec3,
    normal: Vec3,
    size: f32,
    depth: f32,
) -> Vec<DecalVertex> {
    let n = normal.normalize_or(Vec3::Y);
    let u = if n.y.abs() < 0.9 {
        Vec3::Y.cross(n).normalize()
    } else {
        n.cross(Vec3::X).normalize()
    };
    let v = n.cross(u);
    let half = size * 0.5;
    let mut out = Vec::new();
    for t in triangles {
        let face = (t[1] - t[0]).cross(t[2] - t[0]);
        if face.length_squared() < 1e-12 || face.normalize().dot(n) < 0.1 {
            continue;
        }
        // Into the box's space: across, up, along the normal.
        let local = t.map(|p| {
            let d = p - at;
            Vec3::new(d.dot(u), d.dot(v), d.dot(n))
        });
        let mut poly = local.to_vec();
        for (axis, limit) in [(0, half), (1, half), (2, depth * 0.5)] {
            poly = clip(&poly, axis, limit, 1.0);
            poly = clip(&poly, axis, limit, -1.0);
            if poly.len() < 3 {
                break;
            }
        }
        if poly.len() < 3 {
            continue;
        }
        let vert = |p: Vec3| DecalVertex {
            at: at + u * p.x + v * p.y + n * (p.z + LIFT),
            uv: [p.x / size + 0.5, 0.5 - p.y / size],
        };
        for k in 1..poly.len() - 1 {
            out.extend([vert(poly[0]), vert(poly[k]), vert(poly[k + 1])]);
        }
    }
    out
}

/// Keeps the side of `side * p[axis] <= limit`.
fn clip(poly: &[Vec3], axis: usize, limit: f32, side: f32) -> Vec<Vec3> {
    let inside = |p: &Vec3| side * p[axis] <= limit;
    let mut out = Vec::with_capacity(poly.len() + 2);
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        match (inside(&a), inside(&b)) {
            (true, true) => out.push(b),
            (true, false) | (false, true) => {
                let t = (limit - side * a[axis]) / (side * (b[axis] - a[axis]));
                let cross = a + (b - a) * t;
                out.push(cross);
                if inside(&b) {
                    out.push(b);
                }
            }
            (false, false) => {}
        }
    }
    out
}

/// A decal in a list: its triangles, its opacity now, and its time left
/// (none: until pushed out).
#[derive(Clone, Debug, PartialEq)]
pub struct Decal {
    pub vertices: Vec<DecalVertex>,
    pub strength: f32,
    pub fade: Option<(f32, f32)>,
}

impl Decal {
    /// Its opacity now.
    pub fn alpha(&self) -> f32 {
        match self.fade {
            Some((left, all)) if all > 0.0 => self.strength * (left / all).clamp(0.0, 1.0),
            _ => self.strength,
        }
    }
}

/// The two lists.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Decals {
    pub small: Vec<Decal>,
    pub large: Vec<Decal>,
    small_this_frame: u32,
    /// Asked for and cut, and refused (by the frame's limit or a
    /// `DisableDecals`), for the log.
    pub made: u32,
    pub refused: u32,
}

impl Decals {
    /// A new frame: the small limit starts over; timed decals age.
    pub fn frame(&mut self, dt: f32) {
        self.small_this_frame = 0;
        for list in [&mut self.small, &mut self.large] {
            list.retain_mut(|d| match &mut d.fade {
                Some((left, _)) => {
                    *left -= dt;
                    *left > 0.0
                }
                None => true,
            });
        }
    }

    /// Whether a decal of `kind` may be made now (the small list's
    /// per-frame limit), counting it if so.
    pub fn may(&mut self, kind: Kind) -> bool {
        if kind.large {
            return true;
        }
        if self.small_this_frame >= SMALL_PER_FRAME {
            self.refused += 1;
            return false;
        }
        self.small_this_frame += 1;
        true
    }

    /// Keeps `decal` in its list, the oldest going when the list is full.
    pub fn keep(&mut self, kind: Kind, decal: Decal) {
        if decal.vertices.is_empty() {
            return;
        }
        let (list, cap) = if kind.large {
            (&mut self.large, LARGE_KEPT)
        } else {
            (&mut self.small, SMALL_KEPT)
        };
        if list.len() >= cap {
            list.remove(0);
        }
        list.push(decal);
        self.made += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_take_the_360s_depths_and_lists() {
        let h = m2_assets::name_hash;
        assert_eq!(
            kind_of(h("Rocket")),
            Kind {
                large: true,
                depth: 3.0
            }
        );
        assert_eq!(kind_of(h("ExplosionLarge")).depth, 3.0);
        assert_eq!(kind_of(ODD_KIND).depth, 0.9);
        assert!(kind_of(ODD_KIND).large);
        assert_eq!(
            kind_of(h("Bullet")),
            Kind {
                large: false,
                depth: 0.2
            }
        );
        assert_eq!(h("Rocket"), 0x5434_c7ed);
        assert_eq!(h("Explosion"), 0x1693_0afe);
    }

    #[test]
    fn two_small_decals_a_frame_and_the_lists_keep_their_newest() {
        let mut d = Decals::default();
        let small = kind_of(0);
        let large = kind_of(m2_assets::name_hash("Explosion"));
        assert!(d.may(small) && d.may(small));
        assert!(!d.may(small));
        assert!(d.may(large));
        d.frame(0.016);
        assert!(d.may(small));
        let mark = |s| Decal {
            vertices: vec![
                DecalVertex {
                    at: Vec3::ZERO,
                    uv: [0.0; 2]
                };
                3
            ],
            strength: s,
            fade: None,
        };
        for i in 0..LARGE_KEPT + 3 {
            d.keep(large, mark(i as f32));
        }
        assert_eq!(d.large.len(), LARGE_KEPT);
        assert_eq!(d.large[0].strength, 3.0);
    }

    // A mark on the floor: the triangle under it cut to the box, lifted
    // off it, its texture across the box; a wall facing away is left.
    #[test]
    fn a_decal_is_cut_from_the_triangles_facing_it() {
        let floor = [
            Vec3::new(-5.0, 0.0, -5.0),
            Vec3::new(5.0, 0.0, 5.0),
            Vec3::new(5.0, 0.0, -5.0),
        ];
        let cut_floor = cut(&[floor], Vec3::ZERO, Vec3::Y, 1.0, 0.2);
        assert!(!cut_floor.is_empty());
        for v in &cut_floor {
            assert!(
                v.at.x.abs() <= 0.5 + 1e-4 && v.at.z.abs() <= 0.5 + 1e-4,
                "{v:?}"
            );
            assert!((v.at.y - LIFT).abs() < 1e-5);
            assert!((0.0..=1.0).contains(&v.uv[0]) && (0.0..=1.0).contains(&v.uv[1]));
        }
        let away = [floor[0], floor[2], floor[1]];
        assert!(cut(&[away], Vec3::ZERO, Vec3::Y, 1.0, 0.2).is_empty());
        // Beyond the box's depth: nothing.
        let deep = floor.map(|p| p - Vec3::Y * 0.5);
        assert!(cut(&[deep], Vec3::ZERO, Vec3::Y, 1.0, 0.2).is_empty());
    }

    #[test]
    fn a_low_blast_leaves_three_ground_marks() {
        let m = ground_marks(0.0, 4.0).unwrap();
        assert_eq!((m[0].strength, m[0].seconds, m[0].radius), (0.4, 10.0, 8.0));
        assert_eq!((m[2].seconds, m[2].radius), (2.5, 4.0));
        let half = ground_marks(2.0, 4.0).unwrap();
        assert!((half[0].radius - 8.0 * 0.875).abs() < 1e-5);
        assert!(ground_marks(4.0, 4.0).is_none());
        let mut d = Decals::default();
        d.keep(
            kind_of(m2_assets::name_hash("Explosion")),
            Decal {
                vertices: vec![
                    DecalVertex {
                        at: Vec3::ZERO,
                        uv: [0.0; 2]
                    };
                    3
                ],
                strength: 0.4,
                fade: Some((10.0, 10.0)),
            },
        );
        d.frame(5.0);
        assert!((d.large[0].alpha() - 0.2).abs() < 1e-5);
        d.frame(5.1);
        assert!(d.large.is_empty());
    }
}
