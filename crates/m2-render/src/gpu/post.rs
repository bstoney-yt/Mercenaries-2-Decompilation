//! After the world: bloom, exposure and a colour grade.
//!
//! The world draws into a floating-point target; this pass takes its bright
//! parts down to a quarter-size image, blurs them, and adds them back over
//! the scene, scaled by exposure, contrast, saturation and grade, into the
//! frame. The game runs a post chain of this kind (a luminance tone map,
//! bloom and depth of field, with `Bloom*` and `Tone_*` settings in its
//! atmosphere); its exact curve is not known, so this one is plain: light
//! above a threshold glows, everything is scaled, and the frame clamps at
//! white. Contrast and saturation are set to match footage of the game.
//!
//! # Provenance
//!
//! Clean-room: a standard bright-pass, separable blur and composite,
//! written against wgpu's public API. Adaptation is the usual one too:
//! the frame's log luminance averaged down to one texel, followed over
//! time, and exposure scaled towards a key.
//!
//! With the game's tone map (records with `Bloom*` tone settings) the
//! bright pass gives way to the game's own blur, from its post shaders
//! (332, 333, 018/019, 017 and the composite 526): the whole frame, no
//! threshold, halved on display values and raised to 2.5, four levels
//! each blurred by nine taps (.24, .15, .10, .08, .05), combined .6, .3,
//! .08, .02 and raised to 0.4, its luminance kept in alpha. The composite
//! takes the frame part of the way to 1.2 times that image (bloom) and
//! compresses each pixel by the blurred luminance around it rather than
//! its own (a local tone map). From the shaders: all of that. From the
//! 360 code (0x821BD348, 0x8224C398): the bloom's share (`imageParams.x`)
//! is `BloomAmount` alone; the levels are the frame over 2, 4, 8 and 16,
//! blurred 0, 1, 2 and 4 times across and down, their taps 0.4 and 0.8
//! times `BloomBlurRadius`, then 0.45 and 0.95, texels apart.
//! The composite's last two settings match ours at their defaults: its
//! luminance scale `imageParams.z` is 0.5 + the options' brightness / 100
//! (0x8239E338; 50 by default, 0x8256D1B0), so 1, which we leave out; its
//! grain `filterParams.z` is 0 unless a screen effect sets it
//! (0x821BA6B0, 0x821B62B8), as ours is outside the satellite's view.
//! `BloomThreshold` is read but no game shader applies a threshold.
//! `M2_GRADE_BLUR=off` restores the bright pass (PC round grade27).
//!
//! Glows: the world's additive surfaces draw into a glow layer of their own,
//! in display values (the world shader's `fs_glow`), and the first pass
//! merges it into the world in display values, as the game's frame holds
//! them (its particle shaders 346 and 344 add glows to a frame of display
//! values; its composite 526 then clips what passes the display range,
//! which turns the overlapping glows of a big blast white). From the
//! shaders. Its blur levels are held to the largest value its codec
//! stores, as the game's are.
//!
//! Motion blur, as the composite does it (`motion_blurred`): four taps
//! along each pixel's movement since the last frame, from its depth and
//! the two frames' view and projection ([`motion_blur_constants`], from
//! the 360 code), scaled by `MotionBlurVelocityScale`
//! ([`Lighting::motion_blur`]). What changed place since the last frame
//! is left sharp ([`DrawCall::moved`](crate::DrawCall::moved)), by the
//! frame's alpha, which the world's opaque and cut-out surfaces write (the
//! PC's composite reads its depth map's second channel for it, the 360's
//! blur a stencil). Not done: the
//! rain shader's use of the same constants. No atmosphere field names
//! the blur (none of `AtmosphereBase`'s 185 fields hashes to a motion
//! name, gap-list renderer round): the program keeps it at 0.25 and
//! raises it in the hero's survival mode.
//!
//! Anti-aliasing, as the 360's does it (`fs_antialias`): it draws with no
//! multisampling (its targets are made with `MultiSampleType` 0,
//! 0x82565FE0) and smooths edges in a pass of its own over the frame and
//! its depth before the rest (`PgAntiAliasingFP`, run at 0x82567BE8 for
//! every view that draws the world). Each pixel compares the linear depth
//! (0 at the near plane, 1 at the far) of its opposite neighbours in four
//! directions, as a share of its own; where they differ by
//! `depthAntiAliasParams.x` (0.035) or more the pixel lies on an edge
//! across that direction, and it is taken `depthAntiAliasParams.y` (0.8)
//! of the way to the mean of its two neighbours along the edge, averaged
//! over the edges it lies on. From the 360 code (the constants, 0.035 at
//! 0x82DE8C34 and 0.8 at 0x820B8034, and the pass's place) and its shader
//! (`shaders.bin` on the disc, as Xenia disassembles it): all of that.
//! Inferred: that it reads the frame with the glows merged in.

use std::cell::Cell;
use std::time::Instant;

use m2_math::glam::{Mat4, Vec3};

use crate::backend::Lighting;

/// Format the world draws in, before the post pass.
pub const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

const SHADER: &str = r#"
struct Post {
    // x: exposure, y: bloom threshold, z: bloom amount, w: the game's tone
    // map: what the frame's plain mean luminance is raised to
    params: vec4<f32>,
    // rgb: colour grade
    grade: vec4<f32>,
    // xy: sampling step in texture coordinates, z: grain, w: the frame's
    // number, for the grain
    step: vec4<f32>,
    // x: contrast, y: saturation, z: the luminance contrast pivots on,
    // w: 1 for the game's own tone map (below), 2 for it adapting to the
    // geometric mean luminance
    tone: vec4<f32>,
    // Fitted adaptation: x: key, y: strength (0: none), z: how much of the
    // way to follow this frame. The game's: x: target luminance, y: key
    // scale at the least luminance, z: as before, w: key scale at the most
    adapt: vec4<f32>,
    // Fitted: x, y: the least and most exposure is scaled by. The game's:
    // x, y: the least and most luminance adapted to, z: contrast limit,
    // w: contrast multiplier
    limits: vec4<f32>,
    // The game's: rgb: the monochrome ramp's middle, a: how much of it
    mono: vec4<f32>,
    // The game's blur: x: 1 when its image is drawn (tone map and bloom
    // read it), y: how far the bloom takes the frame to it
    // (`imageParams.x`)
    blur: vec4<f32>,
    // The sun flare (see `sun_flare`): xy the sun on screen, z the
    // square's half height, w 1 to draw; its turnings' cosines and sines
    flare: vec4<f32>,
    flare_rot: vec4<f32>,
    // The depth of field: x, y the projection's z scale and offset (view
    // depth -z = y / (depth + x)), z 1 to draw it, w the least it leaves
    // sharp; its focus: near start and end, far start and end
    dof: vec4<f32>,
    focus: vec4<f32>,
    // The screen overlay (see `screen_overlay`): the game's rainVelocity
    // and rainColor; xy its rainCenter, zw its rainFov; x: 0 none, 1
    // added, 2 taken away, 3 blended over
    rain_vel: vec4<f32>,
    rain_color: vec4<f32>,
    rain_view: vec4<f32>,
    rain_mode: vec4<f32>,
    // The motion blur (see `motion_blurred`): the game's
    // MotionBlurConstantX, Y and W, and MotionBlurVelocityScale
    mb_x: vec4<f32>,
    mb_y: vec4<f32>,
    mb_w: vec4<f32>,
    mb_scale: vec4<f32>,
    // The anti-aliasing (see `fs_antialias`): x the edge's depth step, y
    // how far to smooth, z the near and w the far plane (0: off)
    aa: vec4<f32>,
};

fn game_tone_map() -> bool {
    return post.tone.w > 0.5;
}

// The game's post shaders take the luminance (Rec. 709) of display values
// raised to 0.4 and appear to average it plainly down to one texel (no
// log and exp pair among them); the fitted pass, and the game's tone map
// when asked, average log luminance.
fn log_average() -> bool {
    return !game_tone_map() || post.tone.w > 1.5;
}

// The game's own average (its luminance shaders): each pixel's Rec. 601
// luminance of display values kept as ln(l + 0.001) and as l^2.5, both
// averaged down to one texel, and adapted to nine tenths the geometric
// mean (exp of the first) and a tenth the 2.5-power mean (the second
// raised to 0.4). Chosen by a negative average power.
fn game_average() -> bool {
    return game_tone_map() && !log_average() && post.params.w < 0.0;
}

// The game lights and tone maps in display (gamma) space, its textures
// never decoded: for its tone map our linear light is encoded first.
fn to_game(c: vec3<f32>) -> vec3<f32> {
    if game_tone_map() {
        return pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    }
    return c;
}

@group(0) @binding(0) var<uniform> post: Post;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var glow: texture_2d<f32>;
@group(0) @binding(3) var linear: sampler;
// The adapted log luminance (one texel).
@group(0) @binding(4) var adapted: texture_2d<f32>;
// The game's blur: its two coarsest levels while they are combined; the
// combined image (`blurMap`) in the composite.
@group(0) @binding(5) var extra: texture_2d<f32>;
@group(0) @binding(6) var extra2: texture_2d<f32>;
// The game's first blur level across (`BlurH0`), which its sun flare
// samples, in the composite.
@group(0) @binding(7) var blur_h0: texture_2d<f32>;
// The flare's texture (`radial_flare`), in the composite.
@group(1) @binding(0) var flare_map: texture_2d<f32>;
// The screen overlay's texture (`global_rain`) and a repeating sampler.
@group(1) @binding(1) var rain_map: texture_2d<f32>;
@group(1) @binding(2) var repeating: sampler;
// The monochrome ramp (256 texels by luminance, see `mono_ramp_texels`).
@group(1) @binding(3) var mono_ramp: texture_2d<f32>;

// The game's screen overlay over display values `d` (its shaders
// PgRainVP/PgRainFP, the PC's 421/420): the quad's corner v in 0..1 (y
// up) takes the texture at rainFov * (v - 0.5) * 2 + rainCenter, less
// the direction times the phase; times the colour and the density. The
// blend is the record's type (from the 360 code, see `OverlayBlend`).
// Assumed: the texture repeats, and the frame it is drawn onto holds
// values in 0..1.
fn screen_overlay(d: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    if post.rain_mode.x < 0.5 {
        return d;
    }
    let v = vec2<f32>(uv.x, 1.0 - uv.y);
    let at = post.rain_view.zw * (v - vec2<f32>(0.5)) * 2.0 + post.rain_view.xy
        - post.rain_vel.xy * post.rain_vel.z;
    let s = clamp(
        textureSampleLevel(rain_map, repeating, at, 0.0) * post.rain_color * post.rain_vel.w,
        vec4<f32>(0.0),
        vec4<f32>(1.0),
    );
    var o = d + s.rgb * s.a;
    if post.rain_mode.x > 2.5 {
        o = mix(d, s.rgb, s.a);
    } else if post.rain_mode.x > 1.5 {
        o = d - s.rgb * s.a;
    }
    return clamp(o, vec3<f32>(0.0), vec3<f32>(1.0));
}

// The game's sun flare (from the 360 code, 0x821BCB08, and its shader,
// the install's 347): over a square half the screen's height times 0.41
// each way about the sun, four taps of `BlurH0` near the sun, each less
// 0.8, summed and scaled by `colormod` (0.01 each), times the flare
// texture (the mean of two turnings of it, `rotX0/Y0` and `rotX1/Y1`)
// times 0.6 times that mean raised to `brightpow` (3), in display
// values. `post.flare`: xy the sun on screen, z the square's half
// height (0.41), w 1 to draw; `post.flare_rot`: the turnings' cosines
// and sines.
fn sun_flare(uv: vec2<f32>) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(source));
    let half = vec2<f32>(post.flare.z * size.y / size.x, post.flare.z);
    let q = (uv - (post.flare.xy - half)) / (2.0 * half);
    if any(q < vec2<f32>(0.0)) || any(q > vec2<f32>(1.0)) {
        return vec3<f32>(0.0);
    }
    // The taps (`scaleset` 0.16, 0.08, 0.04, 0.02; `srect` the sun and
    // twice the half height; 0.7 of a texel of `BlurH0` over).
    let r = q * 2.0 - 1.0;
    let texel = 0.7 / vec2<f32>(textureDimensions(blur_h0));
    let reach = 2.0 * post.flare.z;
    var sum = vec3<f32>(0.0);
    for (var i = 0; i < 4; i = i + 1) {
        let s = 0.16 / f32(1 << u32(i));
        let at = post.flare.xy + r * s * reach + texel;
        let tap = textureSampleLevel(blur_h0, linear, at, 0.0).rgb;
        sum = sum + max(tap - 0.8, vec3<f32>(0.0));
    }
    sum = sum * 0.01;
    let p = q - 0.5;
    let rot = post.flare_rot;
    let a = vec2<f32>(rot.x * p.x - rot.y * p.y, rot.y * p.x + rot.x * p.y) + 0.5;
    let b = vec2<f32>(rot.z * p.x - rot.w * p.y, rot.w * p.x + rot.z * p.y) + 0.5;
    let f = (textureSampleLevel(flare_map, linear, a, 0.0).rgb
        + textureSampleLevel(flare_map, linear, b, 0.0).rgb) * 0.5;
    return sum * f * 0.6 * pow(max(f, vec3<f32>(0.0)), vec3<f32>(3.0));
}

// The frame's depth (reversed: 1 near, 0 far).
@group(0) @binding(8) var depth_map: texture_depth_2d;

// The game's depth of field as its camera has it by default (from the
// 360 code: the camera settings' defaults at 0x821B6148 and how the post
// pass hands them to its composite, 0x821BD348; the composite, the
// install's shader 526): sharp from 0.1 to 0.2 m and from there out to
// 100 m, fading to 300 m; never less than 0.4 sharp (one less twice the
// camera's 0.3), the rest the first blur level (the frame halved, its
// values taken back from the 2.5 power).
// How sharp the pixel at `uv` is drawn (1: all the frame, 0: all the
// first blur level).
fn dof_sharpness(uv: vec2<f32>) -> f32 {
    let size = vec2<f32>(textureDimensions(depth_map));
    let px = vec2<i32>(clamp(uv * size, vec2<f32>(0.0), size - 1.0));
    let d = textureLoad(depth_map, px, 0);
    let z = post.dof.y / (d + post.dof.x);
    let near = clamp((z - post.focus.y) / (post.focus.y - post.focus.x), 0.0, 1.0);
    let far = clamp((z - post.focus.w) / (post.focus.z - post.focus.w), 0.0, 1.0);
    return max(post.dof.w, near * far);
}

// Exposure, scaled for the eye's adaptation.
fn exposure() -> f32 {
    if game_tone_map() || post.adapt.y <= 0.0 {
        return post.params.x;
    }
    let average = exp(textureLoad(adapted, vec2<i32>(0, 0), 0).r);
    let scale = pow(post.adapt.x / max(average, 1e-4), post.adapt.y);
    return post.params.x * clamp(scale, post.limits.x, post.limits.y);
}

struct Screen {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

// One triangle covering the screen.
@vertex
fn vs_screen(@builtin(vertex_index) i: u32) -> Screen {
    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var out: Screen;
    out.position = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// A quarter-size image of the light above the threshold: four filtered
// taps cover each 4 x 4 block of the scene.
@fragment
fn fs_bright(v: Screen) -> @location(0) vec4<f32> {
    var c = vec3<f32>(0.0);
    for (var y = -1.0; y <= 1.0; y = y + 2.0) {
        for (var x = -1.0; x <= 1.0; x = x + 2.0) {
            c = c + textureSampleLevel(source, linear, v.uv + vec2<f32>(x, y) * post.step.xy, 0.0).rgb;
        }
    }
    c = c * 0.25 * exposure();
    let l = luminance(c);
    return vec4<f32>(c * (max(l - post.params.y, 0.0) / max(l, 1e-4)), 1.0);
}

// Nine-tap Gaussian along `step`.
@fragment
fn fs_blur(v: Screen) -> @location(0) vec4<f32> {
    let weights = array<f32, 5>(0.227027, 0.1945946, 0.1216216, 0.054054, 0.016216);
    var c = textureSampleLevel(source, linear, v.uv, 0.0).rgb * weights[0];
    for (var i = 1; i < 5; i = i + 1) {
        let o = post.step.xy * f32(i);
        c = c + textureSampleLevel(source, linear, v.uv + o, 0.0).rgb * weights[i];
        c = c + textureSampleLevel(source, linear, v.uv - o, 0.0).rgb * weights[i];
    }
    return vec4<f32>(c, 1.0);
}

// The game's blur (its shaders 332, 333, 018/019 and 017; the codec its
// levels are stored in is left out, our targets being floating point).
// First the frame's 2 x 2 blocks averaged on display values and raised to
// 2.5: the whole frame, no threshold.
@fragment
fn fs_game_down0(v: Screen) -> @location(0) vec4<f32> {
    var c = vec3<f32>(0.0);
    for (var y = -0.5; y <= 0.5; y = y + 1.0) {
        for (var x = -0.5; x <= 0.5; x = x + 1.0) {
            let s = textureSampleLevel(source, linear, v.uv + vec2<f32>(x, y) * post.step.xy, 0.0).rgb;
            c = c + to_game(s * exposure());
        }
    }
    // The game stores the result in its codec (332 encodes it), which
    // holds no more than its largest value.
    return vec4<f32>(min(pow(c * 0.25, vec3<f32>(2.5)), vec3<f32>(codec_max())), 1.0);
}

// The largest value the game's HDR codec stores: its decode (see `packed`)
// at 1.
fn codec_max() -> f32 {
    return 0.375 * 2.6667 + pow(0.625 * 255.0, 1.85);
}

// The world and the glow layer together, as the game's frame holds them:
// its glows added in display values (see the world shader's `fs_glow`),
// each channel held to 150 so its light (150^2.2, about 61,000) stays
// within the half-float target.
@fragment
fn fs_merge(v: Screen) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(source, linear, v.uv, 0.0);
    let g = textureSampleLevel(glow, linear, v.uv, 0.0).rgb;
    let display = min(pow(max(c.rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2)) + g, vec3<f32>(150.0));
    return vec4<f32>(pow(display, vec3<f32>(2.2)), c.a);
}

// The frame's linear depth at pixel `p` (clamped to the frame), 0 at the
// near plane and 1 at the far, as the game's `projectParams` give it.
fn aa_depth(p: vec2<i32>) -> f32 {
    let size = vec2<i32>(textureDimensions(depth_map));
    let d = textureLoad(depth_map, clamp(p, vec2<i32>(0), size - 1), 0);
    let z = min(post.dof.y / (d + post.dof.x), post.aa.w);
    return (z - post.aa.z) / (post.aa.w - post.aa.z);
}

fn aa_colour(p: vec2<i32>) -> vec3<f32> {
    let size = vec2<i32>(textureDimensions(source));
    return textureLoad(source, clamp(p, vec2<i32>(0), size - 1), 0).rgb;
}

// The 360's anti-aliasing (its PgAntiAliasingFP): where the depths of a
// pixel's opposite neighbours differ by a share of its own, it is
// smoothed towards the two neighbours along that edge.
@fragment
fn fs_antialias(v: Screen) -> @location(0) vec4<f32> {
    let p = vec2<i32>(v.position.xy);
    let c = aa_colour(p);
    let a = textureLoad(source, p, 0).a;
    if post.aa.w <= 0.0 {
        return vec4<f32>(c, a);
    }
    // Each direction's two neighbours across it, then the two along it.
    var across = array<vec4<i32>, 4>(
        vec4<i32>(0, -1, 0, 1),
        vec4<i32>(-1, -1, 1, 1),
        vec4<i32>(-1, 0, 1, 0),
        vec4<i32>(-1, 1, 1, -1),
    );
    var along = array<vec4<i32>, 4>(
        vec4<i32>(-1, 0, 1, 0),
        vec4<i32>(-1, 1, 1, -1),
        vec4<i32>(0, -1, 0, 1),
        vec4<i32>(-1, -1, 1, 1),
    );
    let centre = aa_depth(p);
    var sum = vec3<f32>(0.0);
    var edges = 0.0;
    for (var k = 0; k < 4; k = k + 1) {
        let x = across[k];
        let step = (aa_depth(p + x.xy) - aa_depth(p + x.zw)) / centre;
        if abs(step) >= post.aa.x {
            let y = along[k];
            sum = sum + (aa_colour(p + y.xy) + aa_colour(p + y.zw)) * 0.5;
            edges = edges + 1.0;
        }
    }
    if edges <= 0.0 {
        return vec4<f32>(c, a);
    }
    return vec4<f32>(c + (sum / edges - c) * post.aa.y, a);
}

// Each level down: the average of 2 x 2 blocks of the one above.
@fragment
fn fs_game_down(v: Screen) -> @location(0) vec4<f32> {
    var c = vec3<f32>(0.0);
    for (var y = -0.5; y <= 0.5; y = y + 1.0) {
        for (var x = -0.5; x <= 0.5; x = x + 1.0) {
            c = c + textureSampleLevel(source, linear, v.uv + vec2<f32>(x, y) * post.step.xy, 0.0).rgb;
        }
    }
    return vec4<f32>(c * 0.25, 1.0);
}

// Nine taps along `step`, weighted .24 in the middle, then .15, .10, .08
// and .05 out to four texels each side.
@fragment
fn fs_game_blur(v: Screen) -> @location(0) vec4<f32> {
    let weights = array<f32, 5>(0.24, 0.15, 0.10, 0.08, 0.05);
    var c = textureSampleLevel(source, linear, v.uv, 0.0).rgb * weights[0];
    for (var i = 1; i < 5; i = i + 1) {
        let o = post.step.xy * f32(i);
        c = c + textureSampleLevel(source, linear, v.uv + o, 0.0).rgb * weights[i];
        c = c + textureSampleLevel(source, linear, v.uv - o, 0.0).rgb * weights[i];
    }
    return vec4<f32>(c, 1.0);
}

// The four blurred levels, finest first, weighted .6, .3, .08 and .02,
// raised to 0.4 (back to display values), with their Rec. 709 luminance
// in alpha: the composite's `blurMap`.
@fragment
fn fs_game_combine(v: Screen) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(source, linear, v.uv, 0.0).rgb * 0.6
        + textureSampleLevel(glow, linear, v.uv, 0.0).rgb * 0.3
        + textureSampleLevel(extra, linear, v.uv, 0.0).rgb * 0.08
        + textureSampleLevel(extra2, linear, v.uv, 0.0).rgb * 0.02;
    let d = pow(max(c, vec3<f32>(0.0)), vec3<f32>(0.4));
    return vec4<f32>(d, luminance(d));
}

// A luminance as the game's HDR codec packs it, the inverse of its
// decode min(v, .375) * 2.6667 + (clamp(v - .375, 0, .625) * 255)^1.85.
fn packed(l: f32) -> f32 {
    if l <= 1.0 {
        return 0.375 * max(l, 0.0);
    }
    return min(0.375 + pow(l - 1.0, 1.0 / 1.85) / 255.0, 1.0);
}

// The frame's luminance (see `log_average`), from four filtered taps.
@fragment
fn fs_log_luminance(v: Screen) -> @location(0) vec4<f32> {
    if game_average() {
        // The 360 samples one pixel per texel (a point sample, no
        // filtering) and keeps its Rec. 601 luminance of display values
        // as ln(l + 0.001) and l^2.5. The hold at 50 is ours: past about
        // 84, l^2.5 overflows our half-float target.
        let size = vec2<f32>(textureDimensions(source));
        let px = vec2<i32>(clamp(v.uv * size, vec2<f32>(0.0), size - 1.0));
        let l = dot(to_game(textureLoad(source, px, 0).rgb), vec3<f32>(0.299, 0.587, 0.114));
        let both = vec2<f32>(log(l + 0.001), pow(clamp(l, 0.0, 50.0), 2.5));
        return vec4<f32>(both, 0.0, 1.0);
    }
    var sum = 0.0;
    for (var y = -1.0; y <= 1.0; y = y + 2.0) {
        for (var x = -1.0; x <= 1.0; x = x + 2.0) {
            let c = textureSampleLevel(source, linear, v.uv + vec2<f32>(x, y) * post.step.xy, 0.0).rgb;
            if log_average() {
                sum = sum + log(max(luminance(to_game(c)), 1e-4));
            } else if post.params.w == 0.0 {
                sum = sum + packed(luminance(pow(to_game(c), vec3<f32>(0.4))));
            } else {
                sum = sum + luminance(pow(to_game(c), vec3<f32>(0.4)));
            }
        }
    }
    return vec4<f32>(sum * 0.25, 0.0, 0.0, 1.0);
}

// The average of each 4 x 4 block: four filtered taps.
@fragment
fn fs_reduce(v: Screen) -> @location(0) vec4<f32> {
    var sum = vec2<f32>(0.0);
    for (var y = -1.0; y <= 1.0; y = y + 2.0) {
        for (var x = -1.0; x <= 1.0; x = x + 2.0) {
            sum = sum + textureSampleLevel(source, linear, v.uv + vec2<f32>(x, y) * post.step.xy, 0.0).rg;
        }
    }
    return vec4<f32>(sum * 0.25, 0.0, 1.0);
}

// The adapted luminance, moved part of the way to this frame's. The
// game's keeps the luminance itself: the frame's, held within its
// limits, times a key scale running from the least to the most with its
// logarithm.
@fragment
fn fs_adapt(v: Screen) -> @location(0) vec4<f32> {
    let both = textureLoad(source, vec2<i32>(0, 0), 0).rg;
    let now = both.x;
    let before = textureLoad(adapted, vec2<i32>(0, 0), 0).r;
    if game_tone_map() {
        let low = post.limits.x;
        let high = max(post.limits.y, low * 1.001);
        var mean = pow(max(now, 0.0), post.params.w);
        if post.params.w == 0.0 {
            mean = now;
        }
        var l = clamp(select(mean, exp(now), log_average()), low, high);
        if game_average() {
            // From the 360's shaders: L = Lgeo + 0.1 (Lpow - Lgeo), held
            // within 0.01..0.8, key from 2.5 to 0.85 over ln(L / 0.01) /
            // ln 80, adapted toward key x L (see `follow`).
            l = clamp(mix(exp(both.x), pow(max(both.y, 0.0), 0.4), 0.1), low, high);
        }
        let k = mix(post.adapt.y, post.adapt.w, log(l / low) / log(high / low));
        return vec4<f32>(clamp(mix(before, l * k, post.adapt.z), 0.0, 1.0), 0.0, 0.0, 1.0);
    }
    return vec4<f32>(mix(before, now, post.adapt.z), 0.0, 0.0, 1.0);
}

// A number in 0..1 for a pixel and a seed, from an integer hash.
fn hash(p: vec2<u32>, seed: u32) -> f32 {
    var h = p.x * 1664525u + p.y * 1013904223u + seed * 2654435761u;
    h = (h ^ (h >> 16u)) * 2246822519u;
    h = (h ^ (h >> 13u)) * 3266489917u;
    h = h ^ (h >> 16u);
    return f32(h) / 4294967295.0;
}

// The frame's grain at a pixel: specks two pixels square, new each frame.
fn grain(at: vec4<f32>) -> f32 {
    if post.step.z <= 0.0 {
        return 0.0;
    }
    let speck = vec2<u32>(at.xy * 0.5);
    return (hash(speck, u32(post.step.w)) - 0.5) * 2.0 * post.step.z;
}

// A display value (sRGB-encoded) as linear light, for the sRGB frame.
fn display_to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

// The game's motion blur (its composite, the install's shader 526, with
// the constants the 360 code makes, 0x821BA898 and 0x821BD348): the
// pixel's movement since the last frame from its depth and the two
// frames' view and projection, times the velocity scale, and four taps
// of the frame a quarter of that apart, from half of it back, started
// on by a dither of the pixel's position; their display values averaged.
fn motion_blurred(v: Screen) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(depth_map));
    let px = vec2<i32>(clamp(v.uv * size, vec2<f32>(0.0), size - 1.0));
    let p = vec4<f32>(v.uv, textureLoad(depth_map, px, 0), 1.0);
    let w = dot(post.mb_w.xyz, p.xyz);
    // Not on what changed place since the last frame (the world shader's
    // `fs_solid`): the camera's move isn't how that moved on the screen.
    let blurs = textureSampleLevel(source, linear, v.uv, 0.0).a;
    let d = (vec2<f32>(dot(post.mb_x, p), dot(post.mb_y, p)) - v.uv * w) * post.mb_scale.x * blurs;
    let at = floor(v.position.xy);
    let dither = fract(at.y * at.y * 0.381966025 + at.x * 0.618034005);
    var t = v.uv + d * (dither * 0.25 - 0.5);
    var sum = vec3<f32>(0.0);
    for (var i = 0; i < 4; i = i + 1) {
        sum = sum + to_game(textureSampleLevel(source, linear, t, 0.0).rgb * exposure());
        t = t + d * 0.25;
    }
    return sum * 0.25;
}

@fragment
fn fs_composite(v: Screen) -> @location(0) vec4<f32> {
    var c = textureSampleLevel(source, linear, v.uv, 0.0).rgb * exposure();
    // `M2_POST_RAW=1`: the world as drawn, nothing finished (a check).
    if post.grade.a < 0.5 {
        return vec4<f32>(textureSampleLevel(source, linear, v.uv, 0.0).rgb, 1.0);
    }
    if !game_tone_map() || post.blur.x < 0.5 {
        c = c + textureSampleLevel(glow, linear, v.uv, 0.0).rgb * post.params.z;
    }
    if game_tone_map() {
        // As the game's: luminance scaled by the target over the adapted,
        // compressed, the colour kept at the new luminance, graded, then
        // a contrast about a limit, all on display values (which the sRGB
        // frame takes as linear light, so they are decoded at the end).
        let a = textureLoad(adapted, vec2<i32>(0, 0), 0).r;
        c = to_game(c);
        if post.mb_scale.x != 0.0 && post.blur.x > 0.5 {
            c = motion_blurred(v);
        }
        // The sun flare, added to the frame's display values before the
        // tone map (inferred: where the game draws it is not established).
        if post.flare.w > 0.5 {
            c = c + sun_flare(v.uv);
        }
        // The depth of field, before the bloom (as the game's composite).
        if post.dof.z > 0.5 {
            let soft = pow(max(textureSampleLevel(extra2, linear, v.uv, 0.0).rgb, vec3<f32>(0.0)), vec3<f32>(0.4));
            c = mix(soft, c, dof_sharpness(v.uv));
        }
        // Bloom: the frame taken part of the way to the blurred image
        // times 1.2; the compression divides by the blurred image's
        // luminance, not the pixel's own (a local tone map).
        // Invented, both: the 360's tone map (decoded from a capture of
        // its shaders) divides by a second luminance `Lw` sampled from a
        // texture's alpha whose source is not identified, and adds its
        // bloom after the contrast by a term not fully traced. Ours takes
        // the blurred image's luminance as `Lw` and blends before.
        var lb = -1.0;
        if post.blur.x > 0.5 {
            let b = textureSampleLevel(extra, linear, v.uv, 0.0);
            c = mix(c, b.rgb * 1.2, post.blur.y);
            lb = b.a * post.adapt.x / (a + 0.001);
        }
        // From the 360's shaders: Ls = 0.4 L709 / (adapted + 0.001), Y =
        // 0.8 Ls / (0.7 + min(Lw, Lw^0.7, 10)), the colour's chromaticity
        // kept at Y (scaling RGB keeps xy), then sat((c - 0.145) 1.95 +
        // 0.145) (the record's target, contrast limit and multiplier).
        let y = luminance(c);
        let ls = y * post.adapt.x / (a + 0.001);
        if lb < 0.0 {
            lb = ls;
        }
        let lout = 0.8 * ls / (0.7 + min(min(lb, pow(lb, 0.7)), 10.0));
        var d = c * (lout / max(y, 1e-5)) * post.grade.rgb;
        d = clamp(mix(vec3<f32>(post.limits.z), d, post.limits.w), vec3<f32>(0.0), vec3<f32>(1.0));
        // The monochrome ramp's colour at the pixel's luminance (texel
        // centres at m x 255).
        let m = clamp(dot(d, vec3<f32>(0.299, 0.587, 0.114)), 0.0, 1.0);
        let ramp = textureSampleLevel(mono_ramp, linear, vec2<f32>((m * 255.0 + 0.5) / 256.0, 0.5), 0.0).rgb;
        d = mix(d, ramp, post.mono.a);
        d = clamp(d + grain(v.position), vec3<f32>(0.0), vec3<f32>(1.0));
        // The game draws its overlay after the composite (0x82396828).
        d = screen_overlay(d, v.uv);
        return vec4<f32>(display_to_linear(d), 1.0);
    }
    // Contrast on luminance about a mid grey, keeping each colour's hue,
    // then saturation.
    let y = luminance(c);
    let pivot = post.tone.z;
    let toned = pivot * pow(max(y, 0.0) / pivot, post.tone.x);
    c = c * (toned / max(y, 1e-5));
    c = max(mix(vec3<f32>(toned), c, post.tone.y), vec3<f32>(0.0));
    // Grain on linear values: about as strong as on display values at
    // mid grey.
    c = max(c * post.grade.rgb + grain(v.position), vec3<f32>(0.0));
    return vec4<f32>(c, 1.0);
}
"#;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    params: [f32; 4],
    grade: [f32; 4],
    step: [f32; 4],
    tone: [f32; 4],
    adapt: [f32; 4],
    limits: [f32; 4],
    mono: [f32; 4],
    blur: [f32; 4],
    flare: [f32; 4],
    flare_rot: [f32; 4],
    dof: [f32; 4],
    focus: [f32; 4],
    rain_vel: [f32; 4],
    rain_color: [f32; 4],
    rain_view: [f32; 4],
    rain_mode: [f32; 4],
    mb_x: [f32; 4],
    mb_y: [f32; 4],
    mb_w: [f32; 4],
    mb_scale: [f32; 4],
    aa: [f32; 4],
}

/// The passes, by index: bright, blur across, blur down, composite, then
/// log luminance and its reductions down to one texel, adaptation, the
/// game's blur (see [`GAME_BLUR`]) and the merge of the glow layer
/// ([`MERGE`]) and the anti-aliasing ([`ANTIALIAS`]), which run first.
const PASSES: usize = GAME_BLUR + 4 + 3 * LEVELS;
/// Side of each luminance image, from the frame's down to one texel.
// The 360's metering chain (its luminance shaders): the frame point
// sampled to 64 x 64, then 16-texel means down to 16, 4 and 1.
const LUMINANCE: [u32; 4] = [64, 16, 4, 1];
/// Pass indices.
const BRIGHT: usize = 0;
const COMPOSITE: usize = 3;
const LOG_LUMINANCE: usize = 4;
const ADAPT: usize = LOG_LUMINANCE + LUMINANCE.len();
/// The game's blur: the frame halved, then for each level halved again
/// and blurred across and down, then the levels combined.
const GAME_BLUR: usize = ADAPT + 1;
const COMBINE: usize = GAME_BLUR + 1 + 3 * LEVELS;
/// The glow layer merged into the world (see `fs_merge`), first of all.
const MERGE: usize = PASSES - 2;
/// The 360's anti-aliasing over the merged frame (see `fs_antialias`),
/// next: every later pass reads its result.
const ANTIALIAS: usize = PASSES - 1;
/// The game's blur levels (its combine shader, 017, reads four).
const LEVELS: usize = 4;
/// What each of the game's blur levels divides the frame's sides by
/// (from the 360 code, 0x821BD348: 2, 4, 8 and 16). The first is the
/// frame halved (its shader 332), each next the one before halved.
const LEVEL_DIVISORS: [u32; LEVELS] = [2, 4, 8, 16];
/// How many times each level is blurred across and down (0x821BD348:
/// 0, 1, 2 and 4; the first level is not blurred).
const BLUR_ROUNDS: [usize; LEVELS] = [0, 1, 2, 4];

/// How far apart each level's blur taps stand, in texels of the level,
/// for a `BloomBlurRadius` of `radius` (0x821BD348: `blurScale` is the
/// level's texel times 0.4 and 0.8 times the radius for the first two
/// levels, 0.45 and 0.95 for the others).
fn blur_spread(radius: f32) -> [f32; LEVELS] {
    [0.4 * radius, 0.8 * radius, 0.45, 0.95]
}

/// The `index`th pass of level `level` of the game's blur: 0 the halving
/// into it, 1 the blur across, 2 the blur down.
const fn level_pass(level: usize, index: usize) -> usize {
    GAME_BLUR + 1 + 3 * level + index
}

/// The 360's anti-aliasing: the share of a pixel's own linear depth by
/// which its opposite neighbours' must differ for an edge (0x82DE8C34),
/// and how far an edge's pixel is taken to its neighbours along it
/// (0x820B8034): its `depthAntiAliasParams`.
pub const ANTIALIAS_STEP: f32 = 0.035;
pub const ANTIALIAS_AMOUNT: f32 = 0.8;

/// Targets and pipelines of the post pass.
#[derive(Debug)]
pub struct Post {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    bright: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    log_luminance: wgpu::RenderPipeline,
    reduce: wgpu::RenderPipeline,
    adapt: wgpu::RenderPipeline,
    game_down0: wgpu::RenderPipeline,
    game_down: wgpu::RenderPipeline,
    game_blur: wgpu::RenderPipeline,
    game_combine: wgpu::RenderPipeline,
    merge: wgpu::RenderPipeline,
    antialias: wgpu::RenderPipeline,
    /// Whether the anti-aliasing runs (it does in the game), and the
    /// frame's near and far planes for it.
    antialias_on: Cell<bool>,
    motion_blur_on: Cell<bool>,
    near_far: Cell<[f32; 2]>,
    /// The sun flare's texture group (black until one is set), which
    /// texture it holds, the flare's four turnings and its clock.
    flare_layout: wgpu::BindGroupLayout,
    flare_group: std::cell::RefCell<wgpu::BindGroup>,
    flare_key: Cell<Option<crate::TextureHandle>>,
    /// The group's two textures as last given (the flare's, the screen
    /// overlay's), which overlay texture it holds, the repeating sampler,
    /// and the overlay's rainCenter and rainFov for this frame.
    flare_views: std::cell::RefCell<[wgpu::TextureView; 2]>,
    /// The monochrome ramp's texture and the texels last written to it.
    mono_ramp: wgpu::Texture,
    mono_ramp_view: wgpu::TextureView,
    mono_ramp_last: std::cell::RefCell<Option<[[u8; 4]; 256]>>,
    rain_key: Cell<Option<crate::TextureHandle>>,
    repeating: wgpu::Sampler,
    rain_view: Cell<[f32; 4]>,
    flare_angles: Cell<[f32; 4]>,
    flare_time: Cell<f64>,
    uniforms: [wgpu::Buffer; PASSES],
    /// The world's floating-point target, and its texture (copied for
    /// water to mirror).
    pub hdr: wgpu::TextureView,
    pub hdr_texture: wgpu::Texture,
    /// Images that change with the frame's size.
    sized: Images,
    /// The frame's log luminance, down to one texel.
    luminance: Vec<wgpu::TextureView>,
    /// The adapted log luminance, one texel each, ping-ponged by frame.
    adapted: [wgpu::TextureView; 2],
    size: (u32, u32),
    /// Which `adapted` holds the last frame's, and when that was.
    parity: Cell<usize>,
    last: Cell<Option<Instant>>,
    /// Frames drawn, seeding the grain.
    frame: Cell<u32>,
    /// The frame's projection: its z scale and offset ([`Post::set_projection`]).
    projection: Cell<[f32; 2]>,
    /// The motion blur's MotionBlurConstantX, Y and W for this frame, and
    /// the last frame's view and projection ([`Post::set_view_projection`]).
    motion: Cell<[[f32; 4]; 3]>,
    last_view_projection: Cell<Option<Mat4>>,
}

/// The post pass's images sized by the frame, and its bind groups.
#[derive(Debug)]
struct Images {
    /// Quarter-size glow images, ping-ponged by the blur.
    glow: [wgpu::TextureView; 2],
    /// The game's blur: each level (the first the frame halved, each
    /// next ping-ponged by its blur) and the levels combined.
    levels: [[wgpu::TextureView; 2]; LEVELS],
    combined: wgpu::TextureView,
    /// The world's glows in display values (the world shader's `fs_glow`),
    /// and the world with them merged in, which every later pass reads.
    glow_layer: wgpu::TextureView,
    merged: wgpu::TextureView,
    /// The world and glows before the anti-aliasing draws `merged`.
    unsmoothed: wgpu::TextureView,
    /// Each pass's bind group, for each way round of `adapted`.
    groups: [[wgpu::BindGroup; PASSES]; 2],
}

/// A floating-point image `width` x `height` to draw into and sample.
fn target(device: &wgpu::Device, label: &str, width: u32, height: u32) -> wgpu::TextureView {
    target_texture(device, label, width, height, wgpu::TextureUsages::empty())
        .create_view(&Default::default())
}

/// A floating-point target `width` x `height`, with `usage` besides
/// drawing into and sampling.
fn target_texture(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: HDR_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | usage,
        view_formats: &[],
    })
}

/// Whether the game's blur feeds its bloom and tone map
/// (`M2_GRADE_BLUR=off`: the bright-pass glow added and each pixel
/// compressed by its own luminance, as before).
fn game_blur_on() -> bool {
    !std::env::var("M2_GRADE_BLUR").is_ok_and(|v| v == "off")
}

impl Post {
    pub fn new(
        device: &wgpu::Device,
        output: wgpu::TextureFormat,
        width: u32,
        height: u32,
        depth: &wgpu::TextureView,
    ) -> Self {
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                texture(1),
                texture(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture(4),
                texture(5),
                texture(6),
                texture(7),
                // The frame's depth, for the depth of field.
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        // The composite's second group: the sun flare's texture.
        let flare_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post flare"),
            entries: &[
                texture(0),
                texture(1),
                texture(3),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let repeating = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post repeating"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let composite_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post composite"),
            bind_group_layouts: &[Some(&layout), Some(&flare_layout)],
            immediate_size: 0,
        });
        // No flare texture yet: a black one (textures start zeroed).
        let black = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("no flare"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let flare_views = [black.clone(), black];
        let mono_ramp = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("monochrome ramp"),
            size: wgpu::Extent3d {
                width: 256,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let mono_ramp_view = mono_ramp.create_view(&Default::default());
        let flare_group = flare_group(
            device,
            &flare_layout,
            &flare_views,
            &mono_ramp_view,
            &repeating,
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_in = |entry: &str, format, layout: &wgpu::PipelineLayout| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_screen"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipeline = |entry: &str, format| pipeline_in(entry, format, &pipeline_layout);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniforms = std::array::from_fn(|_| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("post uniforms"),
                size: size_of::<Uniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let luminance: Vec<wgpu::TextureView> = LUMINANCE
            .iter()
            .map(|&side| target(device, "luminance", side, side))
            .collect();
        let adapted = std::array::from_fn(|_| target(device, "adapted", 1, 1));
        let (hdr_texture, hdr, sized) = Self::targets(
            device, &layout, &sampler, &uniforms, &luminance, &adapted, width, height, depth,
        );
        Self {
            bright: pipeline("fs_bright", HDR_FORMAT),
            blur: pipeline("fs_blur", HDR_FORMAT),
            composite: pipeline_in("fs_composite", output, &composite_layout),
            log_luminance: pipeline("fs_log_luminance", HDR_FORMAT),
            reduce: pipeline("fs_reduce", HDR_FORMAT),
            adapt: pipeline("fs_adapt", HDR_FORMAT),
            game_down0: pipeline("fs_game_down0", HDR_FORMAT),
            game_down: pipeline("fs_game_down", HDR_FORMAT),
            game_blur: pipeline("fs_game_blur", HDR_FORMAT),
            game_combine: pipeline("fs_game_combine", HDR_FORMAT),
            merge: pipeline("fs_merge", HDR_FORMAT),
            antialias: pipeline("fs_antialias", HDR_FORMAT),
            antialias_on: Cell::new(true),
            motion_blur_on: Cell::new(true),
            near_far: Cell::new([0.0; 2]),
            layout,
            flare_layout,
            flare_group: std::cell::RefCell::new(flare_group),
            flare_key: Cell::new(None),
            flare_views: std::cell::RefCell::new(flare_views),
            mono_ramp,
            mono_ramp_view,
            mono_ramp_last: std::cell::RefCell::new(None),
            rain_key: Cell::new(None),
            repeating,
            rain_view: Cell::new([0.0; 4]),
            flare_angles: Cell::new([0.0; 4]),
            flare_time: Cell::new(0.0),
            sampler,
            uniforms,
            hdr,
            hdr_texture,
            sized,
            luminance,
            adapted,
            size: (width, height),
            parity: Cell::new(0),
            last: Cell::new(None),
            frame: Cell::new(0),
            projection: Cell::new([0.0, 1.0]),
            motion: Cell::new([[0.0; 4]; 3]),
            last_view_projection: Cell::new(None),
        }
    }

    /// The world target, the images sized by the frame and each pass's
    /// bind groups for a frame `width` x `height`.
    #[allow(clippy::too_many_arguments)]
    fn targets(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        uniforms: &[wgpu::Buffer; PASSES],
        luminance: &[wgpu::TextureView],
        adapted: &[wgpu::TextureView; 2],
        width: u32,
        height: u32,
        depth: &wgpu::TextureView,
    ) -> (wgpu::Texture, wgpu::TextureView, Images) {
        let hdr_texture = target_texture(
            device,
            "world",
            width,
            height,
            wgpu::TextureUsages::COPY_SRC,
        );
        let hdr = hdr_texture.create_view(&Default::default());
        let glow = [
            target(device, "glow", width / 4, height / 4),
            target(device, "glow", width / 4, height / 4),
        ];
        let levels = LEVEL_DIVISORS.map(|d| {
            [
                target(device, "blur level", width / d, height / d),
                target(device, "blur level", width / d, height / d),
            ]
        });
        let (cw, ch) = (width / LEVEL_DIVISORS[0], height / LEVEL_DIVISORS[0]);
        let combined = target(device, "blur", cw, ch);
        let glow_layer = target(device, "glow layer", width, height);
        let merged = target(device, "world and glows", width, height);
        let unsmoothed = target(device, "world and glows, unsmoothed", width, height);
        let group = |i: usize, views: [&wgpu::TextureView; 5]| {
            // `BlurH0` (the game's first blur level, its image kept in [0])
            // for the composite's sun flare; elsewhere an image no post pass draws into.
            let blur_h0 = if i == COMPOSITE {
                &levels[0][0]
            } else {
                &glow_layer
            };
            let [source, glow, adapted, extra, extra2] = views;
            let view = |binding, view| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(view),
            };
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("post"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniforms[i].as_entire_binding(),
                    },
                    view(1, source),
                    view(2, glow),
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                    view(4, adapted),
                    view(5, extra),
                    view(6, extra2),
                    view(7, blur_h0),
                    view(8, depth),
                ],
            })
        };
        // With last frame's adaptation in `adapted[p]`: log luminance:
        // world -> luminance 0; each reduction: luminance i - 1 -> i;
        // adapt: the last luminance and adapted[p] -> adapted[1 - p].
        // Bright: world -> glow 0; across: 0 -> 1; down: 1 -> 0. The
        // game's blur: world -> half -> level 0 (a), blurred across into
        // b and down back into a, halved into level 1 (a) and so on; the
        // levels' a images combined. Composite: world + glow 0 + the
        // combined blur -> frame, all with adapted[1 - p]. A pass's
        // unused bindings are filled with images it doesn't draw into.
        let last = luminance.len() - 1;
        let groups = std::array::from_fn(|p| {
            let (before, now) = (&adapted[p], &adapted[1 - p]);
            let spare = &combined;
            std::array::from_fn(|i| match i {
                MERGE => group(i, [&hdr, &glow_layer, now, spare, spare]),
                ANTIALIAS => group(i, [&unsmoothed, &glow[0], now, spare, spare]),
                BRIGHT => group(i, [&merged, &glow[1], now, spare, spare]),
                1 => group(i, [&glow[0], &hdr, now, spare, spare]),
                2 => group(i, [&glow[1], &hdr, now, spare, spare]),
                COMPOSITE => group(i, [&merged, &glow[0], now, &combined, &levels[0][0]]),
                ADAPT => group(i, [&luminance[last], &glow[0], before, spare, spare]),
                GAME_BLUR => group(i, [&merged, &glow[0], now, spare, spare]),
                COMBINE => group(
                    i,
                    [
                        &levels[0][0],
                        &levels[1][0],
                        now,
                        &levels[2][0],
                        &levels[3][0],
                    ],
                ),
                i if i > GAME_BLUR => {
                    let level = (i - GAME_BLUR - 1) / 3;
                    let source = match (i - GAME_BLUR - 1) % 3 {
                        // Level 0 is drawn by the halving (GAME_BLUR).
                        0 if level == 0 => &merged,
                        0 => &levels[level - 1][0],
                        1 => &levels[level][0],
                        _ => &levels[level][1],
                    };
                    group(i, [source, &glow[0], now, spare, spare])
                }
                _ => {
                    let level = i - LOG_LUMINANCE;
                    let source = if level == 0 {
                        &merged
                    } else {
                        &luminance[level - 1]
                    };
                    group(i, [source, &glow[0], now, spare, spare])
                }
            })
        });
        (
            hdr_texture,
            hdr,
            Images {
                glow,
                levels,
                combined,
                glow_layer,
                merged,
                unsmoothed,
                groups,
            },
        )
    }

    /// The layer the world's glows draw into, in display values (cleared
    /// each frame by whoever draws them).
    pub fn glow_layer(&self) -> &wgpu::TextureView {
        &self.sized.glow_layer
    }

    /// Remakes the images for a frame `width` x `height` whose depth is
    /// `depth` (always: the depth image is new each time).
    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
        depth: &wgpu::TextureView,
    ) {
        (self.hdr_texture, self.hdr, self.sized) = Self::targets(
            device,
            &self.layout,
            &self.sampler,
            &self.uniforms,
            &self.luminance,
            &self.adapted,
            width,
            height,
            depth,
        );
        self.size = (width, height);
    }

    /// The size of the images the world is drawn into.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The frame's projection `p` (its z row's scale and offset), which
    /// the depth of field turns depth back into distance with.
    pub fn set_projection(&self, p: &m2_math::glam::Mat4) {
        self.projection.set([p.z_axis.z, p.w_axis.z]);
    }

    /// The frame's near and far planes, which the anti-aliasing measures
    /// depth between (as the game's `projectParams`).
    pub fn set_near_far(&self, near: f32, far: f32) {
        self.near_far.set([near, far]);
    }

    /// Runs the 360's anti-aliasing or not (it always runs in the game).
    pub fn set_antialias(&self, on: bool) {
        self.antialias_on.set(on);
    }

    /// Runs the motion blur or not (it always runs in the game).
    pub fn set_motion_blur(&self, on: bool) {
        self.motion_blur_on.set(on);
    }

    /// Whether the anti-aliasing runs.
    pub fn antialias(&self) -> bool {
        self.antialias_on.get()
    }

    /// The frame's view and projection (`projection * view`): with the
    /// last frame's it makes the motion blur's constants
    /// ([`motion_blur_constants`]). The first frame has none to move
    /// from, so nothing blurs. `repeated`: nothing was stepped since the
    /// last frame, so seen the same way it keeps that one's constants (ours:
    /// the 360 draws one picture per update; without this the blur of a
    /// turning camera was there on one of our frames and gone on the next).
    pub fn set_view_projection(&self, view_projection: Mat4, repeated: bool) {
        if repeated && self.last_view_projection.get() == Some(view_projection) {
            return;
        }
        let last = self.last_view_projection.replace(Some(view_projection));
        self.motion.set(motion_blur_constants(
            last.unwrap_or(view_projection),
            view_projection,
        ));
    }

    /// Runs the passes for a frame lit by `lighting`, into `target`.
    /// Gives the sun flare its texture (`radial_flare`), `key` naming it
    /// so it is bound once.
    pub fn set_flare_map(
        &self,
        device: &wgpu::Device,
        key: crate::TextureHandle,
        view: &wgpu::TextureView,
    ) {
        if self.flare_key.get() != Some(key) {
            self.flare_views.borrow_mut()[0] = view.clone();
            self.regroup(device);
            self.flare_key.set(Some(key));
        }
    }

    /// Gives the screen overlay its texture, `key` naming it so it is
    /// bound once.
    pub fn set_rain_map(
        &self,
        device: &wgpu::Device,
        key: crate::TextureHandle,
        view: &wgpu::TextureView,
    ) {
        if self.rain_key.get() != Some(key) {
            self.flare_views.borrow_mut()[1] = view.clone();
            self.regroup(device);
            self.rain_key.set(Some(key));
        }
    }

    fn regroup(&self, device: &wgpu::Device) {
        *self.flare_group.borrow_mut() = flare_group(
            device,
            &self.flare_layout,
            &self.flare_views.borrow(),
            &self.mono_ramp_view,
            &self.repeating,
        );
    }

    /// The screen overlay's rainCenter and rainFov for the frame's view
    /// ([`overlay_view`]).
    pub fn set_overlay_view(&self, forward: Vec3, projection: &Mat4) {
        self.rain_view.set(overlay_view(forward, projection));
    }

    pub fn encode(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        lighting: &Lighting,
        target: &wgpu::TextureView,
        sun: Option<[f32; 2]>,
    ) {
        let (w, h) = (self.size.0, self.size.1);
        let (gw, gh) = ((w / 4).max(1) as f32, (h / 4).max(1) as f32);
        let params = [
            lighting.exposure,
            lighting.bloom_threshold,
            lighting.bloom,
            lighting.tone_map.map_or(1.0, |t| t.average_power),
        ];
        let raw = std::env::var("M2_POST_RAW").is_ok_and(|v| v == "1");
        let grade = lighting
            .grade
            .extend(if raw { 0.0 } else { 1.0 })
            .to_array();
        // How far to follow this frame's luminance: all the way at first.
        let now = Instant::now();
        let dt = self
            .last
            .replace(Some(now))
            .map(|t| now.duration_since(t).as_secs_f32().min(1.0));
        // The game's eye keeps `retention ^ (speed * dt)` of the last
        // luminance each frame, `dt` held within 1/120 and 0.1 s
        // (0x821BD348, its `adaptiveParams`).

        let (adapt, limits) = match (lighting.tone_map, lighting.adaptation) {
            (Some(t), _) => (
                [
                    t.target,
                    t.min_key,
                    dt.map_or(1.0, |dt| follow(t.retention, t.speed, dt)),
                    t.max_key,
                ],
                {
                    // `M2_TONE_CONTRAST=limit/multiplier` replaces the
                    // record's contrast limit and multiplier, to test.
                    // The game's composite shader applies the records' contrast
                    // (multiplier 1.85-1.95 about a limit of 0.13-0.15) to every
                    // frame. Earlier rounds kept it to the night's monochrome
                    // ramp because by day it crushed the ground's blue; that was
                    // with the frame exposed about half as bright as the game's
                    // (the luminance average, see `game_average`). With the
                    // game's average it brings the day spots from L 58-69 to
                    // L 75-99 against PC footage's L 94-104 (round grade01).
                    // `M2_CONTRAST=night` keeps it to the night ramp as before.
                    let night = if std::env::var("M2_CONTRAST").is_ok_and(|v| v == "night") {
                        lighting
                            .monochrome
                            .map_or(0.0, |m| (m.w / 0.3).clamp(0.0, 1.0))
                    } else {
                        1.0
                    };
                    let mut l = [
                        t.min,
                        t.max,
                        t.contrast_limit,
                        1.0 + (t.contrast - 1.0) * night,
                    ];
                    if let Ok(v) = std::env::var("M2_TONE_CONTRAST") {
                        for (slot, x) in l[2..].iter_mut().zip(v.split('/')) {
                            if let Ok(x) = x.trim().parse::<f32>() {
                                *slot = x;
                            }
                        }
                    }
                    l
                },
            ),
            (None, Some(a)) => (
                [
                    a.key,
                    a.strength,
                    dt.map_or(1.0, |dt| 1.0 - (-dt * a.speed).exp()),
                    0.0,
                ],
                [a.limits[0], a.limits[1], 0.0, 0.0],
            ),
            (None, None) => ([0.0; 4], [1.0, 1.0, 0.0, 0.0]),
        };
        let game = lighting.tone_map.is_some();
        // With the game's tone map its own blur runs every frame: its
        // compression reads it even where nothing blooms.
        let game_blur = game && game_blur_on();
        let glowing = lighting.bloom > 0.0 && !game_blur;
        let blur = [if game_blur { 1.0 } else { 0.0 }, lighting.bloom, 0.0, 0.0];
        // The screen overlay, once its texture is bound and where it shows.
        let overlay = lighting
            .screen_overlay
            .filter(|o| self.rain_key.get() == Some(o.map) && o.velocity[3] > 0.0);
        // The sun flare, with the game's tone map and blur only (it reads
        // `BlurH0`), when the sun's square is on screen.
        let (flare, flare_rot) =
            match sun.filter(|_| game && game_blur && self.flare_key.get().is_some()) {
                Some([x, y]) => {
                    let t = self.flare_time.get() + f64::from(dt.unwrap_or(0.0));
                    self.flare_time.set(t);
                    let a = turn_flare(self.flare_angles.get(), t);
                    self.flare_angles.set(a);
                    (
                        [x, y, SUN_FLARE_HALF, 1.0],
                        [a[0].cos(), a[0].sin(), a[1].cos(), a[1].sin()],
                    )
                }
                None => ([0.0; 4], [1.0, 0.0, 1.0, 0.0]),
            };
        let texel = |w: u32, h: u32| [1.0 / w.max(1) as f32, 1.0 / h.max(1) as f32];
        let mut steps = [[0.0f32; 2]; PASSES];
        steps[BRIGHT] = [1.0 / w as f32, 1.0 / h as f32];
        steps[1] = [1.0 / gw, 0.0];
        steps[2] = [0.0, 1.0 / gh];
        // Four taps spread over each texel of the first luminance image,
        // then each reduction's taps at the middle of 4 x 4 blocks.
        steps[LOG_LUMINANCE] = [0.25 / LUMINANCE[0] as f32; 2];
        for level in 1..LUMINANCE.len() {
            steps[LOG_LUMINANCE + level] = [1.0 / LUMINANCE[level - 1] as f32; 2];
        }
        // The game's blur: each halving's taps half a texel of its
        // source either side, each blur's a step apart.
        steps[GAME_BLUR] = texel(w, h);
        let spread = blur_spread(lighting.bloom_radius);
        for (level, d) in LEVEL_DIVISORS.into_iter().enumerate() {
            // Level 0 is the halving itself; each next halves the last.
            let source = (d / 2).max(1);
            steps[level_pass(level, 0)] = texel(w / source, h / source);
            let [x, y] = texel(w / d, h / d);
            steps[level_pass(level, 1)] = [x * spread[level], 0.0];
            steps[level_pass(level, 2)] = [0.0, y * spread[level]];
        }
        let frame = self.frame.get() % 65536;
        self.frame.set(frame + 1);
        for (buffer, step) in self.uniforms.iter().zip(steps) {
            let u = Uniforms {
                params: if glowing {
                    params
                } else {
                    [params[0], 0.0, 0.0, params[3]]
                },
                grade,
                step: [step[0], step[1], lighting.grain, frame as f32],
                tone: [
                    lighting.contrast,
                    lighting.saturation,
                    0.18,
                    match lighting.tone_map {
                        Some(t) if t.log_average => 2.0,
                        Some(_) => 1.0,
                        None => 0.0,
                    },
                ],
                adapt,
                limits,
                mono: lighting
                    .monochrome
                    .filter(|_| game)
                    .map_or([0.0; 4], |m| m.to_array()),
                blur,
                flare,
                flare_rot,
                rain_vel: overlay.map_or([0.0; 4], |o| o.velocity),
                rain_color: overlay.map_or([0.0; 4], |o| o.colour),
                rain_view: self.rain_view.get(),
                mb_x: self.motion.get()[0],
                mb_y: self.motion.get()[1],
                mb_w: self.motion.get()[2],
                mb_scale: [
                    if self.motion_blur_on.get() {
                        lighting.motion_blur
                    } else {
                        0.0
                    },
                    0.0,
                    0.0,
                    0.0,
                ],
                aa: {
                    let [near, far] = self.near_far.get();
                    if self.antialias_on.get() && far > near {
                        [ANTIALIAS_STEP, ANTIALIAS_AMOUNT, near, far]
                    } else {
                        [0.0; 4]
                    }
                },
                rain_mode: [
                    match overlay.map(|o| o.blend) {
                        None => 0.0,
                        Some(crate::OverlayBlend::Add) => 1.0,
                        Some(crate::OverlayBlend::Subtract) => 2.0,
                        Some(crate::OverlayBlend::Alpha) => 3.0,
                    },
                    0.0,
                    0.0,
                    0.0,
                ],
                dof: {
                    let [scale, offset] = self.projection.get();
                    [
                        scale,
                        offset,
                        if game_blur { 1.0 } else { 0.0 },
                        least_sharp(lighting.focus[4]),
                    ]
                },
                focus: [
                    lighting.focus[0],
                    lighting.focus[1],
                    lighting.focus[2],
                    lighting.focus[3],
                ],
            };
            queue.write_buffer(buffer, 0, bytemuck::bytes_of(&u));
        }
        let texels = mono_ramp_texels(lighting);
        if self.mono_ramp_last.borrow().as_ref() != Some(&texels) {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.mono_ramp,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                texels.as_flattened(),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256 * 4),
                    rows_per_image: Some(1),
                },
                wgpu::Extent3d {
                    width: 256,
                    height: 1,
                    depth_or_array_layers: 1,
                },
            );
            *self.mono_ramp_last.borrow_mut() = Some(texels);
        }
        let parity = self.parity.get();
        let groups = &self.sized.groups[parity];
        let flare = self.flare_group.borrow();
        let mut pass = |pipeline: &wgpu::RenderPipeline, group: &wgpu::BindGroup, target| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("post"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            // The composite's flare texture; other passes' layouts lack it.
            pass.set_bind_group(1, &*flare, &[]);
            pass.draw(0..3, 0..1);
        };
        pass(&self.merge, &groups[MERGE], &self.sized.unsmoothed);
        pass(&self.antialias, &groups[ANTIALIAS], &self.sized.merged);
        if game || lighting.adaptation.is_some() {
            pass(
                &self.log_luminance,
                &groups[LOG_LUMINANCE],
                &self.luminance[0],
            );
            for level in 1..LUMINANCE.len() {
                pass(
                    &self.reduce,
                    &groups[LOG_LUMINANCE + level],
                    &self.luminance[level],
                );
            }
            pass(&self.adapt, &groups[ADAPT], &self.adapted[1 - parity]);
            self.parity.set(1 - parity);
        }
        if glowing {
            let glow = &self.sized.glow;
            pass(&self.bright, &groups[BRIGHT], &glow[0]);
            pass(&self.blur, &groups[1], &glow[1]);
            pass(&self.blur, &groups[2], &glow[0]);
        }
        if game_blur {
            let levels = &self.sized.levels;
            // The frame halved is level 0 (not blurred); each next level
            // halves the last and is blurred across and down its rounds.
            pass(&self.game_down0, &groups[GAME_BLUR], &levels[0][0]);
            for (level, images) in levels.iter().enumerate().skip(1) {
                pass(&self.game_down, &groups[level_pass(level, 0)], &images[0]);
                for _ in 0..BLUR_ROUNDS[level] {
                    pass(&self.game_blur, &groups[level_pass(level, 1)], &images[1]);
                    pass(&self.game_blur, &groups[level_pass(level, 2)], &images[0]);
                }
            }
            pass(&self.game_combine, &groups[COMBINE], &self.sized.combined);
        }
        pass(&self.composite, &groups[COMPOSITE], target);
    }
}

/// Half the height of the sun flare's square over the screen's: its size
/// in screen heights, 0.41 near and far (from the 360 code: 0x821BB010
/// sets both ends of its size, 0x821BCB08 scales by the screen height).
const SUN_FLARE_HALF: f32 = 0.41;

/// How far the sun's flare point stands along the sun's way (metres; from
/// the 360 code, 0x821BCB08).
pub const SUN_FLARE_DISTANCE: f32 = 800_000.0;

/// The sun flare's texture group.
/// The least the depth of field leaves a pixel sharp for the camera's
/// focus amount: one less twice it (the game's `filterParams.w`, from the
/// 360 code), not under 0.
fn least_sharp(amount: f32) -> f32 {
    (1.0 - 2.0 * amount).max(0.0)
}

/// The monochrome ramp's texels for a frame: the game's ramp when the
/// lighting has one, else black through the monochrome colour (at
/// texel 127.5) to white, as the pass drew it before it had the game's.
fn mono_ramp_texels(lighting: &Lighting) -> [[u8; 4]; 256] {
    if let Some(r) = lighting.monochrome_ramp {
        return r;
    }
    let mid = lighting
        .monochrome
        .map_or(Vec3::splat(0.5), |m| m.truncate());
    std::array::from_fn(|i| {
        let m = i as f32 / 255.0;
        let c = if m < 0.5 {
            mid * (m * 2.0)
        } else {
            mid.lerp(Vec3::ONE, (m - 0.5) * 2.0)
        };
        let b = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
        [b(c.x), b(c.y), b(c.z), 255]
    })
}

fn flare_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    views: &[wgpu::TextureView; 2],
    ramp: &wgpu::TextureView,
    repeating: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("post flare"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&views[0]),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&views[1]),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(repeating),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(ramp),
            },
        ],
    })
}

/// The motion blur's MotionBlurConstantX, Y and W for a frame drawn with
/// `current` (projection times view) after one drawn with `last`.
///
/// From the 360 code (0x821BA898, called by the post pass 0x821BD348;
/// the view's +0xBA0 holds the last frame's +0xB60, copied by the camera
/// update 0x82569110): the matrix taking a pixel's texture coordinates
/// and depth to the last frame's, as clip space between the two (from
/// texture coordinates: x 2u - 1, y 1 - 2v), less the identity; with
/// `a` that, X is its first row with `a[3][3]` taken off its first
/// element, Y its second with it taken off its second, and W the first
/// three of its last row. The composite moves a pixel at (u, v, depth)
/// by (X.p - u W.p, Y.p - v W.p), p = (u, v, depth, 1) (W.p of the
/// first three): its last position less its own, before dividing by w.
pub fn motion_blur_constants(last: Mat4, current: Mat4) -> [[f32; 4]; 3] {
    use m2_math::glam::Vec4;
    let from_uv = Mat4::from_cols(
        Vec4::new(2.0, 0.0, 0.0, 0.0),
        Vec4::new(0.0, -2.0, 0.0, 0.0),
        Vec4::new(0.0, 0.0, 1.0, 0.0),
        Vec4::new(-1.0, 1.0, 0.0, 1.0),
    );
    let to_uv = Mat4::from_cols(
        Vec4::new(0.5, 0.0, 0.0, 0.0),
        Vec4::new(0.0, -0.5, 0.0, 0.0),
        Vec4::new(0.0, 0.0, 1.0, 0.0),
        Vec4::new(0.5, 0.5, 0.0, 1.0),
    );
    let m = to_uv * last * current.inverse() * from_uv - Mat4::IDENTITY;
    let a = |r: usize, c: usize| m.col(c)[r];
    let w = a(3, 3);
    [
        [a(0, 0) - w, a(0, 1), a(0, 2), a(0, 3)],
        [a(1, 0), a(1, 1) - w, a(1, 2), a(1, 3)],
        [a(3, 0), a(3, 1), a(3, 2), 0.0],
    ]
}

/// The screen overlay's `rainCenter` (x, y) and `rainFov` (z, w) for a
/// camera looking along `forward` through `projection` (from the 360
/// code, 0x821BF628): the centre is the view's bearing and pitch, each
/// over pi plus a half, so the texture stays put in the world as the
/// camera turns; the reach each way from it is the projection's x and y
/// scales over 2 pi.
///
/// The bearing is `atan2(z, x)`. The pitch's routine (0x82854020) clamps
/// to -1..1 and is taken as the arcsine. Our world's handedness against
/// the 360's isn't settled, so the texture may run mirrored.
pub fn overlay_view(forward: Vec3, projection: &Mat4) -> [f32; 4] {
    use std::f32::consts::{PI, TAU};
    let f = forward.normalize_or_zero();
    [
        f.z.atan2(f.x) / PI + 0.5,
        f.y.clamp(-1.0, 1.0).asin() / PI + 0.5,
        projection.x_axis.x.abs() / TAU,
        projection.y_axis.y.abs() / TAU,
    ]
}

/// The game's integer noise (from the 360 code, 0x825733B8): `k` mixed
/// with itself shifted 13 bits, then `k (k^2 15731 + 789221) - 0x2df722f3`
/// in 32 bits, its low 31 bits over 2^30 taken from 1.
fn integer_noise(k: i32) -> f32 {
    let k = (k << 13) ^ k;
    let h = k
        .wrapping_mul(k.wrapping_mul(k).wrapping_mul(15731).wrapping_add(789_221))
        .wrapping_sub(0x2df7_22f3)
        & 0x7fff_ffff;
    1.0 - h as f32 * 9.313_226e-10
}

/// The integer noise at `(x, y)` smoothed with its eight neighbours
/// (0x825733B8): the cell a quarter, its four sides an eighth, its four
/// corners a sixteenth; a cell is `x + 57 y`, reckoned in floats and
/// truncated, as the code does.
fn smooth_noise(x: f32, y: f32) -> f32 {
    let at = |v: f32| integer_noise(v as i32);
    let c = y * 57.0 + x;
    let down = (y - 1.0) * 57.0 + x;
    let sides = at(c + 57.0) + at(down) + at(c - 1.0) + at(c + 1.0);
    let corners = at(c + 56.0) + at(c + 58.0) + at(down - 1.0) + at(down + 1.0);
    at(c) * 0.25 + sides * 0.125 + corners * 0.0625
}

/// [`smooth_noise`] between whole cells, blended in straight lines
/// (0x825736B0).
fn value_noise(x: f32, y: f32) -> f32 {
    let (fx, fy) = (x.floor(), y.floor());
    let (tx, ty) = (x - fx, y - fy);
    let a = smooth_noise(fx + 1.0, fy) * tx + smooth_noise(fx, fy) * (1.0 - tx);
    let b = smooth_noise(fx, fy + 1.0) * (1.0 - tx) + smooth_noise(fx + 1.0, fy + 1.0) * tx;
    a * (1.0 - ty) + b * ty
}

/// The flare's turnings after one more frame (from the 360 code,
/// 0x821BCB08): turning `i` moves by 0.001 times the noise at
/// `(3.931 i + t, 1.98324 i t)` plus 3 and 9 times it at twice and four
/// times those, held within a whole turn; `t` the seconds the flare has
/// been drawn.
fn turn_flare(angles: [f32; 4], t: f64) -> [f32; 4] {
    std::array::from_fn(|i| {
        let x = (i as f64 * f64::from(3.931f32) + t) as f32;
        let y = (i as f64 * t * 1.983_240_051_269_531_4) as f32;
        let n = value_noise(x, y)
            + 3.0 * value_noise(2.0 * x, 2.0 * y)
            + 9.0 * value_noise(4.0 * x, 4.0 * y);
        (angles[i] + 0.001 * n) % std::f32::consts::TAU
    })
}

/// How far the game's eye moves towards this frame's luminance: it keeps
/// `retention ^ (speed * dt)` of what it had, `dt` held within 1/120 and
/// 0.1 s (from the 360 code, 0x821BD348: `adaptiveParams.w`, which the
/// game's adaptation shader blends by).
fn follow(retention: f32, speed: f32, dt: f32) -> f32 {
    1.0 - retention.powf(speed * dt.clamp(1.0 / 120.0, 0.1))
}

#[cfg(test)]
mod tests {
    use m2_math::glam::{Mat4, Vec3, Vec4};

    /// A pixel's move as the composite works it out from the constants:
    /// (X.p - u W.p, Y.p - v W.p), and divided by the last frame's w
    /// (1 + W.p + X's w term, as the matrix less the identity has it).
    fn moved(k: &[[f32; 4]; 3], u: f32, v: f32, depth: f32) -> (f32, f32) {
        let p = Vec4::new(u, v, depth, 1.0);
        let w = Vec3::from_slice(&k[2][..3]).dot(p.truncate());
        (
            Vec4::from(k[0]).dot(p) - u * w,
            Vec4::from(k[1]).dot(p) - v * w,
        )
    }

    fn uv_of(view_projection: Mat4, world: Vec3) -> (f32, f32, f32) {
        let c = view_projection * world.extend(1.0);
        let n = c.truncate() / c.w;
        ((n.x + 1.0) * 0.5, (1.0 - n.y) * 0.5, n.z)
    }

    #[test]
    fn motion_blur_of_a_still_camera_is_nothing() {
        let vp = Mat4::perspective_rh(1.0, 16.0 / 9.0, 0.3, 2000.0)
            * Mat4::look_at_rh(Vec3::new(3.0, 2.0, 5.0), Vec3::ZERO, Vec3::Y);
        let k = super::motion_blur_constants(vp, vp);
        for row in k {
            for x in row {
                assert!(x.abs() < 1e-5, "{k:?}");
            }
        }
    }

    /// A pan: each pixel is moved to where the point under it was on
    /// the last frame's screen (to within the composite's missing divide
    /// by w, which is 1 for a camera that only turns or slides).
    #[test]
    fn motion_blur_moves_each_pixel_to_its_last_place() {
        let proj = Mat4::perspective_rh(1.0, 16.0 / 9.0, 0.3, 2000.0);
        let last = proj * Mat4::look_at_rh(Vec3::ZERO, Vec3::new(0.0, 0.0, -1.0), Vec3::Y);
        let now =
            proj * Mat4::look_at_rh(Vec3::ZERO, Vec3::new(0.05, 0.0, -1.0).normalize(), Vec3::Y);
        let k = super::motion_blur_constants(last, now);
        for world in [Vec3::new(0.0, 0.0, -10.0), Vec3::new(2.0, 1.0, -30.0)] {
            let (u, v, depth) = uv_of(now, world);
            let (u0, v0, _) = uv_of(last, world);
            let (du, dv) = moved(&k, u, v, depth);
            assert!((du - (u0 - u)).abs() < 2e-3, "{du} vs {}", u0 - u);
            assert!((dv - (v0 - v)).abs() < 2e-3, "{dv} vs {}", v0 - v);
            // Turned right: things now stand left of where they were.
            assert!(du > 0.01, "{du}");
        }
    }

    #[test]
    fn the_flare_turns_by_the_codes_noise() {
        // 1 - (k (k^2 15731 + 789221) - 0x2df722f3 & 0x7fffffff) / 2^30
        // with k = (n << 13) ^ n, worked by hand.
        for (n, want) in [(0, -0.281_791), (1, -0.226_373), (57, 0.204_344)] {
            let got = super::integer_noise(n);
            assert!((got - want).abs() < 1e-5, "{n}: {got}");
        }
        // On whole cells the blended noise is the smoothed one.
        assert_eq!(super::value_noise(3.0, 5.0), super::smooth_noise(3.0, 5.0));
        // Each frame a turning moves by at most 0.001 x (1 + 3 + 9) x the
        // smoothed noise's reach (1), and stays within a turn.
        let a = super::turn_flare([0.0; 4], 12.5);
        let b = super::turn_flare(a, 12.6);
        for i in 0..4 {
            assert!(a[i].abs() <= 0.013 + 1e-6 && (b[i] - a[i]).abs() <= 0.013 + 1e-6);
        }
    }

    #[test]
    fn the_eye_follows_at_the_records_speed() {
        // The default record: 0.98 kept at a speed of 30.37. At 30 frames
        // a second each frame keeps 0.98^1.012 of the old luminance.
        let f = super::follow(0.98, 30.3704, 1.0 / 30.0);
        assert!((f - (1.0 - 0.98f32.powf(30.3704 / 30.0))).abs() < 1e-6);
        // Long frames count as a tenth of a second, short ones as 1/120.
        assert_eq!(
            super::follow(0.98, 30.0, 1.0),
            super::follow(0.98, 30.0, 0.1)
        );
        assert_eq!(
            super::follow(0.98, 30.0, 0.001),
            super::follow(0.98, 30.0, 1.0 / 120.0)
        );
    }

    #[test]
    fn post_shader_compiles() {
        let module = naga::front::wgsl::parse_str(super::SHADER)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(super::SHADER)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap();
    }

    /// The glow layer joins the world in display values, held to 150, and
    /// the blur's first halving to the game codec's largest value.
    #[test]
    fn glows_merge_in_display_values() {
        let s = super::SHADER;
        assert!(s.contains(
            "min(pow(max(c.rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2)) + g, vec3<f32>(150.0))"
        ));
        assert!(s.contains("return vec4<f32>(pow(display, vec3<f32>(2.2)), c.a);"));
        assert!(s.contains("min(pow(c * 0.25, vec3<f32>(2.5)), vec3<f32>(codec_max()))"));
        // The codec's decode at 1: 1 + 159.375^1.85.
        let max = 0.375f64 * 2.6667 + (0.625f64 * 255.0).powf(1.85);
        assert!((max - 11_872.0).abs() < 2.0, "{max}");
        assert!(150f64.powf(2.2) < 65_504.0);
    }

    #[test]
    fn the_overlay_is_laid_out_by_view_direction() {
        use super::*;
        // A 90 degree view straight along +x, level: centre (0.5, 0.5),
        // reach 1 / 2 pi each way (the projection's scales are 1).
        let p = Mat4::perspective_rh(std::f32::consts::FRAC_PI_2, 1.0, 0.1, 100.0);
        let v = overlay_view(Vec3::X, &p);
        assert!((v[0] - 0.5).abs() < 1e-6 && (v[1] - 0.5).abs() < 1e-6);
        assert!((v[2] - 1.0 / std::f32::consts::TAU).abs() < 1e-5);
        assert!((v[3] - 1.0 / std::f32::consts::TAU).abs() < 1e-5);
        // Turned a quarter to +z: half a texture on. Straight up: 1.
        assert!((overlay_view(Vec3::Z, &p)[0] - 1.0).abs() < 1e-6);
        assert!((overlay_view(Vec3::Y, &p)[1] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_game_blur_passes_run_in_order_to_the_combine() {
        use super::*;

        let mut seen = vec![GAME_BLUR];
        for level in 0..LEVELS {
            for index in 0..3 {
                seen.push(level_pass(level, index));
            }
        }
        seen.push(COMBINE);
        let expected: Vec<usize> = (GAME_BLUR..=COMBINE).collect();
        assert_eq!(seen, expected);
        assert_eq!(ANTIALIAS, PASSES - 1);
        assert_eq!(MERGE + 1, ANTIALIAS);
        assert_eq!(COMBINE + 1, MERGE);
        const { assert!(ADAPT < GAME_BLUR) };
        // Each level halves the one before.
        for pair in LEVEL_DIVISORS.windows(2) {
            assert_eq!(pair[1], pair[0] * 2);
        }
    }

    #[test]
    fn the_antialiasing_takes_the_games_constants() {
        // shaders.bin PgAntiAliasingFP literals: a depth step of 0.035 of
        // the centre's depth across a pair marks an edge, and the edge
        // pixel moves 0.8 of the way to the average along it.
        assert_eq!(super::ANTIALIAS_STEP, 0.035);
        assert_eq!(super::ANTIALIAS_AMOUNT, 0.8);
        let s = super::SHADER;
        assert!(s.contains("fn fs_antialias"));
        assert!(s.contains("post.aa.x"));
        assert!(s.contains("post.aa.y"));
    }

    #[test]
    fn the_depth_of_field_takes_the_cameras_defaults() {
        // 0x821B6148: focus 0 to 0.1 m near, 100 to 300 m far, and 0.3
        // (so at least 1 - 2 x 0.3 sharp), as the composite (526) takes
        // them; the soft image back from the 2.5 power.
        let s = super::SHADER;
        let own = crate::Lighting::default().focus;
        assert_eq!(own, [0.0, 0.1, 100.0, 300.0, 0.3]);
        assert!((super::least_sharp(own[4]) - 0.4).abs() < 1e-6);
        // A script's full amount leaves nothing held sharp.
        assert_eq!(super::least_sharp(1.0), 0.0);
        assert!(s.contains("return max(post.dof.w, near * far);"));
        assert!(s.contains("vec3<f32>(0.4));\n            c = mix(soft, c, dof_sharpness(v.uv));"));
    }

    #[test]
    fn the_game_blur_takes_the_codes_levels() {
        use super::*;
        assert_eq!(LEVEL_DIVISORS, [2, 4, 8, 16]);
        assert_eq!(BLUR_ROUNDS, [0, 1, 2, 4]);
        // The island's default BloomBlurRadius, 0.556.
        let s = blur_spread(0.556);
        assert!((s[0] - 0.2224).abs() < 1e-5 && (s[1] - 0.4448).abs() < 1e-5);
        assert_eq!([s[2], s[3]], [0.45, 0.95]);
    }

    #[test]
    fn the_game_blur_keeps_the_shaders_weights() {
        // The blur's nine taps (018/019) and the combine's four levels
        // (017) each sum to one.
        let taps: f32 = 0.24 + 2.0 * (0.15 + 0.10 + 0.08 + 0.05);
        assert!((taps - 1.0).abs() < 1e-6);
        assert!((0.6f32 + 0.3 + 0.08 + 0.02 - 1.0).abs() < 1e-6);
        let shader = super::SHADER;
        assert!(shader.contains("array<f32, 5>(0.24, 0.15, 0.10, 0.08, 0.05)"));
        for weight in ["* 0.6", "* 0.3", "* 0.08", "* 0.02", "b.rgb * 1.2"] {
            assert!(shader.contains(weight), "{weight}");
        }
        // The compression reads the blurred luminance.
        assert!(shader.contains("min(min(lb, pow(lb, 0.7)), 10.0)"));
    }

    /// The 360's adaptation, as `fs_adapt` works it out with the default
    /// record (from a capture of its shaders): the frame's (Lgeo, Lpow)
    /// to the luminance adapted toward.
    fn adapt_target(lgeo: f32, lpow: f32) -> f32 {
        let (low, high) = (0.01f32, 0.8f32);
        let l = (lgeo + 0.1 * (lpow - lgeo)).clamp(low, high);
        let t = (l / low).ln() / (high / low).ln();
        l * (2.5 + t * (0.85 - 2.5))
    }

    /// The 360's tone map of a pixel whose own and local luminance are
    /// both `y`, under `adapted`, with the default record's numbers.
    fn toned(y: f32, adapted: f32) -> f32 {
        let ls = 0.4 * y / (adapted + 0.001);
        let lout = 0.8 * ls / (0.7 + ls.min(ls.powf(0.7)).min(10.0));
        ((lout - 0.145) * 1.95 + 0.145).clamp(0.0, 1.0)
    }

    #[test]
    fn exposure_follows_the_360s_metering() {
        // The capture's real 64 x 64 data: mean ln(L + 0.001) -1.9307,
        // mean L^2.5 0.028877. Real hardware adapts toward 0.2273, an
        // exposure of 0.4 / (0.2273 + 0.001) = 1.752.
        let (lgeo, lpow) = ((-1.9307f32).exp(), 0.028877f32.powf(0.4));
        assert!((lgeo - 0.1450).abs() < 1e-4 && (lpow - 0.2422).abs() < 1e-4);
        let target = adapt_target(lgeo, lpow);
        assert!((target - 0.2273).abs() < 2e-4, "{target}");
        assert!((0.4 / (target + 0.001) - 1.752).abs() < 2e-3);
        // Xenia's 1 x 1 is (1, 0): pinned near the 0.68 ceiling.
        assert!((adapt_target(1.0, 0.0) - 0.68).abs() < 1e-6);
        // Each frame keeps 0.98^(dt x 30.37): 0.979756 at a thirtieth.
        assert!((1.0 - super::follow(0.98, 30.3704, 1.0 / 30.0) - 0.979756).abs() < 1e-5);
        // The shader works it the same way.
        let shader = super::SHADER;
        assert!(shader.contains("mix(exp(both.x), pow(max(both.y, 0.0), 0.4), 0.1)"));
        assert!(shader.contains("log(l / low) / log(high / low)"));
        assert!(shader.contains("log(l + 0.001), pow(clamp(l, 0.0, 50.0), 2.5)"));
        assert!(shader.contains("vec3<f32>(0.299, 0.587, 0.114)"));
        assert_eq!(super::LUMINANCE, [64, 16, 4, 1]);
    }

    #[test]
    fn the_tone_map_lands_where_the_360s_does() {
        // The capture's worked outputs at the real adapted luminance
        // (exposure 1.752): local luminance 0.145, 0.25 and 0.5 to 0.278,
        // 0.463 and 0.729.
        let a = 0.2273;
        for (y, want) in [(0.145, 0.278), (0.25, 0.463), (0.5, 0.729)] {
            let got = toned(y, a);
            assert!((got - want).abs() < 2e-3, "{y}: {got}");
        }
        // And at Xenia's pinned 0.664: 0.035, 0.138 and 0.331.
        for (y, want) in [(0.145, 0.035), (0.25, 0.138), (0.5, 0.331)] {
            let got = toned(y, 0.6640625);
            assert!((got - want).abs() < 2e-3, "{y}: {got}");
        }
        let shader = super::SHADER;
        assert!(shader.contains("let ls = y * post.adapt.x / (a + 0.001);"));
        assert!(shader.contains("0.8 * ls / (0.7 + min(min(lb, pow(lb, 0.7)), 10.0))"));
        assert!(shader.contains("mix(vec3<f32>(post.limits.z), d, post.limits.w)"));
    }
}
