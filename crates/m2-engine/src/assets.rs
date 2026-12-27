//! Reading assets from the player's installation.
//!
//! [`Install`] finds the archives under an install directory, and
//! [`AssetSource`] reads models and textures out of `vz.wad` by name hash,
//! gathering the pieces each asset streams from other blocks (model LODs,
//! texture mip tiers). Decoded blocks are kept in a small LRU cache because
//! neighbouring assets usually share blocks.
//!
//! Nothing here touches the GPU; see [`crate::model`] for uploading.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use m2_assets::model::MODEL_TYPE;
use m2_assets::texture::{BODY, INFO, PixelFormat};
use m2_assets::wad::NO_BLOCK;
use m2_assets::{
    BlockContents, Model, ModelError, Texture, TextureError, Ucfx, WadArchive, WadError,
};

/// Type hash of texture assets.
pub const TEXTURE_TYPE: u32 = 0xf011_157a;

/// Errors reading assets.
#[derive(Debug, thiserror::Error)]
pub enum AssetError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{0} does not look like a Mercenaries 2 install (no data\\vz.wad)")]
    NotAnInstall(PathBuf),
    #[error(transparent)]
    Wad(#[from] WadError),
    #[error(transparent)]
    Block(#[from] m2_assets::BlockError),
    #[error("model {hash:08x}: {source}")]
    Model { hash: u32, source: ModelError },
    #[error("texture {hash:08x}: {source}")]
    Texture { hash: u32, source: TextureError },
    #[error("effect {hash:08x}: {source}")]
    Effect {
        hash: u32,
        source: m2_assets::effect::EffectError,
    },
    #[error("terrain {hash:08x}: {message}")]
    Terrain { hash: u32, message: String },
    #[error(transparent)]
    Backend(#[from] m2_render::BackendError),
    #[error("no {kind} with hash {hash:08x}")]
    Missing { kind: &'static str, hash: u32 },
}

/// The files of an installation that the engine reads.
#[derive(Clone, Debug)]
pub struct Install {
    pub root: PathBuf,
    pub data: PathBuf,
}

impl Install {
    /// Checks that `root` (the folder holding `data\`) is an install.
    pub fn find(root: &Path) -> Result<Self, AssetError> {
        let data = root.join("data");
        if data.join("vz.wad").is_file() {
            Ok(Self {
                root: root.to_path_buf(),
                data,
            })
        } else if root.join("vz.wad").is_file() {
            // Pointed at the data folder itself.
            Ok(Self {
                root: root.parent().unwrap_or(root).to_path_buf(),
                data: root.to_path_buf(),
            })
        } else {
            Err(AssetError::NotAnInstall(root.to_path_buf()))
        }
    }

    /// Looks for the game in its usual folders: where the EA app installs
    /// it (seen on a real install) and the older Origin folder (assumed).
    /// `None` when neither holds it.
    pub fn detect() -> Option<Self> {
        Self::detect_in(
            ["ProgramFiles(x86)", "ProgramFiles"]
                .iter()
                .filter_map(std::env::var_os)
                .map(PathBuf::from),
        )
    }

    /// [`detect`](Self::detect), under the given program-files folders.
    pub fn detect_in(program_files: impl IntoIterator<Item = PathBuf>) -> Option<Self> {
        const FOLDERS: [&str; 2] = ["EA Games", "Origin Games"];
        program_files
            .into_iter()
            .flat_map(|p| FOLDERS.map(|f| p.join(f).join("Mercenaries 2 World in Flames")))
            .find_map(|root| Self::find(&root).ok())
    }

    pub fn world_archive(&self) -> PathBuf {
        self.data.join("vz.wad")
    }

    /// Opens `vz.wad`, the archive holding the island and everything on it.
    pub fn open_world(&self) -> Result<AssetSource<BufReader<File>>, AssetError> {
        let path = self.world_archive();
        let file = File::open(&path).map_err(|source| AssetError::Io { path, source })?;
        AssetSource::new(BufReader::new(file))
    }
}

/// A model asset with every streamed chunk, owned. Parse it with
/// [`ModelData::parse`].
#[derive(Clone, Debug)]
pub struct ModelData {
    pub hash: u32,
    pub base: Vec<u8>,
    /// Streamed geometry chunks in slot order.
    pub chunks: Vec<Vec<u8>>,
}

impl ModelData {
    pub fn parse(&self) -> Result<Model<'_>, AssetError> {
        let err = |source| AssetError::Model {
            hash: self.hash,
            source,
        };
        let mut model = Model::parse(&self.base).map_err(err)?;
        for c in &self.chunks {
            model.add_streamed(c).map_err(err)?;
        }
        Ok(model)
    }
}

/// A texture decoded to RGBA8 with its mip chain.
#[derive(Clone, Debug)]
pub struct DecodedTexture {
    pub width: u32,
    pub height: u32,
    /// The size of the texture's own largest mip (its header's): larger than
    /// the one decoded when a coarser level, a width cap or a tier not found
    /// left mips out.
    pub finest: (u32, u32),
    /// Top mip first, each half the size of the one before.
    pub mips: Vec<Vec<u8>>,
    /// The stored format has an alpha channel.
    pub alpha: bool,
    /// Holds data rather than colour (normal and specular maps): upload it
    /// without sRGB decoding. Set by whoever knows what it is used for.
    pub linear: bool,
    /// The mip LOD bias its header gives (`INFO` 0x12), which the 360's
    /// per-texture sampler setup (0x82203958) puts in the fetch constant.
    pub lod_bias: f32,
    /// Its header's flags (`INFO` 0x08), which set its sampler when the
    /// 360 binds it (0x82203958).
    pub flags: u16,
    /// One colour in place of its own pixels ([`Texture::solid_at`]).
    pub solid: bool,
}

/// A cube texture's faces, each a mip chain of RGBA8 images.
pub type CubeFaces = [Vec<Vec<u8>>; 6];

/// The tier (`_Q<n>`) a streamed block belongs to.
fn block_tier(path: &str) -> Option<usize> {
    let at = path.rfind("_Q")?;
    Some(path[at + 2..].chars().next()?.to_digit(10)? as usize)
}

/// An asset's blocks at quality `level` (0 finest to 3 coarsest), from its
/// ASET record's level-0 to level-2 blocks (`alt`, [`NO_BLOCK`] for none)
/// and its level-3 `block`: that level's and every coarser one's.
fn level_blocks(alt: [u16; 3], block: u16, level: u8) -> impl Iterator<Item = u16> {
    alt.into_iter()
        .enumerate()
        .filter(move |&(l, b)| l >= usize::from(level) && b != NO_BLOCK)
        .map(|(_, b)| b)
        .chain(std::iter::once(block))
}

/// Reads assets from one archive, caching decoded blocks.
#[derive(Debug)]
pub struct AssetSource<R> {
    wad: WadArchive<R>,
    cache: HashMap<usize, (u64, Arc<Vec<u8>>)>,
    cached_bytes: usize,
    budget: usize,
    clock: u64,
    /// What the cache holds, for the memory log ([`crate::memory`]).
    meter: Arc<crate::memory::Meter>,
}

impl<R: Read + Seek> AssetSource<R> {
    pub fn new(reader: R) -> Result<Self, AssetError> {
        let wad = WadArchive::open(reader)?;
        Ok(Self {
            meter: crate::memory::Meter::new(wad.index().heap_bytes() as u64),
            wad,
            cache: HashMap::new(),
            cached_bytes: 0,
            budget: 256 << 20,
            clock: 0,
        })
    }

    pub fn archive(&self) -> &WadArchive<R> {
        &self.wad
    }

    /// The bytes of decoded blocks its cache holds.
    pub fn cached_bytes(&self) -> usize {
        self.cached_bytes
    }

    /// Names this reader in the memory log ([`crate::memory`]), which
    /// otherwise calls it after the thread that opened it.
    pub fn named(self, name: &str) -> Self {
        self.meter.rename(name);
        self
    }

    /// Caps the decoded-block cache (default 256 MiB).
    pub fn set_cache_budget(&mut self, bytes: usize) {
        self.budget = bytes;
    }

    /// A decoded block, from the cache if it is there.
    pub fn block(&mut self, block: usize) -> Result<Arc<Vec<u8>>, AssetError> {
        self.clock += 1;
        if let Some((used, data)) = self.cache.get_mut(&block) {
            *used = self.clock;
            return Ok(data.clone());
        }
        let data = Arc::new(self.wad.read_block(block)?);
        self.cached_bytes += data.len();
        self.cache.insert(block, (self.clock, data.clone()));
        while self.cached_bytes > self.budget && self.cache.len() > 1 {
            let (&oldest, _) = self
                .cache
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .expect("cache is not empty");
            if let Some((_, evicted)) = self.cache.remove(&oldest) {
                self.cached_bytes -= evicted.len();
            }
        }
        self.meter.set(self.cache.len(), self.cached_bytes);
        Ok(data)
    }

    /// Every block holding a piece of asset `hash`.
    fn blocks_of(&self, hash: u32) -> Vec<usize> {
        let mut blocks: Vec<usize> = self
            .wad
            .index()
            .assets_by_hash(hash)
            .flat_map(|a| std::iter::once(a.block).chain(a.alt_blocks()))
            .map(usize::from)
            .collect();
        blocks.sort_unstable();
        blocks.dedup();
        blocks
    }

    /// The (unstreamed) asset `hash` of type `type_hash`.
    pub fn asset(&mut self, hash: u32, type_hash: u32) -> Result<Vec<u8>, AssetError> {
        for b in self.blocks_of(hash) {
            let decoded = self.block(b)?;
            for (e, data) in BlockContents::parse(&decoded)?.iter() {
                if e.type_hash == type_hash && e.name_hash == hash && e.unk_0x08 == 0 {
                    return Ok(data.to_vec());
                }
            }
        }
        Err(AssetError::Missing {
            kind: "asset",
            hash,
        })
    }

    /// Every asset of type `type_hash` stored in the same blocks as asset
    /// `hash` (a terrain cell's scatter, say), each once.
    pub fn assets_beside(&mut self, hash: u32, type_hash: u32) -> Result<Vec<Vec<u8>>, AssetError> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for b in self.blocks_of(hash) {
            let decoded = self.block(b)?;
            for (e, data) in BlockContents::parse(&decoded)?.iter() {
                if e.type_hash == type_hash && e.unk_0x08 == 0 && seen.insert(e.name_hash) {
                    out.push(data.to_vec());
                }
            }
        }
        Ok(out)
    }

    /// Every base asset in the blocks holding `hash`: type, name and
    /// length, for logs.
    pub fn census(&mut self, hash: u32) -> Result<Vec<(u32, u32, usize)>, AssetError> {
        let mut out = Vec::new();
        for b in self.blocks_of(hash) {
            let decoded = self.block(b)?;
            for (e, data) in BlockContents::parse(&decoded)?.iter() {
                if e.unk_0x08 == 0 {
                    out.push((e.type_hash, e.name_hash, data.len()));
                }
            }
        }
        Ok(out)
    }

    /// The blocks the 360 holds for asset `hash` asked for at quality
    /// `level` (0 finest to 3 coarsest): its block of that level and of every
    /// coarser one it has. From the 360 code: an ASET record's four block
    /// indices are its blocks for levels 0 to 3 (`Archive_MakeReadReq`
    /// 0x828486B0), and a model's parts follow its level
    /// (`ResParts_SetLevel` 0x8256E970); a request at a level keeps the
    /// coarser ones (the manager's level references, `Res_AddLevelRef`
    /// 0x82847D98).
    fn blocks_at(&self, hash: u32, level: u8) -> Vec<usize> {
        let mut blocks: Vec<usize> = self
            .wad
            .index()
            .assets_by_hash(hash)
            .flat_map(|a| level_blocks(a.alt_blocks, a.block, level))
            .map(usize::from)
            .collect();
        blocks.sort_unstable();
        blocks.dedup();
        blocks
    }

    /// Model `hash` with all its streamed geometry.
    pub fn model(&mut self, hash: u32) -> Result<ModelData, AssetError> {
        let blocks = self.blocks_of(hash);
        self.model_from(hash, blocks)
    }

    /// Model `hash` as the 360 has it at quality `level` (0 finest to 3
    /// coarsest): the streamed geometry in its blocks of that level and the
    /// coarser ones ([`population::quality_level`](crate::population::quality_level)
    /// gives the level an object's distance asks for). Level 0 is the
    /// whole model, as [`model`](Self::model).
    pub fn model_at(&mut self, hash: u32, level: u8) -> Result<ModelData, AssetError> {
        let blocks = self.blocks_at(hash, level);
        self.model_from(hash, blocks)
    }

    fn model_from(&mut self, hash: u32, blocks: Vec<usize>) -> Result<ModelData, AssetError> {
        let (mut base, mut chunks) = (None, Vec::new());
        for b in blocks {
            let decoded = self.block(b)?;
            for (e, data) in BlockContents::parse(&decoded)?.iter() {
                if e.type_hash == MODEL_TYPE && e.name_hash == hash {
                    if e.unk_0x08 == 0 {
                        base = Some(data.to_vec());
                    } else {
                        chunks.push((e.unk_0x08, data.to_vec()));
                    }
                }
            }
        }
        chunks.sort_by_key(|c| c.0);
        let base = base.ok_or(AssetError::Missing {
            kind: "model",
            hash,
        })?;
        Ok(ModelData {
            hash,
            base,
            chunks: chunks.into_iter().map(|c| c.1).collect(),
        })
    }

    /// Texture `hash` decoded to RGBA8, starting at the largest mip no wider
    /// than `max_width` and going down to 1x1. Uses the streamed tiers when
    /// they are present and the resident mips otherwise.
    pub fn texture(&mut self, hash: u32, max_width: u32) -> Result<DecodedTexture, AssetError> {
        let blocks = self.blocks_of(hash);
        self.texture_from(hash, max_width, blocks, None)
    }

    /// Texture `hash` as the 360 holds it at quality `level` (0 finest to 3
    /// coarsest), decoded as [`texture`](Self::texture) does: the streamed
    /// tiers in its blocks of that level and the coarser ones, and its
    /// resident mips. From the 360 code, as for [`model_at`](Self::model_at):
    /// a texture's ASET record's four blocks are its levels'
    /// (`Archive_MakeReadReq` 0x828486B0), and a request at a level holds
    /// the coarser ones. Level 3 is the resident mips alone, or one colour
    /// for a shading map without them ([`Texture::solid_at`]).
    pub fn texture_at(
        &mut self,
        hash: u32,
        max_width: u32,
        level: u8,
    ) -> Result<DecodedTexture, AssetError> {
        let blocks = self.blocks_at(hash, level);
        self.texture_from(hash, max_width, blocks, Some(level))
    }

    /// Cube texture `hash` whole: its width, and each face's (+x, -x, +y,
    /// -y, +z, -z) mip chain as RGBA8.
    pub fn cube(&mut self, hash: u32) -> Result<(u32, CubeFaces), AssetError> {
        let missing = AssetError::Missing {
            kind: "cube texture",
            hash,
        };
        let err = |source| AssetError::Texture { hash, source };
        for b in self.blocks_of(hash) {
            let decoded = self.block(b)?;
            for (e, data) in BlockContents::parse(&decoded)?.iter() {
                if e.type_hash != TEXTURE_TYPE || e.name_hash != hash {
                    continue;
                }
                let Ok(tex) = Texture::parse(data) else {
                    continue;
                };
                if tex.info.faces() != 6 {
                    return Err(missing);
                }
                let mut faces = CubeFaces::default();
                for m in tex.resident_mips() {
                    let rgba = m.to_rgba8(tex.info.format).map_err(err)?;
                    faces[m.face as usize].push(rgba);
                }
                return Ok((u32::from(tex.info.width), faces));
            }
        }
        Err(missing)
    }

    fn texture_from(
        &mut self,
        hash: u32,
        max_width: u32,
        blocks: Vec<usize>,
        level: Option<u8>,
    ) -> Result<DecodedTexture, AssetError> {
        let mut base = None;
        let mut tiers: [Option<Vec<u8>>; 3] = Default::default();
        for b in blocks {
            let tier = block_tier(&self.wad.index().blocks()[b].path);
            let decoded = self.block(b)?;
            for (e, data) in BlockContents::parse(&decoded)?.iter() {
                if e.type_hash != TEXTURE_TYPE || e.name_hash != hash {
                    continue;
                }
                let Ok(u) = Ucfx::parse(data) else { continue };
                if u.top_level(INFO).is_some() {
                    base = Some(data.to_vec());
                } else if let (Some(t), Some(body)) = (tier.filter(|&t| t < 3), u.top_level(BODY)) {
                    tiers[t] = Some(body.to_vec());
                }
            }
        }
        let base = base.ok_or(AssetError::Missing {
            kind: "texture",
            hash,
        })?;
        let tex = Texture::parse(&base).map_err(|source| AssetError::Texture { hash, source })?;
        let chunks = [
            tiers[0].as_deref(),
            tiers[1].as_deref(),
            tiers[2].as_deref(),
        ];
        DecodedTexture::of(hash, &tex, chunks, max_width, level)
    }
}

impl DecodedTexture {
    /// Texture `hash`, `tex` with its streamed tiers `chunks`, as
    /// [`AssetSource::texture`] (`level` `None`) or
    /// [`AssetSource::texture_at`] gives it.
    fn of(
        hash: u32,
        tex: &Texture,
        chunks: [Option<&[u8]>; 3],
        max_width: u32,
        level: Option<u8>,
    ) -> Result<Self, AssetError> {
        let err = |source| AssetError::Texture { hash, source };
        let format = tex.info.format;
        let lod_bias = tex.info.lod_bias;
        let flags = tex.info.flags;
        let has_alpha = matches!(
            format,
            PixelFormat::Dxt3 | PixelFormat::Dxt5 | PixelFormat::A8R8G8B8
        );
        let finest = (u32::from(tex.info.width), u32::from(tex.info.height));
        if let Some(colour) = level.and_then(|l| tex.solid_at(usize::from(l))) {
            return Ok(DecodedTexture {
                width: 4,
                height: 4,
                finest,
                mips: vec![colour.repeat(16)],
                // Its own pixels are not in, so nothing says it cuts out.
                alpha: false,
                linear: false,
                lod_bias,
                flags,
                solid: true,
            });
        }
        // The whole chain, read whole; at a level, the tiers from it on.
        let chain = level.is_none().then(|| tex.assemble(chunks).ok()).flatten();
        let all = match (level, &chain) {
            (Some(level), _) => tex
                .level_mips(usize::from(level), chunks)
                .unwrap_or_else(|_| tex.resident_mips()),
            (None, Some(c)) => tex.chain_mips(c).map_err(err)?,
            (None, None) => tex.resident_mips(),
        };
        let mut mips = Vec::new();
        let mut size: Option<(u32, u32)> = None;
        for m in all.iter().skip_while(|m| m.width > max_width.max(1)) {
            let expected = match size {
                None => (m.width, m.height),
                Some((w, h)) => ((w / 2).max(1), (h / 2).max(1)),
            };
            // Stop at a gap in the chain rather than upload a broken one.
            if (m.width, m.height) != expected {
                break;
            }
            mips.push(m.to_rgba8(format).map_err(err)?);
            size = Some(expected);
        }
        let (width, height) = all
            .iter()
            .find(|m| m.width <= max_width.max(1))
            .map(|m| (m.width, m.height))
            .ok_or(AssetError::Missing {
                kind: "texture mip",
                hash,
            })?;
        let alpha = has_alpha && mips.first().is_some_and(|m| looks_cut_out(m));
        Ok(DecodedTexture {
            width,
            height,
            finest,
            mips,
            alpha,
            linear: false,
            lod_bias,
            flags,
            solid: false,
        })
    }
}

/// Whether an RGBA8 image's alpha cuts shapes out (leaves, fences: some
/// pixels clear, most fully clear or fully solid) rather than holding a
/// mask for something else (shine, dirt), which is mostly in between.
pub fn looks_cut_out(rgba: &[u8]) -> bool {
    let n = rgba.len() / 4;
    if n == 0 {
        return false;
    }
    let (mut clear, mut between) = (0usize, 0usize);
    for p in rgba.chunks_exact(4) {
        if p[3] < 128 {
            clear += 1;
        }
        if (32..224).contains(&p[3]) {
            between += 1;
        }
    }
    clear * 100 >= n && between * 100 <= n * 35
}

#[cfg(test)]
mod tests {
    #[test]
    fn cut_outs_are_mostly_clear_or_solid() {
        let image =
            |alphas: &[u8]| -> Vec<u8> { alphas.iter().flat_map(|&a| [9, 9, 9, a]).collect() };
        assert!(super::looks_cut_out(&image(&[0, 0, 255, 255, 255, 128])));
        // A shine mask: all in between.
        assert!(!super::looks_cut_out(&image(&[60, 90, 120, 150, 200, 100])));
        // Solid everywhere.
        assert!(!super::looks_cut_out(&image(&[255; 8])));
    }

    use super::*;

    /// A specular map with nothing resident is black at level 3, where it
    /// used to be missing, and its own mips from level 2 on. A picture keeps
    /// its resident mips.
    #[test]
    fn a_shading_map_with_nothing_resident_is_solid_at_level_3() {
        use m2_assets::texture::{FLAG_SPECULAR, TextureInfo, TextureKind};
        let mut tex = Texture {
            name: None,
            info: TextureInfo {
                width: 8,
                height: 8,
                depth: 1,
                mip_count: 2,
                flags: FLAG_SPECULAR,
                kind: TextureKind::Texture2d,
                unk_0x0c: 1,
                format: PixelFormat::A8R8G8B8,
                lod_bias: -1.0,
                chain_len: (64 + 16) * 4,
                tier_masks: [0, 0, 3, 0],
            },
            body: &[],
        };
        let (large, small) = ([200u8; 64 * 4], [90u8; 16 * 4]);
        let both = [&large[..], &small[..]].concat();
        let read = |tex: &Texture, chunk, level| {
            DecodedTexture::of(7, tex, [None, None, chunk], 2048, Some(level)).unwrap()
        };
        let far = read(&tex, None, 3);
        assert!(far.solid && !far.alpha);
        assert_eq!((far.width, far.height, far.finest), (4, 4, (8, 8)));
        assert_eq!(far.mips, [vec![0; 64]]);
        assert_eq!((far.lod_bias, far.flags), (-1.0, FLAG_SPECULAR));
        let near = read(&tex, Some(&both), 2);
        assert!(!near.solid);
        assert_eq!((near.width, near.mips.len()), (8, 2));
        assert_eq!(near.mips[0], large);

        tex.info.flags = 0;
        tex.info.tier_masks = [0, 0, 1, 2];
        tex.body = &small;
        let picture = read(&tex, None, 3);
        assert!(!picture.solid);
        assert_eq!((picture.width, picture.mips), (4, vec![small.to_vec()]));
    }

    /// A level reads its own block and the coarser ones, skipping levels
    /// the asset has no block at; level 3 is the one block every asset has.
    #[test]
    fn a_level_reads_its_block_and_the_coarser_ones() {
        let at = |alt, l| level_blocks(alt, 9, l).collect::<Vec<_>>();
        assert_eq!(at([1, 2, 3], 0), [1, 2, 3, 9]);
        assert_eq!(at([1, 2, 3], 1), [2, 3, 9]);
        assert_eq!(at([1, 2, 3], 2), [3, 9]);
        assert_eq!(at([1, 2, 3], 3), [9]);
        assert_eq!(at([NO_BLOCK, 2, NO_BLOCK], 0), [2, 9]);
        assert_eq!(at([NO_BLOCK; 3], 0), [9]);
    }

    #[test]
    fn tiers_from_block_paths() {
        assert_eq!(block_tier(r"vz\textures_P0_Q1"), Some(1));
        assert_eq!(block_tier(r"vz\textures_P0"), None);
        assert_eq!(block_tier("x_Qz"), None);
    }

    #[test]
    fn install_needs_the_world_archive() {
        let dir = std::env::temp_dir().join(format!("m2-install-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("data")).unwrap();
        assert!(matches!(
            Install::find(&dir),
            Err(AssetError::NotAnInstall(_))
        ));
        std::fs::write(dir.join("data").join("vz.wad"), b"").unwrap();
        let install = Install::find(&dir).unwrap();
        assert_eq!(install.data, dir.join("data"));
        let via_data = Install::find(&dir.join("data")).unwrap();
        assert_eq!(via_data.root, dir);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn installs_are_found_in_the_usual_folders() {
        let pf = std::env::temp_dir().join(format!("m2-detect-{}", std::process::id()));
        let root = pf.join("EA Games").join("Mercenaries 2 World in Flames");
        std::fs::create_dir_all(root.join("data")).unwrap();
        assert!(Install::detect_in([pf.clone()]).is_none());
        std::fs::write(root.join("data").join("vz.wad"), b"").unwrap();
        assert_eq!(Install::detect_in([pf.clone()]).unwrap().root, root);
        std::fs::remove_dir_all(&pf).unwrap();
    }
}
