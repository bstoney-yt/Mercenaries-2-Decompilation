//! Textures and materials.
//!
//! A texture is an RGBA8 image with its mip chain, uploaded once and named
//! by a [`TextureHandle`]. A material is the state a draw shades with: an
//! optional base-colour texture, a tint, how it blends, and whether it is
//! lit. Materials are registered under the [`MaterialId`](crate::MaterialId)
//! that sort keys and draw calls already carry, so the queue's grouping by
//! material is also a grouping by GPU state.

use crate::backend::BackendError;
pub use crate::buffer::TextureHandle;

/// Pixel storage of a texture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextureFormat {
    /// 8-bit RGBA, colour data in sRGB (base-colour maps).
    #[default]
    Rgba8Srgb,
    /// 8-bit RGBA, linear data (masks, normal maps).
    Rgba8Unorm,
}

/// Size and format of a texture's top mip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureDesc {
    pub width: u32,
    pub height: u32,
    pub format: TextureFormat,
}

impl TextureDesc {
    /// Size of mip `level`; dimensions halve and stop at 1.
    pub fn mip_size(&self, level: u32) -> (u32, u32) {
        ((self.width >> level).max(1), (self.height >> level).max(1))
    }

    /// Mips in a full chain down to 1x1.
    pub fn full_chain_len(&self) -> u32 {
        32 - self.width.max(self.height).max(1).leading_zeros()
    }

    /// Checks that `mips` is a valid chain for this texture: at least the top
    /// mip, no more than a full chain, each exactly `w * h * 4` bytes.
    pub fn validate(&self, mips: &[&[u8]]) -> Result<(), BackendError> {
        if self.width == 0 || self.height == 0 {
            return Err(BackendError::Texture(format!(
                "{}x{} texture",
                self.width, self.height
            )));
        }
        if mips.is_empty() || mips.len() as u32 > self.full_chain_len() {
            return Err(BackendError::Texture(format!(
                "{} mips for a {}x{} texture",
                mips.len(),
                self.width,
                self.height
            )));
        }
        for (level, data) in mips.iter().enumerate() {
            let (w, h) = self.mip_size(level as u32);
            let expected = u64::from(w) * u64::from(h) * 4;
            if data.len() as u64 != expected {
                return Err(BackendError::InitialDataSize {
                    expected,
                    actual: data.len() as u64,
                });
            }
        }
        Ok(())
    }
}

/// Builds the rest of a mip chain below an RGBA8 image with a 2x2 box
/// filter. Returns every level including the top one.
pub fn generate_mips(width: u32, height: u32, rgba: &[u8]) -> Vec<Vec<u8>> {
    extend_mips(width, height, vec![rgba.to_vec()])
}

/// Completes a mip chain whose first levels are given (`levels`, the top
/// one first): the levels given are kept as they are, and each missing
/// one below is a 2x2 box filter of the one above it. Returns every
/// level. An empty or already full chain comes back as it is.
pub fn extend_mips(width: u32, height: u32, mut levels: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    let desc = TextureDesc {
        width,
        height,
        format: TextureFormat::Rgba8Srgb,
    };
    if levels.is_empty() {
        return levels;
    }
    for level in levels.len() as u32..desc.full_chain_len() {
        let (pw, ph) = desc.mip_size(level - 1);
        let (w, h) = desc.mip_size(level);
        let prev = &levels[level as usize - 1];
        let mut next = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                for c in 0..4 {
                    let mut sum = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (x * 2 + dx).min(pw - 1);
                        let sy = (y * 2 + dy).min(ph - 1);
                        sum += u32::from(prev[((sy * pw + sx) * 4 + c) as usize]);
                    }
                    next[((y * w + x) * 4 + c) as usize] = ((sum + 2) / 4) as u8;
                }
            }
        }
        levels.push(next);
    }
    levels
}

/// How a material's output combines with what is already drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum BlendMode {
    /// Writes colour and depth.
    #[default]
    Opaque,
    /// Opaque, but pixels whose alpha is not above `cutoff` are discarded
    /// (foliage, fences), as the 360's alpha test (func GREATER) does.
    Masked { cutoff: f32 },
    /// Alpha blended over the scene, depth-tested but not depth-written.
    /// Draw these back to front (the [`DrawQueue`](crate::DrawQueue) does).
    Translucent,
    /// Added to the scene, scaled by alpha (lights, glows, trails);
    /// depth-tested but not depth-written, drawn with the translucent.
    Additive,
}

impl BlendMode {
    /// Whether it draws over the scene without writing depth, after the
    /// opaque world.
    pub fn is_translucent(self) -> bool {
        matches!(self, Self::Translucent | Self::Additive)
    }
}

/// Everything a draw shades with besides its geometry and transform.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaterialDesc {
    /// Base colour map; `None` shades with `color` alone.
    pub texture: Option<TextureHandle>,
    /// Multiplied into the base colour (linear RGBA).
    pub color: [f32; 4],
    pub blend: BlendMode,
    /// Draw back faces too.
    pub double_sided: bool,
    /// Shade with the sun and ambient light; unlit materials show their
    /// base colour as is (sky, effects, UI).
    pub lit: bool,
    /// Multiply in the vertex colour, if the vertex layout has one.
    pub vertex_color: bool,
    /// Apply distance fog.
    pub fog: bool,
    /// Clamp texture coordinates to the edge instead of repeating, for
    /// maps that cover one surface exactly (terrain cells), whose filtering
    /// would otherwise pick up the opposite edge.
    pub clamp: bool,
    /// A texture tiled in world space over the base colour near the
    /// camera, for close-up grain (terrain).
    pub detail: Option<DetailMap>,
    /// Fades alpha towards the silhouette, where the surface turns away
    /// from the camera (smoke and other soft volumes).
    pub soft_edge: bool,
    /// A beam of light (a searchlight's cone, a bullet's streak): blended
    /// on display values, as the game's frame is, its glow times its
    /// texture as stored. Its alpha is scaled by the frame's
    /// [`beam_gain`](crate::Lighting::beam_gain), so the lit-up night shows
    /// the searchlights' and the day does not.
    pub beam: bool,
    /// Specular highlights: colour, strength map and sharpness. `None` is
    /// a matte surface.
    pub specular: Option<Specular>,
    /// Tangent-space normal map, upload [`TextureFormat::Rgba8Unorm`];
    /// needs vertex tangents (without them the map is ignored).
    pub normal_map: Option<NormalMap>,
    /// Tiled ground layers blended by the vertex colour (`r` weights the
    /// first, `a` the fourth); see [`ground`](Self::ground).
    pub layers: [Option<TerrainLayer>; 4],
    /// Pulls the surface towards the camera in the depth test, so a
    /// surface laid on another (roads on the ground) wins.
    pub depth_bias: bool,
    /// The base map's mip LOD bias, as the 360 sets it per texture from
    /// its header (0x82203958; negative: sharper).
    pub lod_bias: f32,
    /// The base map's header flags (`INFO` 0x08), which pick its filter
    /// and which coordinates clamp as the 360 binds it (0x82203958).
    pub texture_flags: u16,
    /// Shade as the game's ground: `texture` is the cell's colour map,
    /// `layers` are weighted by the vertex colour and the colour map makes
    /// up the rest and takes over with distance; `detail` adds signed grain
    /// (upload it [`TextureFormat::Rgba8Unorm`]). Unclamped sun plus
    /// ambient light.
    pub ground: bool,
    /// Ground's fade distances; `None` keeps the renderer's own.
    pub ground_fade: Option<GroundFade>,
    /// Linear RGB scale of the sunlight a lit surface takes.
    pub direct: [f32; 3],
    /// Linear RGB scale of the ambient light a lit surface takes.
    pub ambient: [f32; 3],
    /// Light the surface gives off itself (lamps, screens), added after
    /// lighting.
    pub emissive: Option<Emissive>,
    /// Mirror-like reflection of the surroundings (glass, paint, metal).
    pub reflection: Option<Reflection>,
    /// Takes the view's rim light (see [`Lighting`](crate::Lighting)).
    pub rim: bool,
    /// Draw what lies behind it bent, this far (0: not refracting), tinted
    /// by the emissive colour, as the game's `PgDiffRefractNormFP`
    /// (shader3.bin 093; heat haze, shockwaves): the scene sampled at the
    /// pixel plus the world normal's x and y times its facing times this,
    /// in fractions of the screen.
    pub refraction: f32,
    /// Shade as open water: moving waves, reflecting the sky by Fresnel
    /// over `color` (the water's body colour and opacity looking straight
    /// down).
    pub water: bool,
    /// Water: scale on the sky it mirrors (the game's reflection map may
    /// hold only what stands over the water).
    pub water_sky: f32,
    /// Water: scale on its waves' heights, so their slopes (1: as drawn).
    pub water_waves: f32,
    /// Water: waves fade where a pixel spans more than 2 / this of their
    /// wavelength (fully at 1 / this).
    pub water_fade: f32,
    /// Fades alpha out with view depth ([`DepthFade`]).
    pub depth_fade: Option<DepthFade>,
}

/// Alpha scaled by view depth (metres along the view, not the distance):
/// whole as far as `whole`, gone at `gone`. A [`BlendMode::Masked`]
/// surface thins out, as its alpha falls below the cutoff; an opaque one
/// is not changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepthFade {
    pub whole: f32,
    pub gone: f32,
}

/// A reflection of the surroundings, along the view mirrored in the
/// surface, scaled by the specular map when there is one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reflection {
    pub strength: f32,
    /// Schlick's reflectance facing the eye, rising to 1 at grazing
    /// angles; `None` reflects alike at every angle.
    pub fresnel: Option<f32>,
}

/// Light a surface gives off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Emissive {
    /// RGB scale: of the map as stored, on display values, where the
    /// frame's light is summed in them; else linear.
    pub color: [f32; 3],
    /// Per-texel colour, sampled with the base map's coordinates; takes
    /// the specular map's place, so a material has one or the other.
    pub map: Option<TextureHandle>,
}

/// Specular highlights (Blinn-Phong).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Specular {
    /// Linear RGB scale of the highlight.
    pub color: [f32; 3],
    /// Exponent: higher is tighter.
    pub power: f32,
    /// Per-texel highlight colour, sampled with the base map's coordinates.
    pub map: Option<TextureHandle>,
}

/// A tangent-space normal map, sampled with the base map's coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NormalMap {
    pub texture: TextureHandle,
    /// Where x and y are stored: `false` in red and green, `true` in alpha
    /// and green (the DXT5 swizzle).
    pub alpha_x: bool,
}

/// One tiled ground layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainLayer {
    pub texture: TextureHandle,
    /// `u` and `v` as dot products with the world-space `(x, y, z, 1)`.
    pub uv: [[f32; 4]; 2],
}

/// A detail texture: tiled every `tile` metres along world x and z, it
/// scales the base colour by how each texel compares with the texture's
/// average, fading out with distance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DetailMap {
    pub texture: TextureHandle,
    pub tile: f32,
}

/// Where ground's colour map takes over from its tiled layers and where
/// its detail grain fades out, metres from the camera: the 360's
/// `FadeDistances`, which each terrain patch keeps as starts and
/// 1 / (end − start) (`TerrainMeshRenderable_Init` 0x821F4F08).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundFade {
    /// The colour map starts to take over here and has by `global_end`.
    pub global_start: f32,
    pub global_end: f32,
    /// The detail grain starts to fade here and is gone by `detail_end`.
    pub detail_start: f32,
    pub detail_end: f32,
}

impl Default for MaterialDesc {
    fn default() -> Self {
        Self {
            texture: None,
            lod_bias: 0.0,
            texture_flags: 0,
            color: [1.0; 4],
            blend: BlendMode::Opaque,
            double_sided: false,
            lit: true,
            vertex_color: false,
            fog: true,
            clamp: false,
            detail: None,
            soft_edge: false,
            beam: false,
            specular: None,
            normal_map: None,
            layers: [None; 4],
            depth_bias: false,
            ground: false,
            ground_fade: None,
            direct: [1.0; 3],
            ambient: [1.0; 3],
            emissive: None,
            reflection: None,
            rim: false,
            refraction: 0.0,
            water: false,
            water_sky: 1.0,
            water_waves: 1.0,
            water_fade: 8.0,
            depth_fade: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_lengths() {
        let d = |width, height| TextureDesc {
            width,
            height,
            format: TextureFormat::Rgba8Srgb,
        };
        assert_eq!(d(1, 1).full_chain_len(), 1);
        assert_eq!(d(256, 256).full_chain_len(), 9);
        assert_eq!(d(512, 128).full_chain_len(), 10);
        assert_eq!(d(512, 128).mip_size(8), (2, 1));
        assert_eq!(d(512, 128).mip_size(9), (1, 1));
    }

    #[test]
    fn validates_mip_sizes() {
        let desc = TextureDesc {
            width: 4,
            height: 2,
            format: TextureFormat::Rgba8Srgb,
        };
        let top = [0u8; 32];
        let mid = [0u8; 8];
        let low = [0u8; 4];
        assert!(desc.validate(&[&top]).is_ok());
        assert!(desc.validate(&[&top, &mid, &low]).is_ok());
        assert!(desc.validate(&[]).is_err());
        assert!(desc.validate(&[&top, &mid, &low, &low]).is_err());
        assert!(desc.validate(&[&mid]).is_err());
    }

    #[test]
    fn box_filter_averages() {
        // 2x2: black, white, white, black -> one mid-grey pixel.
        let rgba = [
            0, 0, 0, 255, 255, 255, 255, 255, //
            255, 255, 255, 255, 0, 0, 0, 255,
        ];
        let mips = generate_mips(2, 2, &rgba);
        assert_eq!(mips.len(), 2);
        assert_eq!(mips[1], vec![128, 128, 128, 255]);
    }

    // A chain given in part keeps its own levels; only the ones below the
    // last given are filtered, from that last one.
    #[test]
    fn a_partial_chain_keeps_its_own_levels() {
        let top = vec![0u8; 4 * 4 * 4];
        let own = vec![90u8; 2 * 2 * 4];
        let mips = extend_mips(4, 4, vec![top.clone(), own.clone()]);
        assert_eq!(mips.len(), 3);
        assert_eq!(mips[0], top);
        assert_eq!(mips[1], own);
        assert_eq!(mips[2], vec![90; 4]);
        assert!(extend_mips(4, 4, Vec::new()).is_empty());
        let full = extend_mips(4, 4, vec![top.clone()]);
        assert_eq!(extend_mips(4, 4, full.clone()), full);
    }

    #[test]
    fn box_filter_handles_odd_sizes() {
        let rgba = vec![200u8; 3 * 4];
        let mips = generate_mips(3, 1, &rgba);
        assert_eq!(mips.len(), 2);
        assert_eq!(mips[1], vec![200; 4]);
    }
}
