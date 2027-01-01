//! Models on the GPU.
//!
//! Loading is split so the slow half can run on a loader thread:
//! [`CpuModel::build`] turns a parsed [`Model`] into upload-ready vertex and
//! index bytes (no GPU, `Send`), and [`GpuModel::upload`] creates the
//! buffers on a [`RenderBackend`] and resolves materials through a shared
//! [`MaterialCache`], where each texture is uploaded once however many
//! models use it. [`GpuModel::draw`] queues every piece at a world
//! transform.
//!
//! Skinned geometry is drawn in its bind pose for now; animation drives it
//! once the animation runtime lands.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek};
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, Sender, channel};

use m2_assets::mixer::Mixer;
use m2_assets::model::{GeometryKind, Material, ModelInfo, Node, TOPOLOGY};
use m2_assets::vertex::{DeclType, DeclUsage};
use m2_assets::{Model, Ucfx};
use m2_math::glam::{Mat4, Quat, Vec3};
use m2_render::{
    BackendError, BlendMode, DepthFade, DrawCall, DrawQueue, Emissive, Geometry, IndexBufferDesc,
    IndexBufferHandle, IndexFormat, Layer, MaterialDesc, MaterialId, NormalMap, Primitive,
    Reflection, RenderBackend, SkinHandle, Specular, TextureDesc, TextureFormat, TextureHandle,
    Topology, VertexBufferDesc, VertexBufferHandle, VertexElement, VertexFormat, VertexSemantic,
    generate_mips,
};

use crate::assets::{AssetError, AssetSource, DecodedTexture, ModelData};
use crate::physics::{CollisionShape, PathSolid};
use crate::technique::Technique;

/// An uploaded texture and what its pixels say about it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Uploaded {
    pub handle: TextureHandle,
    /// Its alpha cuts shapes out.
    pub alpha: bool,
    /// As a normal map, x is in alpha rather than red.
    pub alpha_x: bool,
    /// Its mip LOD bias (see [`DecodedTexture::lod_bias`]).
    pub lod_bias: f32,
    /// Its header's flags (see [`DecodedTexture::flags`]).
    pub flags: u16,
    /// It holds data rather than colour ([`DecodedTexture::linear`]).
    pub linear: bool,
    /// The size it was read at, and the texture's own
    /// ([`DecodedTexture::finest`]).
    pub size: (u32, u32),
    pub finest: (u32, u32),
    /// One colour in place of its own pixels ([`DecodedTexture::solid`]).
    pub solid: bool,
}

/// What a model material is cached by.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct MaterialKey {
    name: u32,
    textures: Vec<u32>,
    technique: u32,
    flags: u16,
    constants: [u32; m2_assets::model::MATERIAL_CONSTANTS],
    depth_bias: bool,
    /// Its depth fade (f32 bits), and whether it is blended for it.
    fade: Option<([u32; 2], bool)>,
}

/// A model material in use ([`MaterialCache::release`]).
#[derive(Debug)]
struct Held {
    count: u32,
    key: Option<MaterialKey>,
    textures: Vec<u32>,
}

/// Textures and materials shared between models.
#[derive(Debug)]
pub struct MaterialCache {
    /// `None`: the texture could not be read; its materials draw untextured.
    textures: HashMap<u32, Option<Uploaded>>,
    /// By everything in the record that shapes the material, and depth
    /// bias: records sharing a name can differ in flags, constants and
    /// maps (the AMX-30's tracks are two-sided, the M1A1's of the same
    /// name not).
    materials: HashMap<MaterialKey, MaterialId>,
    defined: Vec<(MaterialId, MaterialDesc)>,
    /// Materials that blend over what is behind them.
    translucent: HashSet<MaterialId>,
    next_material: u32,
    /// Material ids given back ([`release`](Self::release)), handed out
    /// again before new ones (only the low 16 bits reach the sort key).
    free_ids: Vec<u32>,
    /// Model materials in use: how many uploads hold each, what it is
    /// cached under and the textures it holds.
    held: HashMap<MaterialId, Held>,
    /// How many model materials hold each texture.
    texture_holds: HashMap<u32, u32>,
    /// Every material, including ones defined later, draws both faces.
    all_double_sided: bool,
    /// Largest texture width to read for models; bigger mips are skipped.
    pub max_texture_width: u32,
    /// The quality level each texture read at one was read at
    /// ([`add_texture_at`](Self::add_texture_at)); the rest were read
    /// whole.
    texture_levels: HashMap<u32, u8>,
    /// Textures something reads whole ([`add_texture`](Self::add_texture),
    /// [`load_textures`](Self::load_textures)): kept whole while held.
    whole: HashSet<u32>,
    /// Per texture, how many models hold it at each quality level
    /// ([`hold_levels`](Self::hold_levels)).
    level_refs: HashMap<u32, [u32; 4]>,
    /// Textures whose held levels changed, to read again at the finest
    /// ([`relevel_textures`](Self::relevel_textures)).
    relevel: HashSet<u32>,
    /// Reads those textures off this thread
    /// ([`read_on_thread`](Self::read_on_thread)); `None`: read here.
    reader: Option<TextureReader>,
}

/// A thread decoding textures to be read again at another level.
#[derive(Debug)]
struct TextureReader {
    ask: Sender<Ask>,
    read: Receiver<LevelRead>,
    /// The textures asked for and not yet back.
    asked: HashSet<u32>,
}

#[derive(Debug)]
struct Ask {
    hash: u32,
    width: u32,
    level: u8,
    linear: bool,
}

#[derive(Debug)]
struct LevelRead {
    hash: u32,
    level: u8,
    texture: Option<DecodedTexture>,
}

/// Texture `ask.hash` decoded, its mips filtered; `None` when it can't be
/// read.
fn decode<R: Read + Seek>(source: &mut AssetSource<R>, ask: &Ask) -> Option<DecodedTexture> {
    let mut t = source.texture_at(ask.hash, ask.width, ask.level).ok()?;
    if t.mips.is_empty() {
        return None;
    }
    t.linear = ask.linear;
    complete_mips(&mut t);
    Some(t)
}

impl Default for MaterialCache {
    fn default() -> Self {
        Self {
            textures: HashMap::new(),
            materials: HashMap::new(),
            defined: Vec::new(),
            translucent: HashSet::new(),
            // 0 stays the backend's default material.
            next_material: 1,
            free_ids: Vec::new(),
            held: HashMap::new(),
            texture_holds: HashMap::new(),
            all_double_sided: false,
            max_texture_width: MODEL_TEXTURE_WIDTH,
            texture_levels: HashMap::new(),
            whole: HashSet::new(),
            level_refs: HashMap::new(),
            relevel: HashSet::new(),
            reader: None,
        }
    }
}

impl MaterialCache {
    /// What its tables take in memory (not the textures, which are the
    /// GPU's), for the memory log ([`crate::memory`]).
    pub fn memory(&self) -> crate::memory::Held {
        use crate::memory::{map, set, vec};
        let key = |k: &MaterialKey| vec(&k.textures);
        let bytes = map(&self.textures)
            + map(&self.materials)
            + self.materials.keys().map(key).sum::<u64>()
            + vec(&self.defined)
            + set(&self.translucent)
            + vec(&self.free_ids)
            + map(&self.held)
            + (self.held.values())
                .map(|h| vec(&h.textures) + h.key.as_ref().map_or(0, key))
                .sum::<u64>()
            + map(&self.texture_holds)
            + map(&self.texture_levels)
            + set(&self.whole)
            + map(&self.level_refs)
            + set(&self.relevel);
        crate::memory::Held::new("material tables", self.defined.len(), bytes)
    }

    pub fn new() -> Self {
        Self::default()
    }

    /// Whether texture `hash` has been added (successfully or not).
    pub fn has_texture(&self, hash: u32) -> bool {
        self.textures.contains_key(&hash)
    }

    /// The uploaded texture `hash` and whether it has alpha.
    pub fn texture(&self, hash: u32) -> Option<(TextureHandle, bool)> {
        self.uploaded(hash).map(|t| (t.handle, t.alpha))
    }

    /// The textures model material `id` holds (none for a material not
    /// made by [`material`](Self::material)).
    pub fn material_textures_held(&self, id: MaterialId) -> &[u32] {
        self.held.get(&id).map_or(&[], |h| &h.textures)
    }

    /// The uploaded texture `hash`.
    pub fn uploaded(&self, hash: u32) -> Option<Uploaded> {
        self.textures.get(&hash).copied().flatten()
    }

    /// Uploads a decoded texture under `hash`, or records that it could not
    /// be read (`None`). One already known is kept, and wanted whole from
    /// now on ([`want_whole`](Self::want_whole)).
    pub fn add_texture(
        &mut self,
        backend: &mut dyn RenderBackend,
        hash: u32,
        texture: Option<&DecodedTexture>,
    ) -> Result<(), BackendError> {
        if self.has_texture(hash) {
            self.want_whole([hash]);
            return Ok(());
        }
        self.insert_texture(backend, hash, texture)?;
        self.whole.insert(hash);
        Ok(())
    }

    /// Something that reads its textures whole draws with `textures`: those
    /// known are kept whole until freed, and one a model read at a coarser
    /// level is read again by [`relevel_textures`](Self::relevel_textures).
    /// On the 360 a resource is at the finest level anyone asks for
    /// (`Res_AddLevelRef` 0x82847D98). Ours: this wish lasts until the
    /// texture is freed, not until the one who had it goes.
    pub fn want_whole(&mut self, textures: impl IntoIterator<Item = u32>) {
        for t in textures {
            if self.has_texture(t) && self.whole.insert(t) {
                self.relevel.insert(t);
            }
        }
    }

    /// As [`add_texture`](Self::add_texture), for `texture` read at quality
    /// `level` ([`AssetSource::texture_at`]): it is read again at another
    /// level as the models holding it ask ([`hold_levels`](Self::hold_levels)).
    pub fn add_texture_at(
        &mut self,
        backend: &mut dyn RenderBackend,
        hash: u32,
        texture: Option<&DecodedTexture>,
        level: u8,
    ) -> Result<(), BackendError> {
        if self.has_texture(hash) {
            return Ok(());
        }
        self.insert_texture(backend, hash, texture)?;
        self.texture_levels.insert(hash, level);
        Ok(())
    }

    fn insert_texture(
        &mut self,
        backend: &mut dyn RenderBackend,
        hash: u32,
        texture: Option<&DecodedTexture>,
    ) -> Result<(), BackendError> {
        let uploaded = match texture {
            Some(t) if !t.mips.is_empty() => {
                let (handle, alpha) = upload_texture(backend, t)?;
                Some(Uploaded {
                    handle,
                    alpha,
                    alpha_x: alpha_holds_x(t),
                    lod_bias: t.lod_bias,
                    flags: t.flags,
                    linear: t.linear,
                    size: (t.width, t.height),
                    finest: t.finest,
                    solid: t.solid,
                })
            }
            _ => None,
        };
        self.textures.insert(hash, uploaded);
        Ok(())
    }

    /// Reads and uploads the textures in `requests` not yet known: (hash,
    /// whether it holds data rather than colour), as
    /// [`material_textures`] lists them.
    pub fn load_textures<R: Read + Seek>(
        &mut self,
        backend: &mut dyn RenderBackend,
        source: &mut AssetSource<R>,
        requests: impl IntoIterator<Item = (u32, bool)>,
    ) -> Result<(), BackendError> {
        for (hash, linear) in requests {
            // Read at a level and wanted whole now: whole at once, so the
            // caller gets the whole one's handle.
            if self.texture_levels.get(&hash).is_some_and(|&l| l > 0) {
                self.whole.insert(hash);
                self.read_again(backend, source, hash, 0)?;
            }
            self.whole.insert(hash);
            if !self.has_texture(hash) {
                let t = source
                    .texture(hash, self.max_texture_width)
                    .ok()
                    .map(|mut t| {
                        t.linear = linear;
                        t
                    });
                self.add_texture(backend, hash, t.as_ref())?;
            }
        }
        Ok(())
    }

    /// Adds `cpu`'s textures: those it decoded ahead as they are, the rest
    /// read from `source`.
    pub fn load_model_textures<R: Read + Seek>(
        &mut self,
        backend: &mut dyn RenderBackend,
        source: &mut AssetSource<R>,
        cpu: &CpuModel,
    ) -> Result<(), BackendError> {
        for (hash, t) in &cpu.textures {
            if !self.has_texture(*hash) {
                self.add_texture(backend, *hash, t.as_ref())?;
            }
        }
        self.load_textures(backend, source, cpu.texture_requests())
    }

    /// As [`load_model_textures`](Self::load_model_textures), for a model
    /// read at quality `level`: textures not yet in are read at that level
    /// (those it decoded ahead are taken to be). A model's textures load
    /// at its level on the 360: its parts' texture requests (type
    /// 0xF011157A, made by 0x8256DD60) follow the model's level
    /// (`ResParts_SetLevel` 0x8256E970, from the model type's vtable +0x40,
    /// 0x821C1D90). Hold the level once the model is up
    /// ([`GpuModel::hold_texture_level`]).
    pub fn load_model_textures_at<R: Read + Seek>(
        &mut self,
        backend: &mut dyn RenderBackend,
        source: &mut AssetSource<R>,
        cpu: &CpuModel,
        level: u8,
    ) -> Result<(), BackendError> {
        for (hash, t) in &cpu.textures {
            self.add_texture_at(backend, *hash, t.as_ref(), level)?;
        }
        for (hash, linear) in cpu.texture_requests() {
            if !self.has_texture(hash) {
                let t = source
                    .texture_at(hash, self.max_texture_width, level)
                    .ok()
                    .map(|mut t| {
                        t.linear = linear;
                        t
                    });
                self.add_texture_at(backend, hash, t.as_ref(), level)?;
            }
        }
        Ok(())
    }

    /// One more model holds `textures` at quality `level`. A texture is
    /// kept at the finest level any holder asks for, as the 360's resource
    /// manager keeps a resource at its finest referenced level (its level
    /// references, `Res_AddLevelRef` 0x82847D98); a change is read in by
    /// [`relevel_textures`](Self::relevel_textures).
    pub fn hold_levels(&mut self, textures: &[u32], level: u8) {
        let l = usize::from(level.min(3));
        for &t in textures {
            self.level_refs.entry(t).or_default()[l] += 1;
            self.relevel.insert(t);
        }
    }

    /// Gives back a hold of [`hold_levels`](Self::hold_levels).
    pub fn drop_levels(&mut self, textures: &[u32], level: u8) {
        let l = usize::from(level.min(3));
        for &t in textures {
            if let Some(r) = self.level_refs.get_mut(&t) {
                r[l] = r[l].saturating_sub(1);
                if r.iter().all(|&n| n == 0) {
                    self.level_refs.remove(&t);
                }
                self.relevel.insert(t);
            }
        }
    }

    /// The level texture `hash` is to be held at: whole when something
    /// reads it whole, else the finest its holders ask for; `None` when
    /// nothing holds it at a level.
    pub fn wanted_level(&self, hash: u32) -> Option<u8> {
        if self.whole.contains(&hash) {
            return Some(0);
        }
        let r = self.level_refs.get(&hash)?;
        (0..4u8).find(|&l| r[usize::from(l)] > 0)
    }

    /// The level texture `hash` was read at (0 for one read whole).
    pub fn texture_level(&self, hash: u32) -> Option<u8> {
        self.has_texture(hash)
            .then(|| self.texture_levels.get(&hash).copied().unwrap_or(0))
    }

    /// Has [`relevel_textures`](Self::relevel_textures) read its textures
    /// on a thread of their own, from `source`; this thread only uploads
    /// them.
    pub fn read_on_thread<R: Read + Seek + Send + 'static>(
        &mut self,
        mut source: AssetSource<R>,
    ) -> std::io::Result<()> {
        let (ask, asks) = channel::<Ask>();
        let (done, read) = channel();
        std::thread::Builder::new()
            .name("texture levels".into())
            .spawn(move || {
                // Ends when the cache drops its end of either channel.
                for a in asks {
                    let texture = decode(&mut source, &a);
                    let (hash, level) = (a.hash, a.level);
                    if done
                        .send(LevelRead {
                            hash,
                            level,
                            texture,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })?;
        self.reader = Some(TextureReader {
            ask,
            read,
            asked: HashSet::new(),
        });
        Ok(())
    }

    /// Reads again, at the level their holders now ask for, the textures
    /// whose holds changed, while `budget` lasts (at least one): uploaded
    /// anew, put in place in every material drawing with them, and the old
    /// upload freed. Returns how many were read again. With
    /// [`read_on_thread`](Self::read_on_thread) they are read there, and
    /// put in place by a later call.
    pub fn relevel_textures<R: Read + Seek>(
        &mut self,
        backend: &mut dyn RenderBackend,
        source: &mut AssetSource<R>,
        budget: std::time::Duration,
    ) -> Result<usize, BackendError> {
        let started = std::time::Instant::now();
        let mut done = 0;
        let pending: Vec<u32> = self.relevel.iter().copied().collect();
        for hash in pending {
            if self.reader.is_none() && done > 0 && started.elapsed() > budget {
                break;
            }
            self.relevel.remove(&hash);
            let Some(ask) = self.ask_for(hash) else {
                continue;
            };
            match &mut self.reader {
                // One already on its way is checked again as it arrives.
                Some(r) => {
                    if r.asked.insert(hash) && r.ask.send(ask).is_err() {
                        self.reader = None;
                        self.relevel.insert(hash);
                    }
                }
                None => {
                    if let Some(t) = decode(source, &ask) {
                        self.put_level(backend, hash, ask.level, &t)?;
                        done += 1;
                    }
                }
            }
        }
        while done == 0 || started.elapsed() <= budget {
            let Some(r) = &mut self.reader else {
                break;
            };
            let Ok(read) = r.read.try_recv() else {
                break;
            };
            r.asked.remove(&read.hash);
            let Some(t) = read.texture else {
                continue;
            };
            // Its holders may have changed while it was read.
            match self.ask_for(read.hash) {
                Some(a) if a.level == read.level => {
                    self.put_level(backend, read.hash, read.level, &t)?;
                    done += 1;
                }
                Some(_) => {
                    self.relevel.insert(read.hash);
                }
                None => {}
            }
        }
        Ok(done)
    }

    /// For tests: [`relevel_textures`](Self::relevel_textures) with a
    /// reading thread that answers each (texture, level) asked for with
    /// `read`. Returns what was asked for.
    #[cfg(test)]
    pub(crate) fn relevel_with(
        &mut self,
        backend: &mut dyn RenderBackend,
        read: impl Fn(u8) -> DecodedTexture,
    ) -> Vec<(u32, u8)> {
        // An archive of a header alone: the thread reads, not this source.
        let (end, zero) = (0x48u32.to_le_bytes(), 0u32.to_le_bytes());
        let mut wad = [*b"FFCS", 2u32.to_le_bytes(), zero].concat();
        for chunk in [b"INDX", b"DATA", b"CSUM", b"ASET", b"PTHS"] {
            wad.extend([*chunk, end, zero].concat());
        }
        let mut source = AssetSource::new(std::io::Cursor::new(wad)).unwrap();
        let (ask, asks) = channel();
        let (done, answers) = channel();
        self.reader = Some(TextureReader {
            ask,
            read: answers,
            asked: HashSet::new(),
        });
        let long = std::time::Duration::from_secs(60);
        self.relevel_textures(backend, &mut source, long).unwrap();
        let mut asked = Vec::new();
        for Ask { hash, level, .. } in asks.try_iter() {
            asked.push((hash, level));
            let texture = Some(read(level));
            let answer = LevelRead {
                hash,
                level,
                texture,
            };
            done.send(answer).unwrap();
        }
        self.relevel_textures(backend, &mut source, long).unwrap();
        self.reader = None;
        asked
    }

    /// What to read of texture `hash`, when it is uploaded at another
    /// level than its holders ask for.
    fn ask_for(&self, hash: u32) -> Option<Ask> {
        let level = self.wanted_level(hash)?;
        if level == self.texture_level(hash)? {
            return None;
        }
        Some(Ask {
            hash,
            width: self.max_texture_width,
            level,
            linear: self.uploaded(hash)?.linear,
        })
    }

    /// Reads texture `hash` again at `level`, here and now, and puts it in
    /// place of the one uploaded. False, and nothing done, when it isn't
    /// uploaded or can't be read.
    fn read_again<R: Read + Seek>(
        &mut self,
        backend: &mut dyn RenderBackend,
        source: &mut AssetSource<R>,
        hash: u32,
        level: u8,
    ) -> Result<bool, BackendError> {
        let Some(old) = self.uploaded(hash) else {
            return Ok(false);
        };
        let ask = Ask {
            hash,
            width: self.max_texture_width,
            level,
            linear: old.linear,
        };
        let Some(t) = decode(source, &ask) else {
            return Ok(false);
        };
        self.put_level(backend, hash, level, &t)?;
        Ok(true)
    }

    /// Puts `t`, texture `hash` read at `level`, in place of the one
    /// uploaded.
    fn put_level(
        &mut self,
        backend: &mut dyn RenderBackend,
        hash: u32,
        level: u8,
        t: &DecodedTexture,
    ) -> Result<(), BackendError> {
        let Some(old) = self.uploaded(hash) else {
            return Ok(());
        };
        let (handle, _) = upload_texture(backend, t)?;
        // Its cut-out and swizzle stay as first read, so its materials
        // draw the same way; but one colour doesn't tell the swizzle.
        let alpha_x = if old.solid || t.solid {
            alpha_holds_x(t)
        } else {
            old.alpha_x
        };
        self.replace_texture(backend, old.handle, handle, alpha_x)?;
        backend.destroy_texture(old.handle)?;
        let size = (t.width, t.height);
        self.textures.insert(
            hash,
            Some(Uploaded {
                handle,
                size,
                alpha_x,
                solid: t.solid,
                ..old
            }),
        );
        self.texture_levels.insert(hash, level);
        Ok(())
    }

    /// Puts texture `new` in place of `old` in every material defined; as
    /// a normal map it has x in alpha if `alpha_x`.
    fn replace_texture(
        &mut self,
        backend: &mut dyn RenderBackend,
        old: TextureHandle,
        new: TextureHandle,
        alpha_x: bool,
    ) -> Result<(), BackendError> {
        for (id, desc) in &mut self.defined {
            if swap_handle(desc, old, new) {
                if let Some(n) = desc.normal_map.as_mut().filter(|n| n.texture == new) {
                    n.alpha_x = alpha_x;
                }
                backend.set_material(
                    *id,
                    &MaterialDesc {
                        double_sided: self.all_double_sided || desc.double_sided,
                        ..*desc
                    },
                )?;
            }
        }
        Ok(())
    }

    /// The material for a model material record, shaded as its technique
    /// says (see [`Technique`]): base colour from slot 0, alpha-tested when
    /// that texture has alpha, and the specular and normal maps when the
    /// technique has them. Add the textures first; a texture not yet added
    /// is left out and the material is not cached.
    pub fn material(
        &mut self,
        backend: &mut dyn RenderBackend,
        material: &Material,
    ) -> Result<MaterialId, BackendError> {
        self.material_biased(backend, material, false, None)
    }

    /// As [`material`](Self::material), its alpha going with view depth by
    /// `fade`: a cut-out thins out, anything else is `blended` with what is
    /// behind it, or drawn whole.
    pub fn fading_material(
        &mut self,
        backend: &mut dyn RenderBackend,
        material: &Material,
        fade: DepthFade,
        blended: bool,
    ) -> Result<MaterialId, BackendError> {
        self.material_biased(backend, material, false, Some((fade, blended)))
    }

    /// As [`material`](Self::material), for a surface laid over another
    /// (roads and markings on the ground): it wins the depth test.
    pub fn overlay_material(
        &mut self,
        backend: &mut dyn RenderBackend,
        material: &Material,
    ) -> Result<MaterialId, BackendError> {
        self.material_biased(backend, material, true, None)
    }

    fn material_biased(
        &mut self,
        backend: &mut dyn RenderBackend,
        material: &Material,
        depth_bias: bool,
        fade: Option<(DepthFade, bool)>,
    ) -> Result<MaterialId, BackendError> {
        let texture_hash = base_texture(material);
        let key = MaterialKey {
            name: material.name_hash,
            textures: material.textures.clone(),
            technique: material.technique,
            flags: material.flags,
            constants: material.constants.map(f32::to_bits),
            depth_bias,
            fade: fade.map(|(f, b)| ([f.whole.to_bits(), f.gone.to_bits()], b)),
        };
        if let Some(&id) = self.materials.get(&key) {
            if let Some(h) = self.held.get_mut(&id) {
                h.count += 1;
            }
            return Ok(id);
        }
        let technique = Technique::from_hash(material.technique);
        let slot = |i: usize| material.textures.get(i).copied().filter(|&t| t != 0);
        let texture = texture_hash.and_then(|t| self.texture(t));
        let specular = technique.filter(|t| t.specular).map(|_| Specular {
            color: [
                material.constants[3],
                material.constants[4],
                material.constants[5],
            ],
            power: material.constants[13].max(1.0),
            map: slot(1)
                .filter(|_| technique.is_some_and(|t| !t.emissive))
                .and_then(|t| self.uploaded(t))
                .map(|t| t.handle),
        });
        // Emis techniques: slot 1 is the emissive map.
        let emissive = technique
            .filter(|t| t.emissive)
            .and_then(|_| glow_colour(material))
            .map(|color| Emissive {
                color,
                map: slot(1).and_then(|t| self.uploaded(t)).map(|t| t.handle),
            });
        // Refl and Metal techniques mirror the surroundings, scaled by
        // constant 14 (the shaders' constant0.x) and the specular map.
        // Metal also weights it by Schlick's Fresnel. Its reflectance facing
        // the eye is taken from constant 15 read as an index of refraction
        // (only Metal materials set it, 1 to 3.34, mostly 2.705: about 0.21
        // facing); that reading is inferred, not confirmed.
        let reflection = technique
            .filter(|t| t.reflection || t.metal)
            .map(|_| material.constants[14])
            .filter(|&s| s > 0.0)
            .map(|strength| Reflection {
                strength,
                fresnel: technique.filter(|t| t.metal).map(|_| {
                    let n = material.constants[15].max(1.0);
                    ((n - 1.0) / (n + 1.0)).powi(2)
                }),
            });
        let normal_map = technique
            .filter(|t| t.normal)
            .and_then(|_| slot(2))
            .and_then(|t| self.uploaded(t))
            .map(|t| NormalMap {
                texture: t.handle,
                alpha_x: t.alpha_x,
            });
        let has = |bit: u16| material.flags & bit != 0;
        let alpha = matches!(texture, Some((_, true)));
        // The refracting shader (shader3.bin 093, PgDiffRefractNormFP)
        // bends by constant0.y, constant 15: 0.015 on the heat haze,
        // 0.08 on the shockwaves, 0.02 to 0.025 on the ghost. It draws over
        // what is behind it, so it comes after everything solid.
        let refraction = technique
            .filter(|t| t.refraction)
            .map_or(0.0, |_| material.constants[15]);
        let emissive = emissive.or_else(|| {
            (refraction > 0.0).then_some(Emissive {
                color: [
                    material.constants[9],
                    material.constants[10],
                    material.constants[11],
                ],
                map: None,
            })
        });
        let blend = if refraction > 0.0 {
            BlendMode::Translucent
        } else if has(flags::ADDITIVE) {
            BlendMode::Additive
        } else if has(flags::BLENDED) {
            BlendMode::Translucent
        } else if alpha || has(flags::CUT_OUT) {
            BlendMode::Masked { cutoff: ALPHA_REF }
        } else if fade.is_some_and(|f| f.1) {
            BlendMode::Translucent
        } else {
            BlendMode::Opaque
        };
        // A beam of light (a searchlight's cone): blended, glowing with
        // its own texture.
        let beam = has(flags::BLENDED) && emissive.is_some() && slot(1) == slot(0);
        // The opacity constant scales the texture's alpha (the shaders'
        // `constant0.w`, 0.1 on the searchlights' beams).
        let opacity = material.constants[12].clamp(0.0, 1.0);
        let desc = MaterialDesc {
            texture: texture.map(|t| t.0),
            blend,
            double_sided: has(flags::TWO_SIDED) || alpha,
            color: if texture.is_some() {
                [1.0, 1.0, 1.0, opacity]
            } else {
                [0.6, 0.6, 0.6, opacity]
            },
            vertex_color: technique.is_some_and(|t| t.ambient_occlusion),
            // materialData's diffuse and ambient colours; which constants
            // feed them is read from how they vary, not confirmed.
            direct: if technique.is_some() {
                [
                    material.constants[0],
                    material.constants[1],
                    material.constants[2],
                ]
            } else {
                [1.0; 3]
            },
            ambient: if technique.is_some() {
                [
                    material.constants[6],
                    material.constants[7],
                    material.constants[8],
                ]
            } else {
                [1.0; 3]
            },
            specular,
            normal_map,
            emissive,
            reflection,
            refraction,
            rim: technique.is_some_and(|t| t.rim),
            depth_bias,
            beam,
            lod_bias: texture_hash
                .and_then(|t| self.uploaded(t))
                .map_or(0.0, |t| t.lod_bias),
            texture_flags: texture_hash
                .and_then(|t| self.uploaded(t))
                .map_or(0, |t| t.flags),
            depth_fade: fade.map(|f| f.0),
            shadow_only: flags::shadow_only(material.flags),
            ..MaterialDesc::default()
        };
        let tinted = debug_tint(material, desc.texture.is_some());
        let desc = if tinted {
            MaterialDesc {
                texture: None,
                color: [1.0, 0.0, 1.0, opacity],
                ..desc
            }
        } else {
            desc
        };
        // `M2_MATERIAL_DUMP=<hex>,...`: those materials' records and what
        // they draw with, each time one is built.
        if std::env::var("M2_MATERIAL_DUMP").is_ok_and(|v| {
            v.split(',')
                .any(|h| u32::from_str_radix(h.trim(), 16) == Ok(material.name_hash))
        }) {
            eprintln!(
                "material dump {:08x}: technique {:08x} {:?}, flags {:04x}, textures {:08x?} (have {:?}), constants {:?}{}\n  draws with {:?}",
                material.name_hash,
                material.technique,
                technique,
                material.flags,
                material.textures,
                material
                    .textures
                    .iter()
                    .map(|&t| t != 0 && self.has_texture(t))
                    .collect::<Vec<_>>(),
                material.constants,
                if depth_bias {
                    " (terrain cell mesh)"
                } else {
                    ""
                },
                desc
            );
        }
        let id = self.define(backend, &desc)?;
        // The textures it holds, freed once no material does.
        let mut textures: Vec<u32> = material_textures(material)
            .iter()
            .map(|&(t, _)| t)
            .filter(|&t| self.uploaded(t).is_some())
            .collect();
        textures.sort_unstable();
        textures.dedup();
        for &t in &textures {
            *self.texture_holds.entry(t).or_default() += 1;
        }
        let cached = material_textures(material)
            .iter()
            .all(|&(t, _)| self.has_texture(t));
        self.held.insert(
            id,
            Held {
                count: 1,
                key: cached.then(|| key.clone()),
                textures,
            },
        );
        if cached {
            if tinted {
                eprintln!(
                    "tinted material {:08x}: technique {:08x}, flags {:04x}, textures {:08x?}{}",
                    material.name_hash,
                    material.technique,
                    material.flags,
                    material.textures,
                    if depth_bias {
                        " (terrain cell mesh)"
                    } else {
                        ""
                    }
                );
            }
            self.materials.insert(key, id);
        }
        Ok(id)
    }

    /// Registers a material that belongs to no model (terrain, ground,
    /// debug shapes).
    pub fn define(
        &mut self,
        backend: &mut dyn RenderBackend,
        desc: &MaterialDesc,
    ) -> Result<MaterialId, BackendError> {
        let id = MaterialId(self.free_ids.pop().unwrap_or_else(|| {
            self.next_material += 1;
            self.next_material - 1
        }));
        backend.set_material(
            id,
            &MaterialDesc {
                double_sided: self.all_double_sided || desc.double_sided,
                ..*desc
            },
        )?;
        self.defined.push((id, *desc));
        if desc.blend.is_translucent() {
            self.translucent.insert(id);
        }
        Ok(id)
    }

    /// Defines `desc` as a material held once, as [`material`](Self::material)
    /// holds one, also holding `textures`: [`release`](Self::release) frees
    /// it, and each texture no material holds any more, once the last hold
    /// ([`hold`](Self::hold)) is given back. For materials made outside a
    /// model (the ground).
    pub fn define_held(
        &mut self,
        backend: &mut dyn RenderBackend,
        desc: &MaterialDesc,
        textures: &[u32],
    ) -> Result<MaterialId, BackendError> {
        let id = self.define(backend, desc)?;
        let mut held = Vec::with_capacity(textures.len());
        for &t in textures {
            if !held.contains(&t) {
                held.push(t);
                *self.texture_holds.entry(t).or_default() += 1;
            }
        }
        self.held.insert(
            id,
            Held {
                count: 1,
                key: None,
                textures: held,
            },
        );
        Ok(id)
    }

    /// One more hold on held material `id` (see [`release`](Self::release)).
    /// Returns whether it is held (and so still defined).
    pub fn hold(&mut self, id: MaterialId) -> bool {
        match self.held.get_mut(&id) {
            Some(h) => {
                h.count += 1;
                true
            }
            None => false,
        }
    }

    /// Whether material `id` is held: defined, and not yet given back for
    /// the last time.
    pub fn is_held(&self, id: MaterialId) -> bool {
        self.held.contains_key(&id)
    }

    /// Holds texture `hash` for good: one drawn by something other than a
    /// model material (the ground, the sea's foam), never freed by
    /// [`release`](Self::release).
    pub fn pin(&mut self, hash: u32) {
        *self.texture_holds.entry(hash).or_default() += 1;
    }

    /// Gives back one hold on model material `id` (one [`material`](Self::material)
    /// call's): once none is left, the backend forgets it, its id is free
    /// again, and each texture no material holds any more is destroyed and
    /// forgotten (added again, it is uploaded again). Returns the textures
    /// destroyed. Materials not made by `material` are kept.
    pub fn release(
        &mut self,
        backend: &mut dyn RenderBackend,
        id: MaterialId,
    ) -> Result<Vec<u32>, BackendError> {
        let Some(h) = self.held.get_mut(&id) else {
            return Ok(Vec::new());
        };
        h.count = h.count.saturating_sub(1);
        if h.count > 0 {
            return Ok(Vec::new());
        }
        let Some(h) = self.held.remove(&id) else {
            return Ok(Vec::new());
        };
        if let Some(key) = &h.key
            && self.materials.get(key) == Some(&id)
        {
            self.materials.remove(key);
        }
        backend.remove_material(id)?;
        self.defined.retain(|(d, _)| *d != id);
        self.translucent.remove(&id);
        self.free_ids.push(id.0);
        let mut freed = Vec::new();
        for t in h.textures {
            let Some(n) = self.texture_holds.get_mut(&t) else {
                continue;
            };
            *n -= 1;
            if *n == 0 {
                self.texture_holds.remove(&t);
                self.texture_levels.remove(&t);
                self.whole.remove(&t);
                self.level_refs.remove(&t);
                self.relevel.remove(&t);
                if let Some(Some(u)) = self.textures.remove(&t) {
                    backend.destroy_texture(u.handle)?;
                }
                freed.push(t);
            }
        }
        Ok(freed)
    }

    /// Whether material `id` blends over what is behind it (draw it after
    /// the opaque world, farthest first).
    pub fn is_translucent(&self, id: MaterialId) -> bool {
        self.translucent.contains(&id)
    }

    /// What material `id` draws with.
    pub fn desc(&self, id: MaterialId) -> Option<&MaterialDesc> {
        self.defined.iter().rev().find(|d| d.0 == id).map(|d| &d.1)
    }

    /// Whether `id` is neither blended nor cut out.
    pub fn is_opaque(&self, id: MaterialId) -> bool {
        self.desc(id).is_some_and(|d| d.blend == BlendMode::Opaque)
    }

    /// Redefines every material, and defines later ones, drawing both faces
    /// (`true`) or as defined (`false`); a debugging aid for checking winding.
    pub fn set_double_sided(
        &mut self,
        backend: &mut dyn RenderBackend,
        on: bool,
    ) -> Result<(), BackendError> {
        self.all_double_sided = on;
        for (id, desc) in &self.defined {
            let desc = MaterialDesc {
                double_sided: on || desc.double_sided,
                ..*desc
            };
            backend.set_material(*id, &desc)?;
        }
        Ok(())
    }

    /// Materials defined so far.
    pub fn len(&self) -> usize {
        self.defined.len()
    }

    pub fn is_empty(&self) -> bool {
        self.defined.is_empty()
    }
}

/// Puts texture `new` in place of `old` wherever `desc` draws with it;
/// whether it did.
fn swap_handle(desc: &mut MaterialDesc, old: TextureHandle, new: TextureHandle) -> bool {
    let mut changed = false;
    let mut put = |h: &mut TextureHandle| {
        if *h == old {
            *h = new;
            changed = true;
        }
    };
    if let Some(h) = desc.texture.as_mut() {
        put(h);
    }
    if let Some(h) = desc.specular.as_mut().and_then(|s| s.map.as_mut()) {
        put(h);
    }
    if let Some(h) = desc.emissive.as_mut().and_then(|e| e.map.as_mut()) {
        put(h);
    }
    if let Some(n) = desc.normal_map.as_mut() {
        put(&mut n.texture);
    }
    if let Some(d) = desc.detail.as_mut() {
        put(&mut d.texture);
    }
    for l in desc.layers.iter_mut().flatten() {
        put(&mut l.texture);
    }
    changed
}

/// Widest model texture read by default; bigger mips are skipped.
pub const MODEL_TEXTURE_WIDTH: u32 = 2048;

/// Material flags bits, read from which materials carry them (a survey of
/// every model material); not confirmed in the game's code.
/// The alpha test's reference for cut-out surfaces (leaves, fences): a
/// pixel is drawn only where its alpha is above 77/255. From the 360 code:
/// both of the draw-state setups (0x8256D998 and 0x8256DB78) set the alpha
/// function to 4 (GREATER, `RB_COLORCONTROL` bits 0-2, 0x825963A8) and the
/// reference to 0x4D (`RB_ALPHA_REF`, scaled by 1/255 at 0x82596348), and
/// that reference setter has no other callers. No alpha-to-coverage.
pub const ALPHA_REF: f32 = 77.0 / 255.0;

pub mod flags {
    /// Alpha blended over what is behind: glass, blob shadows, water,
    /// boards (vehicle glass is 0x0091 where the body is 0x0080).
    pub const BLENDED: u16 = 0x0001;
    /// Added to what is behind: lights, neon, light cones, trails.
    pub const ADDITIVE: u16 = 0x0002;
    /// Cut out by the texture's alpha: leaves, hedges, hair, nets.
    pub const CUT_OUT: u16 = 0x0008;
    /// Both faces drawn: hair, wires, plants, helmets' visors.
    pub const TWO_SIDED: u16 = 0x0010;
    /// Casts a shadow. From the 360 code: the material loader 0x8256DD60
    /// keeps it as bit 8, and the models' shadow lists (0x821C9CD8,
    /// 0x821CB1C8, 0x821CBD88) take only materials with it. They fill draw
    /// list 0, as `TerrainMeshRenderable::RenderShadow` (0x821F56C8) does.
    /// Read here only beside [`NOT_IN_COLOUR`]: the port has every solid
    /// surface cast (docs/fidelity/gaps/leaf-cards-and-wreck-smoke.md).
    pub const CASTS: u16 = 0x0080;
    /// Never drawn in colour or depth: stand-ins for a tree's crown or a
    /// building that only cast its shadow. From the 360 code: the loader
    /// keeps it as bit 10, and the models' colour lists (0x821C98D0,
    /// 0x821CADD8, 0x821CBC90, 0x821C9BF0) and depth lists (0x821CA040,
    /// 0x821CB5F8) leave out materials with it. From samples: 42 materials
    /// of 39 models have it, all but two with [`CASTS`].
    pub const NOT_IN_COLOUR: u16 = 0x0200;
    /// Never drawn: every material carrying it is coloured with the
    /// default normal map.
    pub const HIDDEN: u16 = 0x0800;

    /// Whether a model's material of `flags` is drawn in no pass at all.
    pub fn undrawn(flags: u16) -> bool {
        flags & HIDDEN != 0 || flags & (NOT_IN_COLOUR | CASTS) == NOT_IN_COLOUR
    }

    /// Whether a model's material of `flags` is drawn into shadows alone.
    pub fn shadow_only(flags: u16) -> bool {
        !undrawn(flags) && flags & NOT_IN_COLOUR != 0
    }
}

/// Whether the surfaces of material `m` of `materials` are drawn in any
/// pass ([`flags::undrawn`]).
fn in_some_pass(materials: &[Material], m: usize) -> bool {
    materials.get(m).is_none_or(|m| !flags::undrawn(m.flags))
}

/// Whether to draw `material` solid magenta, to find a surface on screen:
/// `M2_TINT_FLAGS=<hex mask>` picks materials with any of those flag bits,
/// `M2_TINT_MATERIAL=<hex name>,...` those named, `M2_TINT_UNTEXTURED=1`
/// those drawn without a base texture. Each one is logged once its
/// textures are in.
fn debug_tint(material: &Material, textured: bool) -> bool {
    struct Settings {
        mask: u16,
        names: HashSet<u32>,
        untextured: bool,
    }
    static SETTINGS: OnceLock<Settings> = OnceLock::new();
    let hex = |v: &str| u32::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok();
    let s = SETTINGS.get_or_init(|| Settings {
        mask: std::env::var("M2_TINT_FLAGS")
            .ok()
            .and_then(|v| hex(&v))
            .map_or(0, |m| m as u16),
        names: std::env::var("M2_TINT_MATERIAL")
            .map(|v| v.split(',').filter_map(hex).collect())
            .unwrap_or_default(),
        untextured: std::env::var_os("M2_TINT_UNTEXTURED").is_some(),
    });
    material.flags & s.mask != 0
        || s.names.contains(&material.name_hash)
        || (s.untextured && !textured)
}

/// What an `Emis` material's emissive map is coloured by, constants 9-11
/// (lamps 2 to 4, everything else 0): `None` where it is all 0, and the map
/// is not drawn.
pub fn glow_colour(material: &Material) -> Option<[f32; 3]> {
    let c = &material.constants;
    Some([c[9], c[10], c[11]]).filter(|c| c.iter().any(|&c| c > 0.0))
}

/// A material record's base-colour texture (slot 0).
pub fn base_texture(material: &Material) -> Option<u32> {
    material.textures.first().copied().filter(|&t| t != 0)
}

/// The textures a material record draws with, as (hash, holds data rather
/// than colour): the base colour, and the specular, emissive and normal
/// maps its technique uses.
pub fn material_textures(material: &Material) -> Vec<(u32, bool)> {
    let slot = |i: usize| material.textures.get(i).copied().filter(|&t| t != 0);
    let mut out: Vec<(u32, bool)> = slot(0).map(|t| (t, false)).into_iter().collect();
    if let Some(t) = Technique::from_hash(material.technique) {
        if t.emissive {
            out.extend(slot(1).map(|h| (h, false)));
        } else if t.specular {
            out.extend(slot(1).map(|h| (h, true)));
        }
        if t.normal {
            out.extend(slot(2).map(|h| (h, true)));
        }
    }
    out
}

/// Whether a normal map keeps x in alpha (the DXT5 swizzle, red left
/// constant) rather than in red: whichever of the two varies more.
fn alpha_holds_x(t: &DecodedTexture) -> bool {
    // A small mip is enough to tell.
    let Some(m) = t
        .mips
        .iter()
        .find(|m| m.len() <= 64 * 64 * 4)
        .or(t.mips.last())
    else {
        return false;
    };
    let spread = |c: usize| {
        let n = (m.len() / 4).max(1) as f64;
        let mean = m.chunks_exact(4).map(|p| f64::from(p[c])).sum::<f64>() / n;
        m.chunks_exact(4)
            .map(|p| (f64::from(p[c]) - mean).powi(2))
            .sum::<f64>()
            / n
    };
    spread(3) > spread(0)
}

/// How many of a large texture's top mips [`upload_texture`] leaves out
/// ([`set_texture_drop`]).
static TEXTURE_DROP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Textures this size or smaller (both sides) keep every mip.
pub const TEXTURE_DROP_ABOVE: u32 = 256;

/// Has [`upload_texture`] leave out the top `mips` of each texture larger
/// than [`TEXTURE_DROP_ABOVE`], as a phone needs: each mip left out
/// quarters its memory and the memory traffic of drawing it (sampled by
/// position, it maps the same, softer). Invented, not the game's.
pub fn set_texture_drop(mips: u32) {
    TEXTURE_DROP.store(mips, std::sync::atomic::Ordering::Relaxed);
}

/// How many top mips of a `width` x `height` texture are left out with
/// `drop` asked for: while it stays over [`TEXTURE_DROP_ABOVE`].
fn mips_dropped(width: u32, height: u32, drop: u32) -> u32 {
    let mut n = 0;
    while n < drop && (width >> n).max(height >> n) > TEXTURE_DROP_ABOVE {
        n += 1;
    }
    n
}

/// The full mip chain [`upload_texture`] would upload for `t`: its own
/// when complete, else one generated from its top level. Done ahead (the
/// asset loader does it on its thread), so the upload need not: a
/// 1024x1024 map took the main thread 5 ms to filter, a 2048x2048 one 20.
pub fn complete_mips(t: &mut DecodedTexture) {
    if t.mips.is_empty() {
        return;
    }
    let full = TextureDesc {
        width: t.width,
        height: t.height,
        format: TextureFormat::Rgba8Srgb,
    };
    if t.mips.len() as u32 != full.full_chain_len() {
        t.mips = generate_mips(t.width, t.height, &t.mips[0]);
    }
}

/// Uploads a decoded texture, generating any mips its chain lacks.
pub fn upload_texture(
    backend: &mut dyn RenderBackend,
    t: &DecodedTexture,
) -> Result<(TextureHandle, bool), BackendError> {
    let full = TextureDesc {
        width: t.width,
        height: t.height,
        format: if t.linear {
            TextureFormat::Rgba8Unorm
        } else {
            TextureFormat::Rgba8Srgb
        },
    };
    let generated;
    let mips: Vec<&[u8]> = if t.mips.len() as u32 == full.full_chain_len() {
        t.mips.iter().map(Vec::as_slice).collect()
    } else {
        generated = generate_mips(t.width, t.height, &t.mips[0]);
        generated.iter().map(Vec::as_slice).collect()
    };
    let drop = mips_dropped(
        t.width,
        t.height,
        TEXTURE_DROP.load(std::sync::atomic::Ordering::Relaxed),
    );
    let (width, height) = full.mip_size(drop);
    let desc = TextureDesc {
        width,
        height,
        ..full
    };
    Ok((
        backend.create_texture(&desc, &mips[drop as usize..])?,
        t.alpha,
    ))
}

/// One primitive group, ready to upload.
#[derive(Clone, Debug)]
pub struct CpuPiece {
    pub vertex_desc: VertexBufferDesc,
    pub vertices: Vec<u8>,
    pub index_desc: IndexBufferDesc,
    pub indices: Vec<u8>,
    /// Geometry to model space.
    pub local: Mat4,
    /// (first index, index count, index into the model's materials).
    pub ranges: Vec<(u32, u32, usize)>,
    /// How `indices` are drawn: the model's strips, or a triangle list
    /// where ranges were split by member.
    pub topology: Topology,
    /// For a merged batch (`TINY` geometry), the member each range draws
    /// (by position in the batch's [`tiny_members`](CpuModel::tiny_members)),
    /// so a member drawn by its own model can be left out; else empty.
    pub members: Vec<u16>,
    /// Model-space centre, for sorting.
    pub centre: Vec3,
    /// How far its geometry reaches from there (half its box's diagonal).
    pub radius: f32,
    /// For skinned geometry, the node each blend index names; empty for
    /// rigid geometry.
    pub bones: Vec<u16>,
    /// For rigid geometry, the node it hangs from (`local` is that node's
    /// rest transform), so posed models can move it with the node.
    pub node: Option<u16>,
    /// The node its segment places it at (skinned or not), for showing
    /// and hiding parts.
    pub at: u16,
    /// Its blend shapes, if it has any ([`PieceMorph`]).
    pub morph: Option<std::sync::Arc<PieceMorph>>,
}

/// A skinned piece's blend shapes (morph targets): its vertices' rest
/// positions and, per shape, how far the shape at full weight moves each
/// (`m2_assets::model`: one `BSHP` chunk per target of half-float
/// position deltas; `BSHI` gives each target's place among the model's
/// shape names, a u16 each, from samples: 0, 1, 2 ... in every head).
/// A head's face is these: `Blink`, `Flap`, `Angry`, `Scared`
/// ([`crate::face_expression`]).
#[derive(Clone, Debug, PartialEq)]
pub struct PieceMorph {
    /// Bytes per vertex, and where in it the position (four half
    /// floats) sits.
    stride: usize,
    offset: usize,
    base: Vec<[f32; 3]>,
    /// Each shape's name hash and its deltas, one per vertex.
    shapes: Vec<(u32, Vec<[f32; 3]>)>,
}

impl PieceMorph {
    /// The blend shapes of `group`, a skinned group of a model whose
    /// shape names are `names`: `None` without any, or where its
    /// positions are not half floats (none such in the game's data).
    fn of(group: &m2_assets::model::PrimitiveGroup<'_>, names: &[u32]) -> Option<Self> {
        if group.morphs.is_empty() {
            return None;
        }
        let position = group.decl.find(DeclUsage::Position, 0)?;
        if position.ty != DeclType::Float16x4 {
            return None;
        }
        let base: Vec<[f32; 3]> = group
            .vertices
            .read(position)?
            .iter()
            .map(|p| [p[0], p[1], p[2]])
            .collect();
        let index = group.morph_index.unwrap_or_default();
        let shapes = group
            .morphs
            .iter()
            .enumerate()
            .filter_map(|(k, m)| {
                let named = index
                    .get(k * 2..k * 2 + 2)
                    .map_or(k, |b| usize::from(u16::from_le_bytes([b[0], b[1]])));
                let name = *names.get(named)?;
                let deltas: Vec<[f32; 3]> = m
                    .data
                    .chunks_exact(m.stride as usize)
                    .map(|v| {
                        [0, 2, 4].map(|i| {
                            m2_assets::vertex::half_to_f32(u16::from_le_bytes([v[i], v[i + 1]]))
                        })
                    })
                    .collect();
                (deltas.len() == base.len()).then_some((name, deltas))
            })
            .collect::<Vec<_>>();
        (!shapes.is_empty()).then_some(Self {
            stride: group.vertices.stride as usize,
            offset: usize::from(position.offset),
            base,
            shapes,
        })
    }

    /// Whether any of `weights` (shape name hash, weight) moves it.
    pub fn moved_by(&self, weights: &[(u32, f32)]) -> bool {
        weights
            .iter()
            .any(|w| w.1 != 0.0 && self.shapes.iter().any(|s| s.0 == w.0))
    }

    /// Writes the positions blended by `weights` into `vertices` (the
    /// piece's vertex bytes): each rest position plus every shape's
    /// delta times its weight.
    pub fn apply(&self, vertices: &mut [u8], weights: &[(u32, f32)]) {
        let active: Vec<(&[[f32; 3]], f32)> = self
            .shapes
            .iter()
            .filter_map(|(name, deltas)| {
                let w = weights.iter().find(|w| w.0 == *name)?.1;
                (w != 0.0).then_some((&deltas[..], w))
            })
            .collect();
        for (k, base) in self.base.iter().enumerate() {
            let at = k * self.stride + self.offset;
            let Some(out) = vertices.get_mut(at..at + 6) else {
                return;
            };
            let mut p = *base;
            for (deltas, w) in &active {
                for a in 0..3 {
                    p[a] += deltas[k][a] * w;
                }
            }
            for a in 0..3 {
                let h = m2_assets::vertex::f32_to_half(p[a]).to_le_bytes();
                out[a * 2] = h[0];
                out[a * 2 + 1] = h[1];
            }
        }
    }
}

/// One person's face on the GPU: their own copies of a model's pieces
/// with blend shapes, re-blended as their weights change. Made only
/// once a weight is not 0, so people whose faces are at rest, and every
/// model without blend shapes, draw from the model's shared buffers.
#[derive(Debug, Default)]
pub struct MorphedFace {
    /// By piece: its buffer.
    buffers: Vec<(usize, VertexBufferHandle)>,
    /// The weights the buffers were last blended with.
    last: Vec<(u32, f32)>,
    /// The model (its hash) the buffers are copies of: a face kept for
    /// one model is no face for another (the player's after the hero or
    /// the outfit changes), whose pieces differ in number and size.
    model: u32,
}

impl MorphedFace {
    /// Whether it holds any buffer.
    pub fn is_empty(&self) -> bool {
        self.buffers.is_empty()
    }

    /// Makes it a face of model `model`: copies of another model's
    /// pieces are freed first.
    fn fit(&mut self, backend: &mut dyn RenderBackend, model: u32) -> Result<(), BackendError> {
        if self.model != model {
            self.destroy(backend)?;
            self.model = model;
        }
        Ok(())
    }

    /// Frees its buffers.
    pub fn destroy(&mut self, backend: &mut dyn RenderBackend) -> Result<(), BackendError> {
        for (_, b) in self.buffers.drain(..) {
            backend.destroy_vertex_buffer(b)?;
        }
        self.last.clear();
        Ok(())
    }
}

/// A model's hardpoints, as the 360 finds one by name: from the 360
/// code, `Hardpoint_FindInModel`'s model lookup (0x82426B00 through
/// 0x82429658) hashes the name into the model's own node table and takes
/// that node's transform, so a hardpoint is a node of the model. Each
/// node's name hash and model-space transform, in node order.
pub fn hardpoints(model: &Model<'_>) -> Vec<(u32, Mat4)> {
    (0..model.nodes.len())
        .filter_map(|n| {
            let n = u16::try_from(n).ok()?;
            Some((
                model.nodes[usize::from(n)].name_hash,
                model.node_to_model(n)?,
            ))
        })
        .collect()
}

/// The model-space transform of the hardpoint named `name` (a name
/// hash) among `hardpoints`: the first node of that name.
pub fn hardpoint(hardpoints: &[(u32, Mat4)], name: u32) -> Option<Mat4> {
    hardpoints.iter().find(|(h, _)| *h == name).map(|&(_, m)| m)
}

/// The segments a mesh effect covers on `model`, as the 360's
/// `MeshEmit_Walk` (0x821EA888) and `MeshEmit_Place` (0x821EB2A8) pick
/// them. From the 360 code:
/// - a segment counts when its node is shown, or `use_invisible`
///   (template `UseInvisibleNodes`, slot +0x7A5 bit 0x80) is set
///   (`hidden` per node, slot table +0x218);
/// - with a `hardpoint` (name hash, 0 for none), only segments whose node
///   is that node or under it;
/// - of those, only the level of detail that is the coarsest of their
///   finest ones (each segment's lowest set LOD bit, the highest of those).
fn mesh_segments<'m>(
    model: &'m Model<'_>,
    hardpoint: u32,
    use_invisible: bool,
    hidden: Option<&[bool]>,
) -> Vec<&'m m2_assets::model::Segment> {
    let under = |node: u16| {
        let mut at = Some(node);
        while let Some(n) = at {
            let Some(rec) = model.nodes.get(usize::from(n)) else {
                return false;
            };
            if rec.name_hash == hardpoint {
                return true;
            }
            at = rec.parent;
        }
        false
    };
    let counts = |s: &m2_assets::model::Segment| {
        (use_invisible
            || !hidden.is_some_and(|h| h.get(usize::from(s.node)).copied().unwrap_or(false)))
            && (hardpoint == 0 || under(s.node))
    };
    let Some(lod) = model
        .segments
        .iter()
        .filter(|s| counts(s) && s.lod_mask != 0)
        .map(|s| s.lod_mask.trailing_zeros())
        .max()
    else {
        return Vec::new();
    };
    model
        .segments
        .iter()
        .filter(|s| counts(s) && s.in_lod(lod))
        .collect()
}

/// A primitive group's vertex positions as the stream holds them.
fn group_positions(group: &m2_assets::model::PrimitiveGroup<'_>) -> Vec<Vec3> {
    group
        .decl
        .find(DeclUsage::Position, 0)
        .and_then(|e| group.vertices.read(e))
        .unwrap_or_default()
        .iter()
        .map(|p| Vec3::new(p[0], p[1], p[2]))
        .collect()
}

/// The triangles a `Mesh` effect (kind 1) gives off over on `model`
/// ([`mesh_segments`]): each draw range's strip read as triangles
/// `i, i + 1, i + 2` for `i` over its primitive count, skipping any with a
/// 0xFFFF index. Each comes with its corners in model space (its node's
/// transform applied), in the strip's winding order (from the 360 code,
/// 0x821EB2A8: the first corner, then the other two swapped on every
/// other triangle from the range's start or the last skipped one), and
/// its area as the count takes it: half |(c - b) x (a - b)| of the
/// untransformed vertices (0x821EA888's VMX128 pass).
///
/// Inferred: the 360's range list (+0xD8, 16-byte records: start +4,
/// primitive count +8) is the PC `PRMT` draw ranges, whose layout it
/// matches.
pub fn mesh_triangles(
    model: &Model<'_>,
    hardpoint: u32,
    use_invisible: bool,
    hidden: Option<&[bool]>,
) -> Vec<([Vec3; 3], f32)> {
    let mut out = Vec::new();
    for s in mesh_segments(model, hardpoint, use_invisible, hidden) {
        let (Some(geometry), Some(node)) = (model.geometry(s.slot), model.node_to_model(s.node))
        else {
            continue;
        };
        for group in &geometry.groups {
            let at = group_positions(group);
            for r in &group.material_ranges {
                let start = r.start_index as usize;
                let mut restart = start;
                for i in start..start + usize::from(r.primitive_count) {
                    let Some(t) = group.indices.get(i..i + 3) else {
                        break;
                    };
                    if t.contains(&0xffff) {
                        restart = i + 1;
                        continue;
                    }
                    let (Some(&a), Some(&b), Some(&c)) = (
                        at.get(usize::from(t[0])),
                        at.get(usize::from(t[1])),
                        at.get(usize::from(t[2])),
                    ) else {
                        continue;
                    };
                    let area = 0.5 * (c - b).cross(a - b).length();
                    let (b, c) = if (i - restart).is_multiple_of(2) {
                        (b, c)
                    } else {
                        (c, b)
                    };
                    out.push(([a, b, c].map(|p| node.transform_point3(p)), area));
                }
            }
        }
    }
    out
}

/// The box a `BBox4Sides` or `BBox5Sides` effect (kinds 4, 5) gives off
/// around on `model` ([`mesh_segments`]): from the 360 code (0x821EA888's
/// box pass), the union of each segment's geometry box turned into model
/// space by its node (0x821E99F8). Inferred: the geometry's box (its
/// vtable +0x18, +0x1C) is its vertices' bounds.
pub fn mesh_box(
    model: &Model<'_>,
    hardpoint: u32,
    use_invisible: bool,
    hidden: Option<&[bool]>,
) -> Option<(Vec3, Vec3)> {
    let mut out: Option<(Vec3, Vec3)> = None;
    for s in mesh_segments(model, hardpoint, use_invisible, hidden) {
        let (Some(geometry), Some(node)) = (model.geometry(s.slot), model.node_to_model(s.node))
        else {
            continue;
        };
        let points: Vec<Vec3> = geometry.groups.iter().flat_map(group_positions).collect();
        let Some(first) = points.first() else {
            continue;
        };
        let (lo, hi) = points
            .iter()
            .fold((*first, *first), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
        for k in 0..8 {
            let corner = Vec3::new(
                if k & 1 == 0 { lo.x } else { hi.x },
                if k & 2 == 0 { lo.y } else { hi.y },
                if k & 4 == 0 { lo.z } else { hi.z },
            );
            let p = node.transform_point3(corner);
            out = Some(out.map_or((p, p), |(a, b)| (a.min(p), b.max(p))));
        }
    }
    out
}

/// How far a weight must move before a face is blended again.
const MORPH_STEP: f32 = 1.0 / 256.0;

/// An effect a model's part state starts on entering it
/// (`StartEmitter`): the state's name hash (`DamageState` 4aa0beed,
/// `CollapseState` 694683eb), the effect template's name hash, and where,
/// model space: on a node of the model, or `None` for a locator the
/// model doesn't carry. The fuel tanks' `DamageState` starts blue fire
/// jets on three nodes; their `CollapseState` the huge explosion, smoke
/// at three locators and the collapse's bits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StateFx {
    /// The part whose state it is, by its node's name hash, as
    /// [`crate::part_runner::Change::machine`] names it (0 for a part with
    /// no node).
    pub part: u32,
    pub state: u32,
    pub effect: u32,
    pub at: Option<Vec3>,
}

impl StateFx {
    /// `DamageState`, entered as a part's health falls to its
    /// `NodeHealth` damaged-at health.
    pub const DAMAGE: u32 = 0x4aa0_beed;
    /// `CollapseState`, entered as it is destroyed.
    pub const COLLAPSE: u32 = 0x6946_83eb;

    /// Every effect `model`'s part states start, in order.
    pub fn of(model: &Model<'_>) -> Vec<Self> {
        let Some(states) = &model.states else {
            return Vec::new();
        };
        states
            .machines
            .iter()
            .flat_map(|m| {
                let node = m.node.and_then(|n| model.nodes.get(usize::from(n)));
                let part = node.map_or(0, |n| n.name_hash);
                m.states.iter().zip(&m.acts).map(move |s| (part, s))
            })
            .flat_map(|(part, ((state, _), acts))| {
                acts.emitters.iter().map(move |&(effect, at)| Self {
                    part,
                    state: *state,
                    effect,
                    at: at
                        .ok()
                        .and_then(|n| model.node_to_model(n))
                        .map(|m| m.w_axis.truncate()),
                })
            })
            .collect()
    }
}

/// A message one of a model's part states sends as it is entered
/// (`SendMessage`: [`m2_assets::model::StateActs::messages`]): the state,
/// the message and its second operand. A building's `CollapseState` sends
/// the messages the 360's sound system turns into its rumble
/// ([`crate::spawn_sound::object_event`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateMessage {
    pub state: u32,
    pub message: u32,
    pub param: u32,
    /// Sent on leaving the state rather than on entering it
    /// ([`m2_assets::model::StateActs::exit_messages`]).
    pub on_exit: bool,
}

impl StateMessage {
    /// Every message `model`'s part states send, in order.
    pub fn of(model: &Model<'_>) -> Vec<Self> {
        let Some(states) = &model.states else {
            return Vec::new();
        };
        states
            .machines
            .iter()
            .flat_map(|m| m.states.iter().zip(&m.acts))
            .flat_map(|((state, _), acts)| {
                let enter = acts.messages.iter().map(|&m| (m, false));
                let exit = acts.exit_messages.iter().map(|&m| (m, true));
                enter.chain(exit).map(|((message, param), on_exit)| Self {
                    state: *state,
                    message,
                    param,
                    on_exit,
                })
            })
            .collect()
    }
}

/// The finest level of detail any of `model`'s segments is drawn at.
fn finest_lod(model: &Model<'_>) -> Option<u32> {
    (0..model.info.lod_count).find(|&l| model.segments.iter().any(|s| s.in_lod(l)))
}

/// A model's geometry at one level of detail, decoded but not uploaded.
#[derive(Clone, Debug)]
pub struct CpuModel {
    pub hash: u32,
    pub pieces: Vec<CpuPiece>,
    pub materials: Vec<Material>,
    /// Model-space bounds of everything drawn.
    pub bounds: (Vec3, Vec3),
    /// Groups left out because their vertex format isn't supported.
    pub skipped_groups: usize,
    /// The model's level of detail its geometry is, and the finest it has:
    /// a coarser one is taken when a finer one's geometry isn't all there
    /// (not in the level read, or missing).
    pub lods: (u32, u32),
    /// Static collision in model space; [`from_data`](Self::from_data)
    /// builds it, [`build`](Self::build) does not. A merged batch has none
    /// of its own: its buildings' are in `members`.
    pub collision: Option<CollisionShape>,
    /// The collision of a merged batch's buildings, one each.
    pub members: Vec<MemberShape>,
    /// Per node, whether its parts are hidden: intact, and wrecked (see
    /// [`PartStates`](m2_assets::model::PartStates)). Empty when the model
    /// switches nothing.
    pub hidden: [Vec<bool>; 2],
    /// Per node, a tree's or plant's swaying leaves, which show only while
    /// something pushes them ([`crate::foliage_push::wind_hidden`]). Empty
    /// for a model without both sets of leaves.
    pub wind_rest: Vec<bool>,
    /// Textures decoded ahead (on a loading thread, by
    /// [`decode_textures`](Self::decode_textures)), for
    /// [`MaterialCache::load_model_textures`] to upload without reading.
    pub textures: Vec<(u32, Option<DecodedTexture>)>,
    /// For a merged batch, the entity each member is (see
    /// [`Model::tiny_members`]); empty otherwise.
    pub tiny_members: Vec<u32>,
    /// Per node, whether the collapse animation sinks it
    /// ([`PartStates::sinking`](m2_assets::model::PartStates::sinking)).
    /// Empty when nothing sinks.
    pub sinks: Vec<bool>,
    /// How it breaks apart when destroyed outright, for those who want
    /// it ([`Breakup::of`](crate::Breakup::of)): neither
    /// [`from_data`](Self::from_data) nor [`build`](Self::build) works it
    /// out (the island's thousands of models have no use for it).
    pub breakup: Option<std::sync::Arc<crate::Breakup>>,
    /// What stands in the way once it is wrecked, for those who want it
    /// ([`CollisionShape::for_wreck`]), as [`breakup`](Self::breakup).
    pub wreck: Option<std::sync::Arc<CollisionShape>>,
    /// The parts its state machines send off as objects of their own, for
    /// those who want them ([`SentOff::of`](crate::SentOff::of)), as
    /// [`breakup`](Self::breakup).
    pub sent_off: Option<std::sync::Arc<crate::SentOff>>,
    /// Its parts a vehicle breaks one at a time, when its state machine
    /// has more than one ([`ModelParts`]).
    pub parts: Option<std::sync::Arc<ModelParts>>,
    /// The effects its part states start (`StartEmitter`), by state
    /// ([`StateFx`]).
    pub state_fx: std::sync::Arc<Vec<StateFx>>,
    /// Its hardpoints: each node's name hash and model-space transform,
    /// in node order ([`hardpoints`]).
    pub hardpoints: std::sync::Arc<Vec<(u32, Mat4)>>,
    /// Its part state machines and its nodes' name hashes, for running
    /// them once its object is destroyed ([`crate::part_runner`]).
    pub part_states: Option<std::sync::Arc<(m2_assets::model::PartStates, Vec<u32>)>>,
    /// The messages its part states send (`SendMessage`), by state
    /// ([`StateMessage`]).
    pub state_messages: std::sync::Arc<Vec<StateMessage>>,
    /// The looks a person model's mixer can give it ([`Looks`]).
    pub looks: Option<std::sync::Arc<Looks>>,
    /// A vehicle's lamp glow quads' nodes, by lamp ([`lamp_nodes`]):
    /// hidden as the model's states start them, shown while the lamp is
    /// lit ([`GpuModel::lamps`]).
    pub lamp_nodes: [Vec<u16>; 3],
}

/// A person model's mixer with its node tree: the looks it can give (one
/// head, one body, headgear and kit, as a profile allows: see
/// [`m2_assets::mixer`]) and which nodes each look hides.
#[derive(Clone, Debug)]
pub struct Looks {
    pub mixer: Mixer,
    nodes: Vec<Node>,
}

impl Looks {
    /// Model `model`'s, if it has a mixer that names any of its nodes.
    pub fn of(model: &Model<'_>) -> Option<Self> {
        let mixer = model.mixer.clone()?;
        mixer.parts.iter().any(|p| p.node.is_some()).then(|| Self {
            mixer,
            nodes: model.nodes.clone(),
        })
    }

    /// One of a model whose nodes are the parts `names` alone, one worn at
    /// a time, all of them allowed by `profile` (for tests).
    pub fn by_hand(names: &[u32], profile: u32) -> Self {
        Self {
            mixer: Mixer::by_hand(names, profile),
            nodes: Vec::new(),
        }
    }

    /// A look for profile `profile` (a template's `ModelMixerProfile`;
    /// `None`, or one the mixer lacks, may wear every part), the parts
    /// shuffled by `roll` (`roll(k)` below `k`): the parts picked, and per
    /// node whether the look hides it.
    pub fn pick(
        &self,
        profile: Option<u32>,
        roll: impl FnMut(usize) -> usize,
    ) -> (Vec<usize>, Vec<bool>) {
        let picked = self.mixer.pick(&self.mixer.allowed(profile), roll);
        let hidden = self.mixer.hidden(&picked, &self.nodes);
        (picked, hidden)
    }

    /// The look drawn when no one picks one: every part allowed, taken in
    /// order (each that goes with those before it).
    pub fn first(&self) -> Vec<bool> {
        self.pick(None, |_| 0).1
    }
}

/// A collision shape of a model's parts ([`ModelParts::meshes`]): the part
/// it stands on, if any, its vertices (model space), its triangles and
/// whether it stands in an AI's way ([`PathSolid`](crate::physics::PathSolid)).
pub type PartMesh = (Option<usize>, Vec<Vec3>, Vec<[u32; 3]>, bool);

/// The parts of a model its state machine switches one at a time: a long
/// hedge's sections, a gate's two leaves. A vehicle breaks those its
/// template names one at a time (`PhysicsPropertyCrashable` records naming
/// a node, [`crate::durability::crash_parts`]), each to its own wrecked
/// state, the rest standing ([`PartStates::hidden_parts`]).
///
/// [`PartStates::hidden_parts`]: m2_assets::model::PartStates::hidden_parts
#[derive(Clone, Debug)]
pub struct ModelParts {
    states: m2_assets::model::PartStates,
    nodes: Vec<m2_assets::model::Node>,
    /// Per part, the nodes that show only while it stands (hidden once it
    /// alone is wrecked), and the box of their geometry (model space).
    shows: Vec<Vec<u16>>,
    boxes: Vec<Option<(Vec3, Vec3)>>,
    /// Its collision's shapes (model space): the part each stands on
    /// (`None` for one on no part), their vertices and triangles
    /// ([`CollisionShape::shape_meshes`]). The part is that of the shape's
    /// own node, what a hit on it goes by.
    pub meshes: Vec<PartMesh>,
    /// Per shape of [`meshes`](Self::meshes), the part its physics body
    /// stands on, what a vehicle running into it goes by
    /// ([`body_at`](Self::body_at)). Empty where each shape is its own
    /// body's.
    bodies: Vec<Option<usize>>,
}

impl ModelParts {
    /// `model`'s, with `hidden` its intact and wrecked nodes and
    /// `node_boxes` each node's geometry box: `None` unless two of its
    /// parts or more show geometry of their own intact.
    fn of(
        model: &Model<'_>,
        hidden: &[Vec<bool>; 2],
        node_boxes: &HashMap<u16, (Vec3, Vec3)>,
    ) -> Option<Self> {
        let states = model.states.as_ref()?;
        if states.machines.len() < 2 || hidden[0].is_empty() {
            return None;
        }
        let mut shows = Vec::new();
        let mut boxes = Vec::new();
        for k in 0..states.machines.len() {
            let alone = states.hidden_parts(&model.nodes, |j| j == k);
            let nodes: Vec<u16> = (0..model.nodes.len())
                .filter(|&i| !hidden[0][i] && alone.get(i).copied().unwrap_or(false))
                .map(|i| i as u16)
                .collect();
            let b = nodes.iter().filter_map(|n| node_boxes.get(n)).fold(
                None,
                |acc: Option<(Vec3, Vec3)>, &(lo, hi)| {
                    Some(acc.map_or((lo, hi), |(a, b)| (a.min(lo), b.max(hi))))
                },
            );
            shows.push(nodes);
            boxes.push(b);
        }
        (boxes.iter().filter(|b| b.is_some()).count() >= 2).then(|| Self {
            states: states.clone(),
            nodes: model.nodes.clone(),
            shows,
            boxes,
            meshes: Vec::new(),
            bodies: Vec::new(),
        })
    }

    /// How many parts it has (its state machine's).
    pub fn count(&self) -> usize {
        self.boxes.len()
    }

    /// The part the node named `name` (a name hash) belongs to
    /// ([`PartStates::part_of`](m2_assets::model::PartStates::part_of)).
    pub fn part_named(&self, name: u32) -> Option<usize> {
        let node = self.nodes.iter().position(|n| n.name_hash == name)?;
        self.states.part_of(node as u16)
    }

    /// Where message `msg` sends part `k` from its intact state (or its
    /// `InitState`, for a part that never leaves it), by its handlers there (the verb [`ON_MESSAGE`]): the part's node name hash
    /// (the machine an object script's `OnStateChange` is told of) and the
    /// state's name hash. `None` when the intact state has no handler for
    /// it, or one that drops it.
    ///
    /// [`ON_MESSAGE`]: m2_assets::model::ON_MESSAGE
    pub fn on_message(&self, k: usize, msg: u32) -> Option<(u32, u32)> {
        let m = self.states.machines.get(k)?;
        // A part whose `InitState` puts it nowhere stays there.
        let s = m2_assets::model::PartStates::intact_state(m).or_else(|| {
            m.states
                .iter()
                .position(|x| x.0 == m2_assets::model::STATE_INIT)
        })?;
        let to = m
            .acts
            .get(s)?
            .on
            .iter()
            .find(|(x, _)| *x == msg)
            .map(|&(_, to)| to)
            .filter(|&to| to != 0 && to != m.states[s].0)?;
        let node = self.nodes.get(usize::from(m.node?))?.name_hash;
        Some((node, to))
    }

    /// The name hashes of the nodes part `k` shows only while it stands,
    /// and of every node under them: what its breaking hides.
    pub fn hidden_by(&self, k: usize) -> Vec<u32> {
        let Some(shows) = self.shows.get(k) else {
            return Vec::new();
        };
        (0..self.nodes.len())
            .filter(|&i| {
                let mut at = Some(i as u16);
                for _ in 0..=self.nodes.len() {
                    match at {
                        Some(n) if shows.contains(&n) => return true,
                        Some(n) => at = self.nodes[usize::from(n)].parent,
                        None => return false,
                    }
                }
                false
            })
            .map(|i| self.nodes[i].name_hash)
            .collect()
    }

    /// The name hashes of part `k`'s own node and of those above it, the
    /// nearest first.
    pub fn names_up(&self, k: usize) -> Vec<u32> {
        let node = self.states.machines.get(k).and_then(|m| m.node);
        let up = |&n: &u16| self.nodes.get(usize::from(n)).and_then(|x| x.parent);
        std::iter::successors(node, up)
            .take(self.nodes.len() + 1)
            .filter_map(|n| self.node_name(usize::from(n)))
            .collect()
    }

    /// Whether the model has a node named `name` (a name hash).
    pub fn has_node(&self, name: u32) -> bool {
        self.nodes.iter().any(|n| n.name_hash == name)
    }

    /// Whether part `k` stands: neither it nor one it stands on is `down`.
    pub fn stands(&self, k: usize, down: impl Fn(usize) -> bool) -> bool {
        !self.gone(k, down)
    }

    /// The box of what part `k` shows intact (model space), if anything.
    pub fn part_box(&self, k: usize) -> Option<(Vec3, Vec3)> {
        self.boxes.get(k).copied().flatten()
    }

    /// Stands it on its collision's `shapes`
    /// ([`CollisionShape::shape_meshes`]), each by its own node's part and
    /// its body's.
    fn stand_on(&mut self, shapes: Vec<crate::physics::ShapeMesh>) {
        (self.meshes, self.bodies) = shapes
            .into_iter()
            .map(|([own, body], v, t, way)| {
                let mesh = (self.part_holding(own), v, t, way);
                (mesh, self.part_holding(body))
            })
            .unzip();
    }

    /// The part shape `i` of [`meshes`](Self::meshes) goes by as a body.
    fn body_part(&self, i: usize) -> Option<usize> {
        self.bodies.get(i).copied().unwrap_or(self.meshes[i].0)
    }

    /// Whose collision shape is at `point` (model space), of those still
    /// standing (not `down`): the nearest one's part, `None` for a shape on
    /// no part. `None` if it has no shapes of its own (one cut from its
    /// drawn triangles).
    ///
    /// The part is that of the shape's own node, as the 360 has a round's
    /// hit ([`shape_nodes`](m2_assets::physics::Physics::shape_nodes));
    /// what a vehicle runs into is [`body_at`](Self::body_at). The port's
    /// stand in one shape, and the place tells them apart.
    pub fn part_at(&self, point: Vec3, down: impl Fn(usize) -> bool) -> Option<Option<usize>> {
        self.shape_at(point, down).map(|i| self.meshes[i].0)
    }

    /// As [`part_at`](Self::part_at), the part the shape's physics body
    /// stands on: a contact is with a body, which breaks by its own record
    /// (from the 360 code, 0x82183CC0 and 0x821622E0).
    pub fn body_at(&self, point: Vec3, down: impl Fn(usize) -> bool) -> Option<Option<usize>> {
        self.shape_at(point, down).map(|i| self.body_part(i))
    }

    /// Which of [`meshes`](Self::meshes) still standing is nearest `point`.
    fn shape_at(&self, point: Vec3, down: impl Fn(usize) -> bool) -> Option<usize> {
        use rapier3d::parry::query::PointQuery;
        let at = rapier3d::prelude::Vector::new(point.x, point.y, point.z);
        self.meshes
            .iter()
            .enumerate()
            .filter(|(_, (part, ..))| !part.is_some_and(|k| self.gone(k, &down)))
            .filter_map(|(i, (_, v, t, _))| {
                let d = t
                    .iter()
                    .map(|t| {
                        let [a, b, c] = t.map(|i| {
                            let p = v[i as usize];
                            rapier3d::prelude::Vector::new(p.x, p.y, p.z)
                        });
                        rapier3d::prelude::Triangle::new(a, b, c).distance_to_local_point(at, false)
                    })
                    .min_by(f32::total_cmp)?;
                Some((d, i))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, i)| i)
    }

    /// Parts made by hand, for other crates' tests: part `k` stands on the
    /// `k`-th of `nodes` (name hashes) and shows `boxes[k]` intact.
    #[doc(hidden)]
    pub fn by_hand(nodes: &[u32], boxes: &[(Vec3, Vec3)], meshes: Vec<PartMesh>) -> Self {
        use m2_assets::model::{Node, PartMachine, PartStates};
        let machine = |node: u16| PartMachine {
            node: Some(node),
            states: Vec::new(),
            starts: [None, None],
            acts: Vec::new(),
        };
        let count = nodes.len() as u16;
        Self {
            states: PartStates {
                machines: (1..=count).map(machine).collect(),
                ..Default::default()
            },
            nodes: std::iter::once(Node::default())
                .chain(nodes.iter().map(|&name_hash| Node {
                    name_hash,
                    parent: Some(0),
                    ..Default::default()
                }))
                .collect(),
            shows: (1..=count).map(|n| vec![n]).collect(),
            boxes: boxes.iter().map(|&b| Some(b)).collect(),
            meshes,
            bodies: Vec::new(),
        }
    }

    /// Parts made by hand with their root node named `name`, for tests.
    #[doc(hidden)]
    pub fn rooted(mut self, name: u32) -> Self {
        self.nodes[0].name_hash = name;
        self
    }

    /// Parts made by hand whose shapes' bodies stand on `bodies`, shape by
    /// shape, for tests.
    #[doc(hidden)]
    pub fn carried_by(mut self, bodies: Vec<Option<usize>>) -> Self {
        self.bodies = bodies;
        self
    }

    /// The box the collision shapes of part `k`'s physics bodies fill
    /// (model space), if it has any.
    pub fn body_box(&self, k: usize) -> Option<(Vec3, Vec3)> {
        self.box_of(|i| self.body_part(i) == Some(k))
    }

    /// The box the collision shapes on `part` fill (`None`: those on no
    /// part), model space.
    pub fn shapes_box(&self, part: Option<usize>) -> Option<(Vec3, Vec3)> {
        self.box_of(|i| self.meshes[i].0 == part)
    }

    /// The box those of [`meshes`](Self::meshes) that are `mine` fill.
    fn box_of(&self, mine: impl Fn(usize) -> bool) -> Option<(Vec3, Vec3)> {
        let mut points = (self.meshes.iter().enumerate())
            .filter(|&(i, _)| mine(i))
            .flat_map(|(_, (_, v, ..))| v.iter().copied());
        let first = points.next()?;
        Some(points.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
    }

    /// The part `node` goes with, what a collision shape on it stands on:
    /// the nearest of it and the nodes above it that a part is of, or that
    /// a part's standing shows. A gate's leaves hang on nodes their own
    /// parts are of, under one the whole gate's part shows
    /// (`_pmcoutpost_gate`).
    fn part_holding(&self, node: u16) -> Option<usize> {
        self.parts_holding(node).next()
    }

    /// Every part `node` goes with, the nearest first.
    fn parts_holding(&self, node: u16) -> impl Iterator<Item = usize> + '_ {
        let up = |&n: &u16| self.nodes.get(usize::from(n)).and_then(|x| x.parent);
        std::iter::successors(Some(node), up)
            .take(self.nodes.len() + 1)
            .filter_map(|n| {
                let of = |m: &m2_assets::model::PartMachine| m.node == Some(n);
                let shown = || self.shows.iter().position(|s| s.contains(&n));
                self.states.machines.iter().position(of).or_else(shown)
            })
    }

    /// Whether part `k` is `down`, or one it stands on is.
    fn gone(&self, k: usize, down: impl Fn(usize) -> bool) -> bool {
        let node = self.states.machines.get(k).and_then(|m| m.node);
        down(k) || node.is_some_and(|n| self.parts_holding(n).any(down))
    }

    /// Per node, whether it is hidden with the parts `wrecked` marks
    /// wrecked and the rest standing.
    pub fn hidden(&self, wrecked: &[bool]) -> Vec<bool> {
        self.states
            .hidden_parts(&self.nodes, |k| wrecked.get(k).copied().unwrap_or(false))
    }

    /// Per node, whether it is hidden with each part in the state `state`
    /// names for it (a state's name hash, by part; `None`, or a state the
    /// part has not, leaves it intact): what the states entered show and
    /// hide. The 360 rebuilds an object's shown nodes from its parts'
    /// states a step after a state changes (0x8222D2F0 -> 0x821C7648).
    pub fn hidden_in_states(&self, state: impl Fn(usize) -> Option<u32>) -> Vec<bool> {
        self.states.hidden_in(&self.nodes, |k, m| {
            state(k)
                .and_then(|s| m.states.iter().position(|x| x.0 == s))
                .or_else(|| m2_assets::model::PartStates::intact_state(m))
        })
    }

    /// The parts' states applied (0x8222D2F0 -> 0x821C7648): with part
    /// `k` in state `state(k)`, what of the model shows, which parts are
    /// down, and against `before` (what was hidden; `None`: the model
    /// intact) the nodes newly shown and newly hidden, by name hash.
    pub fn apply_states(
        &self,
        state: impl Fn(usize) -> Option<u32>,
        before: Option<&[bool]>,
    ) -> StatesApplied {
        let hidden = self.hidden_in_states(state);
        let wrecked = self.down_in(&hidden);
        let intact;
        let before = match before {
            Some(b) => b,
            None => {
                intact = self.hidden(&[]);
                &intact
            }
        };
        let was = |i: usize| before.get(i).copied().unwrap_or(false);
        let names = |f: &dyn Fn(usize) -> bool| -> Vec<u32> {
            (0..hidden.len())
                .filter(|&i| f(i))
                .filter_map(|i| self.node_name(i))
                .collect()
        };
        let shown = names(&|i| was(i) && !hidden[i]);
        let gone = names(&|i| !was(i) && hidden[i]);
        StatesApplied {
            hidden,
            wrecked,
            shown,
            gone,
        }
    }

    /// Which parts are down with the nodes `hidden` marks hidden: those
    /// that show something of their own intact, none of it shown now.
    pub fn down_in(&self, hidden: &[bool]) -> Vec<bool> {
        self.shows
            .iter()
            .map(|s| {
                !s.is_empty()
                    && s.iter()
                        .all(|&n| hidden.get(usize::from(n)).copied().unwrap_or(false))
            })
            .collect()
    }

    /// The name hash of node `n`.
    pub fn node_name(&self, n: usize) -> Option<u32> {
        self.nodes.get(n).map(|x| x.name_hash)
    }

    /// What entering state `state` of the part whose machine is named
    /// `machine` (its node's name hash) shows and hides, in order: (node
    /// name hash, shown). Empty for no such part or state.
    pub fn entered(&self, machine: u32, state: u32) -> Vec<(u32, bool)> {
        let Some(m) = self.states.machines.iter().find(|m| {
            m.node
                .and_then(|n| self.node_name(usize::from(n)))
                .is_some_and(|h| h == machine)
        }) else {
            return Vec::new();
        };
        m.states
            .iter()
            .find(|x| x.0 == state)
            .map(|x| {
                x.1.iter()
                    .filter_map(|&(n, shown)| Some((self.node_name(usize::from(n))?, shown)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Its collision with the parts `wrecked` marks taken away: `None` if
    /// nothing is left, or if its collision has no shapes of its own (one
    /// cut from its drawn triangles stays whole until all of it breaks).
    ///
    /// From the 360 code: once a state has changed what shows, the physics
    /// is set up again and each shape of a body is held, by its own part
    /// record's node, against the nodes shown; a hidden one goes on layer
    /// 0x18, which meets only layer 0 (0x8216C090). So a small part's
    /// shape goes with it though its body stays the tower's.
    pub fn collision(&self, wrecked: &[bool]) -> Option<CollisionShape> {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        let mut way = Vec::new();
        let mut clear = false;
        for (part, v, t, in_way) in &self.meshes {
            if part.is_some_and(|k| self.gone(k, |k| wrecked.get(k).copied().unwrap_or(false))) {
                continue;
            }
            let first = vertices.len() as u32;
            vertices.extend_from_slice(v);
            triangles.extend(t.iter().map(|t| t.map(|i| first + i)));
            if *in_way {
                way.extend(t.iter().map(|t| t.map(|i| first + i)));
            } else {
                clear = true;
            }
        }
        let mut shape = CollisionShape::mesh(&vertices, &triangles)?;
        if clear {
            shape.path = PathSolid::of(&vertices, &way);
        }
        Some(shape)
    }
}

/// What applying a model's parts' states did ([`ModelParts::apply_states`]).
#[derive(Clone, Debug, PartialEq)]
pub struct StatesApplied {
    /// Per node, hidden now.
    pub hidden: Vec<bool>,
    /// Per part, down now.
    pub wrecked: Vec<bool>,
    /// Nodes newly shown and newly hidden, by name hash.
    pub shown: Vec<u32>,
    pub gone: Vec<u32>,
}

/// The collision of one building of a merged batch (a `TINY` model).
#[derive(Clone, Debug)]
pub struct MemberShape {
    pub shape: CollisionShape,
    /// Where the shape goes: the building's own place in the world, when
    /// it is its own model's `PHY2`; `None` for a shape cut from the
    /// batch's geometry, which goes where the batch does.
    pub placed: Option<(Vec3, Quat)>,
    /// The building's entity (of its batch's `tiny_members`).
    pub entity: u32,
}

impl CpuModel {
    /// The bytes of its geometry and textures, for the memory log.
    pub fn bytes(&self) -> u64 {
        let pieces = self.pieces.iter();
        let pieces: usize = pieces.map(|p| p.vertices.len() + p.indices.len()).sum();
        let textures = self.textures.iter().filter_map(|(_, t)| t.as_ref());
        pieces as u64 + textures.map(DecodedTexture::bytes).sum::<u64>()
    }

    /// The geometry of `model` at the finest level of detail at or after
    /// `lod` that is present (streamed levels may be missing).
    pub fn build(hash: u32, model: &Model<'_>, lod: u32) -> Self {
        let lod = (lod..model.info.lod_count.max(lod + 1))
            .find(|&l| model.has_lod(l))
            .unwrap_or(lod);
        let mut pieces = Vec::new();
        let mut skipped_groups = 0;
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        let hidden = model.states.as_ref().map_or_else(Default::default, |s| {
            [s.hidden(&model.nodes, false), s.hidden(&model.nodes, true)]
        });
        // Each node's geometry box, model space, for the parts' boxes.
        let mut node_boxes: HashMap<u16, (Vec3, Vec3)> = HashMap::new();
        for (segment, geometry) in model.lod(lod) {
            let shown = !hidden[0]
                .get(usize::from(segment.node))
                .copied()
                .unwrap_or(false);
            // Skinned positions are already in model space.
            let skinned = geometry.kind == GeometryKind::Skin;
            let local = match geometry.kind {
                GeometryKind::Skin => Mat4::IDENTITY,
                _ => model.node_to_model(segment.node).unwrap_or(Mat4::IDENTITY),
            };
            for group in &geometry.groups {
                let Ok(vertex_desc) = group.vertex_buffer_desc() else {
                    skipped_groups += 1;
                    continue;
                };
                let Some(vertices) = group
                    .vertices
                    .data
                    .get(..vertex_desc.size_in_bytes() as usize)
                else {
                    skipped_groups += 1;
                    continue;
                };
                let ranges: Vec<(u32, u32, usize)> = group
                    .material_ranges
                    .iter()
                    .filter(|r| r.start_index + r.index_count() <= group.indices.len() as u32)
                    .filter(|r| in_some_pass(&model.materials, r.material as usize))
                    .map(|r| (r.start_index, r.index_count(), r.material as usize))
                    .collect();
                let (ranges, indices, topology, members) = if geometry.kind == GeometryKind::Tiny {
                    let (r, i, m) = split_members(group, &ranges);
                    (r, i, Topology::TriangleList, m)
                } else {
                    (ranges, group.index_bytes(), TOPOLOGY, Vec::new())
                };
                let (mut centre, mut radius) = (Vec3::ZERO, 0.0);
                if let Some(pos) = group
                    .decl
                    .find(DeclUsage::Position, 0)
                    .and_then(|e| group.vertices.read(e))
                    .filter(|p| !p.is_empty())
                {
                    let (mut plo, mut phi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                    for p in &pos {
                        let v = local.transform_point3(Vec3::new(p[0], p[1], p[2]));
                        plo = plo.min(v);
                        phi = phi.max(v);
                    }
                    if shown {
                        lo = lo.min(plo);
                        hi = hi.max(phi);
                    }
                    let b = node_boxes
                        .entry(segment.node)
                        .or_insert((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)));
                    *b = (b.0.min(plo), b.1.max(phi));
                    centre = (plo + phi) * 0.5;
                    radius = (phi - plo).length() * 0.5;
                }
                pieces.push(CpuPiece {
                    vertex_desc,
                    vertices: vertices.to_vec(),
                    index_desc: IndexBufferDesc {
                        index_count: (indices.len() / 2) as u32,
                        ..group.index_buffer_desc()
                    },
                    indices,
                    local,
                    ranges,
                    topology,
                    members,
                    centre,
                    radius,
                    bones: if skinned {
                        group.info.bone_nodes()
                    } else {
                        Vec::new()
                    },
                    node: (!skinned).then_some(segment.node),
                    at: segment.node,
                    morph: skinned
                        .then(|| PieceMorph::of(group, &model.blend_shapes))
                        .flatten()
                        .map(std::sync::Arc::new),
                });
            }
        }
        let parts = ModelParts::of(model, &hidden, &node_boxes).map(std::sync::Arc::new);
        if lo.x > hi.x {
            (lo, hi) = (Vec3::ZERO, Vec3::ZERO);
        }
        // A person model's mixer parts all start hidden, which read as
        // nothing shown drew every head and hat at once: stand in its
        // first look instead (each person picks their own, [`Looks`]).
        let looks = Looks::of(model).map(std::sync::Arc::new);
        let mut hidden = hidden;
        if let Some(l) = &looks {
            let first = l.first();
            for h in &mut hidden {
                h.resize(first.len(), false);
                for (h, &f) in h.iter_mut().zip(&first) {
                    *h |= f;
                }
            }
        }
        Self {
            hash,
            pieces,
            materials: model.materials.clone(),
            bounds: (lo, hi),
            skipped_groups,
            lods: (lod, finest_lod(model).unwrap_or(lod)),
            collision: None,
            members: Vec::new(),
            hidden,
            wind_rest: crate::foliage_push::hidden_at_rest(&model.nodes),
            textures: Vec::new(),
            tiny_members: if model.info.flags & ModelInfo::FLAG_TINY != 0 {
                model.tiny_members()
            } else {
                Vec::new()
            },
            sinks: model
                .states
                .as_ref()
                .filter(|s| !s.collapsing.is_empty())
                .map_or_else(Vec::new, |s| s.sinking(&model.nodes)),
            breakup: None,
            wreck: None,
            sent_off: None,
            parts,
            state_fx: std::sync::Arc::new(StateFx::of(model)),
            hardpoints: std::sync::Arc::new(hardpoints(model)),
            part_states: model.states.as_ref().map(|st| {
                std::sync::Arc::new((
                    st.clone(),
                    model.nodes.iter().map(|n| n.name_hash).collect(),
                ))
            }),
            state_messages: std::sync::Arc::new(StateMessage::of(model)),
            looks,
            lamp_nodes: lamp_nodes(&model.nodes),
        }
    }

    /// The parts `model` (parsed from `data`) sends off as objects of
    /// their own, their shapes from its `PHY2`
    /// ([`SentOff::of`](crate::SentOff::of)).
    pub fn sent_off_of(data: &ModelData, model: &Model<'_>, lod: u32) -> Option<crate::SentOff> {
        let phy2 = Ucfx::parse(&data.base)
            .ok()
            .and_then(|u| u.top_level(*b"PHY2"))
            .and_then(|d| m2_assets::physics::Physics::parse(d).ok());
        crate::SentOff::of(model, phy2.as_ref(), lod)
    }

    /// Parses `data` and builds its geometry at `lod`, with its collision.
    pub fn from_data(data: &ModelData, lod: u32) -> Result<Self, AssetError> {
        let model = data.parse()?;
        let mut cpu = Self::build(data.hash, &model, lod);
        let phy2 = Ucfx::parse(&data.base)
            .ok()
            .and_then(|u| u.top_level(*b"PHY2"));
        cpu.collision = CollisionShape::for_model(&model, phy2, lod);
        // What each part a vehicle breaks on its own stands in the way
        // with (a hedge's section).
        if let Some(parts) = cpu.parts.take() {
            let mut parts = std::sync::Arc::unwrap_or_clone(parts);
            parts.stand_on(CollisionShape::shape_meshes(&model, phy2));
            cpu.parts = Some(std::sync::Arc::new(parts));
        }
        Ok(cpu)
    }

    /// Textures the model's materials use, as [`material_textures`] lists
    /// them.
    pub fn texture_requests(&self) -> Vec<(u32, bool)> {
        let mut out: Vec<(u32, bool)> = self.materials.iter().flat_map(material_textures).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Reads and decodes the model's textures (up to `max_width` wide) into
    /// [`textures`](Self::textures), so a loading thread does the work
    /// rather than the frame that uploads the model.
    pub fn decode_textures<R: Read + Seek>(&mut self, source: &mut AssetSource<R>, max_width: u32) {
        self.decode_textures_from(source, max_width, None);
    }

    /// As [`decode_textures`](Self::decode_textures), each texture read at
    /// quality `level` ([`AssetSource::texture_at`]), for
    /// [`MaterialCache::load_model_textures_at`].
    pub fn decode_textures_at<R: Read + Seek>(
        &mut self,
        source: &mut AssetSource<R>,
        max_width: u32,
        level: u8,
    ) {
        self.decode_textures_from(source, max_width, Some(level));
    }

    fn decode_textures_from<R: Read + Seek>(
        &mut self,
        source: &mut AssetSource<R>,
        max_width: u32,
        level: Option<u8>,
    ) {
        self.textures = self
            .texture_requests()
            .into_iter()
            .map(|(hash, linear)| {
                let read = match level {
                    Some(level) => source.texture_at(hash, max_width, level),
                    None => source.texture(hash, max_width),
                };
                let t = read.ok().map(|mut t| {
                    t.linear = linear;
                    // Filtered here, on the loading thread, not at upload.
                    complete_mips(&mut t);
                    t
                });
                (hash, t)
            })
            .collect();
    }
}

/// (first index, index count, material index) draws, their index bytes
/// and each draw's member.
type SplitRanges = (Vec<(u32, u32, usize)>, Vec<u8>, Vec<u16>);

/// Splits a merged batch's strip `ranges` by member (each vertex's
/// position `w` is the member it belongs to), as triangle lists: the new
/// ranges, their indices as bytes, and each range's member.
fn split_members(
    group: &m2_assets::model::PrimitiveGroup<'_>,
    ranges: &[(u32, u32, usize)],
) -> SplitRanges {
    let member_of: Vec<u16> = group
        .decl
        .find(DeclUsage::Position, 0)
        .and_then(|e| group.vertices.read(e))
        .unwrap_or_default()
        .iter()
        .map(|p| p[3].max(0.0).round() as u16)
        .collect();
    let (mut out, mut indices, mut members) = (Vec::new(), Vec::new(), Vec::new());
    for &(first, count, material) in ranges {
        let mut by_member: std::collections::BTreeMap<u16, Vec<u16>> = Default::default();
        for tri in m2_assets::model::strip_triangles(&group.indices, first, count) {
            let member = member_of.get(usize::from(tri[0])).copied().unwrap_or(0);
            by_member.entry(member).or_default().extend(tri);
        }
        for (member, tris) in by_member {
            out.push(((indices.len() / 2) as u32, tris.len() as u32, material));
            indices.extend(tris.iter().flat_map(|i| i.to_le_bytes()));
            members.push(member);
        }
    }
    (out, indices, members)
}

/// One primitive group on the GPU.
#[derive(Debug)]
struct Piece {
    vertex_buffer: VertexBufferHandle,
    index_buffer: IndexBufferHandle,
    local: Mat4,
    /// First index, index count, material, and whether it blends.
    ranges: Vec<(u32, u32, MaterialId, bool)>,
    topology: Topology,
    /// Per range, its batch member (empty: not a batch).
    members: Vec<u16>,
    /// Per range, if its material could be a vehicle's track (cut out,
    /// as tracks' are: the AMX-30's are two-sided as well, the M1A1's
    /// not), the texture offset per metre the track runs; else zero. A
    /// model's coarser levels of detail aren't uploaded, so a cut-out LOD
    /// material isn't drawn with them.
    track: Vec<[f32; 2]>,
    centre: Vec3,
    /// Its [`CpuPiece::radius`].
    radius: f32,
    bones: Vec<u16>,
    node: Option<u16>,
    at: u16,
    /// Its blend shapes, with what a person's own copy of its vertices
    /// starts from.
    morph: Option<PieceFace>,
}

/// What a piece with blend shapes keeps for the faces drawn from it.
#[derive(Debug)]
struct PieceFace {
    morph: std::sync::Arc<PieceMorph>,
    desc: VertexBufferDesc,
    vertices: std::sync::Arc<Vec<u8>>,
}

/// A model's geometry on the GPU, ready to draw.
#[derive(Debug)]
pub struct GpuModel {
    pub hash: u32,
    pieces: Vec<Piece>,
    /// Model-space bounds of everything drawn.
    pub bounds: (Vec3, Vec3),
    /// Groups left out because their vertex format isn't supported.
    pub skipped_groups: usize,
    /// The model's level of detail its geometry is, and the finest it has:
    /// a coarser one is taken when a finer one's geometry isn't all there
    /// (not in the level read, or missing).
    pub lods: (u32, u32),
    /// Per node, hidden intact and wrecked ([`CpuModel::hidden`]).
    hidden: [Vec<bool>; 2],
    /// Per node, whether the collapse animation sinks it
    /// ([`CpuModel::sinks`]).
    sinks: Vec<bool>,
    /// Draw the wrecked parts instead of the intact ones.
    pub wrecked: bool,
    /// For a merged batch, the entity each member is.
    pub tiny_members: Vec<u32>,
    /// A tracked vehicle: its track materials scroll by
    /// [`track_travel`](Self::track_travel).
    pub tracks: bool,
    /// Metres the tracks have run.
    pub track_travel: f32,
    /// Its parts a vehicle breaks one at a time ([`CpuModel::parts`]).
    pub parts: Option<std::sync::Arc<ModelParts>>,
    /// Per node, hidden as its parts stand when not wrecked (a vehicle's
    /// dented door shown, its thrown-off hood hidden:
    /// [`crate::vehicle_damage::PartDamage::hidden`]), in place of the
    /// intact look.
    pub parts_hidden: Option<Vec<bool>>,
    /// Per node, hidden whatever the state ([`hide`](Self::hide)).
    forced: Vec<bool>,
    /// The effects its part states start ([`CpuModel::state_fx`]).
    pub hardpoints: std::sync::Arc<Vec<(u32, Mat4)>>,
    pub state_fx: std::sync::Arc<Vec<StateFx>>,
    /// Its part state machines and its nodes' name hashes, for running
    /// them once its object is destroyed ([`crate::part_runner`]).
    pub part_states: Option<std::sync::Arc<(m2_assets::model::PartStates, Vec<u32>)>>,
    /// The messages its part states send ([`CpuModel::state_messages`]).
    pub state_messages: std::sync::Arc<Vec<StateMessage>>,
    /// The looks a person model can take ([`CpuModel::looks`]); each
    /// person's is drawn by [`draw_posed_as`](Self::draw_posed_as).
    pub looks: Option<std::sync::Arc<Looks>>,
    /// A vehicle's lamps lit: its brake, reversing and head lamps' glow
    /// quads ([`CpuModel::lamp_nodes`]) are shown while lit and hidden
    /// otherwise, as the model's own states start them.
    pub lamps: Lamps,
    /// The nodes those lamps hang on ([`CpuModel::lamp_nodes`]).
    lamp_nodes: [Vec<u16>; 3],
    /// Those of them that are broken: dark, lit or not
    /// ([`crate::vehicle_lamps::broken`]).
    pub broken_lamps: Vec<u16>,
    /// The material each of its records got from the [`MaterialCache`],
    /// one hold each, given back by [`release`](Self::release).
    material_ids: Vec<MaterialId>,
    /// Each record's material name hash and constants, as
    /// [`material_ids`](Self::material_ids).
    material_names: Vec<u32>,
    material_constants: Vec<[f32; m2_assets::model::MATERIAL_CONSTANTS]>,
    /// Values put in place of its materials' own for the instance drawn
    /// next ([`set_surfaces`](Self::set_surfaces)): a material
    /// animation's, by material.
    surfaces: std::cell::RefCell<Vec<(MaterialId, m2_render::SurfaceOverride)>>,
    /// Multiplies its surfaces' colour and alpha ([`DrawCall::tint`]):
    /// `[1.0; 4]` but for a marker model drawn in the scripts' colour.
    pub tint: [f32; 4],
    /// Its beam materials shine whatever the hour
    /// ([`DrawCall::beams_lit`]): a marker model's.
    pub beams_lit: bool,
    /// Its blended surfaces blend on display values
    /// ([`display_blend`](m2_render::SurfaceOverride::display_blend)): a
    /// marker model's.
    pub display_blend: bool,
    /// Its buffers and material holds are given back while its object
    /// sleeps ([`unload`](Self::unload)); everything else is kept.
    unloaded: bool,
    /// The quality level it holds its textures at, and those textures
    /// ([`hold_texture_level`](Self::hold_texture_level)).
    texture_level: Option<(u8, Vec<u32>)>,
    /// What of its records it was made without, for the log of signs
    /// ([`crate::sign_log`]).
    pub left_out: Vec<crate::sign_log::LeftOut>,
}

/// Which of a vehicle's lamps are lit ([`GpuModel::lamps`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Lamps {
    pub brake: bool,
    pub reverse: bool,
    pub head: bool,
}

impl Lamps {
    fn on(self) -> [bool; 3] {
        [self.brake, self.reverse, self.head]
    }
}

/// The nodes of `nodes` that carry a vehicle's lamp glow quads, by lamp
/// ([`m2_assets::vehicle::LAMP_NODES`]).
pub fn lamp_nodes(nodes: &[m2_assets::model::Node]) -> [Vec<u16>; 3] {
    m2_assets::vehicle::LAMP_NODES.map(|names| {
        nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| names.contains(&n.name_hash))
            .map(|(i, _)| i as u16)
            .collect()
    })
}

/// How far a track's texture moves per metre the track runs where its
/// geometry can't say. Invented: the game scrolls its tracks from code.
const TRACK_UV_PER_METRE: f32 = 0.5;

/// The texture offset per metre a track run by the range `first`, `count`
/// of `piece` needs: along whichever of u and v runs the length of the
/// vehicle (z), so the AMX-30's u-wise track doesn't scroll sideways as
/// a v-wise one would (a play-test), at the texture's own rate
/// along the vehicle (units per metre). Its sign is taken from the
/// lower run, which must move back as the vehicle goes forward (+z,
/// inferred); without readable positions and texture coordinates, v.
fn track_scroll(piece: &CpuPiece, first: u32, count: u32) -> [f32; 2] {
    let fallback = [0.0, TRACK_UV_PER_METRE];
    let layout = &piece.vertex_desc.layout;
    let (Some(pos), Some(uv)) = (
        layout.find(VertexSemantic::Position),
        layout.find(VertexSemantic::TexCoord(0)),
    ) else {
        return fallback;
    };
    let stride = layout.stride() as usize;
    let read = |e: &VertexElement, i: usize, n: usize| -> Option<[f32; 3]> {
        let at = i * stride + e.offset as usize;
        let mut out = [0.0; 3];
        for (c, o) in out.iter_mut().enumerate().take(n) {
            *o = match e.format {
                VertexFormat::Float2 | VertexFormat::Float3 | VertexFormat::Float4 => {
                    let b = piece.vertices.get(at + c * 4..at + c * 4 + 4)?;
                    f32::from_le_bytes(b.try_into().ok()?)
                }
                VertexFormat::Half2 | VertexFormat::Half4 => {
                    let b = piece.vertices.get(at + c * 2..at + c * 2 + 2)?;
                    m2_assets::vertex::half_to_f32(u16::from_le_bytes(b.try_into().ok()?))
                }
                _ => return None,
            };
        }
        Some(out)
    };
    let index = |k: u32| -> Option<usize> {
        let k = k as usize;
        match piece.index_desc.format {
            IndexFormat::U16 => piece
                .indices
                .get(k * 2..k * 2 + 2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]) as usize),
            IndexFormat::U32 => piece
                .indices
                .get(k * 4..k * 4 + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize),
        }
    };
    // Along each edge of consecutive indices: how much u and v change
    // with z, and on the lower run which way each goes with z.
    let mut along = [0.0f32; 2];
    let mut lower = [0.0f32; 2];
    let mut run = 0.0f32;
    let mut verts = Vec::new();
    for k in first..first + count {
        let Some(i) = index(k) else {
            return fallback;
        };
        let (Some(p), Some(t)) = (read(pos, i, 3), read(uv, i, 2)) else {
            return fallback;
        };
        verts.push((p, t));
    }
    let low = verts.iter().map(|(p, _)| p[1]).sum::<f32>() / verts.len().max(1) as f32;
    for w in verts.windows(2) {
        let ((p0, t0), (p1, t1)) = (w[0], w[1]);
        let dz = p1[2] - p0[2];
        run += dz * dz;
        for a in 0..2 {
            let d = t1[a] - t0[a];
            along[a] += (d * dz).abs();
            if p0[1] < low && p1[1] < low {
                lower[a] += d * dz;
            }
        }
    }
    let a = usize::from(along[1] > along[0]);
    if along[a] <= 0.0 {
        return fallback;
    }
    // The texture's own rate along the run, so the lower run holds still
    // on the ground (round DT: the invented 0.5 ran the AMX-30's at half
    // the ground's speed).
    let rate = if run > 0.0 {
        along[a] / run
    } else {
        TRACK_UV_PER_METRE
    };
    let mut out = [0.0; 2];
    out[a] = if lower[a] < 0.0 { -rate } else { rate };
    out
}

impl GpuModel {
    /// The bytes it keeps in memory beside its buffers on the GPU, asleep
    /// ([`unload`](Self::unload)) or not, for the memory log
    /// ([`crate::memory`]).
    pub fn memory(&self, seen: &mut crate::memory::Seen) -> u64 {
        use crate::memory::vec;
        let mut bytes = size_of::<Self>() as u64
            + vec(&self.pieces)
            + self.hidden.iter().map(vec).sum::<u64>()
            + vec(&self.sinks)
            + vec(&self.tiny_members)
            + self.parts_hidden.as_ref().map_or(0, vec)
            + vec(&self.forced)
            + self.lamp_nodes.iter().map(vec).sum::<u64>()
            + vec(&self.material_ids)
            + vec(&self.material_names)
            + vec(&self.material_constants)
            + vec(&self.surfaces.borrow())
            + self.texture_level.as_ref().map_or(0, |t| vec(&t.1))
            + vec(&self.left_out);
        for p in &self.pieces {
            bytes += vec(&p.ranges) + vec(&p.members) + vec(&p.track) + vec(&p.bones);
            let Some(face) = &p.morph else { continue };
            if seen.first(&face.vertices) {
                bytes += vec(&face.vertices);
            }
            if seen.first(&face.morph) {
                let shapes = &face.morph.shapes;
                bytes += vec(&face.morph.base) + vec(shapes);
                bytes += shapes.iter().map(|s| vec(&s.1)).sum::<u64>();
            }
        }
        if let Some(p) = self.parts.as_ref().filter(|p| seen.first(p)) {
            bytes += p.states.heap_bytes() as u64 + vec(&p.nodes) + vec(&p.shows);
            bytes += p.shows.iter().map(vec).sum::<u64>() + vec(&p.boxes) + vec(&p.meshes);
            bytes += vec(&p.bodies);
            let mesh = |m: &PartMesh| vec(&m.1) + vec(&m.2);
            bytes += p.meshes.iter().map(mesh).sum::<u64>();
        }
        if let Some(s) = self.part_states.as_ref().filter(|s| seen.first(s)) {
            bytes += s.0.heap_bytes() as u64 + vec(&s.1);
        }
        if let Some(l) = self.looks.as_ref().filter(|l| seen.first(l)) {
            bytes += l.mixer.heap_bytes() as u64 + vec(&l.nodes);
        }
        if seen.first(&self.hardpoints) {
            bytes += vec(&self.hardpoints);
        }
        if seen.first(&self.state_fx) {
            bytes += vec(&self.state_fx);
        }
        if seen.first(&self.state_messages) {
            bytes += vec(&self.state_messages);
        }
        bytes
    }

    /// Uploads `cpu`. Its textures should already be in `materials`.
    pub fn upload(
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        cpu: &CpuModel,
    ) -> Result<Self, BackendError> {
        let mut ids = Vec::with_capacity(cpu.materials.len());
        for m in &cpu.materials {
            ids.push(materials.material(backend, m)?);
        }
        // Which model draws a tinted material, as its textures may never
        // all load to log it by.
        let mut tinted: Vec<usize> = cpu
            .pieces
            .iter()
            .flat_map(|p| p.ranges.iter().map(|r| r.2))
            .filter(|&m| cpu.materials.get(m).is_some_and(|m| debug_tint(m, true)))
            .collect();
        tinted.sort_unstable();
        tinted.dedup();
        for m in tinted {
            let m = &cpu.materials[m];
            eprintln!(
                "model {:08x} draws tinted material {:08x} (flags {:04x}, textures {:08x?})",
                cpu.hash, m.name_hash, m.flags, m.textures
            );
        }
        // `M2_LOG_FOLIAGE=on`: which models draw plain grey for want of
        // their base texture.
        if std::env::var("M2_LOG_FOLIAGE").as_deref() == Ok("on") {
            for m in &cpu.materials {
                if !flags::undrawn(m.flags)
                    && base_texture(m).is_none_or(|t| materials.texture(t).is_none())
                {
                    eprintln!(
                        "foliage untextured: model {:08x} material {:08x} (flags {:04x}, textures {:08x?}), bounds {:.1?}",
                        cpu.hash, m.name_hash, m.flags, m.textures, cpu.bounds
                    );
                }
            }
        }
        let mut pieces = Vec::with_capacity(cpu.pieces.len());
        for p in &cpu.pieces {
            let vertex_buffer = backend.create_vertex_buffer(&p.vertex_desc, Some(&p.vertices))?;
            let index_buffer = backend.create_index_buffer(&p.index_desc, Some(&p.indices))?;
            pieces.push(Piece {
                vertex_buffer,
                index_buffer,
                local: p.local,
                ranges: p
                    .ranges
                    .iter()
                    .map(|&(first, count, m)| {
                        let id = ids.get(m).copied().unwrap_or_default();
                        (first, count, id, materials.is_translucent(id))
                    })
                    .collect(),
                topology: p.topology,
                members: p.members.clone(),
                track: p
                    .ranges
                    .iter()
                    .map(|&(first, count, m)| {
                        if cpu
                            .materials
                            .get(m)
                            .is_some_and(|m| m.flags & flags::CUT_OUT != 0)
                        {
                            track_scroll(p, first, count)
                        } else {
                            [0.0; 2]
                        }
                    })
                    .collect(),
                // Kept in geometry space, so any transform places it.
                centre: p.local.inverse().transform_point3(p.centre),
                radius: p.radius,
                morph: p.morph.as_ref().map(|m| PieceFace {
                    morph: m.clone(),
                    desc: VertexBufferDesc {
                        usage: m2_render::BufferUsage::Dynamic,
                        ..p.vertex_desc.clone()
                    },
                    vertices: std::sync::Arc::new(p.vertices.clone()),
                }),
                bones: p.bones.clone(),
                node: p.node,
                at: p.at,
            });
        }
        Ok(Self {
            material_ids: ids.clone(),
            material_names: cpu.materials.iter().map(|m| m.name_hash).collect(),
            material_constants: cpu.materials.iter().map(|m| m.constants).collect(),
            surfaces: Default::default(),
            tint: [1.0; 4],
            beams_lit: false,
            display_blend: false,
            hash: cpu.hash,
            pieces,
            bounds: cpu.bounds,
            skipped_groups: cpu.skipped_groups,
            lods: cpu.lods,
            hidden: cpu.hidden.clone(),
            sinks: cpu.sinks.clone(),
            wrecked: false,
            tiny_members: cpu.tiny_members.clone(),
            tracks: false,
            track_travel: 0.0,
            parts: cpu.parts.clone(),
            state_fx: cpu.state_fx.clone(),
            hardpoints: cpu.hardpoints.clone(),
            part_states: cpu.part_states.clone(),
            state_messages: cpu.state_messages.clone(),
            parts_hidden: None,
            forced: Vec::new(),
            looks: cpu.looks.clone(),
            lamps: Lamps::default(),
            lamp_nodes: cpu.lamp_nodes.clone(),
            broken_lamps: Vec::new(),
            unloaded: false,
            texture_level: None,
            left_out: crate::sign_log::left_out(cpu, materials),
        })
    }

    /// Reads, builds and uploads model `hash` and its textures in one go
    /// (on the calling thread).
    pub fn load<R: Read + Seek>(
        backend: &mut dyn RenderBackend,
        source: &mut AssetSource<R>,
        materials: &mut MaterialCache,
        hash: u32,
        lod: u32,
    ) -> Result<Self, crate::AssetError> {
        let data = source.model(hash)?;
        let cpu = CpuModel::build(hash, &data.parse()?, lod);
        materials.load_textures(backend, source, cpu.texture_requests())?;
        Ok(Self::upload(backend, materials, &cpu)?)
    }

    /// Hides the pieces on the nodes `off` marks, intact and wrecked alike:
    /// parts a template puts in a state that shows nothing (the soft-top
    /// jeep's gun mount, [`crate::hijack::part_states`]).
    pub fn hide(&mut self, off: &[bool]) {
        if self.forced.len() < off.len() {
            self.forced.resize(off.len(), false);
        }
        for (f, &o) in self.forced.iter_mut().zip(off) {
            *f |= o;
        }
        for hidden in &mut self.hidden {
            if hidden.len() < off.len() {
                hidden.resize(off.len(), false);
            }
            for (h, &o) in hidden.iter_mut().zip(off) {
                *h |= o;
            }
        }
    }

    /// Queues every piece at `world`, skinned geometry in its bind pose.
    pub fn draw(&self, queue: &mut DrawQueue, world: Mat4) {
        self.draw_as(queue, world, self.wrecked);
    }

    /// As [`draw`](Self::draw), intact or `wrecked` whatever
    /// [`wrecked`](Self::wrecked) says (one model drawn in many places).
    pub fn draw_as(&self, queue: &mut DrawQueue, world: Mat4, wrecked: bool) {
        for piece in self.shown(wrecked) {
            self.push(queue, piece, world, None);
        }
    }

    /// Queues every piece at `world` but those on nodes `hidden` marks
    /// ([`ModelParts::hidden`]: some parts broken, the rest standing).
    /// Per node, whether it is hidden intact or `wrecked`.
    pub fn hidden_as(&self, wrecked: bool) -> &[bool] {
        &self.hidden[usize::from(wrecked)]
    }

    pub fn draw_hiding(&self, queue: &mut DrawQueue, world: Mat4, hidden: &[bool]) {
        let off = |p: &Piece| hidden.get(usize::from(p.at)).copied().unwrap_or(false);
        for piece in self.pieces.iter().filter(|p| !off(p)) {
            self.push(queue, piece, world, None);
        }
    }

    /// Queues a merged batch at `world` without the members `hide` picks
    /// (by position in [`tiny_members`](Self::tiny_members)): those drawn
    /// by their own models.
    pub fn draw_batch(&self, queue: &mut DrawQueue, world: Mat4, hide: &dyn Fn(u16) -> bool) {
        for piece in self.shown(false) {
            self.push_ranges(queue, piece, world * piece.local, None, |k| {
                piece.members.get(k).is_none_or(|&m| !hide(m))
            });
        }
    }

    /// As [`draw_as`](Self::draw_as), with each rigid piece at its node's
    /// place in the model as `nodes` has it (a loose prop's pieces flying,
    /// [`Loose::posed`](crate::Loose::posed)); skinned pieces stay put.
    /// Pieces on nodes `flying` marks are drawn whatever the state shows
    /// (a broken prop's, [`Loose::flying`](crate::Loose::flying)), but for
    /// those [`hide`](Self::hide) took off whatever the state.
    pub fn draw_moved(
        &self,
        queue: &mut DrawQueue,
        world: Mat4,
        nodes: &[Mat4],
        wrecked: bool,
        flying: &[bool],
    ) {
        let hidden = &self.hidden[usize::from(wrecked)];
        let at = |p: &Piece, marks: &[bool]| marks.get(usize::from(p.at)).copied().unwrap_or(false);
        for piece in self
            .pieces
            .iter()
            .filter(|p| (at(p, flying) || !at(p, hidden)) && !at(p, &self.forced))
        {
            match piece.node.and_then(|n| nodes.get(usize::from(n))) {
                Some(&m) if piece.bones.is_empty() => self.push_at(queue, piece, world * m, None),
                _ => self.push(queue, piece, world, None),
            }
        }
    }

    /// How far from `from` the nearest piece [`draw_moved`](Self::draw_moved)
    /// draws is (its bounding sphere), and its middle: the pieces on nodes
    /// `flying` marks and those `hidden` doesn't, each at its node's place in
    /// `nodes` (at rest without one). `None` when none is drawn.
    pub fn nearest_piece(
        &self,
        from: Vec3,
        world: Mat4,
        nodes: &[Mat4],
        hidden: &[bool],
        flying: &[bool],
    ) -> Option<(f32, Vec3)> {
        let at = |p: &Piece, marks: &[bool]| marks.get(usize::from(p.at)).copied().unwrap_or(false);
        (self.pieces.iter())
            .filter(|p| at(p, flying) || !at(p, hidden))
            .filter_map(|p| {
                let place = match p.node.and_then(|n| nodes.get(usize::from(n))) {
                    Some(&m) if p.bones.is_empty() => m,
                    _ => p.local,
                };
                // A piece that is gone is squashed to a point.
                if place.determinant() == 0.0 {
                    return None;
                }
                let middle = (world * place).transform_point3(p.centre);
                Some(((middle.distance(from) - p.radius).max(0.0), middle))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Whether the model has parts its collapse animation sinks (a
    /// building's intact walls going down as its wreck shows).
    pub fn sinks(&self) -> bool {
        self.sinks.contains(&true)
    }

    /// Queues the parts the collapse animation sinks, intact, moved by
    /// `sunk` (model space) on their way down.
    pub fn draw_sinking(&self, queue: &mut DrawQueue, world: Mat4, sunk: Mat4) {
        let marked = |p: &Piece| self.sinks.get(usize::from(p.at)).copied().unwrap_or(false);
        for piece in self
            .pieces
            .iter()
            .filter(|p| marked(p) && p.bones.is_empty())
        {
            self.push(queue, piece, world * sunk, None);
        }
    }

    /// As [`draw_moved`](Self::draw_moved), only the pieces on nodes
    /// `flying` marks (a broken prop's, the rest of it gone).
    pub fn draw_flying(&self, queue: &mut DrawQueue, world: Mat4, nodes: &[Mat4], flying: &[bool]) {
        let marked = |p: &Piece| flying.get(usize::from(p.at)).copied().unwrap_or(false);
        for piece in self.pieces.iter().filter(|p| marked(p)) {
            match piece.node.and_then(|n| nodes.get(usize::from(n))) {
                Some(&m) if piece.bones.is_empty() => self.push_at(queue, piece, world * m, None),
                _ => self.push(queue, piece, world, None),
            }
        }
    }

    /// What [`draw_moved`](Self::draw_moved) draws, `wrecked` or not, with
    /// the nodes `flying` marks: how many pieces it draws at nodes not
    /// flying, how many at nodes flying, and how many of those it draws
    /// are skinned (which stay put, whatever their nodes do).
    pub fn drawn_moved(&self, wrecked: bool, flying: &[bool]) -> (usize, usize, usize) {
        let hidden = &self.hidden[usize::from(wrecked)];
        let at = |p: &Piece, marks: &[bool]| marks.get(usize::from(p.at)).copied().unwrap_or(false);
        let (mut rest, mut flown, mut skinned) = (0, 0, 0);
        for p in &self.pieces {
            if at(p, flying) {
                flown += 1;
            } else if !at(p, hidden) {
                rest += 1;
            } else {
                continue;
            }
            skinned += usize::from(!p.bones.is_empty() || p.node.is_none());
        }
        (rest, flown, skinned)
    }

    /// Whether the model has wrecked parts to show.
    pub fn has_wreck(&self) -> bool {
        self.hidden[0] != self.hidden[1]
    }

    /// Whether any piece is skinned.
    pub fn is_skinned(&self) -> bool {
        self.pieces.iter().any(|p| !p.bones.is_empty())
    }

    /// Queues every piece at `world`, posed: rigid pieces follow their
    /// node's posed matrix in `nodes` (as
    /// [`Skeleton::model_matrices`](crate::Skeleton::model_matrices)
    /// returns) and skinned ones blend `skin` (as
    /// [`Skeleton::skin_matrices`](crate::Skeleton::skin_matrices)). Palettes
    /// are set on `backend`, so call this inside a frame.
    pub fn draw_posed(
        &self,
        backend: &mut dyn RenderBackend,
        queue: &mut DrawQueue,
        world: Mat4,
        nodes: &[Mat4],
        skin: &[Mat4],
    ) -> Result<(), BackendError> {
        self.draw_posed_as(backend, queue, world, nodes, skin, None)
    }

    /// As [`draw_posed`](Self::draw_posed), in look `look` (per node,
    /// hidden: a person's own pick of heads and kit, [`Looks::pick`]) in
    /// place of the model's own when given.
    pub fn draw_posed_as(
        &self,
        backend: &mut dyn RenderBackend,
        queue: &mut DrawQueue,
        world: Mat4,
        nodes: &[Mat4],
        skin: &[Mat4],
        look: Option<&[bool]>,
    ) -> Result<(), BackendError> {
        self.draw_posed_face(backend, queue, world, nodes, skin, look, None)
    }

    /// Whether any piece has blend shapes.
    pub fn has_blend_shapes(&self) -> bool {
        self.pieces.iter().any(|p| p.morph.is_some())
    }

    /// Brings `face`, one person's own copies of the pieces with blend
    /// shapes, up to `weights` (shape name hash, weight). With every
    /// weight at 0 and no copies yet nothing is made; copies are
    /// re-blended only when a weight has moved. True if `face` is to be
    /// drawn from ([`draw_posed_face`](Self::draw_posed_face)).
    pub fn blend_face(
        &self,
        backend: &mut dyn RenderBackend,
        face: &mut MorphedFace,
        weights: &[(u32, f32)],
    ) -> Result<bool, BackendError> {
        face.fit(backend, self.hash)?;
        let moved = self
            .pieces
            .iter()
            .filter_map(|p| p.morph.as_ref())
            .any(|m| m.morph.moved_by(weights));
        if face.buffers.is_empty() && !moved {
            return Ok(false);
        }
        let same = face.last.len() == weights.len()
            && face
                .last
                .iter()
                .zip(weights)
                .all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < MORPH_STEP);
        if same && !face.buffers.is_empty() {
            return Ok(true);
        }
        for (k, piece) in self.pieces.iter().enumerate() {
            let Some(m) = &piece.morph else { continue };
            let mut bytes = (*m.vertices).clone();
            m.morph.apply(&mut bytes, weights);
            match face.buffers.iter().find(|b| b.0 == k) {
                Some(&(_, buffer)) => backend.write_vertex_buffer(buffer, 0, &bytes)?,
                None => {
                    let buffer = backend.create_vertex_buffer(&m.desc, Some(&bytes))?;
                    face.buffers.push((k, buffer));
                }
            }
        }
        face.last = weights.to_vec();
        Ok(true)
    }

    /// As [`draw_posed_as`](Self::draw_posed_as), the pieces with blend
    /// shapes drawn from `face`'s copies where it has them.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_posed_face(
        &self,
        backend: &mut dyn RenderBackend,
        queue: &mut DrawQueue,
        world: Mat4,
        nodes: &[Mat4],
        skin: &[Mat4],
        look: Option<&[bool]>,
        face: Option<&MorphedFace>,
    ) -> Result<(), BackendError> {
        let mut palette = Vec::new();
        let lit = self.lamp_look(look);
        let look = lit.as_deref().or(look);
        let (lo, hi) = self.bounds;
        queue.one_model(Some(world.transform_point3((lo + hi) * 0.5)));
        for piece in self.shown_as(self.wrecked, look) {
            let handle = if piece.bones.is_empty() {
                if let Some(&m) = piece.node.and_then(|n| nodes.get(usize::from(n))) {
                    self.push_at(queue, piece, world * m, None);
                    continue;
                }
                None
            } else {
                palette.clear();
                palette.extend(
                    piece
                        .bones
                        .iter()
                        .map(|&n| skin.get(usize::from(n)).copied().unwrap_or(Mat4::IDENTITY)),
                );
                Some(backend.set_skin(&palette)?)
            };
            // Their own copy of a piece with blend shapes, if they have
            // one.
            let own = face.filter(|_| piece.morph.is_some()).and_then(|f| {
                let k = self.pieces.iter().position(|p| std::ptr::eq(p, piece))?;
                f.buffers.iter().find(|b| b.0 == k).map(|b| b.1)
            });
            match own {
                Some(buffer) => {
                    self.push_ranges_from(queue, piece, buffer, world * piece.local, handle, |_| {
                        true
                    })
                }
                None => self.push(queue, piece, world, handle),
            }
        }
        queue.one_model(None);
        Ok(())
    }

    /// The pieces drawn as the model stands, intact or wrecked.
    fn shown(&self, wrecked: bool) -> impl Iterator<Item = &Piece> {
        self.shown_as(wrecked, None)
    }

    /// The look to draw in with the lit lamps' nodes shown
    /// ([`Self::lamps`]): the given one, else the parts' or the intact
    /// one, with those nodes unhidden but the broken ones'. `None` when no lamp is lit (or the
    /// model is wrecked), leaving the look as it was.
    fn lamp_look(&self, look: Option<&[bool]>) -> Option<Vec<bool>> {
        let on = self.lamps.on();
        if self.wrecked || !on.iter().any(|&l| l) {
            return None;
        }
        let base = look
            .or(self.parts_hidden.as_deref())
            .unwrap_or(&self.hidden[0]);
        let mut mask = base.to_vec();
        for (lit, nodes) in on.iter().zip(&self.lamp_nodes) {
            if *lit {
                for n in nodes.iter().filter(|n| !self.broken_lamps.contains(n)) {
                    if let Some(h) = mask.get_mut(usize::from(*n)) {
                        *h = false;
                    }
                }
            }
        }
        Some(mask)
    }

    /// The nodes its lamps hang on, of every kind.
    pub fn lamps_on(&self) -> impl Iterator<Item = u16> + '_ {
        self.lamp_nodes.iter().flatten().copied()
    }

    /// Per node, whether it is hidden as the model stands now: its parts'
    /// states when they have changed anything, else intact or wrecked.
    pub fn hidden_now(&self) -> Vec<bool> {
        self.parts_hidden
            .as_deref()
            .filter(|_| !self.wrecked)
            .unwrap_or(&self.hidden[usize::from(self.wrecked)])
            .to_vec()
    }

    /// As [`shown`](Self::shown), in look `look` (per node, hidden) when
    /// given and not wrecked.
    fn shown_as<'s>(
        &'s self,
        wrecked: bool,
        look: Option<&'s [bool]>,
    ) -> impl Iterator<Item = &'s Piece> {
        let parts = look.or(self.parts_hidden.as_deref()).filter(|_| !wrecked);
        let hidden = parts.unwrap_or(&self.hidden[usize::from(wrecked)]);
        let forced = if parts.is_some() {
            &self.forced[..]
        } else {
            &[]
        };
        let at = |h: &[bool], p: &Piece| h.get(usize::from(p.at)).copied().unwrap_or(false);
        self.pieces
            .iter()
            .filter(move |p| !at(hidden, p) && !at(forced, p))
    }

    fn push(&self, queue: &mut DrawQueue, piece: &Piece, world: Mat4, skin: Option<SkinHandle>) {
        self.push_at(queue, piece, world * piece.local, skin);
    }

    /// Queues `piece` with geometry-to-world `transform`.
    fn push_at(
        &self,
        queue: &mut DrawQueue,
        piece: &Piece,
        transform: Mat4,
        skin: Option<SkinHandle>,
    ) {
        self.push_ranges(queue, piece, transform, skin, |_| true);
    }

    /// Queues the ranges of `piece` that `keep` picks (by index).
    fn push_ranges(
        &self,
        queue: &mut DrawQueue,
        piece: &Piece,
        transform: Mat4,
        skin: Option<SkinHandle>,
        keep: impl Fn(usize) -> bool,
    ) {
        self.push_ranges_from(queue, piece, piece.vertex_buffer, transform, skin, keep);
    }

    /// As [`push_ranges`](Self::push_ranges), drawing from
    /// `vertex_buffer` in place of the piece's own.
    fn push_ranges_from(
        &self,
        queue: &mut DrawQueue,
        piece: &Piece,
        vertex_buffer: VertexBufferHandle,
        transform: Mat4,
        skin: Option<SkinHandle>,
        keep: impl Fn(usize) -> bool,
    ) {
        let origin = transform.transform_point3(piece.centre);
        for (k, &(first, count, material, translucent)) in piece.ranges.iter().enumerate() {
            if !keep(k) {
                continue;
            }
            // Part faded away, a solid is drawn over what is behind it, in
            // one with the rest of its model.
            let fading = !translucent && self.tint[3] < 1.0 && !self.display_blend;
            let model = queue.model_at().filter(|_| fading);
            queue.push(Primitive {
                call: DrawCall {
                    material,
                    topology: piece.topology,
                    vertex_buffer,
                    geometry: Geometry::Indexed {
                        buffer: piece.index_buffer,
                        first,
                        count,
                        base_vertex: 0,
                    },
                    world: transform,
                    skin,
                    instances: None,
                    uv_offset: match piece.track.get(k) {
                        Some(&[u, v]) if self.tracks => [
                            (self.track_travel * u).fract(),
                            (self.track_travel * v).fract(),
                        ],
                        _ => [0.0; 2],
                    },
                    tint: self.tint,
                    beams_lit: self.beams_lit,
                    moved: false,
                    surface: m2_render::SurfaceOverride {
                        display_blend: self.display_blend,
                        ..self
                            .surfaces
                            .borrow()
                            .iter()
                            .find(|(m, _)| *m == material)
                            .map_or(m2_render::SurfaceOverride::NONE, |s| s.1)
                    },
                },
                layer: Layer::WORLD,
                translucent: translucent || fading,
                sort_origin: model.unwrap_or(origin),
                user: 0,
            });
        }
    }

    /// What each of its records' materials draws with, in the order of
    /// [`CpuModel::materials`].
    pub fn material_descs(&self, materials: &MaterialCache) -> Vec<Option<MaterialDesc>> {
        let ids = self.material_ids.iter();
        ids.map(|&id| materials.desc(id).copied()).collect()
    }

    /// Draws its materials named in `by_name` (material name hash) with
    /// those constants put in place of their own until set again (empty:
    /// as they are): an instance's material animation, set before drawing
    /// it ([`crate::material_anim::surface`]).
    pub fn set_surfaces(&self, by_name: &[(u32, crate::material_anim::Constants)]) {
        let mut s = self.surfaces.borrow_mut();
        s.clear();
        for (name, over) in by_name {
            for (k, n) in self.material_names.iter().enumerate() {
                if n == name
                    && let (Some(&id), Some(base)) =
                        (self.material_ids.get(k), self.material_constants.get(k))
                {
                    s.push((id, crate::material_anim::surface(base, over)));
                }
            }
        }
    }

    /// Frees the model's buffers. Textures stay in the [`MaterialCache`].
    pub fn destroy(self, backend: &mut dyn RenderBackend) -> Result<(), BackendError> {
        for p in self.pieces {
            backend.destroy_vertex_buffer(p.vertex_buffer)?;
            backend.destroy_index_buffer(p.index_buffer)?;
        }
        Ok(())
    }

    /// Frees the model's buffers and gives back its holds on its
    /// materials ([`MaterialCache::release`]), so materials and textures
    /// no other model uses are freed too. Returns the textures freed.
    pub fn release(
        self,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
    ) -> Result<Vec<u32>, BackendError> {
        let ids = self.material_ids.clone();
        if let Some((level, textures)) = &self.texture_level {
            materials.drop_levels(textures, *level);
        }
        self.destroy(backend)?;
        let mut freed = Vec::new();
        for id in ids {
            freed.extend(materials.release(backend, id)?);
        }
        Ok(freed)
    }

    /// Gives back its buffers and its holds on its materials, as
    /// [`release`](Self::release) does, but keeps the model: its bounds,
    /// nodes, parts and state (wrecked, parts hidden, lamps, tracks) stay,
    /// and it draws nothing until [`reload`](Self::reload). The 360 lets go
    /// of a sleeping object's model request the same way
    /// (`ObjModel_ReleaseTree` 0x8226D968, from the frame update 0x8221E340
    /// when its quality band drops to 0), and a model resource no request
    /// holds is freed with its parts' textures (`ResMgr_Release`
    /// 0x82846D48). Returns the textures freed; does nothing when already
    /// unloaded.
    pub fn unload(
        &mut self,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
    ) -> Result<Vec<u32>, BackendError> {
        if self.unloaded {
            return Ok(Vec::new());
        }
        self.unloaded = true;
        if let Some((level, textures)) = self.texture_level.take() {
            materials.drop_levels(&textures, level);
        }
        for p in std::mem::take(&mut self.pieces) {
            backend.destroy_vertex_buffer(p.vertex_buffer)?;
            backend.destroy_index_buffer(p.index_buffer)?;
        }
        let mut freed = Vec::new();
        for id in std::mem::take(&mut self.material_ids) {
            freed.extend(materials.release(backend, id)?);
        }
        self.surfaces.borrow_mut().clear();
        Ok(freed)
    }

    /// Uploads `cpu` (the same model, decoded again, its textures already
    /// in `materials`) into an [`unload`](Self::unload)ed model, keeping
    /// its state. False, and nothing done, when it isn't unloaded or `cpu`
    /// is another model.
    pub fn reload(
        &mut self,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        cpu: &CpuModel,
    ) -> Result<bool, BackendError> {
        if !self.unloaded || cpu.hash != self.hash {
            return Ok(false);
        }
        let fresh = Self::upload(backend, materials, cpu)?;
        self.pieces = fresh.pieces;
        self.material_ids = fresh.material_ids;
        self.material_names = fresh.material_names;
        self.material_constants = fresh.material_constants;
        self.lods = fresh.lods;
        self.left_out = fresh.left_out;
        self.unloaded = false;
        Ok(true)
    }

    /// Replaces its geometry with `cpu`, the same model read at another
    /// quality level (its textures already in `materials`), keeping its
    /// state. The new geometry takes its holds on its materials before the
    /// old one lets go of its own, so a texture both use is never freed
    /// between: as the 360's resource manager adds the new level's
    /// reference before it drops the old one (`ResReq_SetLevel`
    /// 0x82847968). False, and nothing done, when it is unloaded or `cpu`
    /// is another model.
    pub fn swap(
        &mut self,
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        cpu: &CpuModel,
    ) -> Result<bool, BackendError> {
        if self.unloaded || cpu.hash != self.hash {
            return Ok(false);
        }
        let fresh = Self::upload(backend, materials, cpu)?;
        let old_pieces = std::mem::replace(&mut self.pieces, fresh.pieces);
        let old_ids = std::mem::replace(&mut self.material_ids, fresh.material_ids);
        self.material_names = fresh.material_names;
        self.material_constants = fresh.material_constants;
        self.lods = fresh.lods;
        self.left_out = fresh.left_out;
        for p in old_pieces {
            backend.destroy_vertex_buffer(p.vertex_buffer)?;
            backend.destroy_index_buffer(p.index_buffer)?;
        }
        for id in old_ids {
            materials.release(backend, id)?;
        }
        self.surfaces.borrow_mut().clear();
        Ok(true)
    }

    /// Holds the textures its materials draw with at quality `level` (the
    /// level it was read at, [`MaterialCache::load_model_textures_at`]),
    /// then gives back the hold it had, so a texture it keeps is never let
    /// down to a coarser level between: as `ResReq_SetLevel` 0x82847968
    /// adds the new level's reference before dropping the old. Call after
    /// each upload, [`swap`](Self::swap) or [`reload`](Self::reload); the
    /// textures are read again by [`MaterialCache::relevel_textures`].
    pub fn hold_texture_level(&mut self, materials: &mut MaterialCache, level: u8) {
        let mut textures: Vec<u32> = (self.material_ids.iter())
            .flat_map(|&id| materials.material_textures_held(id).iter().copied())
            .collect();
        textures.sort_unstable();
        textures.dedup();
        materials.hold_levels(&textures, level);
        if let Some((old, before)) = self.texture_level.replace((level, textures)) {
            materials.drop_levels(&before, old);
        }
    }

    /// The level it holds its textures at, if any.
    pub fn texture_level(&self) -> Option<u8> {
        self.texture_level.as_ref().map(|t| t.0)
    }

    /// Whether its buffers are given back ([`unload`](Self::unload)).
    pub fn is_unloaded(&self) -> bool {
        self.unloaded
    }

    /// The materials it draws with, one per material of its source.
    pub fn material_ids(&self) -> &[MaterialId] {
        &self.material_ids
    }

    pub fn draw_count(&self) -> usize {
        self.pieces.iter().map(|p| p.ranges.len()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_render::NullBackend;

    /// A sleeping vehicle's model gives back every buffer and material
    /// hold, keeps its state, draws nothing, and comes back whole.
    #[test]
    fn an_unloaded_model_frees_its_buffers_and_reloads_with_its_state() {
        let mut backend = NullBackend::new();
        let mut cache = MaterialCache::new();
        let cpu = crate::osprey::model();
        let mut m = GpuModel::upload(&mut backend, &mut cache, &cpu).unwrap();
        let pieces = m.pieces.len();
        assert!(pieces > 0);
        let draws = m.draw_count();
        assert_eq!(backend.live_buffers().vertex, pieces);
        m.wrecked = true;
        m.parts_hidden = Some(vec![true]);
        m.unload(&mut backend, &mut cache).unwrap();
        assert!(m.is_unloaded());
        assert_eq!(backend.live_buffers().vertex, 0);
        assert_eq!(backend.live_buffers().index, 0);
        assert_eq!(m.draw_count(), 0);
        assert!(m.material_ids().is_empty());
        // Twice is once.
        assert!(m.unload(&mut backend, &mut cache).unwrap().is_empty());
        let mut queue = DrawQueue::new();
        m.draw(&mut queue, Mat4::IDENTITY);
        assert_eq!(queue.len(), 0);
        // Another model's data is refused.
        let mut other = cpu.clone();
        other.hash ^= 1;
        assert!(!m.reload(&mut backend, &mut cache, &other).unwrap());
        assert!(m.reload(&mut backend, &mut cache, &cpu).unwrap());
        assert!(!m.is_unloaded());
        assert_eq!(backend.live_buffers().vertex, pieces);
        assert_eq!(m.draw_count(), draws);
        assert_eq!(m.material_ids().len(), cpu.materials.len());
        assert!(m.wrecked);
        assert_eq!(m.parts_hidden, Some(vec![true]));
        // Loaded already: a second reload does nothing.
        assert!(!m.reload(&mut backend, &mut cache, &cpu).unwrap());
        assert_eq!(backend.live_buffers().vertex, pieces);
    }

    /// Braking lights the brake lamps that are whole: a broken one stays
    /// hidden beside them.
    #[test]
    fn a_broken_lamp_stays_dark_while_braking() {
        let mut backend = NullBackend::new();
        let mut cache = MaterialCache::new();
        let mut cpu = crate::osprey::model();
        cpu.hidden = [vec![false, true, true, true], vec![false; 4]];
        cpu.lamp_nodes = [vec![1, 2], vec![3], Vec::new()];
        let mut m = GpuModel::upload(&mut backend, &mut cache, &cpu).unwrap();
        assert_eq!(m.lamps_on().collect::<Vec<_>>(), [1, 2, 3]);
        m.lamps.brake = true;
        assert_eq!(m.lamp_look(None), Some(vec![false, false, false, true]));
        m.broken_lamps = vec![1];
        assert_eq!(m.lamp_look(None), Some(vec![false, true, false, true]));
        m.broken_lamps = vec![1, 2];
        assert_eq!(m.lamp_look(None), Some(vec![false, true, true, true]));
    }

    /// A model read again at another level swaps in place: same buffer
    /// count, its state kept, the old buffers freed, its materials held
    /// once; refused while unloaded or for another model.
    #[test]
    fn a_loaded_model_swaps_its_geometry_keeping_its_state() {
        let mut backend = NullBackend::new();
        let mut cache = MaterialCache::new();
        let cpu = crate::osprey::model();
        let mut m = GpuModel::upload(&mut backend, &mut cache, &cpu).unwrap();
        let pieces = m.pieces.len();
        m.wrecked = true;
        let mut other = cpu.clone();
        other.hash ^= 1;
        assert!(!m.swap(&mut backend, &mut cache, &other).unwrap());
        assert!(m.swap(&mut backend, &mut cache, &cpu).unwrap());
        assert_eq!(backend.live_buffers().vertex, pieces);
        assert_eq!(backend.live_buffers().index, pieces);
        assert_eq!(m.material_ids().len(), cpu.materials.len());
        assert!(m.wrecked);
        // Unloading after a swap gives every buffer back.
        m.unload(&mut backend, &mut cache).unwrap();
        assert_eq!(backend.live_buffers().vertex, 0);
        assert!(!m.swap(&mut backend, &mut cache, &cpu).unwrap());
    }

    use super::complete_mips_tests::texture as mips_of;

    fn small_texture(side: u32) -> DecodedTexture {
        mips_of(side, side, 1)
    }

    /// Part faded away, its solid pieces are drawn over the world with what
    /// is seen through, unless it blends on display values as a marker
    /// does; whole, before it.
    #[test]
    fn a_fading_models_solid_pieces_are_drawn_over_the_world() {
        let mut backend = m2_render::RecordingBackend::new();
        let mut cache = MaterialCache::new();
        let cpu = crate::osprey::model();
        let mut m = GpuModel::upload(&mut backend, &mut cache, &cpu).unwrap();
        m.pieces.retain(|p| p.ranges.iter().all(|r| !r.3));
        m.pieces.truncate(1);
        assert_eq!(m.pieces.len(), 1, "a solid piece");
        // The nearer of the two is drawn first of solids, last of what is
        // seen through.
        let view = m2_render::View::perspective(Vec3::ZERO, Vec3::NEG_Z, 1.0, 1.0, 0.1, 100.0);
        let mut first = |m: &GpuModel| {
            let mut queue = DrawQueue::new();
            for z in [-20.0, -80.0] {
                m.draw(&mut queue, Mat4::from_translation(Vec3::Z * z));
            }
            backend.take_commands();
            backend.begin_frame(&view).unwrap();
            queue.flush(&view, &mut backend).unwrap();
            backend.end_frame().unwrap();
            let order: Vec<f32> = backend.draws().map(|d| d.world.w_axis.z).collect();
            order[0]
        };
        let whole = first(&m);
        m.tint[3] = 0.5;
        assert_ne!(first(&m), whole, "farthest first");
        m.display_blend = true;
        assert_eq!(first(&m), whole, "a marker");
    }

    /// The solid pieces of a model part faded away take one place among
    /// what is seen through, its middle, wherever each of them is, so that
    /// none of another model's comes between them.
    #[test]
    fn a_fading_models_solid_pieces_are_drawn_together() {
        let mut backend = m2_render::RecordingBackend::new();
        let mut cache = MaterialCache::new();
        let cpu = crate::osprey::model();
        let mut m = GpuModel::upload(&mut backend, &mut cache, &cpu).unwrap();
        m.pieces.retain(|p| p.ranges.iter().all(|r| !r.3));
        assert!(m.pieces.len() > 1, "several solid pieces");
        m.tint[3] = 0.5;
        let view = m2_render::View::perspective(Vec3::ZERO, Vec3::NEG_Z, 1.0, 1.0, 0.1, 100.0);
        let mut queue = DrawQueue::new();
        // Two all but at one place, so that their pieces would mix.
        for z in [-40.0, -40.1] {
            let at = Mat4::from_translation(Vec3::Z * z);
            m.draw_posed(&mut backend, &mut queue, at, &[], &[])
                .unwrap();
        }
        assert_eq!(queue.model_at(), None, "said no longer");
        backend.take_commands();
        backend.begin_frame(&view).unwrap();
        queue.flush(&view, &mut backend).unwrap();
        backend.end_frame().unwrap();
        // Which of the two each draw is of: nothing but its place tells.
        let of: Vec<bool> = (backend.draws())
            .map(|d| {
                m.pieces
                    .iter()
                    .any(|p| d.world == Mat4::from_translation(Vec3::Z * -40.0) * p.local)
            })
            .collect();
        let changes = of.windows(2).filter(|w| w[0] != w[1]).count();
        assert_eq!((of[0], changes), (false, 1), "the farther, then the nearer");
    }

    /// A far model brought a sign's specular and normal maps in as solid
    /// colours. As it comes close they are read again: its material draws
    /// with the real ones, the normal map's x now found in alpha, and goes
    /// back to the solid ones as it goes off.
    #[test]
    fn a_solid_map_gives_way_to_its_own_pixels() {
        let mut backend = NullBackend::new();
        let mut cache = MaterialCache::new();
        let solid = |colour: [u8; 4]| DecodedTexture {
            finest: (16, 16),
            solid: true,
            linear: true,
            mips: vec![colour.repeat(16)],
            ..small_texture(4)
        };
        let flat = solid([128, 128, 255, 128]);
        (cache.add_texture_at(&mut backend, 11, Some(&solid([0; 4])), 3)).unwrap();
        (cache.add_texture_at(&mut backend, 12, Some(&flat), 3)).unwrap();
        let mut m = material(1, 10);
        m.textures = vec![10, 11, 12];
        m.technique = m2_assets::hash::name_hash("PgDiffSpecNormFP");
        cache
            .add_texture(&mut backend, 10, Some(&small_texture(4)))
            .unwrap();
        let id = cache.material(&mut backend, &m).unwrap();
        // Not a missing map, which shines whole.
        let map = |b: &NullBackend| b.material(id).specular.unwrap().map.unwrap();
        let normal = |b: &NullBackend| b.material(id).normal_map.unwrap();
        assert_eq!(map(&backend), cache.uploaded(11).unwrap().handle);
        assert!(!normal(&backend).alpha_x);

        // Red constant, alpha varying: x is in alpha.
        let own = |_| DecodedTexture {
            linear: true,
            mips: vec![(0..=255u8).flat_map(|i| [255, 128, 128, i]).collect()],
            ..small_texture(16)
        };
        cache.hold_levels(&[11, 12], 0);
        let mut asked = cache.relevel_with(&mut backend, own);
        asked.sort_unstable();
        assert_eq!(asked, [(11, 0), (12, 0)]);
        for t in [11, 12] {
            let up = cache.uploaded(t).unwrap();
            assert!(!up.solid);
            assert_eq!(up.size, (16, 16));
        }
        assert_eq!(map(&backend), cache.uploaded(11).unwrap().handle);
        assert_eq!(normal(&backend).texture, cache.uploaded(12).unwrap().handle);
        assert!(normal(&backend).alpha_x);

        cache.hold_levels(&[12], 3);
        cache.drop_levels(&[12], 0);
        let asked = cache.relevel_with(&mut backend, |_| flat.clone());
        assert_eq!(asked, [(12, 3)]);
        assert!(cache.uploaded(12).unwrap().solid);
        assert_eq!(normal(&backend).texture, cache.uploaded(12).unwrap().handle);
        assert!(!normal(&backend).alpha_x);
    }

    /// A texture is held at the finest level its models ask for; a new
    /// hold comes before the old one goes, so it never drops coarser
    /// between; one something reads whole stays whole; a texture read
    /// again is put in place in every material drawing with it.
    #[test]
    fn a_texture_is_held_at_its_models_finest_level() {
        let mut backend = NullBackend::new();
        let mut cache = MaterialCache::new();
        let t = DecodedTexture {
            width: 4,
            height: 4,
            finest: (4, 4),
            mips: vec![vec![0; 64]],
            alpha: false,
            linear: false,
            lod_bias: 0.0,
            flags: 0,
            solid: false,
        };
        cache.add_texture_at(&mut backend, 7, Some(&t), 3).unwrap();
        assert_eq!(cache.texture_level(7), Some(3));
        assert_eq!(cache.wanted_level(7), None);
        // A far model at 3, a nearer one at 1: wanted 1.
        cache.hold_levels(&[7], 3);
        cache.hold_levels(&[7], 1);
        assert_eq!(cache.wanted_level(7), Some(1));
        // The near one swaps to 2: held at 2 before 1 goes.
        cache.hold_levels(&[7], 2);
        assert_eq!(cache.wanted_level(7), Some(1));
        cache.drop_levels(&[7], 1);
        assert_eq!(cache.wanted_level(7), Some(2));
        cache.drop_levels(&[7], 2);
        cache.drop_levels(&[7], 3);
        assert_eq!(cache.wanted_level(7), None);
        // Read whole by something else: whole.
        cache.add_texture(&mut backend, 8, Some(&t)).unwrap();
        cache.hold_levels(&[8], 3);
        assert_eq!(cache.wanted_level(8), Some(0));
        assert_eq!(cache.texture_level(8), Some(0));

        // Put in place in its materials.
        let old = cache.uploaded(7).unwrap().handle;
        let id = cache
            .define(
                &mut backend,
                &MaterialDesc {
                    texture: Some(old),
                    normal_map: Some(m2_render::NormalMap {
                        texture: old,
                        alpha_x: false,
                    }),
                    ..MaterialDesc::default()
                },
            )
            .unwrap();
        let (new, _) = upload_texture(&mut backend, &t).unwrap();
        cache
            .replace_texture(&mut backend, old, new, false)
            .unwrap();
        let desc = cache.defined.iter().find(|d| d.0 == id).unwrap().1;
        assert_eq!(desc.texture, Some(new));
        assert_eq!(desc.normal_map.map(|n| n.texture), Some(new));

        // Read on a thread and put in place by a later call; one whose
        // holders changed meanwhile is left.
        assert!(cache.ask_for(7).is_none());
        cache.hold_levels(&[7], 1);
        assert_eq!(cache.ask_for(7).map(|a| a.level), Some(1));
        cache.put_level(&mut backend, 7, 1, &t).unwrap();
        assert_eq!(cache.texture_level(7), Some(1));
        assert!(cache.ask_for(7).is_none());
    }

    // A part's DestroyMsg handler in its intact state sends it on: the
    // fortress's part told its object script's OnStateChange.
    #[test]
    fn a_part_message_names_its_node_and_new_state() {
        use m2_assets::model::{DESTROY_MSG, PartMachine, PartStates, StateActs};
        let machine = PartMachine {
            node: Some(1),
            states: vec![(0x0ace_072a, vec![]), (0x6946_83eb, vec![(2, true)])],
            // As the island fortress's whole: no start out of InitState.
            starts: [None, Some(0x7687_df41)],
            acts: vec![
                StateActs {
                    on: vec![(DESTROY_MSG, 0x6946_83eb), (0xc650_7ee1, 0)],
                    ..Default::default()
                },
                StateActs::default(),
            ],
        };
        let nodes = vec![
            m2_assets::model::Node::default(),
            m2_assets::model::Node {
                name_hash: 0xcf37_044a,
                ..Default::default()
            },
        ];
        let parts = ModelParts {
            states: PartStates {
                machines: vec![machine],
                ..Default::default()
            },
            nodes,
            shows: vec![vec![]],
            boxes: vec![None],
            meshes: Vec::new(),
            bodies: Vec::new(),
        };
        assert_eq!(
            parts.on_message(0, DESTROY_MSG),
            Some((0xcf37_044a, 0x6946_83eb))
        );
        // A handler that drops it, none, or no such part.
        assert_eq!(parts.on_message(0, 0xc650_7ee1), None);
        assert_eq!(parts.on_message(0, 0x1234), None);
        assert_eq!(parts.on_message(1, DESTROY_MSG), None);
        // What part 0 hides: node 1 and a locator under it.
        let mut parts = parts;
        parts.shows = vec![vec![1]];
        parts.nodes.push(m2_assets::model::Node {
            name_hash: 0x26c4_7dc0,
            parent: Some(1),
            ..Default::default()
        });
        assert_eq!(parts.hidden_by(0), [0xcf37_044a, 0x26c4_7dc0]);
        assert!(parts.hidden_by(1).is_empty());
    }

    // `_pmcoutpost_gate`'s leaves: their shapes are on the nodes their own
    // parts are of, under a node the whole gate's part shows. One broken
    // left its collision standing (#1542).
    #[test]
    fn a_gates_leaf_takes_its_own_collision_with_it() {
        let leaf = |x: f32| -> PartMesh {
            let v = vec![
                Vec3::new(x, 0.0, 0.0),
                Vec3::new(x + 5.0, 0.0, 0.0),
                Vec3::new(x, 4.0, 0.0),
            ];
            (None, v, vec![[0, 1, 2]], true)
        };
        // Part 0 the gate (node 1), parts 1 and 2 its leaves under it.
        let mut parts = ModelParts::by_hand(&[0x10, 0x11, 0x12], &[], Vec::new());
        parts.nodes[2].parent = Some(1);
        parts.nodes[3].parent = Some(1);
        parts.shows = vec![vec![1, 2, 3], vec![], vec![]];
        for (node, x) in [(2, -5.0), (3, 0.0)] {
            let (_, v, t, way) = leaf(x);
            parts.meshes.push((parts.part_holding(node), v, t, way));
        }
        assert_eq!(parts.meshes[0].0, Some(1));
        assert_eq!(parts.meshes[1].0, Some(2));
        let wide = |wrecked: [bool; 3]| {
            parts
                .collision(&wrecked)
                .map(|c| c.bounds())
                .map(|(lo, hi)| (lo.x.round(), hi.x.round()))
        };
        assert_eq!(wide([false; 3]), Some((-5.0, 5.0)));
        assert_eq!(wide([false, true, false]), Some((0.0, 5.0)));
        // The whole gate gone takes both.
        assert_eq!(wide([true, false, false]), None);
        let left = Vec3::new(-4.0, 1.0, 0.0);
        assert_eq!(parts.part_at(left, |_| false), Some(Some(1)));
        assert_eq!(parts.part_at(left, |k| k == 0), None);
    }

    /// An Allied or Chinese guard tower's two small parts: each has a
    /// shape on a node of its own, but their one body is on a node of the
    /// tower's above them both. A round goes by the shape's node, so it
    /// strikes the small part; a vehicle goes by the body, the tower's.
    /// And a small part gone takes its shape with it.
    #[test]
    fn a_shape_is_its_own_nodes_part_and_its_bodys_for_a_crash() {
        const TOWER: usize = 0;
        const SMALL: usize = 1;
        const OTHER: usize = 2;
        // Nodes: 1 the tower's part, 2 and 3 the small parts', 4 what the
        // tower shows, 5 the body's under it, 6 and 7 what they show.
        let mut parts = ModelParts::by_hand(&[0x10, 0x11, 0x12], &[], Vec::new());
        for parent in [1, 4, 2, 3] {
            parts.nodes.push(m2_assets::model::Node {
                parent: Some(parent),
                ..Default::default()
            });
        }
        parts.nodes[2].parent = Some(5);
        parts.nodes[3].parent = Some(5);
        parts.shows = vec![vec![4, 5], vec![6], vec![7]];
        let plate = |nodes, x: f32, top: f32| {
            let v = vec![
                Vec3::new(x, 0.0, 0.0),
                Vec3::new(x + 1.0, 0.0, 0.0),
                Vec3::new(x, top, 0.0),
            ];
            (nodes, v, vec![[0, 1, 2]], true)
        };
        parts.stand_on(vec![
            plate([4, 4], 0.0, 20.0),
            plate([6, 5], 10.0, 2.0),
            plate([7, 5], 14.0, 2.0),
        ]);
        let up = |_| false;
        for (x, part) in [(0.2, TOWER), (10.2, SMALL), (14.2, OTHER)] {
            let at = Vec3::new(x, 0.2, 0.0);
            assert_eq!(parts.part_at(at, up), Some(Some(part)), "{x}");
            assert_eq!(parts.body_at(at, up), Some(Some(TOWER)), "{x}");
        }
        // What a blast's reach and a vehicle's box are held against.
        let span = |b: Option<(Vec3, Vec3)>| b.map(|(lo, hi)| (lo.x, hi.x));
        assert_eq!(span(parts.shapes_box(Some(SMALL))), Some((10.0, 11.0)));
        assert_eq!(span(parts.shapes_box(Some(TOWER))), Some((0.0, 1.0)));
        assert_eq!(span(parts.body_box(TOWER)), Some((0.0, 15.0)));
        assert_eq!(parts.body_box(SMALL), None);
        // With one down its shape is gone, the tower and the other stand.
        let left = parts.collision(&[false, false, true]).expect("the rest");
        assert_eq!(left.bounds().1.x, 11.0);
        assert!(parts.collision(&[true, false, false]).is_none());
    }

    // Two slices of a building, each its own part: the states they are
    // in say what shows (0x821C7648 rebuilds the shown nodes from them),
    // and a slice whose own nodes are all hidden is down.
    #[test]
    fn what_shows_follows_the_states_the_parts_are_in() {
        use m2_assets::model::{PartMachine, PartStates, STATE_INTACT, STATE_WRECKED};
        // Nodes: 0 root, 1 and 2 the slices intact, 3 and 4 their rubble.
        let slice = |node: u16, rubble: u16| PartMachine {
            node: Some(node),
            states: vec![
                (STATE_INTACT, vec![(node, true), (rubble, false)]),
                (STATE_WRECKED, vec![(node, false), (rubble, true)]),
            ],
            starts: [None, None],
            acts: Vec::new(),
        };
        let nodes = (0..5u32)
            .map(|i| m2_assets::model::Node {
                name_hash: 0x100 + i,
                parent: (i > 0).then_some(0),
                ..Default::default()
            })
            .collect();
        let parts = ModelParts {
            states: PartStates {
                switchable: vec![1, 2, 3, 4],
                machines: vec![slice(1, 3), slice(2, 4)],
                ..Default::default()
            },
            nodes,
            shows: vec![vec![1], vec![2]],
            boxes: vec![None, None],
            meshes: Vec::new(),
            bodies: Vec::new(),
        };
        // Never sent anywhere: both intact.
        let intact = parts.hidden_in_states(|_| None);
        assert_eq!(intact, [false, false, false, true, true]);
        assert_eq!(parts.down_in(&intact), [false, false]);
        // The first destroyed: its slice hidden, its rubble shown.
        let one = parts.hidden_in_states(|k| (k == 0).then_some(STATE_WRECKED));
        assert_eq!(one, [false, true, false, false, true]);
        assert_eq!(parts.down_in(&one), [true, false]);
        // A state the part hasn't leaves it intact.
        assert_eq!(parts.hidden_in_states(|_| Some(0xdead)), intact);
        // What entering the wreck shows and hides, by name.
        assert_eq!(
            parts.entered(0x101, STATE_WRECKED),
            [(0x101, false), (0x103, true)]
        );
        assert!(parts.entered(0x109, STATE_WRECKED).is_empty());
    }

    #[test]
    fn a_phone_drops_top_mips_only_while_the_texture_stays_over_256() {
        assert_eq!(mips_dropped(1024, 1024, 0), 0);
        assert_eq!(mips_dropped(1024, 1024, 1), 1);
        assert_eq!(mips_dropped(1024, 512, 2), 2);
        // 512 to 256, and no further.
        assert_eq!(mips_dropped(512, 512, 3), 1);
        assert_eq!(mips_dropped(256, 256, 1), 0);
        assert_eq!(mips_dropped(64, 1024, 1), 1);
        // What is left is a whole chain of the smaller size.
        let full = TextureDesc {
            width: 1024,
            height: 512,
            format: TextureFormat::Rgba8Srgb,
        };
        let (w, h) = full.mip_size(1);
        let left = TextureDesc {
            width: w,
            height: h,
            ..full
        };
        assert_eq!((w, h), (512, 256));
        assert_eq!(left.full_chain_len(), full.full_chain_len() - 1);
    }

    fn material(name_hash: u32, texture: u32) -> Material {
        Material {
            name_hash,
            constants: Default::default(),
            flags: 0,
            textures: vec![texture],
            technique: 0,
            surface: 0,
        }
    }

    /// The 68 Valiant's lamp nodes (57, 58, 62, 63, 71, 72 of 75) by
    /// their hashes, sorted into brake, reversing and head lamps.
    #[test]
    fn lamp_nodes_are_found_by_their_hashes() {
        let mut nodes: Vec<m2_assets::model::Node> = (0..75)
            .map(|i| m2_assets::model::Node {
                name_hash: i,
                ..Default::default()
            })
            .collect();
        for (i, h) in [
            (57, 0xfa92_ee23),
            (58, 0x4119_f5a8),
            (62, 0xd871_b369),
            (63, 0x98b7_6a82),
            (71, 0x8bc2_1f85),
            (72, 0xfe1f_4ea3),
        ] {
            nodes[i].name_hash = h;
        }
        assert_eq!(
            lamp_nodes(&nodes),
            [vec![58, 63], vec![57, 62], vec![71, 72]]
        );
        assert_eq!(
            Lamps {
                brake: true,
                reverse: false,
                head: true
            }
            .on(),
            [true, false, true]
        );
    }

    /// Two vertices of 12 bytes with the position (four half floats)
    /// 2 bytes in, and two shapes: one lifts the first vertex 0.02, the
    /// other slides the second 0.01 along x.
    fn morph() -> (PieceMorph, Vec<u8>) {
        let m = PieceMorph {
            stride: 12,
            offset: 2,
            base: vec![[0.5, 1.0, 0.25], [0.0, 2.0, 0.0]],
            shapes: vec![
                (0xaaaa, vec![[0.0, 0.02, 0.0], [0.0; 3]]),
                (0xbbbb, vec![[0.0; 3], [0.01, 0.0, 0.0]]),
            ],
        };
        // Bytes around the positions that must stay as they are.
        let mut bytes = vec![0xEEu8; 24];
        m.apply(&mut bytes, &[]);
        (m, bytes)
    }

    fn position(bytes: &[u8], vertex: usize) -> [f32; 3] {
        let at = vertex * 12 + 2;
        [0, 2, 4].map(|i| {
            m2_assets::vertex::half_to_f32(u16::from_le_bytes([bytes[at + i], bytes[at + i + 1]]))
        })
    }

    #[test]
    fn blend_shapes_move_only_their_vertices_by_their_weight() {
        let (m, rest) = morph();
        assert_eq!(position(&rest, 0), [0.5, 1.0, 0.25]);
        assert_eq!(position(&rest, 1), [0.0, 2.0, 0.0]);
        assert!(!m.moved_by(&[]) && !m.moved_by(&[(0xaaaa, 0.0)]) && !m.moved_by(&[(0xcccc, 1.0)]));
        assert!(m.moved_by(&[(0xcccc, 1.0), (0xbbbb, 0.5)]));
        let mut bytes = rest.clone();
        m.apply(&mut bytes, &[(0xaaaa, 0.5), (0xbbbb, 1.0), (0xcccc, 1.0)]);
        let (a, b) = (position(&bytes, 0), position(&bytes, 1));
        assert!(
            (a[1] - 1.01).abs() < 1e-3 && a[0] == 0.5 && a[2] == 0.25,
            "{a:?}"
        );
        assert!((b[0] - 0.01).abs() < 1e-4 && b[1] == 2.0, "{b:?}");
        // Nothing but the three position halves of each vertex is
        // touched: the bytes before, the fourth half and the rest.
        for k in [0, 1] {
            let v = &bytes[k * 12..k * 12 + 12];
            assert_eq!(&v[..2], &[0xEE, 0xEE]);
            assert_eq!(&v[8..], &[0xEE; 4]);
        }
        // Back at no weight, the rest positions exactly.
        m.apply(&mut bytes, &[(0xaaaa, 0.0)]);
        assert_eq!(bytes, rest);
    }

    /// A face made for one model is freed before it is used for
    /// another (the hero's when the hero or outfit changes): the old
    /// model's piece copies would be drawn in the new one's pieces.
    #[test]
    fn a_face_of_another_model_is_freed_before_use() {
        let mut backend = NullBackend::new();
        let desc = VertexBufferDesc {
            layout: m2_render::VertexLayout::packed(&[(
                m2_render::VertexSemantic::Position,
                m2_render::VertexFormat::Float3,
            )])
            .unwrap(),
            vertex_count: 2,
            usage: m2_render::BufferUsage::Dynamic,
        };
        let mut face = MorphedFace::default();
        face.fit(&mut backend, 0x15d8_9832).unwrap();
        let b = backend.create_vertex_buffer(&desc, Some(&[0; 24])).unwrap();
        face.buffers.push((4, b));
        face.last = vec![(0xaaaa, 1.0)];
        // The same model again: kept.
        face.fit(&mut backend, 0x15d8_9832).unwrap();
        assert!(!face.is_empty());
        assert_eq!(backend.live_buffers().vertex, 1);
        // Another: its copies go, and it starts afresh for the new one.
        face.fit(&mut backend, 0x39f4_7e08).unwrap();
        assert!(face.is_empty() && face.last.is_empty());
        assert_eq!(face.model, 0x39f4_7e08);
        assert_eq!(backend.live_buffers().vertex, 0);
    }

    #[test]
    fn materials_get_fresh_ids_and_toggle_sides() {
        let mut backend = NullBackend::new();
        let mut cache = MaterialCache::new();
        let a = cache
            .define(&mut backend, &MaterialDesc::default())
            .unwrap();
        let b = cache
            .define(&mut backend, &MaterialDesc::default())
            .unwrap();
        assert_ne!(a, b);
        assert_ne!(a, MaterialId(0));
        cache.set_double_sided(&mut backend, true).unwrap();
        assert!(backend.material(b).double_sided);
        cache.set_double_sided(&mut backend, false).unwrap();
        assert!(!backend.material(b).double_sided);
    }

    /// The 360's colour and depth lists leave out a material of flag
    /// 0x0200, its shadow list takes one of 0x0080 (0x821C98D0,
    /// 0x821CA040, 0x821C9CD8): a tree's crown stand-in (0x0298) only
    /// casts, one that doesn't even cast is drawn nowhere, and its leaves
    /// (0x0418, 0x0098) are drawn.
    #[test]
    fn a_stand_in_that_only_casts_is_kept_out_of_the_colour_picture() {
        let mut backend = NullBackend::new();
        let mut cache = MaterialCache::new();
        let of = |flags: u16| Material {
            flags,
            ..material(u32::from(flags), 0)
        };
        let materials: Vec<Material> = [0x0298, 0x0288, 0x0280, 0x0200, 0x0800, 0x0418, 0x0098, 0]
            .into_iter()
            .map(of)
            .collect();
        let made: Vec<(bool, bool)> = (0..materials.len())
            .map(|m| {
                let id = cache.material(&mut backend, &materials[m]).unwrap();
                (
                    in_some_pass(&materials, m),
                    backend.material(id).shadow_only,
                )
            })
            .collect();
        let (casts, nowhere, drawn) = ((true, true), (false, false), (true, false));
        assert_eq!(
            made,
            [casts, casts, casts, nowhere, nowhere, drawn, drawn, drawn]
        );
    }

    #[test]
    fn partial_mip_chains_are_completed() {
        let mut backend = NullBackend::new();
        let t = DecodedTexture {
            width: 4,
            height: 4,
            finest: (4, 4),
            mips: vec![vec![255; 64]],
            alpha: true,
            linear: false,
            lod_bias: 0.0,
            flags: 0,
            solid: false,
        };
        let (handle, alpha) = upload_texture(&mut backend, &t).unwrap();
        assert!(alpha);
        assert_eq!(backend.texture_desc(handle).unwrap().width, 4);
        assert_eq!(backend.live_buffers().texture, 1);
    }

    /// A model material and its textures are freed once the last model
    /// holding them gives them back; a texture another material still
    /// holds stays, and a freed id is handed out again.
    #[test]
    fn released_materials_free_textures_no_material_holds() {
        let mut backend = NullBackend::new();
        let mut cache = MaterialCache::new();
        let t = DecodedTexture {
            width: 1,
            height: 1,
            finest: (1, 1),
            mips: vec![vec![1, 2, 3, 255]],
            alpha: false,
            linear: false,
            lod_bias: 0.0,
            flags: 0,
            solid: false,
        };
        cache.add_texture(&mut backend, 10, Some(&t)).unwrap();
        cache.add_texture(&mut backend, 11, Some(&t)).unwrap();
        assert_eq!(backend.live_buffers().texture, 2);
        // Two models hold material a; b shares its texture 10; c has 11.
        let a = cache.material(&mut backend, &material(1, 10)).unwrap();
        assert_eq!(cache.material(&mut backend, &material(1, 10)).unwrap(), a);
        let b = cache.material(&mut backend, &material(2, 10)).unwrap();
        let c = cache.material(&mut backend, &material(3, 11)).unwrap();
        assert_eq!(cache.release(&mut backend, c).unwrap(), vec![11]);
        assert!(!cache.has_texture(11));
        assert_eq!(backend.live_buffers().texture, 1);
        // One hold on a given back, then b's: 10 stays for a.
        assert!(cache.release(&mut backend, a).unwrap().is_empty());
        assert!(cache.release(&mut backend, b).unwrap().is_empty());
        assert!(cache.has_texture(10));
        // a's last: 10 goes too, and a freed id comes back.
        assert_eq!(cache.release(&mut backend, a).unwrap(), vec![10]);
        assert_eq!(backend.live_buffers().texture, 0);
        cache.add_texture(&mut backend, 10, Some(&t)).unwrap();
        let again = cache.material(&mut backend, &material(1, 10)).unwrap();
        assert!([a, b, c].contains(&again));
        // A texture pinned (the ground's) is never freed.
        cache.pin(10);
        assert!(cache.release(&mut backend, again).unwrap().is_empty());
        assert!(cache.has_texture(10));
    }

    /// A material defined with its textures held (the ground) is freed,
    /// with each texture nothing else holds, once its last hold is given
    /// back; a pinned texture stays.
    #[test]
    fn held_definitions_free_their_textures() {
        let mut backend = NullBackend::new();
        let mut cache = MaterialCache::new();
        let t = DecodedTexture {
            width: 1,
            height: 1,
            finest: (1, 1),
            mips: vec![vec![1, 2, 3, 255]],
            alpha: false,
            linear: false,
            lod_bias: 0.0,
            flags: 0,
            solid: false,
        };
        for h in [20, 21, 22] {
            cache.add_texture(&mut backend, h, Some(&t)).unwrap();
        }
        cache.pin(22);
        let desc = MaterialDesc::default();
        let g = cache
            .define_held(&mut backend, &desc, &[20, 21, 21, 22])
            .unwrap();
        // A second cell takes the same ground.
        assert!(cache.hold(g));
        assert!(cache.release(&mut backend, g).unwrap().is_empty());
        assert_eq!(backend.live_buffers().texture, 3);
        let mut freed = cache.release(&mut backend, g).unwrap();
        freed.sort_unstable();
        assert_eq!(freed, vec![20, 21]);
        assert_eq!(backend.live_buffers().texture, 1);
        assert!(cache.has_texture(22));
        // Gone, it is held no more.
        assert!(!cache.hold(g));
    }

    #[test]
    fn materials_follow_their_textures() {
        let mut backend = NullBackend::new();
        let mut cache = MaterialCache::new();
        let opaque = DecodedTexture {
            width: 1,
            height: 1,
            finest: (1, 1),
            mips: vec![vec![1, 2, 3, 255]],
            alpha: false,
            linear: false,
            lod_bias: 0.0,
            flags: 0,
            solid: false,
        };
        let cutout = DecodedTexture {
            alpha: true,
            lod_bias: -1.0,
            flags: 0x47,
            ..opaque.clone()
        };
        cache.add_texture(&mut backend, 10, Some(&opaque)).unwrap();
        cache.add_texture(&mut backend, 11, Some(&cutout)).unwrap();
        cache.add_texture(&mut backend, 12, None).unwrap();

        let m = cache.material(&mut backend, &material(1, 10)).unwrap();
        assert_eq!(backend.material(m).blend, BlendMode::Opaque);
        assert!(backend.material(m).texture.is_some());
        // The same record again is the same material.
        assert_eq!(cache.material(&mut backend, &material(1, 10)).unwrap(), m);

        let m = cache.material(&mut backend, &material(2, 11)).unwrap();
        assert_eq!(
            backend.material(m).blend,
            BlendMode::Masked {
                cutoff: 77.0 / 255.0
            }
        );
        assert!(!cache.is_translucent(m));
        // Glass: the blend bit set, its opacity in the colour's alpha.
        let mut glass = Material {
            flags: 0x0091,
            ..material(4, 11)
        };
        glass.constants[12] = 0.5;
        let m = cache.material(&mut backend, &glass).unwrap();
        assert_eq!(backend.material(m).blend, BlendMode::Translucent);
        assert_eq!(backend.material(m).color[3], 0.5);
        assert!(backend.material(m).double_sided);
        assert!(cache.is_translucent(m));
        // A light: added, even without alpha.
        let light = Material {
            flags: 0x0012,
            ..material(5, 10)
        };
        let m = cache.material(&mut backend, &light).unwrap();
        assert_eq!(backend.material(m).blend, BlendMode::Additive);
        assert!(cache.is_translucent(m));
        // The heat haze: PgDiffRefractNormFP bends by constant 15, tinted by
        // constants 9-11, over what is behind it.
        let mut haze = Material {
            flags: 0x0100,
            technique: m2_assets::name_hash("PgDiffRefractNormFP"),
            ..material(6, 10)
        };
        haze.constants[9] = 1.0;
        haze.constants[10] = 1.0;
        haze.constants[11] = 1.0;
        haze.constants[15] = 0.015;
        let m = cache.material(&mut backend, &haze).unwrap();
        assert_eq!(backend.material(m).blend, BlendMode::Translucent);
        assert_eq!(backend.material(m).refraction, 0.015);
        assert_eq!(
            backend.material(m).emissive.map(|e| e.color),
            Some([1.0; 3])
        );
        assert!(cache.is_translucent(m));
        // A lamp lens: PgDiffEmisFP glows with constants 9-11 through slot 1.
        let mut lamp = Material {
            technique: 0x7ed2_de27,
            textures: vec![10, 10],
            ..material(6, 10)
        };
        lamp.constants[9..12].copy_from_slice(&[4.0, 4.0, 2.5]);
        let m = cache.material(&mut backend, &lamp).unwrap();
        let glow = backend.material(m).emissive.unwrap();
        assert_eq!(glow.color, [4.0, 4.0, 2.5]);
        assert!(glow.map.is_some());
        // A brake lamp glows red as the data has it (its node is shown
        // only while braking: `lamp_look`).
        let mut brake = Material {
            name_hash: m2_assets::vehicle::BRAKE_LAMP,
            ..lamp.clone()
        };
        brake.constants[9..12].copy_from_slice(&[3.0, 0.0, 0.0]);
        let lit = cache.material(&mut backend, &brake).unwrap();
        assert_eq!(
            backend.material(lit).emissive.unwrap().color,
            [3.0, 0.0, 0.0]
        );
        // Paint: PgDiffSpecMetalNormFP mirrors by constant 14, weighted by
        // Fresnel from constant 15.
        let mut paint = Material {
            technique: 0xb68e_1be7,
            ..material(7, 10)
        };
        paint.constants[14] = 0.25;
        paint.constants[15] = 3.0;
        let m = cache.material(&mut backend, &paint).unwrap();
        let shine = backend.material(m).reflection.unwrap();
        assert_eq!(shine.strength, 0.25);
        assert_eq!(shine.fresnel, Some(0.25));

        let m = cache.material(&mut backend, &material(3, 12)).unwrap();
        assert!(backend.material(m).texture.is_none());

        // A texture not added yet: untextured now, retried later.
        let early = cache.material(&mut backend, &material(4, 13)).unwrap();
        cache.add_texture(&mut backend, 13, Some(&opaque)).unwrap();
        let late = cache.material(&mut backend, &material(4, 13)).unwrap();
        assert_ne!(early, late);
        assert!(backend.material(late).texture.is_some());
        assert_eq!(backend.live_buffers().texture, 3);
    }
}

#[cfg(test)]
mod complete_mips_tests {
    use super::*;

    pub(super) fn texture(width: u32, height: u32, levels: usize) -> DecodedTexture {
        let mut mips = Vec::new();
        let (mut w, mut h) = (width, height);
        for i in 0..levels {
            mips.push(
                (0..w * h * 4)
                    .map(|b| (b as usize * 7 + i * 31) as u8)
                    .collect(),
            );
            (w, h) = ((w / 2).max(1), (h / 2).max(1));
        }
        DecodedTexture {
            width,
            height,
            finest: (width, height),
            mips,
            alpha: false,
            linear: false,
            lod_bias: 0.0,
            flags: 0,
            solid: false,
        }
    }

    #[test]
    fn a_short_chain_is_made_as_the_upload_made_it() {
        // 16x16 has a five-level chain; three given.
        let mut t = texture(16, 16, 3);
        let expected = generate_mips(16, 16, &t.mips[0]);
        complete_mips(&mut t);
        assert_eq!(t.mips, expected);
    }

    #[test]
    fn a_full_chain_and_no_chain_are_left_alone() {
        let mut t = texture(16, 8, 5);
        let before = t.mips.clone();
        complete_mips(&mut t);
        assert_eq!(t.mips, before);
        let mut empty = texture(16, 16, 0);
        complete_mips(&mut empty);
        assert!(empty.mips.is_empty());
    }
}

#[cfg(test)]
mod hardpoint_tests {
    use super::*;

    #[test]
    fn a_hardpoint_is_the_first_node_of_its_name() {
        let at = |x: f32| Mat4::from_translation(Vec3::new(x, 0.0, 0.0));
        let nodes = [(1, at(1.0)), (0x15c0_2da4, at(2.0)), (0x15c0_2da4, at(3.0))];
        assert_eq!(hardpoint(&nodes, 0x15c0_2da4), Some(at(2.0)));
        assert_eq!(hardpoint(&nodes, 9), None);
    }
}
