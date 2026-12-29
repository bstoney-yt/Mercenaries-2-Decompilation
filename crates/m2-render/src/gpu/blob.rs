//! The soft dark patches under people and vehicles ([`BlobBox`]): each is
//! a box, and what the scene shows inside it is darkened by its texture.
//!
//! From the 360 code (`PgBlobShadowFP`, read line by line; drawn by
//! 0x821C4A08): the pixel's scene point is taken from the depth map into
//! the box, `l` from -0.5 to 0.5 on each axis; outside it nothing changes.
//! Inside, the texture is read at `(0.5 - l.x, 0.5 - l.z)` and the pixel
//! keeps `1 - (1 - texture) x 0.6 x (1 - 2 l.y) x 0.7 x Darkness` of what
//! it shows, so the foot of the box darkens most and its top not at all.
//! The effect goes from 50 m of view depth to nothing at 200 m (its
//! constants 50 and 1 / 150).
//!
//! **Inferred**: that the shader's result multiplies the frame (it writes
//! white where nothing changes), and does so on display values, which is
//! what the 360's frame holds; ours holds linear light, so the share kept
//! is raised to 2.2, as `light_from_display` does.
//!
//! Ours: every patch is laid at once after the solid world, where the 360
//! draws each right after its own model; and the box's far faces are drawn
//! whether the camera is in it or not, where the 360 turns to them only
//! near the box. The shader settles each pixel from the depth map, so both
//! give the same patch.

use m2_math::glam::{Mat4, Vec3};

use super::post::HDR_FORMAT;
use crate::{BlobBox, Frustum, View};

/// View depth where a patch begins to fade, and how much further it takes.
const FADE_FROM: f32 = 50.0;
const FADE_OVER: f32 = 150.0;

const SHADER: &str = r"
struct Scene {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    // The view's row for depth: dot(depth_row, point) metres ahead.
    depth_row: vec4<f32>,
}
@group(0) @binding(0) var<uniform> scene: Scene;
@group(0) @binding(1) var scene_depth: texture_depth_2d;
@group(0) @binding(2) var patch_sampler: sampler;
@group(1) @binding(0) var patch_map: texture_2d<f32>;

struct Varyings {
    @builtin(position) clip: vec4<f32>,
    // The world to the box, a row for each of its axes.
    @location(0) @interpolate(flat) x: vec4<f32>,
    @location(1) @interpolate(flat) y: vec4<f32>,
    @location(2) @interpolate(flat) z: vec4<f32>,
    @location(3) @interpolate(flat) darkness: f32,
}

// The cube's faces, two triangles each, wound anticlockwise from outside.
// A corner's bits are its x, y and z sides.
const CORNERS = array<u32, 36>(
    0u, 4u, 6u, 0u, 6u, 2u,
    1u, 3u, 7u, 1u, 7u, 5u,
    0u, 1u, 5u, 0u, 5u, 4u,
    2u, 6u, 7u, 2u, 7u, 3u,
    0u, 2u, 3u, 0u, 3u, 1u,
    4u, 5u, 7u, 4u, 7u, 6u,
);

@vertex
fn vs_main(
    @builtin(vertex_index) i: u32,
    @location(0) c0: vec4<f32>,
    @location(1) c1: vec4<f32>,
    @location(2) c2: vec4<f32>,
    @location(3) c3: vec4<f32>,
    @location(4) x: vec4<f32>,
    @location(5) y: vec4<f32>,
    @location(6) z: vec4<f32>,
    @location(7) darkness: f32,
) -> Varyings {
    var corners = CORNERS;
    let c = corners[i];
    let p = vec3<f32>(f32(c & 1u), f32((c >> 1u) & 1u), f32((c >> 2u) & 1u)) - 0.5;
    var out: Varyings;
    out.clip = scene.view_proj * (mat4x4<f32>(c0, c1, c2, c3) * vec4<f32>(p, 1.0));
    out.x = x;
    out.y = y;
    out.z = z;
    out.darkness = darkness;
    return out;
}

@fragment
fn fs_main(v: Varyings) -> @location(0) vec4<f32> {
    let d = textureLoad(scene_depth, vec2<i32>(v.clip.xy), 0);
    let size = vec2<f32>(textureDimensions(scene_depth));
    let ndc = vec2<f32>(v.clip.x / size.x * 2.0 - 1.0, 1.0 - v.clip.y / size.y * 2.0);
    let q = scene.inv_view_proj * vec4<f32>(ndc, d, 1.0);
    // The sky has no depth.
    if d <= 0.0 {
        discard;
    }
    let p = vec4<f32>(q.xyz / q.w, 1.0);
    let l = vec3<f32>(dot(v.x, p), dot(v.y, p), dot(v.z, p));
    if any(abs(l) > vec3<f32>(0.5)) {
        discard;
    }
    let map = textureSampleLevel(patch_map, patch_sampler, vec2<f32>(0.5 - l.x, 0.5 - l.z), 0.0).rgb;
    let dark = (1.0 - map) * 0.6 * (1.0 - 2.0 * l.y) * 0.7 * v.darkness;
    let far = saturate((dot(scene.depth_row, p) - FADE_FROM) / FADE_OVER);
    let kept = mix(1.0 - dark, vec3<f32>(1.0), far);
    return vec4<f32>(pow(max(kept, vec3<f32>(0.0)), vec3<f32>(2.2)), 1.0);
}
";

fn source() -> String {
    SHADER
        .replace("FADE_FROM", &format!("{FADE_FROM:?}"))
        .replace("FADE_OVER", &format!("{FADE_OVER:?}"))
}

/// Floats an instance takes: the box to the world (four columns), the
/// world to the box (three rows) and the darkness.
const INSTANCE_FLOATS: usize = 29;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Scene {
    view_proj: [f32; 16],
    inv_view_proj: [f32; 16],
    depth_row: [f32; 4],
}

/// How far ahead of the camera along its view a point lies, as a row to
/// take the point's dot product with (the view looks down its -z).
fn depth_row(view: &Mat4) -> [f32; 4] {
    (-view.row(2)).to_array()
}

/// Whether `b` shows in `view` at all: some of it in the frustum and
/// nearer than the end of its fade.
fn shows(b: &BlobBox, view: &View, frustum: &Frustum) -> bool {
    let centre = b.to_world.transform_point3(Vec3::ZERO);
    let reach = [Vec3::X, Vec3::Y, Vec3::Z]
        .map(|a| b.to_world.transform_vector3(a).length_squared())
        .iter()
        .sum::<f32>()
        .sqrt()
        * 0.5;
    let ahead = -view.view.transform_point3(centre).z;
    b.to_world.determinant() != 0.0
        && ahead + reach > view.near
        && ahead - reach < FADE_FROM + FADE_OVER
        && frustum.sees(centre, reach)
}

/// The boxes of `boxes` that show, those of one texture together.
pub fn showing(boxes: &[BlobBox], view: &View) -> Vec<BlobBox> {
    let frustum = Frustum::from_view_proj(view.projection * view.view);
    let mut out: Vec<BlobBox> = boxes
        .iter()
        .filter(|b| shows(b, view, &frustum))
        .copied()
        .collect();
    out.sort_by_key(|b| b.texture.0);
    out
}

fn instance(b: &BlobBox) -> [f32; INSTANCE_FLOATS] {
    let inv = b.to_world.inverse();
    let mut out = [0.0; INSTANCE_FLOATS];
    out[..16].copy_from_slice(&b.to_world.to_cols_array());
    for i in 0..3 {
        out[16 + 4 * i..20 + 4 * i].copy_from_slice(&inv.row(i).to_array());
    }
    out[28] = b.darkness;
    out
}

/// The pass's pipeline and buffers.
#[derive(Debug)]
pub struct Blobs {
    pipeline: wgpu::RenderPipeline,
    scene_layout: wgpu::BindGroupLayout,
    map_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    scene: wgpu::Buffer,
    instances: wgpu::Buffer,
}

fn instance_buffer(device: &wgpu::Device, boxes: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("blob shadow boxes"),
        size: (boxes * INSTANCE_FLOATS * 4) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl Blobs {
    pub fn new(device: &wgpu::Device) -> Self {
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let texture = |sample_type| wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let scene_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("blob shadow scene"),
            entries: &[
                entry(
                    0,
                    wgpu::ShaderStages::VERTEX_FRAGMENT,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    wgpu::ShaderStages::FRAGMENT,
                    texture(wgpu::TextureSampleType::Depth),
                ),
                entry(
                    2,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let map_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("blob shadow map"),
            entries: &[entry(
                0,
                wgpu::ShaderStages::FRAGMENT,
                texture(wgpu::TextureSampleType::Float { filterable: true }),
            )],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("blob shadow"),
            source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let attributes: Vec<wgpu::VertexAttribute> = (0..8)
            .map(|i| wgpu::VertexAttribute {
                format: if i == 7 {
                    wgpu::VertexFormat::Float32
                } else {
                    wgpu::VertexFormat::Float32x4
                },
                offset: u64::from(i) * 16,
                shader_location: i,
            })
            .collect();
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("blob shadow"),
            bind_group_layouts: &[Some(&scene_layout), Some(&map_layout)],
            immediate_size: 0,
        });
        let multiply = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Dst,
            dst_factor: wgpu::BlendFactor::Zero,
            operation: wgpu::BlendOperation::Add,
        };
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("blob shadow"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: (INSTANCE_FLOATS * 4) as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attributes,
                })],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Front),
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: HDR_FORMAT,
                    blend: Some(wgpu::BlendState {
                        color: multiply,
                        alpha: multiply,
                    }),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            scene_layout,
            map_layout,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("blob shadow"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            scene: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("blob shadow scene"),
                size: size_of::<Scene>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            instances: instance_buffer(device, 64),
        }
    }

    /// Makes room for `boxes` boxes.
    pub fn reserve(&mut self, device: &wgpu::Device, boxes: usize) {
        if self.instances.size() < (boxes * INSTANCE_FLOATS * 4) as u64 {
            self.instances = instance_buffer(device, boxes.next_power_of_two());
        }
    }

    /// Darkens `color` where `depth` (a copy of the scene's) lies in
    /// `boxes`, sorted by texture ([`showing`]). `map` finds a texture.
    pub fn encode<'t>(
        &self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        encoder: &mut wgpu::CommandEncoder,
        view: &View,
        (depth, color): (&wgpu::TextureView, &wgpu::TextureView),
        boxes: &[BlobBox],
        map: impl Fn(crate::TextureHandle) -> Option<&'t wgpu::TextureView>,
    ) {
        let view_proj = view.projection * view.view;
        let scene = Scene {
            view_proj: view_proj.to_cols_array(),
            inv_view_proj: view_proj.inverse().to_cols_array(),
            depth_row: depth_row(&view.view),
        };
        queue.write_buffer(&self.scene, 0, bytemuck::bytes_of(&scene));
        let instances: Vec<[f32; INSTANCE_FLOATS]> = boxes.iter().map(instance).collect();
        queue.write_buffer(
            &self.instances,
            0,
            bytemuck::cast_slice(instances.as_flattened()),
        );
        let scene_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("blob shadow scene"),
            layout: &self.scene_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.scene.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("blob shadows"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &scene_group, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        let mut first = 0;
        for run in boxes.chunk_by(|a, b| a.texture == b.texture) {
            let range = first..first + run.len() as u32;
            first = range.end;
            let Some(view) = map(run[0].texture) else {
                continue;
            };
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("blob shadow map"),
                layout: &self.map_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                }],
            });
            pass.set_bind_group(1, &group, &[]);
            pass.draw(0..36, range);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TextureHandle;
    use crate::buffer::RawHandle;

    fn texture(index: u32) -> TextureHandle {
        TextureHandle(RawHandle {
            index,
            generation: 0,
        })
    }

    #[test]
    fn the_shader_is_valid() {
        let module = naga::front::wgsl::parse_str(&source())
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source())));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap();
    }

    fn view() -> View {
        View::perspective(Vec3::new(0.0, 2.0, 0.0), Vec3::Z, 1.0, 1.0, 0.1, 1000.0)
    }

    #[test]
    fn boxes_out_of_view_or_past_the_fade_are_left_out() {
        let at = |x: f32, z: f32, map: u32| BlobBox {
            to_world: Mat4::from_translation(Vec3::new(x, 0.0, z)),
            texture: texture(map),
            darkness: 1.0,
        };
        // Ahead, behind, off to the side, by the fade's end and past it.
        let boxes = [
            at(0.0, 10.0, 2),
            at(0.0, -10.0, 1),
            at(80.0, 10.0, 1),
            at(0.0, 199.0, 1),
            at(0.0, 202.0, 1),
            at(0.0, 20.0, 1),
        ];
        let shown = showing(&boxes, &view());
        assert_eq!(shown, [boxes[3], boxes[5], boxes[0]], "by texture");
        // The camera in one, it still shows.
        let mut round = at(0.0, 0.0, 1);
        round.to_world = Mat4::from_scale(Vec3::splat(6.0));
        assert_eq!(showing(&[round], &view()).len(), 1);
    }

    #[test]
    fn a_point_is_taken_into_its_box_and_its_depth_along_the_view() {
        let to_world = Mat4::from_translation(Vec3::new(5.0, 1.0, 30.0))
            * Mat4::from_rotation_y(0.7)
            * Mat4::from_scale(Vec3::new(2.0, 1.0, 4.0));
        let b = BlobBox {
            to_world,
            texture: texture(1),
            darkness: 0.85,
        };
        let l = Vec3::new(0.5, -0.25, 0.1);
        let p = to_world.transform_point3(l).extend(1.0);
        let i = instance(&b);
        let row = |r: &[f32]| m2_math::glam::Vec4::from_slice(r).dot(p);
        let back = Vec3::new(row(&i[16..20]), row(&i[20..24]), row(&i[24..28]));
        assert!(back.abs_diff_eq(l, 1e-4), "{back}");
        assert_eq!(i[28], 0.85);
        let ahead = row(&depth_row(&view().view));
        assert!((ahead - p.z).abs() < 1e-3, "{ahead} for {}", p.z);
    }
}
