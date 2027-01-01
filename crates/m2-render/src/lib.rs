//! Rendering abstraction.
//!
//! Translated rendering code talks to a backend trait instead of Direct3D 9
//! directly. The first backend forwards to the original D3D9 device; later
//! backends (Vulkan or Direct3D 12) implement the same trait.
//!
//! - [`clouds`]: the sky's clouds as the game reckons them.
//! - [`buffer`]: vertex layouts, index formats and buffer handles
//!   (after the engine's `PgVertexBufferPc` / `PgIndexBufferPc`).
//! - [`key`]: 64-bit sort keys.
//! - [`queue`]: the per-frame draw queue (after `PgPrimitive`'s
//!   `AssignKeys` / `Sort` / `SubmitToGPU`).
//! - [`backend`]: the [`RenderBackend`] trait and draw description.
//! - [`texture`]: textures and materials.
//! - [`null`]: GPU-less backends for tests and headless runs.
//! - `gpu` (feature `wgpu`): the GPU backend, on Direct3D 12, Vulkan or
//!   Metal through wgpu.
//!
//! # Provenance
//!
//! Clean-room. The engine's class and method names above were seen only in
//! the executable's readable strings; the code behind them is encrypted and
//! was not read. Every layout, bit format and algorithm here is designed from
//! those names and general graphics practice, and no addresses are claimed.

pub mod backend;
pub mod buffer;
pub mod clouds;
pub mod fasthash;
pub mod frustum;
#[cfg(feature = "wgpu")]
pub mod gpu;
pub mod key;
pub mod null;
pub mod pipeline_spec;
pub mod pipeline_work;
pub mod queue;
pub mod texture;

pub use backend::{
    Adaptation, BackendError, Clouds, DrawCall, Geometry, Haze, LIGHTS_REACHING, Lighting,
    LiveBuffers, OverlayBlend, POINT_LIGHTS, PointLight, RenderBackend, ScreenOverlay,
    SurfaceOverride, ToneMap, Topology, View, WATER_RAMP_DEPTH, instance_placement,
    instance_with_opacity,
};
pub use buffer::{
    BufferUsage, IndexBufferDesc, IndexBufferHandle, IndexFormat, SkinHandle, TextureHandle,
    VertexBufferDesc, VertexBufferHandle, VertexElement, VertexFormat, VertexLayout,
    VertexSemantic,
};
pub use frustum::Frustum;
pub use key::{Layer, MaterialId, SortKey};
pub use null::{Command, NullBackend, RecordingBackend};
pub use pipeline_spec::{PipelineBlend, PipelineSpec};
pub use pipeline_work::PipelineWork;
pub use queue::{DrawQueue, Places, Primitive, QueueError, SubmitStats};
pub use texture::{
    BlendMode, DepthFade, DetailMap, Emissive, GroundFade, MaterialDesc, NormalMap, Reflection,
    Specular, TerrainLayer, TextureDesc, TextureFormat, extend_mips, generate_mips,
};

/// The size the world is drawn at in a window of `window` pixels: `asked`
/// if the player chose one that fits the window whole, else the window's own
/// (never a mix of the two, which nobody chose); times the render scale. Ours: the original's way with a
/// size the screen doesn't take isn't read.
pub fn world_size(window: (u32, u32), asked: Option<(u32, u32)>, scale: f32) -> (u32, u32) {
    let (w, h) = asked
        .filter(|&(w, h)| w <= window.0 && h <= window.1)
        .unwrap_or(window);
    let scaled = |n: u32| ((n as f32 * scale).round() as u32).max(1);
    (scaled(w), scaled(h))
}

#[cfg(test)]
mod tests {
    use super::world_size;

    #[test]
    fn the_world_is_drawn_at_the_size_asked_for_up_to_the_windows() {
        let window = (1920, 1200);
        assert_eq!(world_size(window, None, 1.0), window);
        assert_eq!(world_size(window, Some((1280, 720)), 1.0), (1280, 720));
        assert_eq!(world_size(window, Some((2560, 1440)), 1.0), window);
        // Too large one way only: the window's own, not a mix.
        let square = (1280, 1024);
        assert_eq!(world_size(square, Some((1600, 900)), 1.0), square);
        // The render scale takes its share of either.
        assert_eq!(world_size(window, None, 0.5), (960, 600));
        assert_eq!(world_size(window, Some((1280, 720)), 0.5), (640, 360));
        assert_eq!(world_size((1, 1), Some((0, 0)), 0.25), (1, 1));
    }
}
