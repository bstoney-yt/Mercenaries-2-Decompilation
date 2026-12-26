//! What each pass of a frame drew, for the play log: a slow pass with many
//! draws and one with few point at different causes.

use m2_math::glam::{Mat4, Vec3};

use super::RecordedDraw;
use crate::backend::{Geometry, Topology};

/// The passes counted, in order.
pub const PASSES: [&str; 5] = ["shadows", "depth", "world", "water", "glows"];
pub(super) const SHADOWS: usize = 0;
pub(super) const DEPTH: usize = 1;
pub(super) const WORLD: usize = 2;
pub(super) const WATER: usize = 3;
pub(super) const GLOWS: usize = 4;

/// Draws and triangles encoded in one pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PassWork {
    pub draws: u64,
    pub triangles: u64,
}

impl PassWork {
    pub(super) fn count(&mut self, d: &RecordedDraw) {
        let count = match d.geometry {
            Geometry::Vertices { count, .. } | Geometry::Indexed { count, .. } => u64::from(count),
        };
        let triangles = match d.pipeline.topology {
            Topology::TriangleList => count / 3,
            Topology::TriangleStrip | Topology::TriangleFan => count.saturating_sub(2),
            _ => 0,
        };
        self.draws += 1;
        self.triangles += triangles * u64::from(d.instances);
    }
}

/// What the frames summed drew in each of [`PASSES`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawWork {
    pub frames: u64,
    pub passes: [PassWork; PASSES.len()],
    /// Draws outside the view: in no pass but, where they cast into it,
    /// the shadows'.
    pub unseen: u64,
}

impl DrawWork {
    pub(super) fn add(&mut self, other: &Self) {
        self.frames += other.frames;
        for (a, b) in self.passes.iter_mut().zip(other.passes) {
            a.draws += b.draws;
            a.triangles += b.triangles;
        }
        self.unseen += other.unseen;
    }

    /// The log's words: each pass's draws and thousands of triangles a
    /// frame.
    pub fn line(&self) -> String {
        let n = self.frames.max(1);
        let passes: Vec<String> = PASSES
            .iter()
            .zip(self.passes)
            .map(|(name, p)| format!("{name} {}/{}k", p.draws / n, p.triangles / n / 1000))
            .collect();
        format!(
            "draws/triangles a frame: {}; {} draws out of view",
            passes.join(", "),
            self.unseen / n
        )
    }
}

/// The time a frame's end spent waiting rather than working.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Waits {
    /// For the last frame's commands to be finished, submitted and
    /// presented on their own thread.
    pub submit: std::time::Duration,
    /// For the window to give its next picture: where a frame waits when
    /// the GPU is behind, or for the screen with vsync.
    pub window: std::time::Duration,
}

/// The sphere round a mesh's own sphere (`centre`, `radius`) placed at
/// `world`, never too small: the largest axis is the most a placement of
/// square axes stretches by, and a sheared one is taken at its axes'
/// lengths together.
pub(super) fn placed(world: Mat4, (centre, radius): (Vec3, f32)) -> (Vec3, f32) {
    let [x, y, z] = [world.x_axis, world.y_axis, world.z_axis].map(|a| a.truncate());
    let most = x
        .length_squared()
        .max(y.length_squared())
        .max(z.length_squared());
    let lean = x.dot(y).abs().max(y.dot(z).abs()).max(z.dot(x).abs());
    let stretch = if lean <= most * 1e-3 {
        most * 1.01
    } else {
        x.length_squared() + y.length_squared() + z.length_squared()
    };
    // A centimetre for rounding, kilometres out.
    (
        world.transform_point3(centre),
        radius * stretch.sqrt() + 0.01,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_placed_sphere_holds_every_corner_however_it_is_stretched() {
        let corners = |m: Mat4| {
            (0..8).map(move |i| {
                let s = |b: i32| if i >> b & 1 == 0 { -1.0f32 } else { 1.0 };
                m.transform_point3(Vec3::new(s(0), s(1), s(2)))
            })
        };
        let turn = Mat4::from_rotation_y(0.7) * Mat4::from_rotation_x(0.4);
        let far = Mat4::from_translation(Vec3::new(3900.0, 40.0, -3800.0));
        let shear = Mat4::from_scale(Vec3::new(4.0, 1.0, 1.0)) * turn;
        for m in [
            far * turn,
            far * turn * Mat4::from_scale(Vec3::new(1.0, 5.0, 0.2)),
            far * shear,
        ] {
            let (c, r) = placed(m, (Vec3::ZERO, 3f32.sqrt()));
            assert!(corners(m).all(|p| p.distance(c) <= r), "{m}");
        }
    }

    #[test]
    fn the_line_is_a_frame_s() {
        let mut all = DrawWork::default();
        for _ in 0..2 {
            let mut one = DrawWork {
                frames: 1,
                unseen: 7,
                ..DrawWork::default()
            };
            one.passes[SHADOWS] = PassWork {
                draws: 900,
                triangles: 1_500_000,
            };
            all.add(&one);
        }
        assert_eq!(
            all.line(),
            "draws/triangles a frame: shadows 900/1500k, depth 0/0k, world 0/0k, water 0/0k, \
             glows 0/0k; 7 draws out of view"
        );
    }
}
