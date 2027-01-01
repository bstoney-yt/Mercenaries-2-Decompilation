//! Frames through the wgpu backend, rendered offscreen and read back.
//!
//! Needs a GPU or a software rasteriser (lavapipe, WARP); without one the
//! tests print why and pass, so CI machines without graphics still run the
//! rest of the suite.

#![cfg(feature = "wgpu")]

use m2_math::glam::{Mat4, Vec3};
use m2_render::gpu::WgpuBackend;
use m2_render::*;

const SIZE: u32 = 64;

/// One test at a time on the GPU: several headless devices made and
/// driven at once from the test threads hung the debug build's run (CI's
/// and locally, with every test passing alone), so each test holds this
/// lock for as long as it holds its backend.
static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A headless backend, and the GPU to itself while it lives.
struct Gpu {
    backend: WgpuBackend,
    _turn: std::sync::MutexGuard<'static, ()>,
}

impl std::ops::Deref for Gpu {
    type Target = WgpuBackend;
    fn deref(&self) -> &WgpuBackend {
        &self.backend
    }
}

impl std::ops::DerefMut for Gpu {
    fn deref_mut(&mut self) -> &mut WgpuBackend {
        &mut self.backend
    }
}

fn backend() -> Option<Gpu> {
    // A test that failed holding the lock poisons it; the GPU is still
    // free to use.
    let turn = GPU
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match WgpuBackend::headless(SIZE, SIZE) {
        Ok(b) => {
            eprintln!("adapter: {:?}", b.adapter_summary());
            Some(Gpu {
                backend: b,
                _turn: turn,
            })
        }
        Err(e) => {
            eprintln!("skipping: no GPU adapter ({e})");
            None
        }
    }
}

/// The driver stays loaded when a backend goes: unloading and loading it
/// again for each test now and then crashed this program.
#[cfg(windows)]
#[test]
fn the_driver_stays_loaded_after_its_backend() {
    let loaded = || {
        let pid = format!("PID eq {}", std::process::id());
        let out = std::process::Command::new("tasklist")
            .args(["/m", "vulkan-1.dll", "/fi", &pid, "/fo", "csv"])
            .output()
            .expect("tasklist runs");
        String::from_utf8_lossy(&out.stdout).contains("vulkan-1.dll")
    };
    let Some(Gpu { backend, _turn }) = backend() else {
        return;
    };
    if !loaded() {
        eprintln!("skipping: no Vulkan here");
        return;
    }
    // No other test has a backend while this one has the turn.
    drop(backend);
    assert!(loaded(), "the driver was unloaded with the backend");
}

/// A unit quad in the xy plane facing -z (towards a camera at -z looking
/// along +z), wound clockwise as seen from the camera.
fn quad(backend: &mut WgpuBackend) -> (VertexBufferHandle, IndexBufferHandle) {
    use VertexFormat::*;
    use VertexSemantic::*;
    let layout =
        VertexLayout::packed(&[(Position, Float3), (Normal, Float3), (TexCoord(0), Float2)])
            .unwrap();
    #[rustfmt::skip]
    let vertices: [f32; 32] = [
        -1.0,  1.0, 0.0,  0.0, 0.0, -1.0,  0.0, 0.0,
         1.0,  1.0, 0.0,  0.0, 0.0, -1.0,  1.0, 0.0,
         1.0, -1.0, 0.0,  0.0, 0.0, -1.0,  1.0, 1.0,
        -1.0, -1.0, 0.0,  0.0, 0.0, -1.0,  0.0, 1.0,
    ];
    let vb = backend
        .create_vertex_buffer(
            &VertexBufferDesc {
                layout,
                vertex_count: 4,
                usage: BufferUsage::Static,
            },
            Some(bytemuck_bytes(&vertices)),
        )
        .unwrap();
    let indices: Vec<u8> = [0u16, 1, 2, 0, 2, 3]
        .iter()
        .flat_map(|i| i.to_le_bytes())
        .collect();
    let ib = backend
        .create_index_buffer(
            &IndexBufferDesc {
                format: IndexFormat::U16,
                index_count: 6,
                usage: BufferUsage::Static,
            },
            Some(&indices),
        )
        .unwrap();
    (vb, ib)
}

fn bytemuck_bytes(f: &[f32]) -> &[u8] {
    // SAFETY: f32 has no padding or invalid bit patterns as bytes.
    unsafe { std::slice::from_raw_parts(f.as_ptr().cast(), std::mem::size_of_val(f)) }
}

fn view() -> View {
    let mut v = View::perspective(
        Vec3::new(0.0, 0.0, -3.0),
        Vec3::Z,
        60f32.to_radians(),
        1.0,
        0.1,
        100.0,
    );
    v.lighting.sky_color = Vec3::new(0.0, 0.0, 1.0);
    v
}

fn pixel(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * SIZE + x) * 4) as usize;
    rgba[i..i + 4].try_into().unwrap()
}

fn draw(vb: VertexBufferHandle, ib: IndexBufferHandle, material: u32, world: Mat4) -> DrawCall {
    DrawCall {
        material: MaterialId(material),
        topology: Topology::TriangleList,
        vertex_buffer: vb,
        geometry: Geometry::Indexed {
            buffer: ib,
            first: 0,
            count: 6,
            base_vertex: 0,
        },
        world,
        skin: None,
        instances: None,
        uv_offset: [0.0; 2],
        tint: [1.0; 4],
        beams_lit: false,
        moved: false,
        surface: m2_render::SurfaceOverride::NONE,
    }
}

#[test]
fn clears_to_the_sky_colour() {
    let Some(mut b) = backend() else { return };
    b.begin_frame(&view()).unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    assert_eq!(pixel(&rgba, 5, 5), [0, 0, 255, 255]);
}

#[test]
fn a_world_drawn_at_half_scale_fills_the_whole_frame() {
    let Some(mut b) = backend() else { return };
    b.set_render_scale(0.5);
    b.begin_frame(&view()).unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    // The window's size still, the sky stretched to every corner.
    assert_eq!(rgba.len(), (SIZE * SIZE * 4) as usize);
    for (x, y) in [(1, 1), (SIZE - 2, 1), (1, SIZE - 2), (SIZE - 2, SIZE - 2)] {
        assert_eq!(pixel(&rgba, x, y), [0, 0, 255, 255], "({x}, {y})");
    }
}

/// A resolution chosen in the menu where the window stays as it is (issue
/// 1750): the world's images take that size, the frame keeps the window's.
#[test]
fn a_chosen_resolution_resizes_the_worlds_images() {
    let Some(mut b) = backend() else { return };
    assert_eq!(b.world_size(), (SIZE, SIZE));
    b.set_world_size(Some((40, 24)));
    assert_eq!(b.world_size(), (40, 24));
    assert_eq!(b.size(), (SIZE, SIZE));
    b.begin_frame(&view()).unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    assert_eq!(rgba.len(), (SIZE * SIZE * 4) as usize);
    for (x, y) in [(1, 1), (SIZE - 2, 1), (1, SIZE - 2), (SIZE - 2, SIZE - 2)] {
        assert_eq!(pixel(&rgba, x, y), [0, 0, 255, 255], "({x}, {y})");
    }
    // Larger than the window: the window's. Then its own again.
    b.set_world_size(Some((SIZE * 2, 24)));
    assert_eq!(b.world_size(), (SIZE, SIZE));
    b.set_world_size(None);
    assert_eq!(b.world_size(), (SIZE, SIZE));
}

#[test]
fn draws_a_textured_unlit_quad() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    // 8x8 in quadrants: red, green / white, black. Quadrants rather than
    // single texels so bilinear filtering doesn't blend the probes.
    let quadrant = |x: u32, y: u32| match (x < 4, y < 4) {
        (true, true) => [255, 0, 0, 255],
        (false, true) => [0, 255, 0, 255],
        (true, false) => [255, 255, 255, 255],
        (false, false) => [0, 0, 0, 255],
    };
    let texels: Vec<u8> = (0..64).flat_map(|i| quadrant(i % 8, i / 8)).collect();
    let tex = b
        .create_texture(
            &TextureDesc {
                width: 8,
                height: 8,
                format: TextureFormat::Rgba8Srgb,
            },
            &[&texels],
        )
        .unwrap();
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            texture: Some(tex),
            lit: false,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    b.begin_frame(&view()).unwrap();
    b.draw(&draw(vb, ib, 1, Mat4::IDENTITY)).unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    // Texture v runs down the screen, as in Direct3D. The world is
    // right-handed: looking along +z, +x is to the left.
    assert_eq!(pixel(&rgba, 40, 24), [255, 0, 0, 255], "u 0, top");
    assert_eq!(pixel(&rgba, 24, 24), [0, 255, 0, 255], "u 1, top");
    assert_eq!(pixel(&rgba, 40, 40), [255, 255, 255, 255], "u 0, bottom");
    assert_eq!(pixel(&rgba, 24, 40), [0, 0, 0, 255], "u 1, bottom");
    assert_eq!(pixel(&rgba, 2, 2), [0, 0, 255, 255], "sky outside");
    assert_eq!(b.live_buffers().texture, 1);
    // Scrolled half way along u, the quadrants swap sides.
    b.begin_frame(&view()).unwrap();
    b.draw(&DrawCall {
        uv_offset: [0.5, 0.0],
        tint: [1.0; 4],
        beams_lit: false,
        moved: false,
        ..draw(vb, ib, 1, Mat4::IDENTITY)
    })
    .unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    assert_eq!(pixel(&rgba, 40, 24), [0, 255, 0, 255], "scrolled u 0, top");
}

/// The game's shaders (051 and its kin) add a glow map's texels as stored
/// times the glow's colour: 0x33 doubled shows 0x66, not the 0x49 that
/// doubling its light would.
#[test]
fn glow_maps_add_up_in_display_values() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    let mut solid = |c: u8| {
        let desc = TextureDesc {
            width: 1,
            height: 1,
            format: TextureFormat::Rgba8Srgb,
        };
        b.create_texture(&desc, &[&[c, c, c, 255]]).unwrap()
    };
    let (base, map) = (solid(0), solid(0x33));
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            texture: Some(base),
            emissive: Some(m2_render::Emissive {
                color: [2.0, 1.0, 10.0],
                map: Some(map),
            }),
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    let mut v = view();
    v.lighting.gamma_light = true;
    b.begin_frame(&v).unwrap();
    b.draw(&draw(vb, ib, 1, Mat4::IDENTITY)).unwrap();
    b.end_frame().unwrap();
    let p = pixel(&b.read_pixels().unwrap(), 32, 32);
    for (shown, want) in p.into_iter().zip([0x66u8, 0x33, 255]) {
        // The frame keeps light as a 2.2 power and shows it through the sRGB
        // curve: up to 4 apart in the darks.
        assert!(shown.abs_diff(want) <= 4, "{p:x?}");
    }
}

/// A blade of grass is as bright from behind as from in front: the game's
/// pixel shaders light a back face by the same normal (#1602). Turned the
/// other way for its back, its two sides differ, and grass flickers as
/// the view moves past it.
#[test]
fn a_back_face_is_lit_as_its_front_is() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    let grass = MaterialDesc {
        double_sided: true,
        ..MaterialDesc::default()
    };
    b.set_material(MaterialId(1), &grass).unwrap();
    let mut shown = |z: f32| {
        let (eye, ahead) = (Vec3::new(0.0, 0.0, z), Vec3::new(0.0, 0.0, -z));
        let mut v = View::perspective(eye, ahead, 60f32.to_radians(), 1.0, 0.1, 100.0);
        // The sun shines on the side its normal points to.
        v.lighting.sun_direction = Vec3::Z;
        b.begin_frame(&v).unwrap();
        b.draw(&draw(vb, ib, 1, Mat4::IDENTITY)).unwrap();
        b.end_frame().unwrap();
        pixel(&b.read_pixels().unwrap(), 32, 32)
    };
    let (front, back) = (shown(-3.0), shown(3.0));
    assert_eq!(front, back);
    assert!(front[0] > 60, "the sun lights it: {front:?}");
}

#[test]
fn culls_counter_clockwise_faces_unless_double_sided() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    let white = MaterialDesc {
        lit: false,
        ..MaterialDesc::default()
    };
    b.set_material(MaterialId(1), &white).unwrap();
    b.set_material(
        MaterialId(2),
        &MaterialDesc {
            double_sided: true,
            ..white
        },
    )
    .unwrap();
    // Turned around, the quad shows its back.
    let turned = Mat4::from_rotation_y(std::f32::consts::PI);
    for (material, visible) in [(1, false), (2, true)] {
        b.begin_frame(&view()).unwrap();
        b.draw(&draw(vb, ib, material, turned)).unwrap();
        b.end_frame().unwrap();
        let centre = pixel(&b.read_pixels().unwrap(), 32, 32);
        let expected = if visible { [255; 4] } else { [0, 0, 255, 255] };
        assert_eq!(centre, expected, "material {material}");
    }
}

/// Grass goes with view depth: a blended surface by its alpha, a cut-out
/// once its alpha falls to the cutoff.
#[test]
fn alpha_fades_with_view_depth() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    let white = MaterialDesc {
        lit: false,
        fog: false,
        depth_fade: Some(DepthFade {
            whole: 30.0,
            gone: 50.0,
        }),
        ..MaterialDesc::default()
    };
    let blended = MaterialDesc {
        blend: BlendMode::Translucent,
        ..white
    };
    let cut = MaterialDesc {
        blend: BlendMode::Masked { cutoff: 0.3 },
        ..white
    };
    b.set_material(MaterialId(1), &blended).unwrap();
    b.set_material(MaterialId(2), &cut).unwrap();
    let mut red = |material: u32, depth: f32| {
        let eye = Vec3::new(0.0, 0.0, -depth);
        let v = View::perspective(eye, Vec3::Z, 60f32.to_radians(), 1.0, 0.1, 200.0);
        b.begin_frame(&v).unwrap();
        b.draw(&draw(
            vb,
            ib,
            material,
            Mat4::from_scale(Vec3::new(100.0, 100.0, 1.0)),
        ))
        .unwrap();
        b.end_frame().unwrap();
        pixel(&b.read_pixels().unwrap(), 32, 32)[0]
    };
    let near = red(1, 29.0);
    let gone = red(1, 51.0);
    let half = red(1, 40.0);
    assert!(gone < half && half < near, "{gone} {half} {near}");
    assert_eq!(near, red(1, 10.0));
    // 0.35 of it left at 43 m, 0.25 at 45 m.
    assert_eq!(red(2, 10.0), near);
    assert_eq!(red(2, 43.0), near);
    assert_eq!(red(2, 45.0), gone);
}

#[test]
fn nearer_draws_hide_farther_ones() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    let colour = |c: [f32; 4]| MaterialDesc {
        color: c,
        lit: false,
        ..MaterialDesc::default()
    };
    b.set_material(MaterialId(1), &colour([1.0, 0.0, 0.0, 1.0]))
        .unwrap();
    b.set_material(MaterialId(2), &colour([0.0, 1.0, 0.0, 1.0]))
        .unwrap();
    // Near red first, then far green: depth testing must keep red.
    b.begin_frame(&view()).unwrap();
    b.draw(&draw(vb, ib, 1, Mat4::IDENTITY)).unwrap();
    b.draw(&draw(
        vb,
        ib,
        2,
        Mat4::from_translation(Vec3::new(0.0, 0.0, 50.0)) * Mat4::from_scale(Vec3::splat(40.0)),
    ))
    .unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    assert_eq!(pixel(&rgba, 32, 32), [255, 0, 0, 255]);
    assert_eq!(pixel(&rgba, 2, 2), [0, 255, 0, 255]);
}

#[test]
fn of_opaque_surfaces_as_near_the_last_drawn_shows() {
    // As with the depth test alone, the depth pre-pass keeps the later of
    // two coplanar opaque surfaces, and one drawn behind a nearer one
    // stays hidden whichever comes first.
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    let colour = |c: [f32; 4]| MaterialDesc {
        color: c,
        lit: false,
        ..MaterialDesc::default()
    };
    b.set_material(MaterialId(1), &colour([1.0, 0.0, 0.0, 1.0]))
        .unwrap();
    b.set_material(MaterialId(2), &colour([0.0, 1.0, 0.0, 1.0]))
        .unwrap();
    b.set_material(MaterialId(3), &colour([0.0, 0.0, 1.0, 1.0]))
        .unwrap();
    b.begin_frame(&view()).unwrap();
    b.draw(&draw(vb, ib, 1, Mat4::IDENTITY)).unwrap();
    b.draw(&draw(vb, ib, 2, Mat4::IDENTITY)).unwrap();
    b.draw(&draw(
        vb,
        ib,
        3,
        Mat4::from_translation(Vec3::new(0.0, 0.0, 50.0)) * Mat4::from_scale(Vec3::splat(40.0)),
    ))
    .unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    assert_eq!(pixel(&rgba, 32, 32), [0, 255, 0, 255]);
    assert_eq!(pixel(&rgba, 2, 2), [0, 0, 255, 255]);
}

#[test]
fn many_draws_grow_the_uniform_buffer() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    b.begin_frame(&view()).unwrap();
    for i in 0..3000 {
        let x = (i % 60) as f32 * 0.1 - 3.0;
        b.draw(&draw(
            vb,
            ib,
            0,
            Mat4::from_translation(Vec3::new(x, 0.0, 10.0)) * Mat4::from_scale(Vec3::splat(0.05)),
        ))
        .unwrap();
    }
    b.end_frame().unwrap();
    b.read_pixels().unwrap();
    assert_eq!(b.frames(), 1);
}

#[test]
fn odd_index_writes_keep_their_neighbours() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            lit: false,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    // Rewrite index 3 alone (bytes 6..8, not 4-aligned) with its own value.
    b.write_index_buffer(ib, 6, &0u16.to_le_bytes()).unwrap();
    b.begin_frame(&view()).unwrap();
    b.draw(&draw(vb, ib, 1, Mat4::IDENTITY)).unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    assert_eq!(pixel(&rgba, 24, 40), [255; 4]);
    assert_eq!(pixel(&rgba, 40, 24), [255; 4]);
}

#[test]
fn skinned_vertices_follow_their_bones() {
    use VertexFormat::*;
    use VertexSemantic::*;
    let Some(mut b) = backend() else { return };
    let layout = VertexLayout::packed(&[
        (Position, Float3),
        (Color, Bgra8),
        (BlendIndices, UInt4x8),
        (BlendWeight, UNorm4x8),
    ])
    .unwrap();
    // A small quad bound wholly to bone 1, coloured red stored B, G, R, A.
    let mut vertices = Vec::new();
    for (x, y) in [
        (-0.25f32, 0.25f32),
        (0.25, 0.25),
        (0.25, -0.25),
        (-0.25, -0.25),
    ] {
        for f in [x, y, 0.0] {
            vertices.extend(f.to_le_bytes());
        }
        vertices.extend([0, 0, 255, 255, 1, 0, 0, 0, 255, 0, 0, 0]);
    }
    let vb = b
        .create_vertex_buffer(
            &VertexBufferDesc {
                layout,
                vertex_count: 4,
                usage: BufferUsage::Static,
            },
            Some(&vertices),
        )
        .unwrap();
    let (_, ib) = quad(&mut b);
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            lit: false,
            vertex_color: true,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    let red = [255, 0, 0, 255];
    let sky = [0, 0, 255, 255];

    // Bind pose without a palette.
    b.begin_frame(&view()).unwrap();
    b.draw(&draw(vb, ib, 1, Mat4::IDENTITY)).unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    assert_eq!(pixel(&rgba, 32, 32), red, "bind pose");

    // Bone 1 moves the quad along +x: left, looking along +z.
    b.begin_frame(&view()).unwrap();
    let skin = b
        .set_skin(&[
            Mat4::IDENTITY,
            Mat4::from_translation(Vec3::new(0.6, 0.0, 0.0)),
        ])
        .unwrap();
    b.draw(&DrawCall {
        skin: Some(skin),
        ..draw(vb, ib, 1, Mat4::IDENTITY)
    })
    .unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    assert_eq!(pixel(&rgba, 32, 32), sky, "moved away");
    assert_eq!(pixel(&rgba, 20, 32), red, "moved left");

    // A palette lasts one frame.
    b.begin_frame(&view()).unwrap();
    let stale = b.draw(&DrawCall {
        skin: Some(skin),
        ..draw(vb, ib, 1, Mat4::IDENTITY)
    });
    assert!(matches!(stale, Err(BackendError::StaleSkin { .. })));
    b.end_frame().unwrap();
}

#[test]
fn instanced_draws_repeat_the_geometry() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            lit: false,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    // Two small quads, left and right, and nothing in the middle.
    b.begin_frame(&view()).unwrap();
    let small = Mat4::from_scale(Vec3::splat(0.2));
    let instances = b
        .set_skin(&[
            Mat4::from_translation(Vec3::new(-1.0, 0.0, 0.0)) * small,
            Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0)) * small,
        ])
        .unwrap();
    b.draw(&DrawCall {
        instances: Some(instances),
        uv_offset: [0.0; 2],
        tint: [1.0; 4],
        beams_lit: false,
        moved: false,
        ..draw(vb, ib, 1, Mat4::IDENTITY)
    })
    .unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    let (white, sky) = ([255; 4], [0, 0, 255, 255]);
    assert_eq!(pixel(&rgba, 32, 32), sky, "middle");
    assert_eq!(pixel(&rgba, 14, 32), white, "left");
    assert_eq!(pixel(&rgba, 50, 32), white, "right");
}

/// A blended, two-sided strip with no normals (a race's ring) draws.
#[test]
fn blended_strips_without_normals_draw() {
    use VertexFormat::*;
    use VertexSemantic::*;
    let Some(mut b) = backend() else { return };
    let layout = VertexLayout::packed(&[(Position, Float3), (TexCoord(0), Float2)]).unwrap();
    #[rustfmt::skip]
    let vertices: [f32; 20] = [
        -1.0,  1.0, 0.0,  0.0, 0.0,
        -1.0, -1.0, 0.0,  0.0, 1.0,
         1.0,  1.0, 0.0,  1.0, 0.0,
         1.0, -1.0, 0.0,  1.0, 1.0,
    ];
    let vb = b
        .create_vertex_buffer(
            &VertexBufferDesc {
                layout,
                vertex_count: 4,
                usage: BufferUsage::Static,
            },
            Some(bytemuck_bytes(&vertices)),
        )
        .unwrap();
    let indices: Vec<u8> = [0u16, 1, 2, 3]
        .iter()
        .flat_map(|i| i.to_le_bytes())
        .collect();
    let ib = b
        .create_index_buffer(
            &IndexBufferDesc {
                format: IndexFormat::U16,
                index_count: 4,
                usage: BufferUsage::Static,
            },
            Some(&indices),
        )
        .unwrap();
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            blend: BlendMode::Translucent,
            double_sided: true,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    b.begin_frame(&view()).unwrap();
    b.draw(&DrawCall {
        topology: Topology::TriangleStrip,
        geometry: Geometry::Indexed {
            buffer: ib,
            first: 0,
            count: 4,
            base_vertex: 0,
        },
        ..draw(vb, ib, 1, Mat4::from_scale(Vec3::splat(0.5)))
    })
    .unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    assert_ne!(
        pixel(&rgba, 32, 32),
        [0, 0, 255, 255],
        "middle is still sky"
    );
}

/// A clear film mirroring the reflection cube (an eye's: alpha 26, three
/// quarters of a cube of 100) lies over what is behind it as the game's
/// frame, which holds display values, has it: a dark pupil stays dark
/// (8, where a blend in linear light gives 27), and the white of the
/// eye white.
#[test]
fn a_faint_shiny_film_keeps_what_is_dark_behind_it_dark() {
    let Some(mut b) = backend() else { return };
    let faces: [Vec<Vec<u8>>; 6] = std::array::from_fn(|_| {
        [4usize, 2, 1]
            .map(|w| [100, 100, 100, 255].repeat(w * w))
            .to_vec()
    });
    b.set_reflection_map(4, &faces).unwrap();
    let (vb, ib) = quad(&mut b);
    let mut texture = |rgba: [u8; 4]| {
        let desc = TextureDesc {
            width: 1,
            height: 1,
            format: TextureFormat::Rgba8Srgb,
        };
        b.create_texture(&desc, &[&rgba]).unwrap()
    };
    let film = texture([0, 0, 0, 26]);
    let behind = [texture([0, 0, 0, 255]), texture([255; 4])];
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            texture: Some(film),
            blend: BlendMode::Translucent,
            reflection: Some(Reflection {
                strength: 0.75,
                fresnel: None,
            }),
            lit: true,
            fog: false,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    for (texture, want) in behind.into_iter().zip([8.0, 237.0]) {
        b.set_material(
            MaterialId(2),
            &MaterialDesc {
                texture: Some(texture),
                lit: false,
                fog: false,
                ..MaterialDesc::default()
            },
        )
        .unwrap();
        let mut v = view();
        v.lighting.gamma_light = true;
        b.begin_frame(&v).unwrap();
        let back = Mat4::from_translation(Vec3::new(0.0, 0.0, 0.5));
        b.draw(&draw(vb, ib, 2, back)).unwrap();
        b.draw(&draw(vb, ib, 1, Mat4::IDENTITY)).unwrap();
        b.end_frame().unwrap();
        let got = pixel(&b.read_pixels().unwrap(), 32, 32);
        for c in &got[..3] {
            // The target holds sRGB bytes; the frame's display values are
            // its light to the 1/2.2 (the post pass's).
            let s = f32::from(*c) / 255.0;
            let light = if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            };
            let shown = light.powf(1.0 / 2.2) * 255.0;
            assert!((shown - want).abs() <= 4.0, "{got:?}: {shown}, not {want}");
        }
    }
}

/// A half-clear yellow draw (an objective's circle, #1757) over dark and
/// over light. On display values, as the game's frame holds them, half of
/// what is behind it shows: 31 and 80 of 62 and 159, on top of its own
/// 127. In linear light the two come out half as far apart in red and
/// green, so an edge behind it is lost. Drawn opaque, asking for it changes nothing.
#[test]
fn a_marker_shows_what_is_behind_it_as_the_games_frame_does() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    let mut texture = |rgba: [u8; 4]| {
        let desc = TextureDesc {
            width: 1,
            height: 1,
            format: TextureFormat::Rgba8Srgb,
        };
        b.create_texture(&desc, &[&rgba]).unwrap()
    };
    let white = texture([255, 255, 255, 127]);
    let behind = [texture([60, 60, 60, 255]), texture([160, 160, 160, 255])];
    let mut shown = |blend: BlendMode, display_blend: bool, back: TextureHandle| {
        for (id, texture, blend) in [(1, white, blend), (2, back, BlendMode::Opaque)] {
            let desc = MaterialDesc {
                texture: Some(texture),
                blend,
                lit: false,
                fog: false,
                ..MaterialDesc::default()
            };
            b.set_material(MaterialId(id), &desc).unwrap();
        }
        b.begin_frame(&view()).unwrap();
        let far = Mat4::from_translation(Vec3::new(0.0, 0.0, 0.5));
        b.draw(&draw(vb, ib, 2, far)).unwrap();
        b.draw(&DrawCall {
            tint: [1.0, 1.0, 0.0, 1.0],
            surface: m2_render::SurfaceOverride {
                display_blend,
                ..m2_render::SurfaceOverride::NONE
            },
            ..draw(vb, ib, 1, Mat4::IDENTITY)
        })
        .unwrap();
        b.end_frame().unwrap();
        // The target holds sRGB bytes; the frame's display values are its
        // light to the 1/2.2 (the post pass's). 60 and 160 are 62 and 159.
        pixel(&b.read_pixels().unwrap(), 32, 32).map(|c| {
            let s = f32::from(c) / 255.0;
            let light = if s <= 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            };
            (light.powf(1.0 / 2.2) * 255.0).round() as i32
        })
    };
    let dark = shown(BlendMode::Translucent, true, behind[0]);
    let light = shown(BlendMode::Translucent, true, behind[1]);
    for (got, want) in [(dark, [158, 158, 31]), (light, [207, 207, 80])] {
        for (g, w) in got.into_iter().zip(want) {
            assert!((g - w).abs() <= 2, "{got:?}, not {want:?}");
        }
    }
    let linear = behind.map(|t| shown(BlendMode::Translucent, false, t));
    let apart = linear[1][0] - linear[0][0];
    eprintln!("on display values: {dark:?} {light:?}, linear: {linear:?}");
    assert!(apart * 3 < (light[0] - dark[0]) * 2, "linear: {linear:?}");
    let opaque = shown(BlendMode::Opaque, true, behind[0]);
    assert_eq!(opaque[..3], [255, 255, 0]);
}

/// A marker's fade is its tint's alpha: a searchlight-beam material, as the
/// objective circle's is, at half of it is half as solid on display values,
/// and at none shows only what is behind it.
#[test]
fn a_fading_beam_marker_shows_more_of_what_is_behind_it() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    let mut texture = |rgba: [u8; 4]| {
        let desc = TextureDesc {
            width: 1,
            height: 1,
            format: TextureFormat::Rgba8Srgb,
        };
        b.create_texture(&desc, &[&rgba]).unwrap()
    };
    let (white, grey) = (texture([255, 255, 255, 255]), texture([160, 160, 160, 255]));
    for (id, texture, blend, beam) in [
        (1, white, BlendMode::Translucent, true),
        (2, grey, BlendMode::Opaque, false),
    ] {
        let desc = MaterialDesc {
            texture: Some(texture),
            blend,
            beam,
            lit: false,
            fog: false,
            ..MaterialDesc::default()
        };
        b.set_material(MaterialId(id), &desc).unwrap();
    }
    let mut shown = |fade: f32| {
        b.begin_frame(&view()).unwrap();
        let far = Mat4::from_translation(Vec3::new(0.0, 0.0, 0.5));
        b.draw(&draw(vb, ib, 2, far)).unwrap();
        b.draw(&DrawCall {
            tint: [1.0, 1.0, 0.0, fade],
            beams_lit: true,
            ..draw(vb, ib, 1, Mat4::IDENTITY)
        })
        .unwrap();
        b.end_frame().unwrap();
        pixel(&b.read_pixels().unwrap(), 32, 32)
    };
    let near = |got: [u8; 4], want: [i32; 3]| {
        for (g, w) in got.into_iter().zip(want) {
            assert!((i32::from(g) - w).abs() <= 3, "{got:?}, not {want:?}");
        }
    };
    near(shown(1.0), [255, 255, 0]);
    // Half of its 255 and of the grey's 160; none of its own in blue.
    near(shown(0.5), [207, 207, 79]);
    near(shown(0.0), [160, 160, 160]);
}

/// Unlit materials 1 (white), 2 (grey, 160), 3 (red) and 4 (white, its
/// left half cut away), each solid.
fn fading_materials(b: &mut WgpuBackend) {
    let mut texture = |texels: &[u8]| {
        let desc = TextureDesc {
            width: texels.len() as u32 / 4,
            height: 1,
            format: TextureFormat::Rgba8Srgb,
        };
        b.create_texture(&desc, &[texels]).unwrap()
    };
    let white = texture(&[255; 4]);
    let grey = texture(&[160, 160, 160, 255]);
    let red = texture(&[255, 0, 0, 255]);
    let half = texture(&[255, 255, 255, 0, 255, 255, 255, 255]);
    let cut = BlendMode::Masked { cutoff: 0.5 };
    for (id, texture, blend) in [
        (1, white, BlendMode::Opaque),
        (2, grey, BlendMode::Opaque),
        (3, red, BlendMode::Opaque),
        (4, half, cut),
    ] {
        let desc = MaterialDesc {
            texture: Some(texture),
            blend,
            lit: false,
            fog: false,
            ..MaterialDesc::default()
        };
        b.set_material(MaterialId(id), &desc).unwrap();
    }
}

/// `call` with opacity `a`.
fn faded(call: DrawCall, a: f32) -> DrawCall {
    DrawCall {
        tint: [1.0, 1.0, 1.0, a],
        ..call
    }
}

/// A glow, a sheet of glass and water behind a solid model part faded in
/// show through it by the share it lacks, as the wall does, and a glow
/// before it adds to it whole.
#[test]
fn what_is_seen_through_shows_behind_a_fading_solid() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    fading_materials(&mut b);
    let see_through = |color, blend, water| MaterialDesc {
        color,
        blend,
        water,
        lit: false,
        fog: false,
        double_sided: true,
        ..MaterialDesc::default()
    };
    let glow = see_through([1.0, 0.0, 0.0, 0.5], BlendMode::Additive, false);
    let glass = see_through([0.0, 0.0, 1.0, 0.5], BlendMode::Translucent, false);
    let water = see_through([0.05, 0.22, 0.30, 0.85], BlendMode::Translucent, true);
    for (id, desc) in [(5, glow), (6, glass), (7, water)] {
        b.set_material(MaterialId(id), &desc).unwrap();
    }
    let at = |z: f32| Mat4::from_translation(Vec3::new(0.0, 0.0, z));
    // The frame of `calls`, over a wall far enough off that the water before
    // it has no foam.
    let wall = at(60.0) * Mat4::from_scale(Vec3::splat(60.0));
    let mut shown = |calls: &[DrawCall]| {
        b.begin_frame(&view()).unwrap();
        b.draw(&draw(vb, ib, 2, wall)).unwrap();
        for call in calls {
            b.draw(call).unwrap();
        }
        b.end_frame().unwrap();
        pixel(&b.read_pixels().unwrap(), 32, 32).map(i32::from)
    };
    let solid = |a: f32| faded(draw(vb, ib, 1, Mat4::IDENTITY), a);
    // What lies inside it, drawn before its skin.
    let inside = |a: f32| faded(draw(vb, ib, 3, at(0.2)), a);
    let close = |got: [i32; 4], want: [i32; 4], what: &str| {
        // The water's waves move with the clock: its red the least, by 11
        // over some seconds, where the wall's is 64 off it.
        let (channels, slack) = if what.starts_with("water") {
            (1, 20)
        } else {
            (3, 4)
        };
        for (g, w) in got.iter().zip(want).take(channels) {
            assert!((g - w).abs() <= slack, "{what}: {got:?}, not {want:?}");
        }
    };
    for (id, what) in [(5, "glow"), (6, "glass"), (7, "water")] {
        let behind = draw(vb, ib, id, at(0.5));
        let alone = shown(std::slice::from_ref(&behind));
        let bare = shown(&[]);
        let differs = (0..3).any(|k| (alone[k] - bare[k]).abs() > 30);
        assert!(differs, "the {what} shows: {alone:?} on {bare:?}");
        for a in [0.01, 0.25, 0.75] {
            // White over what was there, by its opacity.
            let want = alone.map(|c| (c as f32 + (255 - c) as f32 * a).round() as i32);
            close(shown(&[behind, inside(a), solid(a)]), want, what);
        }
        // The water is sorted as the nearest thing; it is behind even so.
        if id == 7 {
            let want = alone.map(|c| (c as f32 + (255 - c) as f32 * 0.25).round() as i32);
            close(shown(&[solid(0.25), behind]), want, "water drawn last");
        }
    }
    // Before it, the glow adds its own to the red the vehicle left short.
    let before = shown(&[solid(0.25), draw(vb, ib, 5, at(-0.5))]);
    let without = shown(&[solid(0.25)]);
    assert!(before[0] > without[0] + 30, "{before:?} on {without:?}");
    close(
        [without[0], before[1], before[2], 0],
        without,
        "a glow before",
    );
}

/// Heat haze before a solid model part faded in shows it as it stands
/// beside the haze, and one behind it with a haze of its own.
#[test]
fn a_haze_before_a_fading_solid_shows_it() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    fading_materials(&mut b);
    let haze = MaterialDesc {
        blend: BlendMode::Translucent,
        emissive: Some(Emissive {
            color: [1.0; 3],
            map: None,
        }),
        refraction: 1e-4,
        ..MaterialDesc::default()
    };
    b.set_material(MaterialId(5), &haze).unwrap();
    let at = |z: f32| Mat4::from_translation(Vec3::new(0.0, 0.0, z));
    for a in [0.25, 0.75, 0.95] {
        let mut shown = |hazy: bool| {
            b.begin_frame(&view()).unwrap();
            b.draw(&draw(vb, ib, 2, at(0.9))).unwrap();
            // Two of them, one behind the other, each with its haze.
            for (material, z) in [(3, 0.5), (1, 0.0)] {
                b.next_model();
                b.draw(&faded(draw(vb, ib, material, at(z)), a)).unwrap();
                if hazy {
                    b.next_model();
                    b.draw(&draw(vb, ib, 5, at(z - 0.2))).unwrap();
                }
            }
            b.end_frame().unwrap();
            pixel(&b.read_pixels().unwrap(), 32, 32).map(i32::from)
        };
        let (clear, hazy) = (shown(false), shown(true));
        eprintln!("{a}: {clear:?}, through haze {hazy:?}");
        let near = (0..3).all(|k| (clear[k] - hazy[k]).abs() <= 4);
        assert!(near, "{a}: {clear:?}, through haze {hazy:?}");
    }
}

/// Of two models fading in one behind the other, the farther shows through
/// the nearer, each one's own inside through neither.
#[test]
fn a_fading_solid_shows_another_one_behind_it() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    fading_materials(&mut b);
    let at = |z: f32| Vec3::new(0.0, 0.0, z);
    let mut queue = DrawQueue::new();
    let mut push = |material, z: f32, a: f32, model: f32| {
        queue.push(Primitive {
            call: faded(draw(vb, ib, material, Mat4::from_translation(at(z))), a),
            layer: Layer::WORLD,
            translucent: a < 1.0,
            sort_origin: at(model),
            user: 0,
        });
    };
    push(2, 0.9, 1.0, 0.9);
    // The nearer: a white skin over red, both at one place. The farther
    // red over grey.
    push(1, 0.0, 0.5, 0.0);
    push(3, 0.2, 0.5, 0.0);
    push(3, 0.4, 0.5, 0.4);
    push(2, 0.6, 0.5, 0.4);
    b.begin_frame(&view()).unwrap();
    queue.flush(&view(), &mut *b).unwrap();
    b.end_frame().unwrap();
    let got = pixel(&b.read_pixels().unwrap(), 32, 32);
    // Grey 160, half red over it, half white over that.
    for (g, w) in got.iter().zip([231, 168, 168]) {
        assert!((i32::from(*g) - w).abs() <= 4, "{got:?}");
    }
}

/// A solid model part faded in is seen through by the share it lacks, on
/// display values, and what lies inside it does not show through, in
/// whichever order its parts are drawn.
#[test]
fn a_fading_solid_shows_what_is_behind_it_and_not_its_inside() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    fading_materials(&mut b);
    let away = |z: f32| Mat4::from_translation(Vec3::new(0.0, 0.0, z));
    let mut shown = |a: f32, inside_first: bool| {
        b.begin_frame(&view()).unwrap();
        b.draw(&draw(vb, ib, 2, away(0.6))).unwrap();
        let inside = faded(draw(vb, ib, 3, away(0.3)), a);
        let skin = faded(draw(vb, ib, 1, Mat4::IDENTITY), a);
        let parts = if inside_first {
            [inside, skin]
        } else {
            [skin, inside]
        };
        for part in &parts {
            b.draw(part).unwrap();
        }
        b.end_frame().unwrap();
        pixel(&b.read_pixels().unwrap(), 32, 32)
    };
    for inside_first in [true, false] {
        let looks = [(1.0, 255), (0.75, 231), (0.5, 207), (0.25, 184), (0.0, 160)];
        for (a, want) in looks {
            let got = shown(a, inside_first);
            for c in &got[..3] {
                assert!(
                    (i32::from(*c) - want).abs() <= 3,
                    "{a}: {got:?}, not {want}"
                );
            }
        }
    }
    // One that asks to blend on display values is drawn by its material
    // alone, as a marker is: a solid one whole.
    b.begin_frame(&view()).unwrap();
    b.draw(&draw(vb, ib, 2, away(0.6))).unwrap();
    let marker = DrawCall {
        surface: SurfaceOverride {
            display_blend: true,
            ..SurfaceOverride::NONE
        },
        ..faded(draw(vb, ib, 1, Mat4::IDENTITY), 0.5)
    };
    b.draw(&marker).unwrap();
    b.end_frame().unwrap();
    let got = pixel(&b.read_pixels().unwrap(), 32, 32);
    assert!(got[0] > 250, "seen through: {got:?}");
}

/// What a cut-out cuts away stays open while it fades: what is behind the
/// hole, fading with it, is drawn there.
#[test]
fn a_fading_cut_out_keeps_its_holes() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    fading_materials(&mut b);
    let away = |z: f32| Mat4::from_translation(Vec3::new(0.0, 0.0, z));
    b.begin_frame(&view()).unwrap();
    b.draw(&draw(vb, ib, 2, away(0.6))).unwrap();
    for (material, z) in [(4, 0.0), (3, 0.3)] {
        b.draw(&faded(draw(vb, ib, material, away(z)), 0.5))
            .unwrap();
    }
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    // Looking along +z, the texture's left is on the right.
    let (hole, solid) = (pixel(&rgba, 41, 32), pixel(&rgba, 23, 32));
    // Red over the grey in the hole, white over it beside the hole.
    assert!(
        hole[0].abs_diff(207) <= 3 && hole[1].abs_diff(80) <= 3,
        "the hole: {hole:?}"
    );
    assert!(
        solid[..3].iter().all(|c| c.abs_diff(207) <= 3),
        "beside it: {solid:?}"
    );
}

/// Laid depth hides: one faded away altogether lays none, so what is drawn
/// later behind it, seen through itself, still shows.
#[test]
fn a_solid_faded_away_altogether_hides_nothing() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    fading_materials(&mut b);
    let away = |z: f32| Mat4::from_translation(Vec3::new(0.0, 0.0, z));
    b.begin_frame(&view()).unwrap();
    b.draw(&draw(vb, ib, 2, away(0.6))).unwrap();
    b.draw(&faded(draw(vb, ib, 3, Mat4::IDENTITY), 0.0))
        .unwrap();
    b.draw(&faded(draw(vb, ib, 1, away(0.3)), 0.5)).unwrap();
    b.end_frame().unwrap();
    let got = pixel(&b.read_pixels().unwrap(), 32, 32);
    assert!(got[..3].iter().all(|c| c.abs_diff(207) <= 3), "{got:?}");
}

/// A part faded solid and cut-out cast their whole shadow.
#[test]
fn a_fading_solid_casts_its_whole_shadow() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    for (id, blend) in [
        (1, BlendMode::Opaque),
        (2, BlendMode::Masked { cutoff: 0.5 }),
    ] {
        let desc = MaterialDesc {
            blend,
            ..MaterialDesc::default()
        };
        b.set_material(MaterialId(id), &desc).unwrap();
    }
    let mut v = View::perspective(
        Vec3::new(0.0, 6.0, -6.0),
        Vec3::new(0.0, -1.0, 1.0),
        60f32.to_radians(),
        1.0,
        0.1,
        100.0,
    );
    // The slab 2 m up shades the ground around x = 2.
    v.lighting.sun_direction = Vec3::new(1.0, -1.0, 0.0);
    let up = Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
    let ground = Mat4::from_scale(Vec3::splat(10.0)) * up;
    let slab = Mat4::from_translation(Vec3::new(0.0, 2.0, 0.0)) * up;
    let at = (v.projection * v.view).project_point3(Vec3::new(2.0, 0.0, 0.0));
    let (x, y) = (
        ((at.x * 0.5 + 0.5) * SIZE as f32) as u32,
        ((0.5 - at.y * 0.5) * SIZE as f32) as u32,
    );
    let mut ground_at = |slab_drawn: Option<(u32, f32)>| {
        b.begin_frame(&v).unwrap();
        b.draw(&draw(vb, ib, 1, ground)).unwrap();
        if let Some((material, a)) = slab_drawn {
            b.draw(&faded(draw(vb, ib, material, slab), a)).unwrap();
        }
        b.end_frame().unwrap();
        pixel(&b.read_pixels().unwrap(), x, y)[0]
    };
    let lit = ground_at(None);
    for material in [1, 2] {
        let whole = ground_at(Some((material, 1.0)));
        assert!(whole + 40 < lit, "shaded {whole}, lit {lit}");
        for a in [0.1, 0.0] {
            let faint = ground_at(Some((material, a)));
            assert!(faint.abs_diff(whole) <= 1, "{a}: {faint}, whole {whole}");
        }
    }
}

/// A draw's tint multiplies its surface's colour.
#[test]
fn a_tint_colours_the_draw() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            lit: false,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    b.begin_frame(&view()).unwrap();
    b.draw(&DrawCall {
        tint: [1.0, 0.0, 0.0, 1.0],
        ..draw(vb, ib, 1, Mat4::from_scale(Vec3::splat(0.2)))
    })
    .unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    assert_eq!(pixel(&rgba, 32, 32), [255, 0, 0, 255]);
}

/// Draws share one bind group and find their uniforms by instance: a
/// plain draw after an instanced one still gets its own matrix, and the
/// instanced one each of its instances.
#[test]
fn draws_after_instanced_ones_keep_their_own_uniforms() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            lit: false,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    b.begin_frame(&view()).unwrap();
    let small = Mat4::from_scale(Vec3::splat(0.2));
    let instances = b
        .set_skin(&[
            Mat4::from_translation(Vec3::new(-1.0, 0.0, 0.0)) * small,
            Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0)) * small,
        ])
        .unwrap();
    b.draw(&DrawCall {
        instances: Some(instances),
        uv_offset: [0.0; 2],
        tint: [1.0; 4],
        beams_lit: false,
        moved: false,
        ..draw(vb, ib, 1, Mat4::IDENTITY)
    })
    .unwrap();
    // A small quad in the middle, drawn on its own after them.
    b.draw(&draw(vb, ib, 1, small)).unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    let (white, sky) = ([255; 4], [0, 0, 255, 255]);
    assert_eq!(pixel(&rgba, 32, 32), white, "middle");
    assert_eq!(pixel(&rgba, 14, 32), white, "left");
    assert_eq!(pixel(&rgba, 50, 32), white, "right");
    assert_eq!(pixel(&rgba, 23, 32), sky, "between left and middle");
}

#[test]
fn detail_maps_add_grain_up_close() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    // Dark and light stripes along x, tiled every metre of world x.
    let texels: Vec<u8> = (0..64)
        .flat_map(|i| {
            if i % 8 < 4 {
                [60, 60, 60, 255]
            } else {
                [200, 200, 200, 255]
            }
        })
        .collect();
    let mips = generate_mips(8, 8, &texels);
    let levels: Vec<&[u8]> = mips.iter().map(Vec::as_slice).collect();
    let detail = b
        .create_texture(
            &TextureDesc {
                width: 8,
                height: 8,
                format: TextureFormat::Rgba8Srgb,
            },
            &levels,
        )
        .unwrap();
    let plain = MaterialDesc {
        lit: false,
        color: [0.5, 0.5, 0.5, 1.0],
        ..MaterialDesc::default()
    };
    b.set_material(MaterialId(1), &plain).unwrap();
    b.set_material(
        MaterialId(2),
        &MaterialDesc {
            detail: Some(DetailMap {
                texture: detail,
                tile: 1.0,
            }),
            ..plain
        },
    )
    .unwrap();
    let row = |b: &mut WgpuBackend, material| {
        b.begin_frame(&view()).unwrap();
        b.draw(&draw(vb, ib, material, Mat4::IDENTITY)).unwrap();
        b.end_frame().unwrap();
        let rgba = b.read_pixels().unwrap();
        let reds: Vec<u8> = (18..46).map(|x| pixel(&rgba, x, 32)[0]).collect();
        (*reds.iter().min().unwrap(), *reds.iter().max().unwrap())
    };
    let (lo, hi) = row(&mut b, 1);
    assert!(hi - lo <= 1, "flat without detail: {lo}..{hi}");
    let (lo, hi) = row(&mut b, 2);
    assert!(hi - lo > 40, "striped with detail: {lo}..{hi}");
}

#[test]
fn soft_edges_fade_where_the_surface_turns_away() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    let soft = MaterialDesc {
        lit: false,
        color: [1.0, 1.0, 1.0, 1.0],
        blend: BlendMode::Translucent,
        double_sided: true,
        soft_edge: true,
        ..MaterialDesc::default()
    };
    b.set_material(MaterialId(1), &soft).unwrap();
    let centre = |b: &mut WgpuBackend, world| {
        b.begin_frame(&view()).unwrap();
        b.draw(&draw(vb, ib, 1, world)).unwrap();
        b.end_frame().unwrap();
        pixel(&b.read_pixels().unwrap(), 32, 32)
    };
    // Face on: opaque white over the blue sky.
    assert_eq!(centre(&mut b, Mat4::IDENTITY), [255, 255, 255, 255]);
    // Turned 70° away: mostly sky.
    let turned = centre(&mut b, Mat4::from_rotation_y(70f32.to_radians()));
    assert!(turned[2] > 200 && turned[0] < 120, "{turned:?}");
}

#[test]
fn overlays_draw_over_the_finished_world() {
    let Some(mut backend) = backend() else { return };
    backend.begin_frame(&view()).unwrap();
    let mut called = 0;
    backend
        .end_frame_with(&mut |t| {
            called += 1;
            assert_eq!(t.size, (SIZE, SIZE));
            // A pass that keeps what the world drew.
            let mut pass =
                t.encoder
                    .begin_render_pass(&m2_render::gpu::wgpu::RenderPassDescriptor {
                        label: Some("overlay"),
                        color_attachments: &[Some(
                            m2_render::gpu::wgpu::RenderPassColorAttachment {
                                view: t.view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: m2_render::gpu::wgpu::Operations {
                                    load: m2_render::gpu::wgpu::LoadOp::Load,
                                    store: m2_render::gpu::wgpu::StoreOp::Store,
                                },
                            },
                        )],
                        ..Default::default()
                    });
            pass.set_scissor_rect(0, 0, SIZE / 2, SIZE);
        })
        .unwrap();
    assert_eq!(called, 1);
    // The world (all sky) is still there.
    let pixels = backend.read_pixels().unwrap();
    let sky = &pixels[..4];
    assert!(sky[2] > sky[0], "{sky:?}");
}

#[test]
fn objects_shadow_what_the_sun_lights_behind_them() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    b.set_material(MaterialId(1), &MaterialDesc::default())
        .unwrap();
    // A cut-out caster runs the shadow fragment stage.
    b.set_material(
        MaterialId(2),
        &MaterialDesc {
            blend: BlendMode::Masked { cutoff: 0.5 },
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    let mut v = View::perspective(
        Vec3::new(0.0, 6.0, -6.0),
        Vec3::new(0.0, -1.0, 1.0),
        60f32.to_radians(),
        1.0,
        0.1,
        100.0,
    );
    // Sunlight slanting down along +x: the slab 2 m up shades the ground
    // around x = 2, not around x = -2.
    v.lighting.sun_direction = Vec3::new(1.0, -1.0, 0.0);
    let up = Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
    let ground = Mat4::from_scale(Vec3::splat(10.0)) * up;
    let slab = Mat4::from_translation(Vec3::new(0.0, 2.0, 0.0)) * up;
    let at = |p: Vec3| {
        let c = (v.projection * v.view).project_point3(p);
        (
            ((c.x * 0.5 + 0.5) * SIZE as f32) as u32,
            ((0.5 - c.y * 0.5) * SIZE as f32) as u32,
        )
    };
    let frame = |b: &mut WgpuBackend, v: &View, slab_material| {
        b.begin_frame(v).unwrap();
        b.draw(&draw(vb, ib, 1, ground)).unwrap();
        b.draw(&draw(vb, ib, slab_material, slab)).unwrap();
        b.end_frame().unwrap();
        b.read_pixels().unwrap()
    };
    let (s, l) = (at(Vec3::new(2.0, 0.0, 0.0)), at(Vec3::new(-2.0, 0.0, 0.0)));
    for slab_material in [1, 2] {
        let rgba = frame(&mut b, &v, slab_material);
        let (shaded, lit) = (pixel(&rgba, s.0, s.1)[0], pixel(&rgba, l.0, l.1)[0]);
        assert!(
            shaded + 40 < lit,
            "material {slab_material}: shaded {shaded}, lit {lit}"
        );
    }
    // Without shadows both sides match.
    v.lighting.shadow_distance = 0.0;
    let rgba = frame(&mut b, &v, 1);
    let (s, l) = (pixel(&rgba, s.0, s.1)[0], pixel(&rgba, l.0, l.1)[0]);
    assert!(s.abs_diff(l) <= 2, "unshadowed {s}, {l}");
}

/// A stand-in that only casts (the game's material flag 0x0200) shades the
/// ground as a drawn one does, and is not in the picture itself.
#[test]
fn a_shadow_only_surface_casts_and_is_not_seen() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    let blend = BlendMode::Masked { cutoff: 0.5 };
    for (id, blend, shadow_only) in [
        (1, BlendMode::Opaque, false),
        (2, blend, false),
        (3, blend, true),
        (4, BlendMode::Opaque, true),
    ] {
        let desc = MaterialDesc {
            blend,
            shadow_only,
            double_sided: true,
            // The cards red over the white ground.
            color: if id == 1 {
                [1.0; 4]
            } else {
                [1.0, 0.0, 0.0, 1.0]
            },
            ..MaterialDesc::default()
        };
        b.set_material(MaterialId(id), &desc).unwrap();
    }
    let mut v = View::perspective(
        Vec3::new(0.0, 6.0, -6.0),
        Vec3::new(0.0, -1.0, 1.0),
        60f32.to_radians(),
        1.0,
        0.1,
        100.0,
    );
    v.lighting.sun_direction = Vec3::new(1.0, -1.0, 0.0);
    let up = Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
    let ground = Mat4::from_scale(Vec3::splat(10.0)) * up;
    let slab = Mat4::from_translation(Vec3::new(0.0, 2.0, 0.0)) * up;
    let at = |p: Vec3| {
        let c = (v.projection * v.view).project_point3(p);
        (
            ((c.x * 0.5 + 0.5) * SIZE as f32) as u32,
            ((0.5 - c.y * 0.5) * SIZE as f32) as u32,
        )
    };
    let mut frame = |slab_material: Option<u32>| {
        b.begin_frame(&v).unwrap();
        b.draw(&draw(vb, ib, 1, ground)).unwrap();
        if let Some(m) = slab_material {
            b.draw(&draw(vb, ib, m, slab)).unwrap();
        }
        b.end_frame().unwrap();
        b.read_pixels().unwrap()
    };
    let bare = frame(None);
    let shadow = at(Vec3::new(2.0, 0.0, 0.0));
    let card = at(Vec3::new(-0.5, 2.0, 0.0));
    let red = |rgba: &[u8], (x, y)| i32::from(pixel(rgba, x, y)[0]);
    let seen = frame(Some(2));
    assert_ne!(
        pixel(&seen, card.0, card.1),
        pixel(&bare, card.0, card.1),
        "a drawn card shows"
    );
    for m in [3, 4] {
        let only = frame(Some(m));
        assert!(
            red(&only, shadow) + 40 < red(&bare, shadow),
            "material {m} casts"
        );
        assert!(
            (red(&only, shadow) - red(&seen, shadow)).abs() <= 2,
            "material {m} casts as a drawn one"
        );
        assert_eq!(
            pixel(&only, card.0, card.1),
            pixel(&bare, card.0, card.1),
            "material {m} is not seen"
        );
    }
}

/// Draws out of view leave the depth, world and glow passes but not the
/// shadows': the picture is the same to the byte for fewer draws.
#[test]
fn draws_out_of_view_only_cast_and_the_picture_stays() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    b.set_material(MaterialId(1), &MaterialDesc::default())
        .unwrap();
    b.set_material(
        MaterialId(2),
        &MaterialDesc {
            blend: BlendMode::Additive,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    let mut v = View::perspective(
        Vec3::new(0.0, 6.0, -6.0),
        Vec3::new(0.0, -1.0, 1.0),
        60f32.to_radians(),
        1.0,
        0.1,
        100.0,
    );
    // Low sun along +x: a wall standing off to the left of the view
    // shades the ground in the middle of it.
    v.lighting.sun_direction = Vec3::new(1.0, -0.5, 0.0);
    let flat = Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
    let ground = Mat4::from_scale(Vec3::splat(10.0)) * flat;
    let wall = Mat4::from_translation(Vec3::new(-14.0, 6.0, 0.0))
        * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2)
        * Mat4::from_scale(Vec3::splat(2.0));
    let behind = Mat4::from_translation(Vec3::new(0.0, 6.0, -40.0));
    // On the view's edge: part of it shows.
    let edge = Mat4::from_translation(Vec3::new(-4.0, 1.0, 0.0));
    let mut frame = |cull: bool, with_wall: bool| {
        b.set_view_cull(cull);
        let _ = b.take_draw_work();
        b.begin_frame(&v).unwrap();
        for (material, at) in [(1, ground), (1, edge), (1, behind), (2, behind)] {
            b.draw(&draw(vb, ib, material, at)).unwrap();
        }
        if with_wall {
            b.draw(&draw(vb, ib, 1, wall)).unwrap();
        }
        b.end_frame().unwrap();
        (b.read_pixels().unwrap(), b.take_draw_work())
    };
    let (all, before) = frame(false, true);
    let (fewer, after) = frame(true, true);
    assert!(all == fewer, "the pictures differ");
    assert_ne!(all, frame(true, false).0, "the wall's shadow is in view");
    let draws = |w: &m2_render::gpu::work::DrawWork| w.passes.map(|p| p.draws);
    let ([s0, _, w0, _, g0], [s1, _, w1, _, g1]) = (draws(&before), draws(&after));
    assert_eq!((before.unseen, after.unseen), (0, 3));
    assert_eq!((w0, w1), (4, 2), "the ground and the edge one left");
    assert_eq!((g0, g1), (1, 0));
    assert_eq!(s0, s1, "every caster still casts");
}

#[test]
fn exposure_grade_and_bloom_finish_the_frame() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            lit: false,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    let mut v = view();
    v.lighting.sky_color = Vec3::splat(0.25);
    let mut frame = |v: &View| {
        b.begin_frame(v).unwrap();
        b.draw(&draw(vb, ib, 1, Mat4::IDENTITY)).unwrap();
        b.end_frame().unwrap();
        b.read_pixels().unwrap()
    };
    // Linear 0.25 is 137 in sRGB; twice the exposure is linear 0.5, 188.
    let plain = frame(&v);
    assert_eq!(pixel(&plain, 2, 2)[..3], [137, 137, 137]);
    v.lighting.exposure = 2.0;
    v.lighting.grade = Vec3::new(1.0, 0.5, 0.0);
    let graded = pixel(&frame(&v), 2, 2);
    // Within one step: the world target is half precision.
    for (got, want) in graded.iter().zip([188u8, 137, 0]) {
        assert!(got.abs_diff(want) <= 1, "{graded:?}");
    }
    // A white quad on black glows past its edges (the quad starts near
    // x = 14).
    v.lighting.sky_color = Vec3::ZERO;
    v.lighting.exposure = 1.0;
    v.lighting.grade = Vec3::ONE;
    assert_eq!(pixel(&frame(&v), 8, 32)[..3], [0, 0, 0]);
    v.lighting.bloom = 1.0;
    v.lighting.bloom_threshold = 0.5;
    let glow = frame(&v);
    assert!(pixel(&glow, 8, 32)[0] > 20, "{:?}", pixel(&glow, 8, 32));
    assert_eq!(pixel(&glow, 32, 32)[..3], [255, 255, 255]);
}

#[test]
fn the_game_tone_map_adapts_to_its_own_average() {
    let Some(mut b) = backend() else { return };
    let mut v = view();
    // A plain grey frame of display value 0.3 under the default record's
    // tone map.
    v.lighting.sky_color = Vec3::splat(0.3f32.powf(2.2));
    let tone = |average_power| ToneMap {
        target: 0.4,
        min: 0.01,
        max: 0.8,
        min_key: 2.5,
        max_key: 0.85,
        // None of the last frame kept: each frame adapts all the way.
        retention: 0.0,
        speed: 30.0,
        contrast_limit: 0.145,
        contrast: 1.95,
        log_average: false,
        average_power,
    };
    let mut grey = |v: &View| {
        // The first frame adapts; the second is drawn with it.
        for _ in 0..2 {
            b.begin_frame(v).unwrap();
            b.end_frame().unwrap();
        }
        pixel(&b.read_pixels().unwrap(), 2, 2)[0]
    };
    // The game's average (0.9 of the geometric mean, 0.1 of the 2.5-power
    // mean) is 0.3 here: adapted 0.3 * key 1.22, luminance 0.4 * 0.3 /
    // 0.367 compressed to 0.254, stretched about 0.145 by 1.95 to 0.358.
    v.lighting.tone_map = Some(tone(-1.0));
    let game = grey(&v);
    assert!(game.abs_diff(91) <= 2, "{game}");
    // The earlier average of luminance^0.4 (0.62 here) exposes it at
    // about 0.215.
    v.lighting.tone_map = Some(tone(1.0));
    let earlier = grey(&v);
    assert!(earlier.abs_diff(55) <= 2, "{earlier}");
}

#[test]
fn hazy_skies_pale_towards_the_horizon() {
    let Some(mut b) = backend() else { return };
    let mut v = View::perspective(
        Vec3::ZERO,
        Vec3::new(0.0, 1.0, 1.0),
        90f32.to_radians(),
        1.0,
        0.1,
        100.0,
    );
    // The outdoor atmosphere's multipliers on standard air.
    v.lighting.sun_direction = Vec3::new(0.0, -0.5, 1.0);
    v.lighting.haze = Haze {
        rayleigh: Vec3::new(6.95e-6, 1.18e-5, 2.44e-5),
        mie: Vec3::new(5.75e-5, 7.39e-5, 1.045e-4),
        g: 0.805,
        inscattering: 15.0,
        ..Haze::default()
    };
    b.begin_frame(&v).unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    // Top row looks straight up, the bottom row along the horizon.
    let (up, horizon) = (pixel(&rgba, 32, 1), pixel(&rgba, 32, SIZE - 2));
    eprintln!("up {up:?}, horizon {horizon:?}");
    assert!(up[2] > up[0], "blue overhead: {up:?}");
    let sum = |p: [u8; 4]| p[..3].iter().map(|&c| u32::from(c)).sum::<u32>();
    assert!(sum(horizon) > sum(up), "{horizon:?} vs {up:?}");
    // Dense noise over most of the sky clouds it over, whiter overhead.
    let noise = b
        .create_texture(
            &TextureDesc {
                width: 4,
                height: 4,
                format: TextureFormat::Rgba8Unorm,
            },
            &[&[255; 64]],
        )
        .unwrap();
    v.lighting.clouds = Clouds {
        noise: Some(noise),
        coverage: 0.8,
        ..Clouds::default()
    };
    b.begin_frame(&v).unwrap();
    b.end_frame().unwrap();
    let cloudy = pixel(&b.read_pixels().unwrap(), 32, 1);
    eprintln!("cloudy {cloudy:?}");
    assert!(
        sum(cloudy) > sum(up) + 60
            && i32::from(cloudy[2]) - i32::from(cloudy[0]) < i32::from(up[2] - up[0]),
        "{cloudy:?} vs {up:?}"
    );
}

#[test]
fn shallow_water_shows_the_bed_beneath() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            color: [1.0, 0.0, 0.0, 1.0],
            lit: false,
            double_sided: true,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    b.set_material(
        MaterialId(2),
        &MaterialDesc {
            color: [0.05, 0.22, 0.30, 0.85],
            blend: BlendMode::Translucent,
            double_sided: true,
            water: true,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    let v = View::perspective(
        Vec3::new(0.0, 10.0, 0.0),
        Vec3::new(0.0, -1.0, 0.001),
        90f32.to_radians(),
        1.0,
        0.1,
        100.0,
    );
    let up = Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
    let at = |p: Vec3| {
        let c = (v.projection * v.view).project_point3(p);
        (
            ((c.x * 0.5 + 0.5) * SIZE as f32) as u32,
            ((0.5 - c.y * 0.5) * SIZE as f32) as u32,
        )
    };
    // Deeper than the shore's foam.
    let (shallow, deep) = (Vec3::new(4.0, -3.5, 0.0), Vec3::new(-4.0, -30.0, 0.0));
    b.begin_frame(&v).unwrap();
    b.draw(&draw(
        vb,
        ib,
        1,
        Mat4::from_translation(shallow) * Mat4::from_scale(Vec3::splat(3.0)) * up,
    ))
    .unwrap();
    b.draw(&draw(
        vb,
        ib,
        1,
        Mat4::from_translation(deep) * Mat4::from_scale(Vec3::splat(20.0)) * up,
    ))
    .unwrap();
    b.draw(&draw(vb, ib, 2, Mat4::from_scale(Vec3::splat(50.0)) * up))
        .unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    let (s, d) = (at(Vec3::new(4.0, 0.0, 0.0)), at(Vec3::new(-4.0, 0.0, 0.0)));
    let (s, d) = (pixel(&rgba, s.0, s.1), pixel(&rgba, d.0, d.1));
    eprintln!("shallow {s:?}, deep {d:?}");
    assert!(s[0] > s[1] && s[0] > d[0] + 40, "shallow {s:?}, deep {d:?}");
}

/// What the sea looks like over a dark bed `down` metres under it, seen
/// from `eye` looking at the spot below the origin; and the bed alone.
fn sea_over_a_bed(b: &mut WgpuBackend, eye: Vec3, down: f32) -> ([u8; 4], [u8; 4]) {
    let (vb, ib) = quad(b);
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            color: [0.2, 0.02, 0.02, 1.0],
            lit: false,
            double_sided: true,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    // No foam map: foam all over, as strong as it gets.
    b.set_material(
        MaterialId(2),
        &MaterialDesc {
            color: [0.05, 0.20, 0.30, 1.0],
            blend: BlendMode::Translucent,
            double_sided: true,
            water: true,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    let v = View::perspective(
        eye,
        (Vec3::Z * 1e-3 - eye).normalize(),
        0.5,
        1.0,
        0.1,
        500.0,
    );
    let up = Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
    let mut shoot = |sea: bool| {
        b.begin_frame(&v).unwrap();
        b.draw(&draw(
            vb,
            ib,
            1,
            Mat4::from_translation(Vec3::NEG_Y * down) * Mat4::from_scale(Vec3::splat(200.0)) * up,
        ))
        .unwrap();
        if sea {
            b.draw(&draw(vb, ib, 2, Mat4::from_scale(Vec3::splat(200.0)) * up))
                .unwrap();
        }
        b.end_frame().unwrap();
        pixel(&b.read_pixels().unwrap(), SIZE / 2, SIZE / 2)
    };
    (shoot(true), shoot(false))
}

fn apart(a: [u8; 4], b: [u8; 4]) -> i32 {
    (0..3)
        .map(|i| (i32::from(a[i]) - i32::from(b[i])).abs())
        .max()
        .unwrap()
}

/// Where a swim's camera looks from: 3 m up, 30 m off.
const LOW: Vec3 = Vec3::new(0.0, 3.0, -30.0);

/// #1517: a swimmer's body, a rock just under the surface, seen along the
/// water: 40 cm down it is seen through the sea's colour, not white with
/// the shore's foam.
#[test]
fn what_lies_under_the_sea_is_not_white_with_foam() {
    let Some(mut b) = backend() else { return };
    let (sea, bed) = sea_over_a_bed(&mut b, LOW, 0.4);
    eprintln!("40 cm down {sea:?}, bare {bed:?}");
    assert!(apart(sea, bed) < 130, "{sea:?} over {bed:?}");
}

/// #1518: looked at along the surface, the water looked through is what
/// counts: a bed 2 m down and one 5 m down look much alike, where foam by
/// the depth straight down drew the edge of a shelf across the sea.
#[test]
fn a_shelf_under_the_sea_draws_no_line_across_it_at_a_low_angle() {
    let Some(mut b) = backend() else { return };
    let (shelf, _) = sea_over_a_bed(&mut b, LOW, 2.0);
    let (deep, _) = sea_over_a_bed(&mut b, LOW, 5.0);
    eprintln!("2 m down {shelf:?}, 5 m down {deep:?}");
    assert!(apart(shelf, deep) < 20, "{shelf:?} beside {deep:?}");
}

// The overlay draws in gamma: its view is the frame's non-sRGB twin, so a
// grey of 0.5 lands as 128, not as the 188 an sRGB view would store, and
// see-through overlay colours blend in gamma as the game's interface does.
#[test]
fn overlays_draw_in_gamma() {
    use m2_render::gpu::wgpu;
    let Some(mut backend) = backend() else { return };
    backend.begin_frame(&view()).unwrap();
    backend
        .end_frame_with(&mut |t| {
            assert!(!t.format.is_srgb(), "{:?}", t.format);
            let _pass = t.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("overlay"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: t.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.5,
                            g: 0.5,
                            b: 0.5,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        })
        .unwrap();
    let pixels = backend.read_pixels().unwrap();
    let p = pixel(&pixels, SIZE / 2, SIZE / 2);
    assert!((i32::from(p[0]) - 128).abs() <= 1, "{p:?}");
}

#[test]
fn a_draws_opacity_in_place_of_its_materials_hides_a_cut_out_quad() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    let white = vec![255u8; 64 * 4];
    let tex = b
        .create_texture(
            &TextureDesc {
                width: 8,
                height: 8,
                format: TextureFormat::Rgba8Srgb,
            },
            &[&white],
        )
        .unwrap();
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            texture: Some(tex),
            lit: false,
            blend: m2_render::BlendMode::Masked { cutoff: 0.5 },
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    // As it is: drawn.
    b.begin_frame(&view()).unwrap();
    b.draw(&draw(vb, ib, 1, Mat4::IDENTITY)).unwrap();
    b.end_frame().unwrap();
    assert_eq!(
        pixel(&b.read_pixels().unwrap(), 32, 32),
        [255, 255, 255, 255]
    );
    // At no opacity (a burnt leaf's last frame): cut out, the sky shows.
    b.begin_frame(&view()).unwrap();
    b.draw(&DrawCall {
        surface: m2_render::SurfaceOverride {
            opacity: Some(0.0),
            ..m2_render::SurfaceOverride::NONE
        },
        ..draw(vb, ib, 1, Mat4::IDENTITY)
    })
    .unwrap();
    b.end_frame().unwrap();
    assert_eq!(pixel(&b.read_pixels().unwrap(), 32, 32), [0, 0, 255, 255]);
}

#[test]
fn a_draws_texture_transform_moves_its_coordinates() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    let quadrant = |x: u32, y: u32| match (x < 4, y < 4) {
        (true, true) => [255, 0, 0, 255],
        (false, true) => [0, 255, 0, 255],
        (true, false) => [255, 255, 255, 255],
        (false, false) => [0, 0, 0, 255],
    };
    let texels: Vec<u8> = (0..64).flat_map(|i| quadrant(i % 8, i / 8)).collect();
    let tex = b
        .create_texture(
            &TextureDesc {
                width: 8,
                height: 8,
                format: TextureFormat::Rgba8Srgb,
            },
            &[&texels],
        )
        .unwrap();
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            texture: Some(tex),
            lit: false,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    // u' = u - 0.5: as scrolling half way, the quadrants swap sides.
    b.begin_frame(&view()).unwrap();
    b.draw(&DrawCall {
        surface: m2_render::SurfaceOverride {
            uv: Some([[1.0, 0.0, -0.5], [0.0, 1.0, 0.0]]),
            ..m2_render::SurfaceOverride::NONE
        },
        ..draw(vb, ib, 1, Mat4::IDENTITY)
    })
    .unwrap();
    b.end_frame().unwrap();
    let rgba = b.read_pixels().unwrap();
    assert_eq!(pixel(&rgba, 40, 24), [0, 255, 0, 255], "moved u 0, top");
    assert_eq!(pixel(&rgba, 24, 24), [255, 0, 0, 255], "moved u 1, top");
}

/// The game's tone map, as the islands' default record has it.
fn game_tone() -> ToneMap {
    ToneMap {
        target: 0.4,
        min: 0.01,
        max: 0.8,
        min_key: 2.5,
        max_key: 0.85,
        retention: 0.0,
        speed: 30.0,
        contrast_limit: 0.145,
        contrast: 1.95,
        log_average: false,
        average_power: -1.0,
    }
}

/// How many pixels of the middle row are neither near the darkest nor
/// near the brightest: the width of the white quad's blurred edge.
fn soft_edge(b: &mut WgpuBackend, last: &View, now: &View, motion_blur: f32, moved: bool) -> usize {
    let (vb, ib) = quad(b);
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            color: [1.0, 1.0, 1.0, 1.0],
            lit: false,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    // The quad's right half covers the left of the screen at 10 m.
    let world =
        Mat4::from_translation(Vec3::new(5.0, 0.0, 10.0)) * Mat4::from_scale(Vec3::splat(5.0));
    let mut row = Vec::new();
    for v in [last, now, last, now] {
        let mut v = *v;
        v.lighting.tone_map = Some(game_tone());
        v.lighting.sky_color = Vec3::ZERO;
        v.lighting.motion_blur = motion_blur;
        b.begin_frame(&v).unwrap();
        // Behind it the sky, which has nothing to show a blur by.
        let call = DrawCall {
            moved,
            ..draw(vb, ib, 1, world)
        };
        b.draw(&call).unwrap();
        b.end_frame().unwrap();
        let rgba = b.read_pixels().unwrap();
        row = (0..SIZE).map(|x| pixel(&rgba, x, SIZE / 2)[0]).collect();
    }
    let (lo, hi) = (*row.iter().min().unwrap(), *row.iter().max().unwrap());
    let span = hi.saturating_sub(lo);
    row.iter()
        .filter(|&&c| c > lo + span / 10 && c < hi - span / 10)
        .count()
}

/// The game's motion blur (its composite's four taps along each pixel's
/// move since the last frame): a turning camera softens the quad's edge,
/// a still one or no blur leaves it sharp.
#[test]
fn a_turning_camera_blurs_the_frame() {
    let Some(mut b) = backend() else { return };
    let look = |x: f32| {
        View::perspective(
            Vec3::ZERO,
            Vec3::new(x, 0.0, 1.0).normalize(),
            60f32.to_radians(),
            1.0,
            0.1,
            100.0,
        )
    };
    let still = soft_edge(&mut b, &look(0.0), &look(0.0), 0.25, false);
    let off = soft_edge(&mut b, &look(0.0), &look(0.3), 0.0, false);
    let turning = soft_edge(&mut b, &look(0.0), &look(0.3), 2.5, false);
    let mover = soft_edge(&mut b, &look(0.0), &look(0.3), 2.5, true);
    eprintln!(
        "soft edge pixels: still {still}, turning unblurred {off}, turning blurred {turning}, a mover {mover}"
    );
    assert!(still <= 2 && off <= 2, "{still} {off}");
    assert!(turning >= still + 3, "{turning}");
    // Playtest 2026-12-16: the car she drove smeared at any steering. What
    // moved keeps its own pixels; only the sky's beside it still blur.
    assert!(mover < turning, "{mover} of {turning}");
}

/// A model part faded in blurs with the camera as a whole one does, and
/// one that moved keeps its own pixels while it fades in.
#[test]
fn a_fading_solid_blurs_as_a_whole_one() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    fading_materials(&mut b);
    let look = |x: f32| {
        let to = Vec3::new(x, 0.0, 1.0).normalize();
        let mut v = View::perspective(Vec3::ZERO, to, 60f32.to_radians(), 1.0, 0.1, 100.0);
        v.lighting.tone_map = Some(game_tone());
        v.lighting.motion_blur = 2.5;
        v
    };
    // A wall that moved or not, all over the view, and striped by a cut-out
    // before it that fades in and moved or not.
    let place = |z: f32, s: f32| {
        Mat4::from_translation(Vec3::new(0.0, 0.0, z)) * Mat4::from_scale(Vec3::splat(s))
    };
    let mut edge = |wall_moved: bool, moved: bool| {
        let mut row = Vec::new();
        for v in [look(0.0), look(0.3), look(0.0), look(0.3)] {
            b.begin_frame(&v).unwrap();
            let wall = DrawCall {
                moved: wall_moved,
                ..draw(vb, ib, 3, place(20.0, 40.0))
            };
            let before = DrawCall {
                moved,
                ..faded(draw(vb, ib, 1, place(10.0, 3.0)), 0.9)
            };
            b.draw(&wall).unwrap();
            b.draw(&before).unwrap();
            b.end_frame().unwrap();
            let rgba = b.read_pixels().unwrap();
            row = (0..SIZE).map(|x| pixel(&rgba, x, SIZE / 2)[1]).collect();
        }
        let (lo, hi) = (*row.iter().min().unwrap(), *row.iter().max().unwrap());
        let span = hi - lo;
        assert!(span > 60, "{row:?}");
        let soft = |c: &&u8| **c > lo + span / 10 && **c < hi - span / 10;
        row.iter().filter(soft).count()
    };
    let (sharp, blurred) = (edge(true, true), edge(false, false));
    // Each one's own flag tells, whatever the wall's behind it.
    let (still_model, moved_model) = (edge(true, false), edge(false, true));
    eprintln!("soft: {sharp}, {still_model}, {moved_model}, {blurred}");
    assert!(sharp < still_model && moved_model < blurred);
}

/// The window draws more often than it steps. A frame that draws the last
/// step again, seen the same way, is the same picture: its blur too.
#[test]
fn a_repeated_frame_keeps_the_blur() {
    let Some(mut gpu) = backend() else {
        return;
    };
    let b = &mut *gpu;
    let (vb, ib) = quad(b);
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            color: [1.0, 1.0, 1.0, 1.0],
            lit: false,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    // The quad's right half covers the left of the screen at 10 m.
    let world =
        Mat4::from_translation(Vec3::new(5.0, 0.0, 10.0)) * Mat4::from_scale(Vec3::splat(5.0));
    let frame = |b: &mut WgpuBackend, yaw: f32, repeated: bool| -> Vec<u8> {
        let mut v = View::perspective(
            Vec3::ZERO,
            Vec3::new(yaw, 0.0, 1.0).normalize(),
            60f32.to_radians(),
            1.0,
            0.1,
            100.0,
        );
        v.lighting.tone_map = Some(game_tone());
        v.lighting.sky_color = Vec3::ZERO;
        v.lighting.motion_blur = 2.5;
        b.set_repeated_frame(repeated);
        b.begin_frame(&v).unwrap();
        b.draw(&draw(vb, ib, 1, world)).unwrap();
        b.end_frame().unwrap();
        let rgba = b.read_pixels().unwrap();
        (0..SIZE).map(|x| pixel(&rgba, x, SIZE / 2)[0]).collect()
    };
    let soft = |row: &[u8]| {
        let lo = i32::from(*row.iter().min().unwrap()) + 25;
        let hi = i32::from(*row.iter().max().unwrap()) - 25;
        row.iter()
            .filter(|&&p| i32::from(p) > lo && i32::from(p) < hi)
            .count()
    };
    frame(b, 0.0, false);
    let turned = soft(&frame(b, 0.3, false));
    let again = soft(&frame(b, 0.3, true));
    // A step on with the camera still: nothing blurs.
    let still = soft(&frame(b, 0.3, false));
    eprintln!("soft edge pixels: turned {turned}, drawn again {again}, then still {still}");
    assert!(turned >= still + 3, "{turned} {still}");
    assert_eq!(again, turned);
    // The play test's switch turns the blur alone off.
    b.set_motion_blur(false);
    let off = soft(&frame(b, 0.6, false));
    b.set_motion_blur(true);
    let on = soft(&frame(b, 0.3, false));
    assert!(off <= still + 2 && on >= still + 3, "off {off}, on {on}");
}

/// What else is in a frame of [`depth_scene`]: below the middle, but for
/// `Fading`, which is the measured surfaces themselves part faded in.
#[derive(Clone, Copy, Debug)]
enum Besides {
    Nothing,
    Glow,
    Water,
    Fading,
}

/// Draws `solids` and what else is `besides` them as `v` sees it, every view
/// of `views` in turn, and gives the last one's rows, green alone.
fn depth_scene(
    b: &mut WgpuBackend,
    views: &[View],
    solids: &[DrawCall],
    besides: Besides,
) -> Vec<Vec<u8>> {
    let (vb, ib) = quad(b);
    let see_through = |blend, water| MaterialDesc {
        color: [0.1, 0.2, 0.3, 0.5],
        blend,
        water,
        lit: false,
        fog: false,
        ..MaterialDesc::default()
    };
    b.set_material(MaterialId(5), &see_through(BlendMode::Additive, false))
        .unwrap();
    b.set_material(MaterialId(7), &see_through(BlendMode::Translucent, true))
        .unwrap();
    for v in views {
        let below =
            v.view.inverse() * Mat4::from_translation(Vec3::new(0.0, -2.0, -5.0)) * facing();
        b.begin_frame(v).unwrap();
        for s in solids {
            b.draw(&match besides {
                Besides::Fading => faded(*s, 0.9),
                _ => *s,
            })
            .unwrap();
        }
        match besides {
            Besides::Glow => b.draw(&draw(vb, ib, 5, below)).unwrap(),
            Besides::Water => b.draw(&draw(vb, ib, 7, below)).unwrap(),
            Besides::Nothing | Besides::Fading => {}
        }
        b.end_frame().unwrap();
    }
    let rgba = b.read_pixels().unwrap();
    (0..SIZE)
        .map(|y| (0..SIZE).map(|x| pixel(&rgba, x, y)[1]).collect())
        .collect()
}

/// The unit quad turned to a camera looking down its own -z, 0.8 each way.
fn facing() -> Mat4 {
    Mat4::from_rotation_y(std::f32::consts::PI) * Mat4::from_scale(Vec3::splat(0.8))
}

/// The anti-aliasing, the depth of field and the motion blur tell near from
/// far: they read the depth the world was drawn with, whatever is drawn
/// between the two. (The glow pass once threw it away: everything was at the
/// far plane to them, glows in the frame or not.)
#[test]
fn the_finishing_pass_reads_the_frames_depth() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    fading_materials(&mut b);
    let look = |x: f32, focus: f32, motion_blur: f32| {
        let eye = Vec3::new(x, 0.0, 0.0);
        let mut v = View::perspective(eye, Vec3::Z, 60f32.to_radians(), 1.0, 0.1, 2400.0);
        v.lighting.tone_map = Some(game_tone());
        v.lighting.focus[4] = focus;
        v.lighting.motion_blur = motion_blur;
        v
    };
    // White beside red `z` metres off, in one plane: no depth edge, so no
    // anti-aliasing there.
    let halves = |z: f32| {
        [(1, 1.0), (3, -1.0)].map(|(material, side)| {
            let at = Mat4::from_translation(Vec3::new(side * z, 0.0, z));
            draw(vb, ib, material, at * Mat4::from_scale(Vec3::splat(z)))
        })
    };
    // How many pixels across the halves' edge are neither's.
    let soft = |row: &[u8]| {
        let (lo, hi) = (*row.iter().min().unwrap(), *row.iter().max().unwrap());
        let tenth = (hi - lo) / 10;
        assert!(hi - lo > 50, "{row:?}");
        (row.iter())
            .filter(|&&c| c > lo + tenth && c < hi - tenth)
            .count()
    };
    let mut below = Vec::new();
    for besides in [
        Besides::Nothing,
        Besides::Glow,
        Besides::Water,
        Besides::Fading,
    ] {
        // A slanted white edge 3 m off, before the sky.
        let slant = Mat4::from_translation(Vec3::Z * 3.0) * Mat4::from_rotation_z(0.3);
        let slanted = [draw(vb, ib, 1, slant)];
        let mut plain = look(0.0, 0.0, 0.0);
        plain.lighting.tone_map = None;
        let mut smoothed = |on: bool| {
            b.set_antialias(on);
            depth_scene(&mut b, &[plain], &slanted, besides)
        };
        let (with, without) = (smoothed(true), smoothed(false));
        // Above the middle: the water below it moves with the clock.
        let above = |rows: &[Vec<u8>]| rows[..SIZE as usize / 2].concat();
        let changed = (above(&with).iter().zip(above(&without)))
            .filter(|(a, b)| **a != *b)
            .count();
        below.push(with[54][SIZE as usize / 2]);

        b.set_antialias(true);
        let mut shown = |views: &[View], z| {
            depth_scene(&mut b, views, &halves(z), besides).swap_remove(SIZE as usize / 4)
        };
        // The game's focus is sharp to 100 m, then soft by 300: the most a
        // pixel across the edge changes with it on.
        let focus = [10.0, 400.0].map(|z| {
            let [off, on] = [0.0, 0.3].map(|amount| shown(&[look(0.0, amount, 0.0)], z));
            let apart = off.iter().zip(on).map(|(a, b)| a.abs_diff(b));
            apart.max().unwrap()
        });
        // 1.5 m sideways since the last frame.
        let blur = |scale| [look(0.0, 0.0, scale), look(1.5, 0.0, scale)];
        let sideways = [0.0, 2.5].map(|scale| [10.0, 400.0].map(|z| soft(&shown(&blur(scale), z))));
        eprintln!(
            "{besides:?}: {changed} pixels anti-aliased; at 10 and 400 m the focus \
             changes {focus:?}; soft pixels moving without and with blur {sideways:?}"
        );
        assert!(changed > 10, "{besides:?}: {changed} pixels anti-aliased");
        let [near, far] = focus;
        assert!(near <= 4, "{besides:?}: 10 m off is in focus: {near}");
        assert!(far >= 20, "{besides:?}: 400 m off is not: {far}");
        let [[near, far], [near_blur, far_blur]] = sideways;
        assert!(near_blur >= near + 4, "{besides:?}: what is near slid by");
        assert!(far_blur <= far + 1, "{besides:?}: what is far stood still");
    }
    let [nothing, glow, water, _] = below[..] else {
        unreachable!()
    };
    assert!(glow != nothing && water != nothing, "drawn: {below:?}");
}

/// The post pass's GPU time at 2560 x 1440 with the game's tone map, its
/// motion blur off and on (`cargo test -p m2-render --features wgpu
/// --release --test gpu -- --ignored post_cost --nocapture`).
#[test]
#[ignore = "a timing, run by hand"]
fn post_cost_at_1440p() {
    let _turn = GPU
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Ok(mut b) = WgpuBackend::headless(2560, 1440) else {
        eprintln!("no GPU");
        return;
    };
    eprintln!("adapter: {:?}", b.adapter_summary());
    for blur in [0.0, 0.25, 0.0, 0.25] {
        let mut ms = Vec::new();
        for i in 0..240 {
            let x = (i as f32 * 0.01).sin() * 0.2;
            let mut v = View::perspective(
                Vec3::ZERO,
                Vec3::new(x, 0.0, 1.0).normalize(),
                60f32.to_radians(),
                16.0 / 9.0,
                0.1,
                100.0,
            );
            v.lighting.tone_map = Some(game_tone());
            v.lighting.motion_blur = blur;
            b.begin_frame(&v).unwrap();
            b.end_frame().unwrap();
            if i == 40 {
                let _ = b.take_gpu_times();
            }
        }
        b.read_pixels().unwrap();
        if let Some(t) = b.take_gpu_times() {
            ms.push(t.stages[4] / f64::from(t.frames.max(1)));
            eprintln!(
                "motion blur {blur}: post {:.3} ms a frame over {} frames",
                ms[0], t.frames
            );
        } else {
            eprintln!("no GPU timestamps");
        }
    }
}

/// A frame may still be on its way to the GPU (finished on a thread of its
/// own) while the next is being made ready: a mesh freed then, and its
/// place taken by another, must not change what that frame draws.
#[test]
fn a_mesh_replaced_after_end_frame_leaves_that_frame_as_drawn() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            lit: false,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    for _ in 0..20 {
        b.begin_frame(&view()).unwrap();
        b.draw(&draw(vb, ib, 1, Mat4::IDENTITY)).unwrap();
        b.end_frame().unwrap();
    }
    let before = b.read_pixels().unwrap();
    assert_ne!(pixel(&before, 32, 32), [0, 0, 255, 255], "the quad");
    b.begin_frame(&view()).unwrap();
    b.draw(&draw(vb, ib, 1, Mat4::IDENTITY)).unwrap();
    b.end_frame().unwrap();
    // Its corners all moved to one point: a write that must wait for the
    // frame on its way.
    b.write_vertex_buffer(vb, 0, &[0; 128]).unwrap();
    assert_eq!(b.read_pixels().unwrap(), before);
    b.destroy_vertex_buffer(vb).unwrap();
    b.destroy_index_buffer(ib).unwrap();
}

/// What a white wall shows lit by `lights` alone.
fn lamp_lit(b: &mut WgpuBackend, lights: &[PointLight]) -> [u8; 4] {
    let (vb, ib) = quad(b);
    b.set_material(MaterialId(1), &MaterialDesc::default())
        .unwrap();
    let mut v = view();
    v.lighting.sun_color = Vec3::ZERO;
    v.lighting.ambient_cube = [Vec3::ZERO; 6];
    v.lighting.rim_color = Vec3::ZERO;
    v.lighting.gamma_light = true;
    v.lighting.point_lights[..lights.len()].copy_from_slice(lights);
    b.begin_frame(&v).unwrap();
    b.draw(&draw(vb, ib, 1, Mat4::IDENTITY)).unwrap();
    b.end_frame().unwrap();
    pixel(&b.read_pixels().unwrap(), 32, 32)
}

/// A lamp's colour is summed as the display value it is stored as, falls
/// from its inner reach to its outer, and the first eight that reach a
/// point light it, however many the frame holds before and after them.
#[test]
fn lamps_light_a_wall_by_their_reach_and_eight_at_most() {
    let Some(mut b) = backend() else { return };
    let lamp = |away: f32, color: f32| PointLight {
        position: Vec3::new(0.0, 0.0, -away),
        color: Vec3::splat(color),
        inner: 2.0,
        outer: 4.0,
    };
    let near = |got: [u8; 4], want: f32| {
        let off = (f32::from(got[0]) - want * 255.0).abs();
        assert!(off < 4.0, "{got:?}, not {want}");
    };
    near(lamp_lit(&mut b, &[]), 0.0);
    near(lamp_lit(&mut b, &[lamp(1.0, 0.5)]), 0.5);
    // Half-way from one reach to the other.
    near(lamp_lit(&mut b, &[lamp(3.0, 0.5)]), 0.25);
    near(lamp_lit(&mut b, &[lamp(4.5, 0.5)]), 0.0);
    let mut many = vec![lamp(9.0, 1.0); 20];
    many.extend([lamp(1.0, 0.05); 12]);
    near(lamp_lit(&mut b, &many), 0.4);
}

/// That `got` (display values) is `want`, within what bytes and the two
/// display curves leave.
fn near(got: [f32; 3], want: Vec3, what: &str) {
    for (g, w) in got.iter().zip(want.to_array()) {
        assert!((g - w).abs() < 0.02, "{what}: {got:?}, not {want}");
    }
}

/// A white wall square to a sun of display colour `sun`, seen through the
/// game's haze from 3 m: what it shows, as display values. The camera looks
/// along +z, the way the light goes.
fn seen_through_haze(b: &mut WgpuBackend, sun: Vec3, ambient: f32, haze: Haze) -> [f32; 3] {
    let (vb, ib) = quad(b);
    b.set_material(MaterialId(1), &MaterialDesc::default())
        .unwrap();
    let mut v = view();
    v.lighting.gamma_light = true;
    v.lighting.sun_color = sun.powf(2.2);
    v.lighting.sun_direction = Vec3::Z;
    v.lighting.ambient_cube = [Vec3::splat(ambient).powf(2.2); 6];
    v.lighting.rim_color = Vec3::ZERO;
    v.lighting.haze = haze;
    b.begin_frame(&v).unwrap();
    b.draw(&draw(vb, ib, 1, Mat4::IDENTITY)).unwrap();
    b.end_frame().unwrap();
    middle(b)
}

/// The middle of the frame, as display values.
fn middle(b: &mut WgpuBackend) -> [f32; 3] {
    let p = pixel(&b.read_pixels().unwrap(), 32, 32);
    [p[0], p[1], p[2]].map(|c| f32::from(c) / 255.0)
}

/// The game's haze so thin that it takes nothing near by, and scatters
/// nothing in.
fn clear_air() -> Haze {
    Haze {
        rayleigh: Vec3::splat(1e-9),
        extinction: 1.0,
        inscattering: 0.0,
        layers: Some([1.0, 1e-9, 0.0, 0.0]),
        ..Haze::default()
    }
}

/// As the 360's vertex and pixel shaders have it: what the air keeps of a
/// surface's light is multiplied by the sun's own colour, each channel by
/// its own extinction, and the sun is not held to white on the surface.
#[test]
fn the_air_multiplies_what_it_keeps_by_the_suns_colour_per_channel() {
    let Some(mut b) = backend() else { return };
    // Thin air, nothing scattered in: ambient light once by the sun's
    // colour, sunlight twice.
    let clear = clear_air();
    let sun = Vec3::new(0.8, 0.6, 0.4);
    let lit = seen_through_haze(&mut b, sun, 0.3, clear);
    near(lit, sun * (sun + Vec3::splat(0.3)), "sun and ambient");
    // Thick air under a white sun: each channel by its own loss,
    // reckoned at the vertices (the corners, 11^0.5 m off) as the game does.
    let thick = Vec3::new(0.1, 0.2, 0.4);
    let far = seen_through_haze(
        &mut b,
        Vec3::ONE,
        0.0,
        Haze {
            rayleigh: thick,
            ..clear
        },
    );
    near(far, (thick * -11f32.sqrt()).exp(), "each channel's own");
    // A sun over white: 1.2 x 1.2 x 0.6 of it.
    let bright = seen_through_haze(
        &mut b,
        Vec3::splat(1.2),
        0.0,
        Haze {
            extinction: 0.6,
            ..clear
        },
    );
    near(bright, Vec3::splat(0.864), "over white");
}

/// The sky is what the air scatters in and no more (the 360's `PgSkyFP`):
/// with none scattered in it is black, however bright the sun.
#[test]
fn the_sky_shows_only_what_the_air_scatters_in() {
    let Some(mut b) = backend() else { return };
    let mut v = view();
    v.lighting.gamma_light = true;
    v.lighting.sun_color = Vec3::ONE;
    let mut sky = |inscattering: f32| {
        v.lighting.haze = Haze {
            rayleigh: Vec3::splat(1e-6),
            extinction: 1.0,
            inscattering,
            layers: Some([1.0, 1e-3, 0.0, 0.0]),
            ..Haze::default()
        };
        b.begin_frame(&v).unwrap();
        b.end_frame().unwrap();
        pixel(&b.read_pixels().unwrap(), 32, 20)
    };
    assert_eq!(sky(0.0)[..3], [0; 3]);
    assert!(sky(2000.0)[0] > 20);
}

/// The sea as the 360's `PgWaterFP` has it: its body takes the sun's own
/// colour and the ambient light, and all of it the sun's colour again with
/// what the air keeps (`PgWaterVP`).
#[test]
fn the_sea_takes_the_suns_colour_as_the_land_does() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            blend: BlendMode::Translucent,
            double_sided: true,
            water: true,
            water_waves: 0.0,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    let mut v = View::perspective(
        Vec3::new(0.0, 10.0, 0.0),
        Vec3::new(0.0, -1.0, 0.001),
        0.5,
        1.0,
        0.1,
        100.0,
    );
    let sun = Vec3::new(0.8, 0.6, 0.4);
    v.lighting.gamma_light = true;
    v.lighting.sun_color = sun.powf(2.2);
    v.lighting.sun_direction = Vec3::NEG_Y;
    v.lighting.ambient_cube = [Vec3::splat(0.3).powf(2.2); 6];
    v.lighting.water_ramp = Some([m2_math::glam::Vec4::ONE; 4]);
    v.lighting.haze = clear_air();
    b.begin_frame(&v).unwrap();
    b.draw(&draw(
        vb,
        ib,
        1,
        Mat4::from_scale(Vec3::splat(20.0)) * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2),
    ))
    .unwrap();
    b.end_frame().unwrap();
    near(middle(&mut b), sun * (sun + Vec3::splat(0.3)), "sea");
}

/// A refracting surface shows the scene behind it, which has the air on it
/// already: no air again, and no sun's colour (the 360's
/// `PgDiffRefractNormFP`).
#[test]
fn a_refracting_surface_shows_the_scene_as_bright_as_it_is() {
    let Some(mut b) = backend() else { return };
    let (vb, ib) = quad(&mut b);
    b.set_material(
        MaterialId(1),
        &MaterialDesc {
            color: [0.5, 0.5, 0.5, 1.0],
            lit: false,
            fog: false,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    b.set_material(
        MaterialId(2),
        &MaterialDesc {
            blend: BlendMode::Translucent,
            emissive: Some(Emissive {
                color: [1.0; 3],
                map: None,
            }),
            refraction: 1e-4,
            ..MaterialDesc::default()
        },
    )
    .unwrap();
    let mut v = view();
    v.lighting.gamma_light = true;
    v.lighting.sun_color = Vec3::splat(0.5).powf(2.2);
    v.lighting.haze = clear_air();
    let mut shoot = |bent: bool| {
        b.begin_frame(&v).unwrap();
        b.draw(&draw(vb, ib, 1, Mat4::IDENTITY)).unwrap();
        if bent {
            b.draw(&draw(vb, ib, 2, Mat4::from_translation(-0.5 * Vec3::Z)))
                .unwrap();
        }
        b.end_frame().unwrap();
        middle(&mut b)
    };
    let behind = shoot(false);
    assert!(behind[0] > 0.6, "{behind:?}");
    near(shoot(true), Vec3::from_array(behind), "through it");
}

/// A cloud noise `width` texels square, `texel(x, y)` its red, green, blue
/// and alpha.
fn cloud_noise(b: &mut Gpu, width: u32, texel: impl Fn(u32, u32) -> [u8; 4]) -> Clouds {
    let texels: Vec<u8> = (0..width * width)
        .flat_map(|i| texel(i % width, i / width))
        .collect();
    let noise = b
        .create_texture(
            &TextureDesc {
                width,
                height: width,
                format: TextureFormat::Rgba8Unorm,
            },
            &[&texels],
        )
        .unwrap();
    Clouds {
        noise: Some(noise),
        coverage: 1.0,
        ..Clouds::default()
    }
}

/// What the middle of the frame shows of `clouds` from `eye` along `to`,
/// in air that scatters nothing in (so the sky is black), under a white sun
/// square to straight up.
fn clouds_seen(b: &mut Gpu, clouds: Clouds, eye: Vec3, to: Vec3, haze: Haze) -> [f32; 3] {
    let mut v = View::perspective(eye, to.normalize(), 0.02, 1.0, 0.1, 100.0);
    v.lighting.gamma_light = true;
    v.lighting.sun_color = Vec3::ONE;
    v.lighting.sun_direction = Vec3::Z;
    v.lighting.haze = haze;
    v.lighting.clouds = clouds;
    b.begin_frame(&v).unwrap();
    b.end_frame().unwrap();
    middle(b)
}

/// All but straight up.
const UP: Vec3 = Vec3::new(0.0, 1.0, 1e-4);

/// The layers are the noise's alpha, red, green and blue in that order, each
/// counting by its weight; what is over 1 - coverage makes the mass, by the
/// profile `Shape` sets (`PgCloudGenFP1`).
#[test]
fn a_clouds_mass_is_the_weighted_layers_cut_by_the_coverage() {
    let Some(mut b) = backend() else { return };
    let white = cloud_noise(&mut b, 4, |_, _| [102, 153, 204, 51]);
    let mut mass = |clouds: Clouds| {
        // Tone 1 and no darkness: over black, the mass is what shows. (Kept
        // out of the darks, which a frame of sRGB texels shows darker.)
        clouds_seen(&mut b, clouds, Vec3::ZERO, UP, clear_air())
    };
    // Alpha 0.2, red 0.4, green 0.6, blue 0.8.
    for (layer, noise) in [0.2f32, 0.4, 0.6, 0.8].into_iter().enumerate() {
        let mut weights = [0.0; 4];
        weights[layer] = 3.0;
        let shape = 0.0;
        let seen = mass(Clouds {
            weights,
            shape,
            ..white
        });
        let domed = (1.0 - (1.0 - noise).powi(2)).sqrt();
        near(seen, Vec3::splat(domed), &format!("layer {layer}"));
    }
    let mixed = Clouds {
        weights: [2.0, 2.0, 4.0, 8.0],
        ..white
    };
    let sum = 0.125 * (0.2 + 0.4) + 0.25 * 0.6 + 0.5 * 0.8;
    near(mass(mixed), Vec3::splat(sum * sum), "weighed");
    // Blue alone, 0.8, against a cut of 0.5: 0.3 / 0.5 is left.
    let cut = Clouds {
        weights: [0.0, 0.0, 0.0, 1.0],
        coverage: 0.5,
        ..white
    };
    near(mass(cut), Vec3::splat(0.36), "cut");
    let domed = Clouds { shape: 0.0, ..cut };
    near(
        mass(domed),
        Vec3::splat((1.0f32 - 0.16).sqrt()),
        "full clouds",
    );
    let gone = Clouds {
        coverage: 0.2,
        ..cut
    };
    near(mass(gone), Vec3::ZERO, "all under the cut");
}

/// Each layer is read at its own offset, so as the first slides along u and
/// the second along v (`clouds::Drift`) what is overhead changes.
#[test]
fn clouds_change_as_their_layers_slide() {
    let Some(mut b) = backend() else { return };
    // The first layer white in the left half, the second in the top half.
    let halves = cloud_noise(&mut b, 8, |x, y| {
        let on = |yes: bool| if yes { 255 } else { 0 };
        [on(y < 4), 0, 0, on(x < 4)]
    });
    let mut seen = |layer: usize, offset: [f32; 2]| {
        let mut clouds = halves;
        clouds.weights = [0.0; 4];
        clouds.weights[layer] = 1.0;
        clouds.offsets[layer] = offset;
        clouds_seen(&mut b, clouds, Vec3::ZERO, UP, clear_air())
    };
    for (layer, there, gone) in [
        (0, [0.25, 0.25], [0.75, 0.25]),
        (1, [0.25; 2], [0.25, 0.75]),
    ] {
        near(seen(layer, there), Vec3::ONE, &format!("{layer} overhead"));
        near(seen(layer, gone), Vec3::ZERO, &format!("{layer} gone by"));
    }
}

/// Clouds hang down from the deck's top through its thickness, so a ray that
/// passes under the edge of a cloud runs into its side further on; a flat
/// deck shows it the gap (`PgCloudRenderFP1`'s march). The deck stays with
/// the camera wherever it goes.
#[test]
fn a_ray_meets_the_side_of_a_thick_cloud() {
    let Some(mut b) = backend() else { return };
    let mut wall = cloud_noise(&mut b, 256, |x, _| if x < 128 { [255; 4] } else { [0; 4] });
    // The cloud begins 0.146 of a repeat (818 m) off along x.
    wall.offsets = [[1.0 - 0.146, 0.0]; 4];
    // Up at 45 degrees: over a flat deck's 750 m at 0.134 of a repeat, still
    // short of it; through a deck from 500 m to 1000 m, 0.089 to 0.179.
    let slanted = Vec3::new(1.0, 1.0, 0.0);
    let mut seen = |thickness: f32, eye: Vec3| {
        let clouds = Clouds { thickness, ..wall };
        clouds_seen(&mut b, clouds, eye, slanted, clear_air())[0]
    };
    let flat = seen(0.0, Vec3::ZERO);
    let thick = seen(500.0, Vec3::ZERO);
    assert!(flat < 0.05 && thick > 0.6, "flat {flat}, thick {thick}");
    let elsewhere = seen(500.0, Vec3::new(3000.0, 200.0, -1500.0));
    assert!((elsewhere - thick).abs() < 0.02, "{elsewhere}, not {thick}");
}

/// Far from the world's middle a cloud's edge stands where it does at it, to
/// the pixel: the sky's rays do not suffer from the camera's large numbers.
#[test]
fn clouds_stand_still_far_from_the_worlds_middle() {
    let Some(mut b) = backend() else { return };
    let mut wall = cloud_noise(&mut b, 256, |x, _| if x < 128 { [255; 4] } else { [0; 4] });
    // Its edge 750 m off, 45 degrees up.
    wall.offsets = [[1.0 - 750.0 / 5600.0, 0.0]; 4];
    let mut cover = |eye: Vec3| {
        let to = Vec3::new(1.0, 1.0, 0.0).normalize();
        let mut v = View::perspective(eye, to, 0.02, 1.0, 0.2, 2400.0);
        v.lighting.gamma_light = true;
        v.lighting.haze = clear_air();
        v.lighting.clouds = wall;
        b.begin_frame(&v).unwrap();
        b.end_frame().unwrap();
        let rgba = b.read_pixels().unwrap();
        // How many rows are cloud, down the middle.
        (0..SIZE).filter(|&y| pixel(&rgba, 32, y)[0] > 128).count() as i32
    };
    let here = cover(Vec3::ZERO);
    assert!((8..SIZE as i32 - 8).contains(&here), "{here}");
    for k in 0..12 {
        let k = k as f32;
        let eye = Vec3::new(3000.37 + 7.3 * k, 120.21 + 0.9 * k, -2500.73 - 5.1 * k);
        let there = cover(eye);
        assert!((there - here).abs() <= 1, "{eye}: {there}, not {here}");
    }
}

/// The deck is whole to 4 km off, level, half gone by the square of the
/// distance at 5.7 km and gone at 7 km: no cloud reaches the horizon.
#[test]
fn clouds_fade_out_before_the_horizon() {
    let Some(mut b) = backend() else { return };
    let white = cloud_noise(&mut b, 4, |_, _| [255; 4]);
    for (metres, left) in [(3800.0, 1.0), (5700.877, 0.5), (7300.0, 0.0)] {
        let to = Vec3::new(metres, 750.0, 0.0);
        let seen = clouds_seen(&mut b, white, Vec3::ZERO, to, clear_air());
        near(seen, Vec3::splat(left), &format!("{metres} m off"));
    }
}

/// The record's ranges make opacity of the mass, and the cloud is laid over
/// the sky and the sun's disc in display values.
#[test]
fn clouds_cover_the_suns_disc_by_their_opacity() {
    let Some(mut b) = backend() else { return };
    // 0.5 squared: a mass of 0.25.
    let grey = cloud_noise(&mut b, 4, |_, _| [128; 4]);
    let mut v = View::perspective(Vec3::ZERO, UP, 0.02, 1.0, 0.1, 100.0);
    v.lighting.gamma_light = true;
    v.lighting.sun_color = Vec3::ONE;
    v.lighting.sun_direction = Vec3::NEG_Y;
    v.lighting.sun_disc = Vec3::splat(0.9);
    v.lighting.haze = clear_air();
    let mut shoot = |clouds: Clouds| {
        v.lighting.clouds = clouds;
        b.begin_frame(&v).unwrap();
        b.end_frame().unwrap();
        middle(&mut b)
    };
    near(shoot(Clouds::default()), Vec3::splat(0.9), "the disc");
    let over = Clouds {
        tone: Vec3::splat(0.1),
        opacity_src: [0.0, 0.5],
        ..grey
    };
    near(shoot(over), Vec3::splat(0.5), "half covered");
    let held = Clouds {
        opacity_dst: [0.0, 0.5],
        ..over
    };
    near(shoot(held), Vec3::splat(0.7), "a quarter covered");
}

/// Clouds take the sun's colour with the air in front of them, as the 360's
/// do: once, whole however thin the air is taken, each channel by its own
/// loss; and once more in their tone as far as `LightBlend` has it. Without
/// the game's haze, by itself.
#[test]
fn clouds_take_the_suns_colour_with_the_air() {
    let Some(mut b) = backend() else { return };
    let white = cloud_noise(&mut b, 4, |_, _| [255; 4]);
    let sun = Vec3::new(0.9, 0.7, 0.5);
    // Mass 1, and 100 m x 10 x 0.001 of darkness.
    let clouds = Clouds {
        thickness: 100.0,
        darkness_k: 10.0,
        tone: Vec3::splat(1.5),
        ..white
    };
    let mut shoot = |haze: Haze, clouds: Clouds, eye: Vec3| {
        let mut v = View::perspective(eye, UP, 0.02, 1.0, 0.1, 100.0);
        v.lighting.gamma_light = true;
        v.lighting.sun_color = sun.powf(2.2);
        // Level, so the way to the clouds overhead is square to it.
        v.lighting.sun_direction = Vec3::Z;
        v.lighting.haze = haze;
        v.lighting.clouds = clouds;
        b.begin_frame(&v).unwrap();
        b.end_frame().unwrap();
        middle(&mut b)
    };
    // The tone over 1 + mass x darkness: 1.5 / 2.
    let plain = 0.75 * sun;
    near(shoot(clear_air(), clouds, Vec3::ZERO), plain, "clear air");
    near(shoot(Haze::default(), clouds, Vec3::ZERO), plain, "no haze");
    let blended = Clouds {
        light_blend: 1.0,
        ..clouds
    };
    near(
        shoot(clear_air(), blended, Vec3::ZERO),
        plain * sun,
        "tone blended",
    );
    // g 0 square to the sun: a phase of 0.75.
    let phased = Clouds {
        phase: [0.0, 0.4],
        ..clouds
    };
    near(shoot(clear_air(), phased, Vec3::ZERO), plain * 1.3, "phase");
    // All of the air between the eye's place in the world and the deck's
    // underside overhead (700 m) taken as a place in the world, though it is
    // measured from the eye: the game's own slip (`cloud_through_air`).
    let loss = Vec3::new(0.1, 0.2, 0.3);
    let hazy = Haze {
        rayleigh: loss / 700.0,
        ..clear_air()
    };
    near(
        shoot(hazy, clouds, Vec3::ZERO),
        plain * (-loss).exp(),
        "thick air",
    );
    let far = (700f32.powi(2) + 1000f32.powi(2)).sqrt() / 700.0;
    near(
        shoot(hazy, clouds, 1000.0 * Vec3::X),
        plain * (-loss * far).exp(),
        "a kilometre from the world's middle",
    );
}
