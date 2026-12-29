//! WGSL generated per vertex layout.
//!
//! Model vertex formats vary (positions as `float3` or `half4`, optional
//! normals, colours and texture coordinates), so each layout gets its own
//! vertex stage reading exactly the attributes it has and filling in
//! defaults for the rest. The fragment stage is shared text.

use std::fmt::Write;

use crate::buffer::{VertexFormat, VertexLayout, VertexSemantic};

/// Bind group 0: per frame. Must match `FrameUniforms` in `mod.rs`.
const COMMON: &str = r#"
// The materials' maps are one array of textures (see `maps`).
enable wgpu_binding_array;
struct Frame {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    sun_dir: vec4<f32>,
    // rgb: sunlight, a: 1 to sum light in display values
    // (`light_to_display`)
    sun_color: vec4<f32>,
    // rgb: sky and fog colour, a: fog density per metre
    sky: vec4<f32>,
    // Ambient light from +x, -x, +y, -y, +z, -z
    ambient_cube: array<vec4<f32>, 6>,
    // rgb: rim light colour, a: how far a surface turns away before it shows
    rim: vec4<f32>,
    // xyz: the way the camera looks, w: seconds (animation)
    view_dir: vec4<f32>,
    // World to each sun shadow cascade's clip space
    shadow: array<mat4x4<f32>, 4>,
    // View depth where each cascade ends (all 0: no shadows)
    shadow_splits: vec4<f32>,
    // Clip space back to the world
    inv_view_proj: mat4x4<f32>,
    // Haze: rgb Rayleigh scattering per metre (0: plain fog), a: the Mie
    // phase function's g
    rayleigh: vec4<f32>,
    // rgb: Mie scattering per metre, a: in-scattering multiplier
    mie: vec4<f32>,
    // x: extinction multiplier, y: Rayleigh scale height, z: Mie scale
    // height (metres), w: density of the air near the ground
    scatter: vec4<f32>,
    // Clouds: xyz each layer's scale, w coverage
    clouds: vec4<f32>,
    // xy: wind (x, z), z: clouds on (2: without fading towards the
    // horizon), w: how fast they darken with mass
    // (lit as the game's), negative for the earlier lighting
    wind: vec4<f32>,
    // The water's colour (rgb) and opacity (a) through none, a third, two
    // thirds and all of water_depth.y metres of it
    water_ramp: array<vec4<f32>, 4>,
    // x: the ramp is set, y: metres at its end
    water_depth: vec4<f32>,
    // rgb: scale on the clouds' colour, a: the thickest cloud's opacity
    cloud_tone: vec4<f32>,
    // The game's haze: x, y the first layer's force and 1 / its limit,
    // z, w the second's (all 0: the earlier haze)
    haze_layers: vec4<f32>,
    // x: the farthest the cloud deck is taken to be for the air in front
    // of it (0: wherever the ray meets it), yzw: a display colour what
    // the air keeps is tinted by (`through_air`; negative: none)
    deck: vec4<f32>,
    // x: surfaces take the sun's brightness without its hue
    // (`surface_sun`), y: scale on searchlight beams' alpha, z: ground
    // is summed in linear light, w: scale on the air in front of clouds
    surface: vec4<f32>,
    // x: the least cloud cover anywhere in the sky, y: a sky stage to
    // paint alone (1: the cloud before the air, 2: the cloud tone / 2,
    // 3: the sun's colour / 2, 4: the deck tint / 2, 5: the cloud after
    // the air, 6: cover as grey), z: the sea mirrors the cloud deck too,
    // w: the sea's glint keeps the sun's hue
    sky_fit: vec4<f32>,
    // Trial scales on the sea's glint: x strength, y power (0: the dusk
    // power), z least share of each wave kept however far, w the night
    // ramp's alpha
    glint_fit: vec4<f32>,
    // x: the cloud deck takes the sun's colour twice, as the game's (0:
    // once, `M2_DECK=old`), y: its Tone scales display values
    // (`M2_DECK=full`; see `deck_light`), z: half the width of the
    // cloud quad whose corners the sky's haze is taken at (`quad_air`;
    // 0: along each ray), w: the clouds take that haze too
    deck_fit: vec4<f32>,
    // x: water mirrors the scene drawn before it (0: `M2_SEA_MIRROR=off`),
    // y: scale on what it mirrors, z: how far it looks (metres; see
    // `scene_mirror`)
    mirror: vec4<f32>,
    // Point lights, two rows each: xyz position, w inner reach; rgb
    // colour (brightness included), a outer reach (0: none)
    lights: array<vec4<f32>, 96>,
    // x: how many of them
    light_info: vec4<f32>,
    // The sun's disc: rgb its colour (display values, 0 for none), w the
    // cosine of its angular radius
    sun_disc: vec4<f32>,
};

// The point lights' light on a surface at `p` facing `n`, summed as the
// game's shaders do: each light's colour times saturate(d * a + b) (1
// within its inner reach, 0 at its outer) times N.L. The colour is a
// display value, handed to the shaders as it is (0x821F9CC8).
fn point_lights(p: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    var reaching = 0;
    let count = i32(frame.light_info.x);
    for (var i = 0; i < count; i = i + 1) {
        let a = frame.lights[i * 2];
        let b = frame.lights[i * 2 + 1];
        let to = a.xyz - p;
        let away = dot(to, to);
        if away >= b.a * b.a {
            continue;
        }
        let d = sqrt(away);
        let reach = clamp((b.a - d) / max(b.a - a.w, 1e-3), 0.0, 1.0);
        let n_dot_l = max(dot(n, to / max(d, 1e-3)), 0.0);
        sum = sum + b.rgb * reach * n_dot_l;
        // As many as the game gives a model.
        reaching = reaching + 1;
        if reaching == 8 {
            break;
        }
    }
    return sum;
}

// The game lights surfaces in display values: the sun's colour times
// N.L and shadow, plus the ambient light, summed there. With
// frame.sun_color.a set, light is encoded to display values to be summed
// and the sum decoded; otherwise both are as they are.
fn light_to_display(c: vec3<f32>) -> vec3<f32> {
    if frame.sun_color.a < 0.5 {
        return c;
    }
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
}

// The sun's light on surfaces: its colour, or with frame.surface.x set
// its luminance alone, grey.
fn surface_sun() -> vec3<f32> {
    let c = frame.sun_color.rgb;
    if frame.surface.x > 0.5 {
        return vec3<f32>(dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)));
    }
    return c;
}

fn light_from_display(c: vec3<f32>) -> vec3<f32> {
    if frame.sun_color.a < 0.5 {
        return c;
    }
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.2));
}

// The ambient cube's light for normal `n`, its faces blended as display
// values when light is summed in them.
fn ambient_display(n: vec3<f32>) -> vec3<f32> {
    let n2 = n * n;
    return n2.x * light_to_display(select(frame.ambient_cube[1], frame.ambient_cube[0], n.x >= 0.0).rgb)
        + n2.y * light_to_display(select(frame.ambient_cube[3], frame.ambient_cube[2], n.y >= 0.0).rgb)
        + n2.z * light_to_display(select(frame.ambient_cube[5], frame.ambient_cube[4], n.z >= 0.0).rgb);
}

// The depth colour map at `metres` of water looked through.
fn water_ramp(metres: f32) -> vec4<f32> {
    let u = clamp(metres / frame.water_depth.y, 0.0, 1.0) * 3.0;
    let i = min(u32(u), 2u);
    return mix(frame.water_ramp[i], frame.water_ramp[i + 1u], u - f32(i));
}

struct Draw {
    world: mat4x4<f32>,
    // x: first palette matrix, y: palette length (0: not skinned),
    // z: first instance matrix, w: instance count (0: not instanced)
    skin: vec4<u32>,
    // xy: added to the texture coordinates (scrolling textures), z: the
    // varyings' `flags`
    uv: vec4<f32>,
    // Multiplies the surface's colour and alpha (a marker model's colour)
    tint: vec4<f32>,
    // In place of the material's direct light colour, when w is 1
    direct: vec4<f32>,
    // In place of the material's highlight colour, when w is 1
    specular: vec4<f32>,
    // In place of the material's ambient and emitted colours, when w is 1
    ambient: vec4<f32>,
    emissive: vec4<f32>,
    // The texture coordinates' transform, two rows over (u, v, 1), when
    // the first's w is 1
    uv_u: vec4<f32>,
    uv_v: vec4<f32>,
};

struct Material {
    color: vec4<f32>,
    // x: alpha cutoff, y: lit, z: vertex colour, w: fog
    params: vec4<f32>,
    // x: detail tiles per metre (0: none), y: fade-out distance,
    // z: soft edge, w: ground layers
    detail: vec4<f32>,
    // rgb: highlight colour (0: none), a: exponent
    specular: vec4<f32>,
    // x: specular map, y: normal map, z: normal x in alpha, w: ground
    maps: vec4<f32>,
    // rgb: direct light tint, w: a searchlight beam
    direct: vec4<f32>,
    // rgb: ambient light tint, w: ground detail strength
    ambient: vec4<f32>,
    // Ground: x, y: distance the colour map starts taking over and 1 / the
    // distance it takes; z, w: the same for the detail map fading out.
    // Anything else: x, y: the view depth its alpha is gone at and 1 / the
    // depth it goes over (0: it doesn't fade).
    ground: vec4<f32>,
    // Per ground layer, u then v as rows over world-space (x, y, z, 1).
    layer_uv: array<vec4<f32>, 8>,
    // rgb: emitted colour (0: none), w: scaled by the specular map's texel
    emissive: vec4<f32>,
    // x: reflection strength (0: none), y: Fresnel reflectance facing the
    // eye (negative: no Fresnel), z: takes the rim light, w: refraction
    // strength (0: none)
    reflection: vec4<f32>,
    // x: open water, y: scale on the sky it mirrors, z: on its waves,
    // w: how soon its waves fade with the pixel's size
    water: vec4<f32>,
    // Its maps' places in `maps`: base, detail, specular, normal (0: the
    // white stand-in)
    tex: vec4<u32>,
    // Its ground layers' places in `maps`
    layer_tex: vec4<u32>,
    // x: its base map's sampler in `samplers` (by filter, then v and u
    // clamped),
    // y: its base map's mip LOD bias (f32 bits)
    samp: vec4<u32>,
};

// The material's base map at `uv`, with the texture's own mip LOD bias as
// the 360 puts it in the fetch constant (0x82203958).
fn base_sample(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleBias(maps[materials[material_at].tex.x], samplers[materials[material_at].samp.x], uv, bitcast<f32>(materials[material_at].samp.y));
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var shadow_map: texture_depth_2d_array;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;
// What shiny surfaces mirror, in display values; one mip: none set.
@group(0) @binding(3) var reflection_map: texture_cube<f32>;
@group(0) @binding(4) var reflection_sampler: sampler;
// Every draw's uniforms, one after another, and per instance drawn, the
// draw it belongs to and which of its instances it is: a draw is drawn
// with its first slot as its first instance, so the instance index finds
// its slot, and no bind group changes between draws.
@group(1) @binding(0) var<storage, read> draws: array<Draw>;
@group(1) @binding(4) var<storage, read> slots: array<vec2<u32>>;
// The draw the vertex belongs to (set by the entry points).
var<private> draw: Draw;
@group(1) @binding(1) var<storage, read> palette: array<mat4x4<f32>>;
// Every texture a material uses, by the places its record names, and the
// samplers (bound once a pass: switching material sets only the record).
@group(2) @binding(0) var maps: binding_array<texture_2d<f32>>;
@group(2) @binding(1) var samplers: binding_array<sampler>;
// A window of the materials' records (`MATERIAL_WINDOW` of them, the most
// a uniform binding holds). A draw names its own (`Draw::uv_v.w`), so the
// group changes only as the draws move to another window.
@group(4) @binding(0) var<uniform> materials: array<Material, 184>;
// The record of the fragment's draw (set by the entry points).
var<private> material_at: u32;
// Depth of what was drawn before the water (reversed: 0 is nothing).
@group(3) @binding(0) var scene_depth: texture_depth_2d;
@group(3) @binding(1) var scene_color: texture_2d<f32>;

struct Varyings {
    // Invariant: the depth pre-pass and the shading after it place every
    // vertex alike, so the depths they test agree exactly.
    @builtin(position) @invariant clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) color: vec4<f32>,
    // xyz: world-space tangent (0: none), w: handedness
    @location(4) tangent: vec4<f32>,
    // The air between eye and vertex, as the game computes it per vertex:
    // rgb light it adds, a: fraction of the surface's light it keeps
    @location(5) haze: vec4<f32>,
    // The draw's tint (see `Draw`)
    @location(6) tint: vec4<f32>,
    // Its beams shine whatever the hour (see `Draw`)
    // 1: its beams shine whatever the hour, 2: it changed place since the
    // last frame, 4: it blends on display values
    @location(7) @interpolate(flat) flags: f32,
    // The draw's material values in place of its material's (see `Draw`)
    @location(8) @interpolate(flat) over_direct: vec4<f32>,
    @location(9) @interpolate(flat) over_specular: vec4<f32>,
    // Negative: the material's own
    @location(10) @interpolate(flat) over_opacity: f32,
    @location(11) @interpolate(flat) over_ambient: vec4<f32>,
    @location(12) @interpolate(flat) over_emissive: vec4<f32>,
    // Its place in `materials`
    @location(13) @interpolate(flat) material: u32,
    // The instance's own opacity ([`crate::instance_with_opacity`]), 1
    // when not instanced
    @location(14) @interpolate(flat) instance_opacity: f32,
};
"#;

const FRAGMENT: &str = r#"
// The material's direct light colour, highlight colour and opacity, or
// the draw's in their place (a material animation's).
fn surface_direct(v: Varyings) -> vec3<f32> {
    return select(materials[material_at].direct.rgb, v.over_direct.rgb, v.over_direct.w > 0.5);
}
fn surface_specular(v: Varyings) -> vec3<f32> {
    return select(materials[material_at].specular.rgb, v.over_specular.rgb, v.over_specular.w > 0.5);
}
fn surface_ambient(v: Varyings) -> vec3<f32> {
    return select(materials[material_at].ambient.rgb, v.over_ambient.rgb, v.over_ambient.w > 0.5);
}
fn surface_emissive(v: Varyings) -> vec3<f32> {
    return select(materials[material_at].emissive.rgb, v.over_emissive.rgb, v.over_emissive.w > 0.5);
}
fn surface_opacity(v: Varyings) -> f32 {
    return select(materials[material_at].color.a, v.over_opacity, v.over_opacity >= 0.0) * v.instance_opacity;
}
// The game's ambient cube: each axis's face, picked by the normal's sign,
// weighted by that component squared.
fn ambient_light(n: vec3<f32>) -> vec3<f32> {
    let n2 = n * n;
    return n2.x * select(frame.ambient_cube[1], frame.ambient_cube[0], n.x >= 0.0).rgb
        + n2.y * select(frame.ambient_cube[3], frame.ambient_cube[2], n.y >= 0.0).rgb
        + n2.z * select(frame.ambient_cube[5], frame.ambient_cube[4], n.z >= 0.0).rgb;
}

fn hazy() -> bool {
    return dot(frame.rayleigh.rgb, vec3<f32>(1.0)) > 0.0;
}

// Whether the haze is the game's two layers (`game_air`).
fn game_haze() -> bool {
    return hazy() && (frame.haze_layers.y > 0.0 || frame.haze_layers.w > 0.0);
}

// The mean density along a path between heights a and b of a layer whose
// density falls linearly from 1 at height 0 to nothing at 1 / k, as the
// game's vertex shaders reckon it (exactly, for a straight path).
fn layer_density(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return 0.0;
    }
    let lo = min(min(a, b) * k, 1.0);
    let hi = min(max(a, b) * k, 1.0);
    let dh = abs(b - a) * k;
    if dh < 1e-4 {
        return 1.0 - lo;
    }
    return (hi - lo) / dh * (1.0 - (lo + hi) * 0.5);
}

// The air's Mie scattering towards the eye per unit of its scattering
// (frame.mie), for red, green and blue: the game's code hands its
// shaders a table of its own, (1.3337875e-3, 1.7344574e-3, 2.4976188e-3)
// against its Mie scattering (5.740597e-3, 7.3996866e-3, 1.0514312e-2),
// rather than 1 / (4 pi). From the 360 code (0x821B51F0, 0x821B5728).
const MIE_ANGULAR: vec3<f32> = vec3<f32>(0.232343, 0.234396, 0.237544);

// The air between the eye and p as the game's vertex shaders have it: the
// light it adds (rgb), in display values, and the share of p's light it
// keeps (a). Both layers scatter with the same coefficients, weighted by
// their force times mean density over the straight path; the sun's colour
// lights it, through a Rayleigh phase and the code's Mie phase,
// (1 - g^2) (1 + g + 2 g mu)^-1.5, mu the cosine between the ways to
// the eye and to the sun,
// held at 0 or below (constants from the 360 code, 0x821B587C..A0).
fn game_air(p: vec3<f32>) -> vec4<f32> {
    let eye = frame.eye.xyz;
    let d = distance(p, eye);
    let l = frame.haze_layers;
    let rho = l.x * layer_density(p.y, eye.y, l.y) + l.z * layer_density(p.y, eye.y, l.w);
    let beta = max(frame.rayleigh.rgb + frame.mie.rgb, vec3<f32>(1e-12));
    let e = exp(-rho * beta * d);
    let v = (eye - p) / max(d, 1e-3);
    let mu = min(dot(v, -normalize(frame.sun_dir.xyz)), 0.0);
    let g = frame.rayleigh.a;
    let phase = frame.rayleigh.rgb * (0.0596831 * (1.0 + mu * mu))
        + frame.mie.rgb * MIE_ANGULAR * ((1.0 - g * g)
            / pow(max(1.0 + g + 2.0 * g * mu, 1e-4), 1.5));
    let add = phase / beta * (1.0 - e) * light_to_display(frame.sun_color.rgb) * frame.mie.a;
    return vec4<f32>(add, dot(e, vec3<f32>(1.0 / 3.0)) * frame.scatter.x);
}

// The game's sky dome: a unit sphere stretched to these half-sizes
// (metres, x y z) about the eye (from the 360 code: the sky object's
// constant `Matrix_`, set to (20000, 10000, 20000) at 0x821D0A28; its
// 65 x 65 sphere is built at 0x821CDD70).
const SKY_DOME: vec3<f32> = vec3<f32>(20000.0, 10000.0, 20000.0);

// The sky along the unit ray r, in display values, as the game's sky
// shaders colour the dome: the install's vertex shader 417 (the only one
// with the sky's `Matrix` constant) hands its pixel shader the sunlight
// the air keeps (E * dirLightColor * ScatteringTermMultiplier.x) and the
// air's in-scattering; pixel shader 416 adds half the first to the
// second, held within 1e-5 and 30000. Inferred: that 416 is the sky's
// pixel shader. The other reading of the pair, 482, keeps the in-scattering
// alone (and may be the sun's or the reflected sky's); footage of an
// in-scattering-only sky ran darker than the game's.
fn game_sky(r: vec3<f32>) -> vec3<f32> {
    let eye = frame.eye.xyz;
    let p = eye + r / max(length(r / SKY_DOME), 1e-6);
    let d = distance(p, eye);
    let l = frame.haze_layers;
    let rho = l.x * layer_density(p.y, eye.y, l.y) + l.z * layer_density(p.y, eye.y, l.w);
    let beta = max(frame.rayleigh.rgb + frame.mie.rgb, vec3<f32>(1e-12));
    let e = exp(-rho * beta * d);
    let keep = 0.5 * e * light_to_display(frame.sun_color.rgb) * frame.scatter.x;
    return clamp(keep + game_air(p).rgb, vec3<f32>(1e-5), vec3<f32>(30000.0));
}

// The air in front of the cloud deck along the unit ray r as the game's
// sky has it: its cloud quad's vertex shader (025) reckons the haze
// (`game_air`) at the quad's vertices and the pixels between take it
// blended across the quad, so the sky overhead is about as hazy as the
// far corners, not the thin air straight up. The quad is taken as one
// square centred under the eye at the deck's height, `frame.deck_fit.z`
// metres each way from the middle (its vertices and size come from code:
// fitted to footage's open sky); rays past its edge take the edge's.
fn quad_air(r: vec3<f32>) -> vec4<f32> {
    let half = frame.deck_fit.z;
    let up = max(r.y, 1e-3);
    let at = clamp(r.xz * (CLOUD_HEIGHT / up), vec2<f32>(-half), vec2<f32>(half));
    let t = at / (2.0 * half) + 0.5;
    let e = frame.eye.xyz;
    let y = e.y + CLOUD_HEIGHT;
    let a00 = game_air(vec3<f32>(e.x - half, y, e.z - half));
    let a10 = game_air(vec3<f32>(e.x + half, y, e.z - half));
    let a01 = game_air(vec3<f32>(e.x - half, y, e.z + half));
    let a11 = game_air(vec3<f32>(e.x + half, y, e.z + half));
    return mix(mix(a00, a10, t.x), mix(a01, a11, t.x), t.y);
}

// Whether the sky's haze is the cloud quad's (`quad_air`).
fn quad_sky() -> bool {
    return game_haze() && frame.deck_fit.z > 0.0;
}

// The light at rgb seen through air h (`haze_terms`): with the game's
// haze, blended in display values as its shaders do.
fn through_air(rgb: vec3<f32>, h: vec4<f32>) -> vec3<f32> {
    if game_haze() {
        var keep = vec3<f32>(h.a);
        if frame.deck.y >= 0.0 {
            keep = keep * frame.deck.yzw;
        }
        return light_from_display(light_to_display(rgb) * keep + h.rgb);
    }
    return rgb * h.a + h.rgb;
}

// Sunlight scattered towards the eye per unit of scattering, for a ray
// whose angle to the sun has cosine c, weighted by how much of the
// scattering along it is Rayleigh (tr) and Mie (tm): Hoffman and
// Preetham's in-scattering, as the game's vertex shaders compute it.
fn inscatter(c: f32, tr: vec3<f32>, tm: vec3<f32>) -> vec3<f32> {
    let g = frame.rayleigh.a;
    let rayleigh = 0.0596831 * (1.0 + c * c);
    let mie = MIE_ANGULAR * ((1.0 - g * g) / pow(max(1.0 + g - 2.0 * g * c, 1e-4), 1.5));
    let t = max(tr + tm, vec3<f32>(1e-9));
    return (tr * rayleigh + tm * mie) / t * frame.sun_color.rgb * frame.mie.a;
}

// The sky along the unit ray r: the haze's in-scattering through the air
// above, the path longer towards the horizon. Without haze settings, the
// flat sky colour.
fn sky(r: vec3<f32>) -> vec3<f32> {
    if !hazy() {
        return frame.sky.rgb;
    }
    if game_haze() {
        return light_from_display(game_sky(r));
    }
    // Flat-earth path through each layer, kept finite at the horizon.
    let mu = max(r.y, 0.0) + 0.035;
    let tr = frame.rayleigh.rgb * frame.scatter.y / mu;
    let tm = frame.mie.rgb * frame.scatter.z / mu;
    let c = dot(r, -normalize(frame.sun_dir.xyz));
    return inscatter(c, tr, tm) * (1.0 - exp(-(tr + tm)));
}

// The air between the eye and a height `h` metres above it along r: the
// light it adds (rgb) and the share it keeps of what lies there (a), as
// `sky` but only through the layers below h.
fn sky_below(r: vec3<f32>, h: f32) -> vec4<f32> {
    let mu = max(r.y, 0.0) + 0.035;
    let tr = frame.rayleigh.rgb * frame.scatter.y * (1.0 - exp(-h / frame.scatter.y)) / mu;
    let tm = frame.mie.rgb * frame.scatter.z * (1.0 - exp(-h / frame.scatter.z)) / mu;
    let c = dot(r, -normalize(frame.sun_dir.xyz));
    let keep = exp(-(tr + tm));
    return vec4<f32>(inscatter(c, tr, tm) * (1.0 - keep), dot(keep, vec3<f32>(1.0 / 3.0)));
}

// The surface colour rgb at p seen through the air from the eye: the
// game's extinction and in-scattering, or plain exponential fog.
fn haze(rgb: vec3<f32>, p: vec3<f32>) -> vec3<f32> {
    return through_air(rgb, haze_terms(p));
}

// What the air between the eye and p adds (rgb) and keeps (a).
fn haze_terms(p: vec3<f32>) -> vec4<f32> {
    let d = distance(p, frame.eye.xyz);
    if !hazy() {
        if frame.sky.a <= 0.0 {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        }
        let f = exp(-frame.sky.a * d);
        return vec4<f32>(frame.sky.rgb * (1.0 - f), f);
    }
    if game_haze() {
        return game_air(p);
    }
    // What the air takes away over d, and what it adds: the light the sky
    // shows along the same line (looking down, the sky at the horizon),
    // so distant land fades into the sky behind it.
    let e = exp(-(frame.rayleigh.rgb + frame.mie.rgb) * d * frame.scatter.x * frame.scatter.w);
    let r = (p - frame.eye.xyz) / max(d, 1e-3);
    let keep = dot(e, vec3<f32>(0.3333));
    return vec4<f32>(sky(normalize(vec3<f32>(r.x, max(r.y, 0.0), r.z))) * (1.0 - e), keep);
}

// What a reflection sees along r where no cube is set (the game's is
// `reflection_map`): the sky above, the ground's light below.
fn environment(r: vec3<f32>) -> vec3<f32> {
    let horizon = select(mix(frame.sky.rgb, vec3<f32>(1.0), 0.35), sky(vec3<f32>(r.x, 0.0, r.z)), hazy());
    if r.y >= 0.0 {
        if hazy() {
            return mirrored_sky(r);
        }
        return mix(horizon, frame.sky.rgb, sqrt(r.y));
    }
    return mix(horizon * 0.6, frame.ambient_cube[3].rgb, sqrt(-r.y));
}

// Height of the cloud deck (metres). Invented: the game's comes from
// code.
const CLOUD_HEIGHT: f32 = 1500.0;

// The sea glint's power before night falls (see `fs_main`): fitted.
const DUSK_GLINT_POWER: f32 = 20.0;

// The cloud deck's own light along the unit ray r where the cloud there
// has mass `mass` (0 to 1): sunlight through the game's phase, darkened by
// the mass, in the record's cloud tone.
fn deck_light(r: vec3<f32>, mass: f32) -> vec3<f32> {
    let l = -normalize(frame.sun_dir.xyz);
    let c = dot(r, l);
    var cloud: vec3<f32>;
    if frame.wind.w >= 0.0 {
        // As the game's: sunlight alone, through a Cornette-Shanks
        // phase (its g taken from the haze's; the cloud's own is not
        // known), divided by 1 + mass * darkness, the mass here the
        // cloud's opacity before it fades towards the horizon.
        let g = frame.rayleigh.a;
        let phase = 1.5 * (1.0 - g * g) / (2.0 + g * g) * (1.0 + c * c)
            / pow(1.0 + g * g - 2.0 * g * c, 1.5);
        // The game's cloud pixel shader (023) lights a colour constant
        // and its vertex shader (025) multiplies the result by the air's
        // E * dirLightColor, so the sun's colour comes in twice: once
        // here, once in the air's tint (`through_air`). Round ED: dusk
        // sky B/R .84 -> .78 at the villa (console .69-.77), .90 -> .87
        // on the boat (PC ~.79); night sky top L80 -> 74 (Xbox 81).
        // `M2_DECK=old` divides the sun by the air's tint, so it comes in
        // once. `M2_DECK=full` also takes Tone over display values, as
        // the game's shaders sum them (inferred: boat .81, but night top
        // L64, B/R 2.42 against Xbox 1.49).
        var sun = frame.sun_color.rgb;
        var tone = light_from_display(frame.cloud_tone.rgb);
        if frame.deck_fit.y < 0.5 {
            tone = frame.cloud_tone.rgb;
        }
        if frame.deck_fit.x < 0.5 {
            if frame.deck.y >= 0.0 && game_haze() {
                sun = sun / max(light_from_display(frame.deck.yzw), vec3<f32>(1e-3));
            }
        }
        cloud = sun * (1.0 + phase) / (1.0 + mass * frame.wind.w) * tone;
        return cloud;
    } else {
        // Lit by the sun, brighter looking towards it; thicker cloud
        // is darker underneath.
        let lit = frame.sun_color.rgb * (0.5 + 0.5 * pow(max(c, 0.0), 4.0)) * mix(1.0, 0.7, mass);
        cloud = lit + frame.ambient_cube[2].rgb * 0.5;
    }
    cloud = cloud * frame.cloud_tone.rgb;
    return cloud;
}

// The deck's light `cloud` along r as seen through the air in front of it.
fn deck_through_air(cloud_in: vec3<f32>, r: vec3<f32>) -> vec3<f32> {
    var cloud = cloud_in;
    let up = max(r.y, 0.03);
    if frame.wind.w >= 0.0 && game_haze() {
        // As the game's, the air between the eye and the deck dims the
        // cloud and adds its own light in front of it.
        var reach = CLOUD_HEIGHT / up;
        if frame.deck.x > 0.0 {
            reach = min(reach, frame.deck.x);
        }
        var air = game_air(frame.eye.xyz + r * reach);
        if quad_sky() && frame.deck_fit.w > 0.5 {
            air = quad_air(r);
        }
        air = vec4<f32>(air.rgb * frame.surface.w, 1.0 - frame.surface.w * (1.0 - air.a));
        cloud = through_air(cloud, air);
    } else if frame.wind.w >= 0.0 && hazy() {
        let air = sky_below(r, CLOUD_HEIGHT);
        cloud = cloud * air.a + air.rgb;
    }
    // Thin veils: the game's footage shows a hazy sky with little
    // solid cloud.
    return cloud;
}

// The sky along r as the sea mirrors it: the haze, and over it the cloud
// deck at its mean cover (the coverage), its noise left out since ripples
// blur the mirror. The game's water mirrors a render of the sky, deck
// included; that the mean cover stands in for the blurred deck is
// inferred, and it made the night sea 3-5x too bright, so the deck is
// mirrored only with `M2_SEA_SKY=deck`.
fn mirrored_sky(r: vec3<f32>) -> vec3<f32> {
    var rgb = sky(r);
    if frame.wind.z > 0.5 && r.y > 0.0 && frame.sky_fit.z > 0.5 {
        let cover = clamp(frame.clouds.w, 0.0, 1.0);
        let cloud = deck_through_air(deck_light(r, cover), r);
        rgb = mix(rgb, cloud, cover * frame.cloud_tone.a);
    }
    return rgb;
}

// The scene drawn before the water as mirrored from p along the unit ray
// r: its colour, and how much of it to take (0 where the ray finds
// nothing). The game's water mirrors a planar render of the scene, sky
// and all (its ReflectionMap, sampled in screen space); here the frame's
// own colour stands in for that render, found by marching the ray
// through the depth beneath in steps that lengthen with distance. What
// lies off screen or past `frame.mirror.z` is left to the sky.
fn scene_mirror(p: vec3<f32>, r: vec3<f32>) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(scene_depth));
    let reach = frame.mirror.z;
    var t = 0.5;
    var last = 0.0;
    for (var i = 0; i < 48; i = i + 1) {
        if t > reach {
            break;
        }
        let c = frame.view_proj * vec4<f32>(p + r * t, 1.0);
        if c.w <= 0.0 {
            break;
        }
        let ndc = c.xyz / c.w;
        if any(abs(ndc.xy) > vec2<f32>(1.0)) {
            break;
        }
        let px = vec2<i32>(vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * size);
        let d = textureLoad(scene_depth, px, 0);
        // Depth runs from 1 near to 0 far: the scene lies in front of the
        // ray's point here.
        if d > ndc.z {
            let s = frame.inv_view_proj * vec4<f32>(ndc.xy, d, 1.0);
            let behind = distance(p + r * t, frame.eye.xyz) - distance(s.xyz / s.w, frame.eye.xyz);
            if behind < (t - last) * 1.5 + 0.3 {
                // Narrowed down to where the ray meets it.
                var lo = last;
                var hi = t;
                for (var j = 0; j < 5; j = j + 1) {
                    let mid = 0.5 * (lo + hi);
                    let m = frame.view_proj * vec4<f32>(p + r * mid, 1.0);
                    let mn = m.xyz / m.w;
                    let mp = vec2<i32>(vec2<f32>(mn.x * 0.5 + 0.5, 0.5 - mn.y * 0.5) * size);
                    if textureLoad(scene_depth, mp, 0) > mn.z {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                let h = frame.view_proj * vec4<f32>(p + r * hi, 1.0);
                let hn = h.xy / h.w;
                let hp = clamp(
                    vec2<i32>(vec2<f32>(hn.x * 0.5 + 0.5, 0.5 - hn.y * 0.5) * size),
                    vec2<i32>(0),
                    vec2<i32>(size) - 1,
                );
                // Faded towards the screen's edges and the far end.
                let edge = 1.0 - smoothstep(0.85, 1.0, max(abs(hn.x), abs(hn.y)));
                let far = 1.0 - smoothstep(0.8 * reach, reach, hi);
                return vec4<f32>(textureLoad(scene_color, hp, 0).rgb, edge * far);
            }
        }
        last = t;
        t = t + t * 0.15 + 0.25;
    }
    return vec4<f32>(0.0);
}

// How much sunlight reaches p (0 to 1), from the shadow cascade its view
// depth falls in. From the 360 code (its shaders, read line by line): p is
// compared where it is, not moved along its normal (the bias is all in the
// maps, `shadow::BIAS`). Models and the ground (`PgDiffFP`,
// `PgTerrainMeshFP2D`) weigh nine compared texels by where p lies between
// them, a box two texels wide: the same sum as four blended samples half a
// texel out. Water (`PgWaterFP`) blends the four texels round p alone.
fn sunlight(p: vec3<f32>, water: bool) -> f32 {
    let last = frame.shadow_splits.w;
    if last <= 0.0 {
        return 1.0;
    }
    let depth = dot(p - frame.eye.xyz, frame.view_dir.xyz);
    var i = 0u;
    while i < 4u && depth >= frame.shadow_splits[i] {
        i = i + 1u;
    }
    if i >= 4u {
        return 1.0;
    }
    let c = frame.shadow[i] * vec4<f32>(p, 1.0);
    let uv = vec2<f32>(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
    if any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || c.z > 1.0 {
        return 1.0;
    }
    let texel = 1.0 / f32(textureDimensions(shadow_map).x);
    var lit = 0.0;
    if water {
        lit = textureSampleCompareLevel(shadow_map, shadow_sampler, uv, i, c.z);
    } else {
        lit = 0.25 * (
            textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(-0.5, -0.5) * texel, i, c.z)
            + textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(0.5, -0.5) * texel, i, c.z)
            + textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(-0.5, 0.5) * texel, i, c.z)
            + textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(0.5, 0.5) * texel, i, c.z)
        );
    }
    // Fades out over the last 50 m, as the game's
    // (0x821B5728, 50 at 0x820B7FB8).
    let fade = clamp((last - depth) / 50.0, 0.0, 1.0);
    return mix(1.0, lit, fade);
}

// The sea's waves: direction (radians) and wavelength (metres); each one's
// amplitude is its wavelength over 100. From the 360 code: the 20 waves
// `Water_BuildWaves` (0x821D1B48) builds into its wave table, each a
// deep-water wave under g = 9.18 (`m2_engine::sea`, which keeps the same
// table for the sea's height). The 360 packs all 20 into its water
// shader's one `Waves` constant (0x821D7610); how that shader sums them is
// not readable, so this sums their slopes.
var<private> WAVES: array<vec2<f32>, 20> = array<vec2<f32>, 20>(
    vec2<f32>(0.319, 14.52),
    vec2<f32>(-0.473, 12.24),
    vec2<f32>(-0.297, 6.54),
    vec2<f32>(-0.187, 6.06),
    vec2<f32>(0.627, 5.04),
    vec2<f32>(0.055, 4.08),
    vec2<f32>(0.209, 3.66),
    vec2<f32>(-0.165, 3.54),
    vec2<f32>(-0.627, 3.24),
    vec2<f32>(-0.132, 3.06),
    vec2<f32>(0.638, 2.82),
    vec2<f32>(-0.253, 2.52),
    vec2<f32>(0.011, 2.34),
    vec2<f32>(-0.253, 2.04),
    vec2<f32>(-0.990, 2.04),
    vec2<f32>(0.627, 1.68),
    vec2<f32>(-0.825, 1.50),
    vec2<f32>(-0.561, 1.26),
    vec2<f32>(0.022, 1.08),
    vec2<f32>(0.176, 0.96),
);

// The sea's normal at p (world x, z) after t seconds: the slope of the
// 360's waves, each lifting the water by -A cos(k (sin a x + cos a z) -
// w t) as its `Water_SampleHeight` (0x821D1498) gives the first. Waves
// too short for a pixel `footprint` metres wide fade out as the game's do
// (its sat(2 - pixel length * OOWavelengthScale), PC round X), the scale
// taken as materials[material_at].water.w over the wavelength (inferred).
fn sea_normal(p: vec2<f32>, t: f32, footprint: f32) -> vec3<f32> {
    var slope = vec2<f32>(0.0);
    for (var i = 0u; i < 20u; i = i + 1u) {
        let w = WAVES[i];
        let dir = vec2<f32>(sin(w.x), cos(w.x));
        let k = 6.2831853 / w.y;
        let amplitude = w.y * 0.01;
        let theta = k * dot(dir, p) - sqrt(9.18 * k) * t;
        let fade = max(clamp(2.0 - materials[material_at].water.w * footprint / w.y, 0.0, 1.0), frame.glint_fit.z);
        // d/dp of -A cos(theta) is A k sin(theta) along the wave.
        slope = slope + dir * (amplitude * materials[material_at].water.z * k * fade * sin(theta));
    }
    return normalize(vec3<f32>(-slope.x, 1.0, -slope.y));
}

fn layer_uv(i: u32, p: vec4<f32>) -> vec2<f32> {
    return vec2<f32>(dot(materials[material_at].layer_uv[i * 2u], p), dot(materials[material_at].layer_uv[i * 2u + 1u], p));
}

// A surface's colour, light included, and its alpha, before the air it is
// seen through.
fn surface(v: Varyings) -> vec4<f32> {
    let ground = materials[material_at].maps.w > 0.5;
    let water = materials[material_at].water.x > 0.5;
    // Water's map is its foam, which it samples for itself below.
    let base_texel = base_sample(v.uv);
    var base = select(base_texel, vec4<f32>(1.0), water) * vec4<f32>(materials[material_at].color.rgb, surface_opacity(v));
    let ao = materials[material_at].params.z > 0.5 && !ground;
    if ao {
        base.a = base.a * v.color.a;
    }
    if !ground && materials[material_at].ground.y > 0.0 {
        // Not from `clip.w`: WGSL has 1 / the view depth there, but
        // Direct3D gives the depth itself.
        let depth = dot(v.world_pos - frame.eye.xyz, frame.view_dir.xyz);
        base.a = base.a * clamp((materials[material_at].ground.x - depth) * materials[material_at].ground.y, 0.0, 1.0);
    }
    // The 360's alpha test passes alpha above its reference only (func
    // GREATER); a cutoff of 0 tests nothing.
    if materials[material_at].params.x > 0.0 && base.a <= materials[material_at].params.x {
        discard;
    }
    var rgb = base.rgb;
    let dist = distance(v.world_pos, frame.eye.xyz);
    let footprint = length(fwidth(v.world_pos.xz));
    var water_alpha = 1.0;
    // Each map is sampled only by materials that use it. The branches
    // test the material alone, the same for every pixel of a draw, so
    // the control flow stays uniform (derivatives need it) and each
    // sample is what it was when every map was sampled for every pixel
    // (a 1440p frame spent ~9 ms of its world pass shading, measured).
    let p = vec4<f32>(v.world_pos, 1.0);
    var t0 = vec3<f32>(0.0);
    var t1 = vec3<f32>(0.0);
    var t2 = vec3<f32>(0.0);
    var t3 = vec3<f32>(0.0);
    if ground {
        t0 = textureSample(maps[materials[material_at].layer_tex.x], samplers[0], layer_uv(0u, p)).rgb;
        t1 = textureSample(maps[materials[material_at].layer_tex.y], samplers[0], layer_uv(1u, p)).rgb;
        t2 = textureSample(maps[materials[material_at].layer_tex.z], samplers[0], layer_uv(2u, p)).rgb;
        t3 = textureSample(maps[materials[material_at].layer_tex.w], samplers[0], layer_uv(3u, p)).rgb;
    }
    let detail_uv = v.world_pos.xz * materials[material_at].detail.x;
    var detail_texel = vec3<f32>(0.0);
    if materials[material_at].detail.x > 0.0 {
        detail_texel = textureSample(maps[materials[material_at].tex.y], samplers[0], detail_uv).rgb;
    }
    if ground {
        // As the game's terrain shaders: the vertex colour weights the
        // tiled layers (r the first), the colour map makes up any shortfall
        // and takes over with distance, and the detail map adds signed
        // grain up close.
        let layers = materials[material_at].detail.w;
        let c = v.color * vec4<f32>(1.0, select(0.0, 1.0, layers > 1.5), select(0.0, 1.0, layers > 2.5), select(0.0, 1.0, layers > 3.5));
        let s = select(0.0, c.x + c.y + c.z + c.w, layers > 0.5);
        let w_global = clamp(max((dist - materials[material_at].ground.x) * materials[material_at].ground.y, 1.0 - s), 0.0, 1.0);
        let w = c * clamp((1.0 - w_global) / (s + 1e-5), 0.0, 1.0);
        // The game sums these as sampled, display values; ours are
        // decoded to linear light, so the sum is made in display values
        // too, where the grain's size is the game's (the grain added to
        // linear colours came out twice as strong on dark ground).
        // `M2_GROUND_SPACE=linear` sums in linear light as before.
        let display = frame.surface.z < 0.5;
        let e = select(vec3<f32>(1.0), vec3<f32>(1.0 / 2.2), display);
        rgb = pow(max(base.rgb, vec3<f32>(0.0)), e) * w_global
            + pow(t0, e) * w.x + pow(t1, e) * w.y + pow(t2, e) * w.z + pow(t3, e) * w.w;
        if materials[material_at].detail.x > 0.0 {
            let w_detail = clamp(1.0 - (dist - materials[material_at].ground.z) * materials[material_at].ground.w, 0.0, 1.0);
            rgb = max(rgb + 2.0 * materials[material_at].ambient.w * (detail_texel - 0.5) * w_detail, vec3<f32>(0.0));
        }
        rgb = pow(rgb, 1.0 / e);
    } else if materials[material_at].detail.x > 0.0 {
        // Each texel against the map's average (its smallest mip), so the
        // base colour keeps its brightness.
        let mean = textureSampleLevel(maps[materials[material_at].tex.y], samplers[0], detail_uv, 16.0).rgb;
        let fade = clamp(1.0 - dist / materials[material_at].detail.y, 0.0, 1.0);
        rgb = rgb * mix(vec3<f32>(1.0), detail_texel / max(mean, vec3<f32>(0.05)), fade);
    }
    var spec_texel = vec3<f32>(1.0);
    if materials[material_at].maps.x > 0.5 || materials[material_at].emissive.w > 0.5 {
        spec_texel = textureSample(maps[materials[material_at].tex.z], samplers[materials[material_at].samp.x], v.uv).rgb;
    }
    var normal_texel = vec4<f32>(0.0);
    if materials[material_at].maps.y > 0.5 {
        normal_texel = textureSample(maps[materials[material_at].tex.w], samplers[materials[material_at].samp.x], v.uv);
    }
    // Highlight and reflection, added after any ambient occlusion.
    var shine = vec3<f32>(0.0);
    var spec_light = vec3<f32>(0.0);
    // The reflection, in display values.
    var mirrored = vec3<f32>(0.0);
    if water {
        // As the game's water: the body colour lit by sun and sky, the sky
        // mirrored over it by Schlick's Fresnel (water reflects 2% facing
        // the eye), and a tight sun glint.
        let n = sea_normal(v.world_pos.xz, frame.view_dir.w, footprint);
        let view = normalize(frame.eye.xyz - v.world_pos);
        let l = -normalize(frame.sun_dir.xyz);
        // The shadow maps are read only where the sun can light the
        // surface: everything shade scales is zero where it can't.
        var shade = 1.0;
        if dot(n, l) > 0.0 {
            shade = sunlight(v.world_pos, true);
        }
        // What lies beneath: the seabed's point from the depth drawn
        // before the water. How much farther into the view it lies than
        // the surface is what the game's water shader goes by (its
        // linear depths' difference), for the body's colour and opacity,
        // the foam and the fade alike.
        var depth = 1000.0;
        var through = 1000.0;
        let size = vec2<f32>(textureDimensions(scene_depth));
        let below = textureLoad(scene_depth, vec2<i32>(v.clip.xy), 0);
        if below > 0.0 {
            let ndc = vec2<f32>(v.clip.x / size.x * 2.0 - 1.0, 1.0 - v.clip.y / size.y * 2.0);
            let q = frame.inv_view_proj * vec4<f32>(ndc, below, 1.0);
            let bed = q.xyz / q.w;
            depth = max(v.world_pos.y - bed.y, 0.0);
            through = max(dot(bed - v.world_pos, frame.view_dir.xyz), 0.0);
        }
        // Sun and ambient summed as the game's water shader does (in
        // display values when surfaces are lit so), each scaled by the
        // material's diffuse and ambient colours.
        let light = light_from_display(
            light_to_display(surface_sun()) * (max(dot(n, l), 0.0) * shade) * surface_direct(v)
                + ambient_display(n) * surface_ambient(v),
        );
        let shallow = vec3<f32>(0.09, 0.30, 0.34);
        var body = mix(shallow, base.rgb, 1.0 - exp(-depth / 5.0)) * light;
        var opacity = 1.0 - exp(-through * 0.2);
        if frame.water_depth.x > 0.5 {
            // The atmosphere's depth colour map, by the water looked
            // through.
            let ramp = water_ramp(through);
            body = ramp.rgb * light;
            opacity = ramp.a;
        }
        // A Blinn-Phong glint in the sun's colour, added to the body
        // before the reflection, as the game's. Before night falls it
        // spreads into a field of glitter: the PC clip's dusk sea glares
        // over a broad band (round DQ: power 20 matched its share of
        // bright pixels, L159 against 144), while at night the material's
        // power keeps the near sea dark. The dusk power and the fade by
        // the night ramp (full at 0.3, as the beams) are inferred.
        var power = mix(DUSK_GLINT_POWER, materials[material_at].specular.a, clamp(frame.glint_fit.w / 0.3, 0.0, 1.0));
        if frame.glint_fit.y > 0.0 {
            power = frame.glint_fit.y;
        }
        let h = normalize(l + view);
        let sun = select(surface_sun(), frame.sun_color.rgb, frame.sky_fit.w > 0.5);
        let glint = select(0.0, 1.0, dot(n, l) > 0.0) * sun * shade
            * pow(max(dot(n, h), 0.0), power) * surface_specular(v) * frame.glint_fit.x;
        body = body + glint;
        // Schlick's Fresnel from the material's reflectance facing the
        // eye, times its reflection strength, mixes in the sky mirrored.
        let r0 = max(materials[material_at].reflection.y, 0.0);
        let f = r0 + (1.0 - r0) * pow(1.0 - max(dot(n, view), 0.0), 5.0);
        let k = clamp(f * materials[material_at].reflection.x, 0.0, 1.0);
        // The game mixes the body over what is behind by its opacity, then
        // the reflection over that; blended here, the same sum is the
        // body and reflection over the reflection's and body's share.
        water_alpha = mix(opacity, 1.0, k);
        // The game's mirror is a planar render of what stands above the
        // water (its ReflectionMap), so a wave's slope never mirrors the
        // seabed or what lies below the surface: a ray the slope turns
        // down is held at the horizon. Turned down, the frame's own depth
        // found the seabed under the surface, and rows of dark blots of it
        // lay along the waves (#1049).
        var r = reflect(-view, n);
        r = normalize(vec3<f32>(r.x, max(r.y, 0.0), r.z) + vec3<f32>(0.0, 1e-4, 0.0));
        var mirror = environment(r) * materials[material_at].water.y;
        if frame.mirror.x > 0.5 {
            // The scene around it, where the ray finds some, over the sky.
            let seen = scene_mirror(v.world_pos, r);
            mirror = mix(mirror, seen.rgb * frame.mirror.y, seen.a);
        }
        rgb = (body * opacity * (1.0 - k) + mirror * k) / max(water_alpha, 1e-4);
        // Foam where the water looked through is thin, gone at 3 m; then
        // all of it, foam, body and mirror, fades to the scene behind
        // over the last metre, so the water's edge is soft and what lies
        // just under the surface shows as itself. From the game's water
        // shader (`PgWaterFP`, the PC game's shader file): its foam map
        // twice, over the screen's place bent by the wave plus the
        // world's, in the light of sun and ambient.
        let bent = v.clip.xy / size - n.xz * 0.1;
        let foam_texel = 0.5 * (base_sample((bent + v.world_pos.xz) * 0.1)
            + base_sample((v.world_pos.xz - bent + 0.5) * 0.15));
        let foam = clamp(1.0 - 0.33 * through, 0.0, 1.0) * foam_texel.a * 0.85;
        let foam_color = light_from_display(
            light_to_display(foam_texel.rgb)
                * (light_to_display(surface_sun()) * (max(dot(n, l), 0.0) * shade) + ambient_display(n)),
        );
        // Laid over what is there already, which lets `1 - water_alpha`
        // of the scene through.
        let under = water_alpha * (1.0 - foam);
        water_alpha = under + foam;
        rgb = (rgb * under + foam_color * foam) / max(water_alpha, 1e-4);
        water_alpha = water_alpha * clamp(0.95 * through, 0.0, 1.0);
    } else if materials[material_at].params.y > 0.5 {
        // A back face is lit by its own normal, as its front is: none of
        // the game's model, grass or ground pixel shaders asks which side
        // it draws (only its refraction and composite ones read where
        // they are on the screen, and the side comes with that).
        var n = v.normal;
        if materials[material_at].maps.y > 0.5 && dot(v.tangent.xyz, v.tangent.xyz) > 1e-6 {
            // As the game decodes them: x in alpha, y in green, and z from
            // 1 - x² - 2y (linear in y, as its shaders have it).
            let t = v.tangent.xyz;
            let b = cross(n, t) * select(1.0, sign(v.tangent.w), abs(v.tangent.w) > 0.5);
            var xy = normal_texel.xy;
            if materials[material_at].maps.z > 0.5 {
                xy = normal_texel.wy;
            }
            xy = xy * 2.0 - 1.0;
            let z = sqrt(abs(1.0 - xy.x * xy.x - 2.0 * xy.y));
            n = t * xy.x + b * xy.y + n * z;
        }
        n = normalize(n);
        let l = -normalize(frame.sun_dir.xyz);
        let n_dot_l = dot(n, l);
        let view = normalize(frame.eye.xyz - v.world_pos);
        if materials[material_at].reflection.w > 0.0 {
            // The scene behind it, bent as the game's PgDiffRefractNormFP
            // bends it: by the world normal's x and y, times the facing,
            // times the strength, in fractions of the screen. Tinted by
            // the emissive colour; the shader's lit terms are left out
            // (all zero on the haze and the shockwaves).
            let bend = n.xy * dot(view, n) * materials[material_at].reflection.w;
            let size = vec2<f32>(textureDimensions(scene_color));
            let at = clamp(
                vec2<i32>(v.clip.xy + bend * size),
                vec2<i32>(0),
                vec2<i32>(size) - 1,
            );
            return vec4<f32>(textureLoad(scene_color, at, 0).rgb * materials[material_at].emissive.rgb, 1.0);
        }
        let surface_n = normalize(v.normal + vec3<f32>(0.0, 1e-6, 0.0));
        // The shadow maps (four taps) are read only where the sun can
        // light the surface: everything shade scales is zero where it
        // can't (the sun term by N.L, the highlight only with N.L > 0).
        var shade = 1.0;
        if n_dot_l > 0.0 {
            shade = sunlight(v.world_pos, false);
        }
        let points = point_lights(v.world_pos, n);
        var lit: vec3<f32>;
        if ground {
            let sun = light_to_display(surface_sun()) * max(n_dot_l, 0.0) * shade + points;
            lit = rgb * light_from_display(sun + ambient_display(n));
        } else {
            var sun = light_to_display(surface_sun()) * max(n_dot_l, 0.0) * shade;
            if materials[material_at].reflection.z > 0.5 {
                // Rim light where the surface turns away from the eye, on
                // the side the sun doesn't reach.
                sun = sun + light_to_display(frame.rim.rgb) * max(frame.rim.a - dot(n, view), 0.0) * (1.0 - max(n_dot_l, 0.0));
            }
            // The point lights past the clamp: the game's shaders sum them
            // unclamped (an explosion's flash, 12 times white, blows out).
            let direct = clamp(sun, vec3<f32>(0.0), vec3<f32>(1.0)) + points;
            lit = rgb * light_from_display(direct * surface_direct(v) + ambient_display(n) * surface_ambient(v));
        }
        var tint = vec3<f32>(1.0);
        if materials[material_at].maps.x > 0.5 {
            tint = spec_texel;
        }
        if dot(materials[material_at].specular.rgb, materials[material_at].specular.rgb) > 0.0 && n_dot_l > 0.0 {
            // Blinn-Phong, never shadowed below a quarter.
            let h = normalize(l + view);
            let n_dot_h = dot(n, h);
            if n_dot_h > 0.0 {
                spec_light = surface_sun() * surface_specular(v) * tint * pow(n_dot_h, materials[material_at].specular.a) * max(shade, 0.25);
            }
        }
        shine = spec_light;
        if materials[material_at].reflection.x > 0.0 {
            // The view mirrored in the surface, through the specular map;
            // metal weights it by Schlick's Fresnel.
            var strength = materials[material_at].reflection.x;
            if materials[material_at].reflection.y >= 0.0 {
                let f0 = materials[material_at].reflection.y;
                strength = strength * (f0 + (1.0 - f0) * pow(1.0 - max(dot(n, view), 0.0), 5.0));
            }
            let r = reflect(-view, n);
            if textureNumLevels(reflection_map) > 1u {
                // As the game's shaders (PgDiffSpecReflNormFP): its one
                // cube, as stored, through the map as stored, added to the
                // lit colour in display values.
                mirrored = textureSample(reflection_map, reflection_sampler, r).rgb * srgb_encode(tint) * strength;
            } else {
                shine = shine + environment(r) * tint * strength;
            }
        }
        rgb = lit;
    }
    if ao {
        rgb = rgb * v.color.rgb;
    }
    rgb = rgb + shine;
    if materials[material_at].reflection.x > 0.0 {
        let display = pow(max(rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
        rgb = pow(display + mirrored, vec3<f32>(2.2));
    }
    // Light the surface gives off, on top of what it reflects. Through its
    // map it is as the game's shaders (051 and its kin) sum it: the map as
    // stored times its colour, on display values.
    let glow = surface_emissive(v);
    if materials[material_at].emissive.w > 0.5 {
        let map = select(spec_texel, srgb_encode(spec_texel), frame.sun_color.a >= 0.5);
        rgb = light_from_display(light_to_display(rgb) + glow * map);
    } else {
        rgb = rgb + glow;
    }
    // Bright highlights make glass more opaque, as the game's shaders have it.
    var alpha = clamp(max(base.a, dot(spec_light, vec3<f32>(0.299, 0.587, 0.114))), 0.0, 1.0);
    if water {
        alpha = water_alpha;
    }
    if materials[material_at].detail.z > 0.5 {
        let facing = abs(dot(normalize(v.normal), normalize(frame.eye.xyz - v.world_pos)));
        alpha = alpha * facing * facing;
    }
    if materials[material_at].direct.w > 0.5 && (u32(v.flags) & 1u) == 0u {
        alpha = alpha * frame.surface.y;
    }
    // The draw's tint over all of it, its own light too.
    return vec4<f32>(rgb, alpha) * v.tint;
}

@fragment
fn fs_main(v: Varyings) -> @location(0) vec4<f32> {
    return shaded(v);
}

// An opaque or cut-out surface: the frame's alpha says where the motion
// blur runs, 0 on what changed place since the last frame (from the 360
// code, 0x821BFF70 and 0x821C4498: such a model is drawn with stencil 2,
// which its blur leaves out).
@fragment
fn fs_solid(v: Varyings) -> @location(0) vec4<f32> {
    let blurs = select(0.0, 1.0, (u32(v.flags) & 2u) == 0u);
    return vec4<f32>(shaded(v).rgb, blurs);
}

// Whether it blends on display values, its own light going into the glow
// layer: a beam, or a draw that asks for it.
fn on_display(v: Varyings) -> bool {
    return materials[material_at].direct.w > 0.5 || (u32(v.flags) & 4u) != 0u;
}

fn shaded(v: Varyings) -> vec4<f32> {
    material_at = v.material;
    let s = surface(v);
    var rgb = s.rgb;
    if materials[material_at].params.w > 0.5 {
        // Per vertex as the game's, except over the sea's few huge
        // triangles.
        if materials[material_at].water.x > 0.5 {
            rgb = haze(rgb, v.world_pos);
        } else {
            rgb = through_air(rgb, v.haze);
        }
    }
    if on_display(v) {
        // It blends as the game's frame does, on display values: here
        // it dims what is behind it by its alpha, and its own light goes
        // into the glow layer (`fs_cover`).
        return vec4<f32>(0.0, 0.0, 0.0, 1.0 - pow(1.0 - s.a, 2.2));
    }
    if materials[material_at].reflection.x > 0.0 && materials[material_at].water.x < 0.5 && s.a < 1.0 {
        return over_display(rgb, s.a);
    }
    return vec4<f32>(rgb, s.a);
}

// A clear shiny layer (glass, the film over an eye) of linear colour `rgb`
// and alpha `a`, blended as the game's frame blends it, on display values.
// The frame here holds linear light, where a faint layer over something
// dark came out far too bright (a pupil read as pale as the white, #1532).
// What it adds and what it keeps are set so the blend gives the game's
// answer over black and over white; between them it is within a few
// hundredths (a blend can't raise what is behind it to a power).
fn over_display(rgb: vec3<f32>, a: f32) -> vec4<f32> {
    let own = pow(max(rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2)) * a;
    let black = pow(own, vec3<f32>(2.2));
    let white = pow(own + 1.0 - a, vec3<f32>(2.2));
    let hides = clamp(1.0 - dot(white - black, vec3<f32>(0.2126, 0.7152, 0.0722)), 1e-3, 1.0);
    return vec4<f32>(black / hides, hides);
}

// An additive surface (a glow) into the glow layer, in display values, as
// the game adds its glows to its frame (its particle shaders, 346 and
// 344: the texture as stored, times the vertex colour, times what the
// air keeps; nothing scattered in). An unlit one with a vertex colour
// (a particle) takes its texture as stored and its vertex colour as a
// display value; any other is its colour turned to display values.
@fragment
fn fs_glow(v: Varyings) -> @location(0) vec4<f32> {
    material_at = v.material;
    let s = surface(v);
    var rgb = pow(max(s.rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    if materials[material_at].params.y < 0.5 && materials[material_at].params.z > 0.5 {
        let t = base_sample(v.uv);
        rgb = srgb_encode(t.rgb) * materials[material_at].color.rgb * v.color.rgb * v.tint.rgb;
    }
    if materials[material_at].params.w > 0.5 {
        var keep = vec3<f32>(v.haze.a);
        if frame.deck.y >= 0.0 {
            keep = keep * frame.deck.yzw;
        }
        rgb = rgb * keep;
    }
    return vec4<f32>(rgb, s.a);
}

// A translucent surface over the glow layer: it hides what lies behind it
// by its alpha, as it does the frame. A beam, or any other that blends on
// display values, adds its own light to it, by its alpha.
@fragment
fn fs_cover(v: Varyings) -> @location(0) vec4<f32> {
    material_at = v.material;
    let s = surface(v);
    var rgb = vec3<f32>(0.0);
    if on_display(v) {
        rgb = s.rgb;
        if materials[material_at].params.w > 0.5 {
            rgb = through_air(rgb, v.haze);
        }
        rgb = pow(max(rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2)) * s.a;
    }
    return vec4<f32>(rgb, s.a);
}

// Light's stored (sRGB) value: undoes the decode a texture is sampled
// through.
fn srgb_encode(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3<f32>(0.0));
    return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
}

// Shadow casters with cut-out textures (leaves, fences) cut their shadow
// out as they cut themselves.
@fragment
fn fs_shadow(v: Varyings) {
    material_at = v.material;
    var a = base_sample(v.uv).a * surface_opacity(v);
    if materials[material_at].params.z > 0.5 && materials[material_at].maps.w < 0.5 {
        a = a * v.color.a;
    }
    if materials[material_at].params.x > 0.0 && a <= materials[material_at].params.x {
        discard;
    }
}
"#;

/// The sky behind the world: a triangle over the screen at the far plane.
const SKY: &str = r#"
struct SkyVaryings {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) i: u32) -> SkyVaryings {
    let ndc = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    var out: SkyVaryings;
    // Depth 0 is the far plane (reversed depth).
    out.clip = vec4<f32>(ndc, 0.0, 1.0);
    out.ndc = ndc;
    return out;
}

@group(1) @binding(2) var cloud_noise: texture_2d<f32>;
@group(1) @binding(3) var cloud_sampler: sampler;

// The span one repeat of the noise covers at layer scale 1 and the
// wind's speed (metres, m/s). Invented: the game's come from code. A layer's scale stretches its noise, so the scale-8
// layer gives the broad masses and the others break them up.
const CLOUD_SPAN: f32 = 6000.0;
const CLOUD_SPEED: f32 = 6.0;
// The least height (sine) of a ray met by the cloud deck: invented.
const HORIZON_UP: f32 = 0.01;

@fragment
fn fs_sky(v: SkyVaryings) -> @location(0) vec4<f32> {
    // A point on the near plane, then the ray from the eye through it.
    let p = frame.inv_view_proj * vec4<f32>(v.ndc, 1.0, 1.0);
    let r = normalize(p.xyz / p.w - frame.eye.xyz);
    // The game's sky dome (`game_sky`), drawn before its clouds.
    var rgb = sky(r);
    // Then its sun disc, a flat colour (the material's emissive, shader
    // 484), before the clouds (0x821D0A28).
    let disc = frame.sun_disc;
    if max(disc.r, max(disc.g, disc.b)) > 0.0 && dot(r, -normalize(frame.sun_dir.xyz)) > disc.w {
        rgb = light_from_display(disc.rgb);
    }
    // Where the ray meets the cloud deck, the deck moving with the eye so
    // clouds stay overhead; sampled before any branch for mip selection.
    // Rays below a floor all met the deck at one far point per column,
    // which drew a band of vertical streaks along the horizon that
    // shimmered as the camera turned (a play-test); the floor is
    // now low and the deck fades out above it.
    let up = max(r.y, HORIZON_UP);
    let deck = frame.eye.xz + r.xz * (CLOUD_HEIGHT / up);
    let drift = frame.wind.xy * CLOUD_SPEED * frame.view_dir.w;
    let scale = max(frame.clouds.xyz, vec3<f32>(0.01)) * CLOUD_SPAN;
    // The texture holds four octaves of noise, coarsest in alpha, then
    // red, green and blue; the broad layer takes the coarsest.
    let n1 = textureSample(cloud_noise, cloud_sampler, (deck + drift) / scale.x).a;
    let n2 = textureSample(cloud_noise, cloud_sampler, (deck + drift * 1.3) / scale.y).g;
    let n3 = textureSample(cloud_noise, cloud_sampler, (deck + drift * 1.15) / scale.z).b;
    if frame.wind.z > 0.5 && r.y > 0.0 {
        // The broad layer shapes, the finer ones erode the edges; the
        // coverage sets how much of the sum clears a soft cut-off.
        let density = n1 * 0.6 + n3 * 0.25 + n2 * 0.15;
        let cut = 1.0 - frame.clouds.w;
        var alpha = max(smoothstep(cut - 0.1, cut + 0.35, density), frame.sky_fit.x);
        let mass = alpha;
        // As the game's quad, which ends a finite way off, the deck is
        // gone at the horizon whatever the record's fade.
        alpha = alpha * smoothstep(HORIZON_UP, 4.0 * HORIZON_UP, r.y);
        // Far deck fades into the haze towards the horizon.
        if frame.wind.z < 1.5 {
            alpha = alpha * smoothstep(0.02, 0.35, r.y);
        }
        var cloud = deck_light(r, mass);
        let stage = u32(frame.sky_fit.y + 0.5);
        if stage == 1u {
            return vec4<f32>(cloud, 1.0);
        } else if stage == 2u {
            return vec4<f32>(frame.cloud_tone.rgb * 0.5, 1.0);
        } else if stage == 3u {
            return vec4<f32>(frame.sun_color.rgb * 0.5, 1.0);
        } else if stage == 4u {
            return vec4<f32>(light_from_display(max(frame.deck.yzw, vec3<f32>(0.0))) * 0.5, 1.0);
        } else if stage == 6u {
            return vec4<f32>(vec3<f32>(alpha * frame.cloud_tone.a), 1.0);
        }
        cloud = deck_through_air(cloud, r);
        if stage == 5u {
            return vec4<f32>(cloud, 1.0);
        }
        rgb = mix(rgb, cloud, alpha * frame.cloud_tone.a);
    }
    return vec4<f32>(rgb, 1.0);
}
"#;

/// The sky stage's source: the shared declarations and helpers plus its
/// own entry points.
pub fn sky_source() -> String {
    format!("{COMMON}{FRAGMENT}{SKY}")
}

fn wgsl_type(format: VertexFormat) -> &'static str {
    match format {
        VertexFormat::Float1 => "f32",
        VertexFormat::Float2 | VertexFormat::Half2 => "vec2<f32>",
        VertexFormat::Float3 => "vec3<f32>",
        VertexFormat::Float4
        | VertexFormat::Half4
        | VertexFormat::UNorm4x8
        | VertexFormat::Bgra8 => "vec4<f32>",
        VertexFormat::UInt4x8 => "vec4<u32>",
    }
}

/// `name` widened to a `vec4<f32>`, missing components 0 (w 1).
fn as_vec4(name: &str, format: VertexFormat) -> String {
    match format {
        VertexFormat::Float1 => format!("vec4<f32>({name}, 0.0, 0.0, 1.0)"),
        VertexFormat::Float2 | VertexFormat::Half2 => format!("vec4<f32>({name}, 0.0, 1.0)"),
        VertexFormat::Float3 => format!("vec4<f32>({name}, 1.0)"),
        VertexFormat::Float4 | VertexFormat::Half4 | VertexFormat::UNorm4x8 => name.to_string(),
        // Direct3D 9 colours are stored B, G, R, A.
        VertexFormat::Bgra8 => format!("{name}.zyxw"),
        VertexFormat::UInt4x8 => format!("vec4<f32>({name})"),
    }
}

/// The full WGSL module (vertex and fragment stages) for `layout`.
pub fn source(layout: &VertexLayout) -> String {
    let mut s = String::from(COMMON);
    s.push_str("\nstruct VertexIn {\n");
    for (i, e) in layout.elements().iter().enumerate() {
        let _ = writeln!(s, "    @location({i}) a{i}: {},", wgsl_type(e.format));
    }
    s.push_str("};\n");

    let find = |semantic: VertexSemantic| {
        layout
            .elements()
            .iter()
            .position(|e| e.semantic == semantic)
            .map(|i| as_vec4(&format!("v.a{i}"), layout.elements()[i].format))
    };
    // A position's w is a sub-object index in some models, never a
    // homogeneous coordinate, so it is dropped.
    let position = find(VertexSemantic::Position)
        .map(|p| format!("{p}.xyz"))
        .unwrap_or_else(|| "vec3<f32>(0.0)".into());
    let normal = find(VertexSemantic::Normal)
        .map(|n| format!("{n}.xyz"))
        .unwrap_or_else(|| "vec3<f32>(0.0, 1.0, 0.0)".into());
    let uv = find(VertexSemantic::TexCoord(0))
        .map(|t| format!("{t}.xy"))
        .unwrap_or_else(|| "vec2<f32>(0.0)".into());
    let color = find(VertexSemantic::Color).unwrap_or_else(|| "vec4<f32>(1.0)".into());
    let tangent = find(VertexSemantic::Tangent).unwrap_or_else(|| "vec4<f32>(0.0)".into());
    // Skinned layouts blend up to four palette matrices, weights normalised
    // by their sum; a zero sum leaves the vertex in its bind pose.
    let indices = layout.elements().iter().position(|e| {
        e.semantic == VertexSemantic::BlendIndices && e.format == VertexFormat::UInt4x8
    });
    let skin = match (indices, find(VertexSemantic::BlendWeight)) {
        (Some(i), Some(weights)) => format!(
            r#"
    if draw.skin.y > 0u {{
        let w = {weights};
        let total = w.x + w.y + w.z + w.w;
        if total > 0.0 {{
            let last = vec4<u32>(draw.skin.y - 1u);
            let b = min(v.a{i}, last) + vec4<u32>(draw.skin.x);
            let m = palette[b.x] * (w.x / total) + palette[b.y] * (w.y / total)
                + palette[b.z] * (w.z / total) + palette[b.w] * (w.w / total);
            local = m * local;
            normal = (m * vec4<f32>(normal, 0.0)).xyz;
            tangent = vec4<f32>((m * vec4<f32>(tangent.xyz, 0.0)).xyz, tangent.w);
        }}
    }}"#
        ),
        _ => String::new(),
    };

    let _ = write!(
        s,
        r#"
fn place(v: VertexIn, instance: u32) -> Varyings {{
    var local = vec4<f32>({position}, 1.0);
    var normal = {normal};
    var tangent = {tangent};{skin}
    var model = draw.world;
    var instance_opacity = 1.0;
    if draw.skin.w > 0u {{
        // An instance's matrix carries 1 - its opacity where an affine
        // matrix has 0 (`instance_with_opacity`).
        var placed = palette[draw.skin.z + min(instance, draw.skin.w - 1u)];
        instance_opacity = 1.0 - placed[0].w;
        placed[0].w = 0.0;
        model = model * placed;
    }}
    let world = model * local;
    var out: Varyings;
    out.clip = frame.view_proj * world;
    out.world_pos = world.xyz;
    out.normal = (model * vec4<f32>(normal, 0.0)).xyz;
    let base_uv = {uv};
    let moved_uv = vec2<f32>(
        dot(draw.uv_u.xyz, vec3<f32>(base_uv, 1.0)),
        dot(draw.uv_v.xyz, vec3<f32>(base_uv, 1.0)),
    );
    out.uv = select(base_uv, moved_uv, draw.uv_u.w > 0.5) + draw.uv.xy;
    out.color = {color};
    out.tangent = vec4<f32>((model * vec4<f32>(tangent.xyz, 0.0)).xyz, tangent.w);
    out.haze = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    out.tint = draw.tint;
    out.flags = draw.uv.z;
    out.over_direct = draw.direct;
    out.over_specular = draw.specular;
    out.over_opacity = draw.uv.w;
    out.over_ambient = draw.ambient;
    out.over_emissive = draw.emissive;
    out.material = u32(draw.uv_v.w);
    out.instance_opacity = instance_opacity;
    return out;
}}

@vertex
fn vs_main(v: VertexIn, @builtin(instance_index) slot: u32) -> Varyings {{
    let s = slots[slot];
    draw = draws[s.x];
    var out = place(v, s.y);
    out.haze = haze_terms(out.world_pos);
    return out;
}}

// Shadow casters need no haze.
@vertex
fn vs_shadow(v: VertexIn, @builtin(instance_index) slot: u32) -> Varyings {{
    let s = slots[slot];
    draw = draws[s.x];
    return place(v, s.y);
}}
"#
    );
    s.push_str(FRAGMENT);
    s
}

/// [`source`] for a GPU without non-uniform indexing of binding arrays:
/// the material's record is a uniform, bound as the draw changes material,
/// so the places of its maps are uniform over the draw.
pub fn bound_material(source: &str) -> String {
    source
        .replace(
            "var<uniform> materials: array<Material, 184>;",
            "var<uniform> material: Material;",
        )
        .replace("materials[material_at].", "material.")
        .replace("    material_at = v.material;\n", "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use VertexFormat::*;
    use VertexSemantic::*;

    fn validate(src: &str) {
        let module = naga::front::wgsl::parse_str(src)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            // The materials' texture and sampler arrays.
            naga::valid::Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY
                | naga::valid::Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY_NON_UNIFORM_INDEXING,
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{e:?}\n{src}"));
    }

    /// The fallback's shader asks nothing of non-uniform indexing.
    #[test]
    fn bound_material_needs_no_non_uniform_indexing() {
        let layout =
            VertexLayout::packed(&[(VertexSemantic::Position, VertexFormat::Float3)]).unwrap();
        let src = bound_material(&source(&layout));
        assert!(!src.contains("materials["));
        assert!(!src.contains("material_at = "));
        let module = naga::front::wgsl::parse_str(&src)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY,
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{e:?}\n{src}"));
    }

    /// The 360's models and ground (`PgDiffFP`, `PgTerrainMeshFP2D`)
    /// weigh three texels along each axis by (1 - f) / 2, 1 / 2 and f / 2,
    /// f being where the point lies in the middle one; its water blends
    /// two. Neither moves the point along the surface's normal.
    #[test]
    fn shadows_are_filtered_as_the_games() {
        let layout = VertexLayout::packed(&[(Position, Float3)]).unwrap();
        let src = source(&layout);
        let from = src.find("fn sunlight(").unwrap();
        let sunlight = &src[from..from + src[from..].find("\n}\n").unwrap()];
        assert!(sunlight.contains("frame.shadow[i] * vec4<f32>(p, 1.0)"));
        // The samples a model takes, in texels from its point.
        let models = &sunlight[sunlight.find("} else {").unwrap()..];
        let taps: Vec<[f32; 2]> = models
            .match_indices("uv + vec2<f32>(")
            .map(|(at, open)| {
                let rest = &models[at + open.len()..];
                let mut n = rest[..rest.find(')').unwrap()].split(", ");
                [0; 2].map(|_| n.next().unwrap().parse().unwrap())
            })
            .collect();
        assert_eq!(taps.len(), 4, "{sunlight}");
        assert!(models.contains("lit = 0.25 * ("));
        // What a blended sample at `x` texels takes of the texel whose
        // middle is at `t`.
        let blended = |x: f32, t: f32| (1.0 - (x - t).abs()).max(0.0);
        for (fx, fy) in [(0.0, 0.0), (0.25, 0.75), (0.5, 0.1), (0.9, 0.6)] {
            let games = |f: f32| [(1.0 - f) / 2.0, 0.5, f / 2.0];
            for (i, wx) in games(fx).iter().enumerate() {
                for (j, wy) in games(fy).iter().enumerate() {
                    // The texels' middles are at -1, 0 and 1, the point
                    // between half before and half after the middle one.
                    let (tx, ty) = (i as f32 - 1.0, j as f32 - 1.0);
                    let ours: f32 = taps
                        .iter()
                        .map(|[x, y]| 0.25 * blended(fx - 0.5 + x, tx) * blended(fy - 0.5 + y, ty))
                        .sum();
                    assert!((ours - wx * wy).abs() < 1e-6, "{fx} {fy} texel {i} {j}");
                }
            }
        }
        let water = &sunlight[sunlight.find("if water {").unwrap()..];
        let water = &water[..water.find('}').unwrap()];
        assert_eq!(water.matches("textureSampleCompareLevel(").count(), 1);
        assert!(water.contains("shadow_sampler, uv, i, c.z)"));
        assert!(src.contains("shade = sunlight(v.world_pos, true);"));
        assert!(src.contains("shade = sunlight(v.world_pos, false);"));
        assert!(sunlight.contains("(last - depth) / 50.0"));
    }

    #[test]
    fn sky_compiles() {
        validate(&sky_source());
    }

    #[test]
    fn clouds_take_the_quads_haze_and_the_sky_the_dome() {
        // The clouds' air comes from the quad's corners when its size is
        // set, as the game's cloud vertex shader reckons it; the sky
        // between is the game's dome (0x821D0A28, shaders 417/416).
        let sky = sky_source();
        assert!(sky.contains("fn quad_air("));
        assert_eq!(sky.matches("quad_air(r)").count(), 1);
        assert!(sky.contains("vec3<f32>(20000.0, 10000.0, 20000.0)"));
        assert!(sky.contains("0.5 * e * light_to_display(frame.sun_color.rgb) * frame.scatter.x"));
        assert!(!sky.contains("SKY_FAR"));
    }

    #[test]
    fn haze_takes_the_codes_mie_phase() {
        // 0x821B587C..A0 hand the shaders (1 - g^2, 1 + g, 2g) and
        // 0x821B51F0 its own table of Mie scattering towards the eye.
        let sky = sky_source();
        assert!(sky.contains("MIE_ANGULAR * ((1.0 - g * g)"));
        assert!(sky.contains("pow(max(1.0 + g + 2.0 * g * mu, 1e-4), 1.5)"));
        assert!(!sky.contains("0.0795775"));
    }

    #[test]
    fn layouts_compile() {
        let layouts = [
            vec![(Position, Float3)],
            vec![(Position, Float3), (Normal, Float3), (TexCoord(0), Float2)],
            vec![
                (Position, Half4),
                (Normal, UNorm4x8),
                (Color, Bgra8),
                (TexCoord(0), Half2),
                (BlendWeight, UNorm4x8),
                (BlendIndices, UInt4x8),
            ],
            vec![
                (Position, Float4),
                (TexCoord(0), Float2),
                (TexCoord(1), Float1),
            ],
            // Terrain: colour as layer weights, tangents for laid-in roads.
            vec![
                (Position, Float3),
                (Normal, Float3),
                (TexCoord(0), Float2),
                (Color, UNorm4x8),
                (Tangent, Float4),
            ],
            // Skinned with tangents.
            vec![
                (Position, Half4),
                (TexCoord(0), Half2),
                (BlendIndices, UInt4x8),
                (BlendWeight, UNorm4x8),
                (Normal, Half4),
                (Tangent, Half4),
            ],
        ];
        for attrs in layouts {
            validate(&source(&VertexLayout::packed(&attrs).unwrap()));
        }
    }

    #[test]
    fn colour_is_swizzled_from_bgra() {
        let layout = VertexLayout::packed(&[(Position, Float3), (Color, Bgra8)]).unwrap();
        assert!(source(&layout).contains("out.color = v.a1.zyxw;"));
        let layout = VertexLayout::packed(&[(Position, Float3), (Color, UNorm4x8)]).unwrap();
        assert!(source(&layout).contains("out.color = v.a1;"));
    }

    /// Glows draw in display values: a particle's texture as stored times
    /// its vertex colour, what the air keeps and nothing scattered in; a
    /// translucent surface covers them by its alpha, and a beam, or a draw
    /// that blends on display values, adds its light to them.
    #[test]
    fn glows_draw_in_display_values() {
        let layout =
            VertexLayout::packed(&[(Position, Float3), (TexCoord(0), Float2), (Color, Float4)])
                .unwrap();
        let src = source(&layout);
        validate(&src);
        assert!(
            src.contains(
                "rgb = srgb_encode(t.rgb) * materials[material_at].color.rgb * v.color.rgb * v.tint.rgb;"
            )
        );
        assert!(src.contains("var keep = vec3<f32>(v.haze.a);"));
        // It adds no light of its own, unless it is a beam or a draw that
        // blends on display values.
        let cover = src.split("fn fs_cover").nth(1).unwrap();
        let (cover, _) = cover.split_once("\n}").unwrap();
        assert!(cover.contains("var rgb = vec3<f32>(0.0);"));
        assert!(cover.contains("if on_display(v) {"));
        assert!(src.contains(
            "return materials[material_at].direct.w > 0.5 || (u32(v.flags) & 4u) != 0u;"
        ));
        let glow = src.split("fn fs_glow").nth(1).unwrap();
        let glow = glow.split("fn fs_cover").next().unwrap();
        assert!(!glow.contains("through_air"));
    }

    #[test]
    fn skinned_layouts_blend_the_palette() {
        let skinned = VertexLayout::packed(&[
            (Position, Half4),
            (BlendIndices, UInt4x8),
            (BlendWeight, UNorm4x8),
        ])
        .unwrap();
        let src = source(&skinned);
        validate(&src);
        assert!(src.contains("palette[b.x]"));
        let rigid = VertexLayout::packed(&[(Position, Half4), (BlendIndices, UInt4x8)]).unwrap();
        assert!(!source(&rigid).contains("palette[b.x]"));
    }
}
