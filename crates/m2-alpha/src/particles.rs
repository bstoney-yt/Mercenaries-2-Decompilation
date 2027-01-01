//! The game's own particle effects in the alpha: blasts, fires and smoke
//! drawn from the particle atlas with the game's emitters
//! ([`m2_engine::particles`]), in place of the coloured spheres
//! ([`crate::combat::Effect`]) the fight drew them with.
//!
//! The fight says what goes off where ([`GameFx`]); this sets off each
//! template's effects, runs them, and draws every particle as a square
//! facing the camera, cut from the atlas, in two batches: blended (smoke,
//! dust, dirt), back to front, and added (fire, flashes, sparks). Blended
//! particles are drawn unlit, their colour keys' brightness times
//! [`SHADE`] standing in for the sun (invented).
//!
//! Every sprite is sorted back to front, whatever its blend, and drawn
//! in runs of one blend: a fireball's smoke behind its glow where it is
//! behind, over it where it is in front (from the 360 code, 0x821E3440:
//! all particles are sorted together by depth). Before, every glow
//! drew after every blended sprite, so no smoke ever crossed a fireball.
//!

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;

use anyhow::Context as _;
use m2_assets::effect::ATLAS_TEXTURE;
use m2_engine::AssetSource;
use m2_engine::model::{MaterialCache, upload_texture};
use m2_engine::particles::{HOLD, Library, Particles, Sprite};
use m2_engine::world::Templates;
use m2_math::glam::{Mat4, Quat, Vec3};
use m2_render::{
    BlendMode, BufferUsage, DrawCall, DrawQueue, Geometry, IndexBufferDesc, IndexBufferHandle,
    IndexFormat, Layer, MaterialDesc, MaterialId, PipelineSpec, PointLight, Primitive,
    RenderBackend, TextureHandle, Topology, VertexBufferDesc, VertexBufferHandle, VertexFormat,
    VertexLayout, VertexSemantic, View,
};

use crate::combat::{FxTemplate, GameFx};

/// Most particles drawn in a frame.
const CAPACITY: usize = 12_000;
/// Floats a vertex: place, atlas position, colour.
const VERTEX: usize = 3 + 2 + 4;
/// What blended particles' colour is scaled by, for want of their
/// lighting (invented: the keys' grey smoke read dark against the
/// footage's at 1, washed out at 1.2).
const SHADE: f32 = 0.85;

/// How the particles' vertices are laid out ([`quad`] writes them).
fn layout() -> Result<VertexLayout, m2_render::buffer::LayoutError> {
    use VertexFormat::*;
    use VertexSemantic::*;
    VertexLayout::packed(&[(Position, Float3), (TexCoord(0), Float2), (Color, Float4)])
}

/// What particles of `blend` are drawn with, from the atlas `texture`.
fn material(texture: Option<TextureHandle>, blend: BlendMode) -> MaterialDesc {
    MaterialDesc {
        texture,
        color: [1.0; 4],
        blend,
        double_sided: true,
        lit: false,
        vertex_color: true,
        fog: true,
        clamp: true,
        ..MaterialDesc::default()
    }
}

/// The blends particles are drawn with: smoke and dust, then fire,
/// flashes and sparks.
const BLENDS: [BlendMode; 2] = [BlendMode::Translucent, BlendMode::Additive];
const TOPOLOGY: Topology = Topology::TriangleList;

/// The pipelines every particle draw needs, one for each of [`BLENDS`]:
/// the port's own vertices, so known before any of the game's files are
/// read ([`crate::warmup`] builds them ahead of the first draw).
pub fn pipelines() -> Vec<PipelineSpec> {
    let Ok(layout) = layout() else {
        return Vec::new();
    };
    BLENDS
        .iter()
        .map(|&blend| {
            let m = material(None, blend);
            PipelineSpec::Draw {
                layout: layout.clone(),
                topology: TOPOLOGY,
                strip_index: None,
                blend: m.blend.into(),
                double_sided: m.double_sided,
                depth_bias: m.depth_bias,
            }
        })
        .collect()
}

/// How a template's effects resolved, for the log and the round's
/// numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resolved {
    pub asked: u32,
    pub effects: usize,
    pub emitters: usize,
    /// Emitters whose every texture is on the atlas.
    pub textured: usize,
    pub glowing: usize,
}

#[derive(Debug)]
pub struct ParticleDraw {
    lib: Library,
    sim: Particles,
    vb: VertexBufferHandle,
    ib: IndexBufferHandle,
    blended: MaterialId,
    glowing: MaterialId,
    sprites: Vec<Sprite>,
    /// Draw calls the last frame took: the runs of one blend, for the logs.
    pub draw_runs: usize,
    vertices: Vec<f32>,
    /// Templates asked for by name, resolved to ids.
    ids: HashMap<String, Option<u32>>,
    /// Template ids by their names' hashes, once one is asked for so.
    by_hash: Option<HashMap<u32, u32>>,
    /// The effects started on owners, by (owner, template name hash), for
    /// `StopEmitter` ([`Self::stop`]).
    owned: HashMap<(u64, u32), Vec<u32>>,
    /// Per template asked for (its name, or its id in hex).
    pub resolved: HashMap<String, Resolved>,
    /// The lights the effects lit ([`m2_engine::lights`]).
    flashes: Vec<Flash>,
    /// Seconds run, and when each held state effect was last asked for
    /// ([`fresh_hold`]).
    clock: f32,
    held_asks: HashMap<u64, f32>,
    /// The same for stand-ins, by source and template: each is shown once
    /// while its source goes on asking.
    stand_in_asks: HashMap<(u64, u32), f32>,
    /// The effect objects there are, for their sounds
    /// ([`Self::sounding`]), and how many there have been.
    objects: Vec<EffectObject>,
    made: u64,
    /// Where the camera is, for the effects' stand-ins by distance
    /// ([`m2_engine::particles::LodBand`]).
    eye: Vec3,
    /// The three constants `Graphics.Effect.CameraFade` last set
    /// ([`m2_engine::particles::camera_fade`]): particles fade out close
    /// in front of the camera.
    pub camera_fade: [f32; 3],
    /// `Graphics.Effect.Terrain` calls the scripts made, not yet started
    /// ([`ParticleDraw::run_terrain`]).
    pub terrain_asks: Vec<m2_game::script_effects::TerrainEffect>,
    /// Helicopters' rotor washes this frame (one each a frame while low,
    /// [`m2_engine::particles::rotor_wash`]); started without a log line.
    pub wash_asks: Vec<m2_game::script_effects::TerrainEffect>,
    /// Washes started, for the log line every 10 s.
    washes: (usize, f32),
}

/// A light an effect lit: where, what, how old, and for a held effect
/// (a fire) the source's key and how long since it last called.
#[derive(Debug)]
struct Flash {
    at: Vec3,
    spec: m2_engine::lights::LightSpec,
    age: f32,
    key: Option<u64>,
    since_call: f32,
}

/// An object of an effect template as it lives: what its looping sound
/// stays on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectObject {
    /// Its number, never used again.
    pub id: u64,
    pub template: u32,
    pub at: Vec3,
    age: f32,
    end: EffectEnd,
    /// What it rides on, and where on it.
    owner: Option<(u64, Vec3)>,
    /// The name hash it was asked for by, for [`ParticleDraw::stop`].
    asked: u32,
}

#[cfg(test)]
impl EffectObject {
    /// An object of `template` at `at`, for the sound's tests.
    pub(crate) fn still(id: u64, template: u32, at: Vec3) -> Self {
        Self {
            id,
            template,
            at,
            age: 0.0,
            end: EffectEnd::Held(0),
            owner: None,
            asked: 0,
        }
    }
}

/// When an effect object goes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum EffectEnd {
    /// After this many seconds.
    After(f32),
    /// Once its source no longer asks for it.
    Held(u64),
    /// Not on its own.
    Never,
}

/// When an object of template `id` goes, not held by a source, for `draw`
/// evenly in 0 to 1. From the 360 code: an effect that deletes itself
/// lives its `Duration` give or take `DurationVar` (0x821D7B10), any other
/// stays; a template that shows nothing itself goes with its stand-in
/// ([`m2_engine::particles::LodBand`]).
fn effect_end(templates: &Templates, id: u32, draw: f32) -> EffectEnd {
    let runs = |t: u32| templates.effect_runs.get(&t).and_then(|r| r.first());
    let stand_in = templates
        .lod_bands
        .get(&id)
        .and_then(|b| b.iter().find_map(|b| runs(b.template)));
    match runs(id).or(stand_in) {
        Some(r) if r.auto_delete => {
            EffectEnd::After((r.duration + (0.5 - draw) * 2.0 * r.var).max(0.0))
        }
        _ => EffectEnd::Never,
    }
}

impl ParticleDraw {
    /// What it holds, for the memory log ([`crate::mem_log`]).
    pub fn memory(&self) -> Vec<m2_engine::memory::Held> {
        use m2_engine::memory::{Held, vec};
        let scratch = vec(&self.sprites) + vec(&self.vertices);
        vec![
            self.sim.memory(),
            Held::new("their last frame's sprites", self.sprites.len(), scratch),
        ]
    }

    /// Reads every effect and the atlas, and uploads the atlas.
    pub fn load(
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        source: &mut AssetSource<BufReader<File>>,
        templates: &Templates,
    ) -> anyhow::Result<Self> {
        let mut lib = Library::load(source, templates.effects.clone()).context("effects")?;
        lib.runs = templates.effect_runs.clone();
        let atlas = source
            .texture(ATLAS_TEXTURE, 2048)
            .context("the particle atlas")?;
        let (texture, _) = upload_texture(backend, &atlas)?;
        let textures: usize = lib
            .effects
            .values()
            .flat_map(|e| &e.emitters)
            .map(|e| e.textures)
            .sum();
        let found: usize = lib
            .effects
            .values()
            .flat_map(|e| &e.emitters)
            .map(|e| e.found)
            .sum();
        eprintln!(
            "particles: {} effects, {} emitters, {found} of {textures} textures on the atlas, {} templates show effects",
            lib.effects.len(),
            lib.effects
                .values()
                .map(|e| e.emitters.len())
                .sum::<usize>(),
            lib.by_template.len()
        );
        Self::new(backend, materials, lib, texture)
    }

    /// Draws `lib`'s effects from the atlas `texture`: its materials and
    /// buffers made, nothing running.
    fn new(
        backend: &mut dyn RenderBackend,
        materials: &mut MaterialCache,
        lib: Library,
        texture: TextureHandle,
    ) -> anyhow::Result<Self> {
        let [blended, glowing] =
            BLENDS.map(|blend| materials.define(backend, &material(Some(texture), blend)));
        let (blended, glowing) = (blended?, glowing?);
        let vb = backend.create_vertex_buffer(
            &VertexBufferDesc {
                layout: layout()?,
                vertex_count: (CAPACITY * 4) as u32,
                usage: BufferUsage::Dynamic,
            },
            None,
        )?;
        let indices: Vec<u8> = (0..CAPACITY as u16)
            .flat_map(|q| {
                let v = q * 4;
                [v, v + 1, v + 2, v, v + 2, v + 3]
            })
            .flat_map(u16::to_le_bytes)
            .collect();
        let ib = backend.create_index_buffer(
            &IndexBufferDesc {
                format: IndexFormat::U16,
                index_count: (CAPACITY * 6) as u32,
                usage: BufferUsage::Static,
            },
            Some(&indices),
        )?;
        Ok(Self {
            lib,
            sim: Particles::default(),
            vb,
            ib,
            blended,
            glowing,
            sprites: Vec::new(),
            draw_runs: 0,
            vertices: Vec::new(),
            ids: HashMap::new(),
            by_hash: None,
            owned: HashMap::new(),
            resolved: HashMap::new(),
            flashes: Vec::new(),
            clock: 0.0,
            held_asks: HashMap::new(),
            stand_in_asks: HashMap::new(),
            objects: Vec::new(),
            made: 0,
            eye: Vec3::ZERO,
            camera_fade: m2_game::script_effects::FADE_ON,
            terrain_asks: Vec::new(),
            wash_asks: Vec::new(),
            washes: (0, 0.0),
        })
    }

    /// Sets off what the fight asked for. Returns the effect templates a
    /// model's state started (`StartEmitter`, [`FxTemplate::Hash`]) that
    /// came into being as objects this time, with where: a held one only
    /// as it starts, not while its source keeps asking ([`fresh_hold`]).
    /// From the 360 code: `StartEmitter` (verb 0x3347914F, handler
    /// 0x8222FA30 calling 0x8222FA68, also behind
    /// `lua_ObjectState_StartEmitter`) finds the template by the effect's
    /// name hash (0x82408B88) and spawns an object of it through the
    /// game's spawner (0x82409B38, as `lua_Pg_SpawnRelative` does), so
    /// the template's components come into being with it, its
    /// `SoundEffect` among them ([`m2_engine::spawn_sound`]).
    pub fn take(&mut self, asked: Vec<GameFx>, templates: &Templates) -> Vec<(u32, Vec3)> {
        let mut created = Vec::new();
        for fx in asked {
            // The effects this one starts, to be turned to its frame.
            let (label, id) = match &fx.template {
                FxTemplate::Id(id) => (format!("{id:08x}"), Some(*id)),
                FxTemplate::Name(n) => {
                    let id = *self.ids.entry(n.clone()).or_insert_with(|| templates.id(n));
                    (n.clone(), id)
                }
                FxTemplate::Hash(h) => {
                    let by_hash = self.by_hash.get_or_insert_with(|| {
                        let mut ids: Vec<(&u32, &String)> = templates.names.iter().collect();
                        // Of twins by name, the lowest id's.
                        ids.sort_unstable_by_key(|&(&id, _)| std::cmp::Reverse(id));
                        ids.into_iter()
                            .map(|(&id, n)| (m2_assets::name_hash(n), id))
                            .collect()
                    });
                    let id = by_hash.get(h).copied();
                    let label = id
                        .and_then(|id| templates.names.get(&id).cloned())
                        .unwrap_or_else(|| format!("#{h:08x}"));
                    (label, id)
                }
            };
            if let (&FxTemplate::Hash(asked), Some(id)) = (&fx.template, id) {
                let fresh = match fx.hold {
                    Some(key) => fresh_hold(&mut self.held_asks, key, self.clock),
                    None => true,
                };
                if fresh {
                    if !self.resolved.contains_key(&label) {
                        eprintln!("state effect: {label} ({id:08x}) comes into being");
                    }
                    created.push((id, fx.at));
                    self.made += 1;
                    self.objects.push(EffectObject {
                        id: self.made,
                        template: id,
                        at: fx.at,
                        age: 0.0,
                        end: match fx.hold {
                            Some(key) => EffectEnd::Held(key),
                            None => effect_end(templates, id, spread_of(self.made)),
                        },
                        owner: fx.owner.map(|(owner, at, _)| (owner, at)),
                        asked,
                    });
                }
            }
            // One that shows nothing itself shows its stand-in for how far
            // the camera is (chosen once, as it starts: the port's own).
            let stand_in =
                id.and_then(|id| shown_stand_in(templates, id, fx.at.distance(self.eye)));
            let shown = stand_in.or(id);
            // A stand-in lives its own time, whatever asked for it: a
            // source that goes on asking (a wreck's part state) sees it
            // once, not over and over.
            let hold = fx.hold.filter(|_| stand_in.is_none());
            // Told by its own template, not the stand-in's: the camera
            // crossing from one band to the next starts nothing.
            let again = id
                .filter(|id| templates.lod_bands.contains_key(id))
                .zip(fx.hold)
                .is_some_and(|(id, key)| {
                    !fresh_hold(&mut self.stand_in_asks, (key, id), self.clock)
                })
                && stand_in.is_some();
            let effects: Vec<u32> =
                shown.map_or_else(Vec::new, |id| self.lib.of_template(id).to_vec());
            let first = !self.resolved.contains_key(&label);
            let r = self.resolved.entry(label.clone()).or_default();
            r.asked += 1;
            if first {
                let specs: Vec<_> = effects
                    .iter()
                    .filter_map(|h| self.lib.effects.get(h))
                    .collect();
                r.effects = specs.len();
                r.emitters = specs.iter().map(|s| s.emitters.len()).sum();
                r.textured = specs
                    .iter()
                    .flat_map(|s| &s.emitters)
                    .filter(|e| e.textures > 0 && e.found == e.textures)
                    .count();
                r.glowing = specs
                    .iter()
                    .flat_map(|s| &s.emitters)
                    .filter(|e| e.glows())
                    .count();
                eprintln!(
                    "particles: {label} -> {} effects {:08x?}, {} emitters, {} textured, {} glowing",
                    r.effects, effects, r.emitters, r.textured, r.glowing
                );
            }
            let effects = if again { Vec::new() } else { effects };
            for (k, h) in effects.into_iter().enumerate() {
                // Each as long as its template says (`RedEffectComponent`).
                let run = shown.and_then(|id| self.lib.run(id, k));
                let before = self.sim.running();
                // Over its object's surface, when its template says so and
                // it was started on an object (0x8222FA68): placed with the
                // object, riding on it.
                let mesh = run.and_then(|r| Some((r, r.mesh?))).and_then(|(r, m)| {
                    let (surface, place) = fx.surface.as_ref()?;
                    Some((r, surface.source(&m)?, *place))
                });
                if let Some((run, source, place)) = mesh {
                    if first && k == 0 {
                        eprintln!(
                            "particles: {label} gives off over its object: {} {}",
                            source.faces.len(),
                            if source.boxed {
                                "box sides"
                            } else {
                                "triangles"
                            }
                        );
                    }
                    self.sim
                        .spawn_mesh(&self.lib, h, place, run, std::sync::Arc::new(source));
                    if let Some((owner, _, _)) = fx.owner {
                        self.sim.attach(before, owner, (Vec3::ZERO, Quat::IDENTITY));
                        if let FxTemplate::Hash(t) = fx.template {
                            let list = self.owned.entry((owner, t)).or_default();
                            if !list.contains(&h) {
                                list.push(h);
                            }
                        }
                    }
                    continue;
                }
                if let (Some(key), Some(run)) = (hold, run)
                    && crate::game::water_key(key)
                {
                    self.sim.renew(key, h, run);
                }
                match (hold, run) {
                    (Some(key), _) => self.sim.hold(&self.lib, key, h, fx.at, 1.0),
                    (None, Some(run)) => self.sim.spawn_run(&self.lib, h, fx.at, run, 1.0),
                    (None, None) => self.sim.spawn(&self.lib, h, fx.at, 0.0, 1.0),
                };
                if let Some(turn) = fx.turn {
                    self.sim.turn_from(before, turn);
                    if let Some(key) = hold {
                        self.sim.turn_held(key, h, turn);
                    }
                }
                if let Some((owner, at, turn)) = fx.owner {
                    if let FxTemplate::Hash(t) = fx.template {
                        let list = self.owned.entry((owner, t)).or_default();
                        if !list.contains(&h) {
                            list.push(h);
                        }
                    }
                    if first && k == 0 && owner >> 40 != 3 {
                        eprintln!(
                            "particles: {label} rides on object {owner:#x} at {:.2?}",
                            at.to_array()
                        );
                    }
                    self.sim.attach(before, owner, (at, turn));
                }
            }
            let Some(id) = id else { continue };
            // What it sets off with it ([`m2_engine::lights::links`]): each
            // child's effects and light at its offset, and its own
            // children in turn (an explosion's flash and dirt effects, its
            // frag explosion, its light 2 m up).
            let tree = link_tree(id, &templates.links);
            if first && tree.len() > 1 {
                let named: Vec<String> = tree[1..]
                    .iter()
                    .map(|(c, at, _)| {
                        let n = templates
                            .names
                            .get(c)
                            .cloned()
                            .unwrap_or(format!("{c:08x}"));
                        format!("{n} at {:.1?}", at.to_array())
                    })
                    .collect();
                eprintln!("links: {label} sets off {}", named.join(", "));
            }
            for (k, &(child, offset, link_turn)) in tree.iter().enumerate() {
                let at = fx.at + fx.turn.map_or(offset, |t| t * offset);
                if k > 0 {
                    for &h in self.lib.of_template(child) {
                        let before = self.sim.running();
                        match fx.hold {
                            Some(key) => self.sim.hold(&self.lib, key, h, at, 1.0),
                            None => self.sim.spawn(&self.lib, h, at, 0.0, 1.0),
                        };
                        // Turned as its link has it, in its parent's frame.
                        let turn = fx.turn.unwrap_or(Quat::IDENTITY) * link_turn;
                        self.sim.turn_from(before, turn);
                        if let Some(key) = fx.hold {
                            self.sim.turn_held(key, h, turn);
                        }
                        // A child rides at its offset from its parent.
                        if let Some((owner, local, turn)) = fx.owner {
                            if let FxTemplate::Hash(t) = fx.template {
                                let list = self.owned.entry((owner, t)).or_default();
                                if !list.contains(&h) {
                                    list.push(h);
                                }
                            }
                            self.sim.attach(
                                before,
                                owner,
                                (local + turn * offset, turn * link_turn),
                            );
                        }
                    }
                }
                // A light: a flash that runs its envelope, or a held fire's
                // glow for as long as its source keeps calling.
                let Some(spec) = templates.lights.get(&child) else {
                    continue;
                };
                if first {
                    eprintln!(
                        "lights: {label} -> {:?} within {} m, gone at {} m, {:.1?} off, {}",
                        spec.color,
                        spec.inner,
                        spec.outer,
                        offset.to_array(),
                        match spec.envelope {
                            Some([a, b, c]) => format!("up {a} s, held {b} s, down {c} s"),
                            None => "steady".into(),
                        }
                    );
                }
                let key = fx.hold.map(|k| k ^ u64::from(child));
                let room = m2_engine::lights::pool_takes(self.flashes.len());
                match key.and_then(|key| self.flashes.iter_mut().find(|f| f.key == Some(key))) {
                    Some(f) => {
                        f.at = at;
                        f.since_call = 0.0;
                    }
                    // The world's light pool is full: refused, as the
                    // 360's 257th light is ([`m2_engine::lights::LIGHT_POOL`]).
                    None if !room => {}
                    None => self.flashes.push(Flash {
                        at,
                        spec: spec.clone(),
                        age: 0.0,
                        key,
                        since_call: 0.0,
                    }),
                }
            }
        }
        created
    }

    /// The camera the effects kept about it follow.
    pub fn set_camera(&mut self, eye: Vec3, right: Vec3, up: Vec3, forward: Vec3) {
        self.eye = eye;
        self.sim.set_camera(eye, right, up, forward);
    }

    /// Swaps the ambient effects for a record's (`AmbientEffect0..4`): the
    /// last ones deleted with their particles, each new one with a
    /// template started about the camera, as the game does on every
    /// change of the light (from the 360 code, 0x8224D650): type 0 on a
    /// disc about it (kind 2), type 1 on the ground about it (kind 7), any
    /// other type not at all. Of the 69 slots the records set, 68 are
    /// type 1 and one type 0 (PC data, 2026-11-12). Returns how many
    /// effects started.
    ///
    /// The drifting papers (`global_particle_flotsum_papers`) are a model
    /// in the game, never squares ([`Particles::as_models`]); that model
    /// is not drawn yet, so they show nothing
    /// (docs/fidelity/gaps/white-particles-round-the-camera.md).
    pub fn set_ambient(
        &mut self,
        effects: &[m2_engine::atmosphere::AmbientEffect],
        templates: &Templates,
    ) -> usize {
        self.sim.clear_about_camera();
        let mut started = 0;
        for a in effects.iter().filter(|a| a.template != 0 && a.kind <= 1) {
            let Some(id) = self.template_by_hash(a.template, templates) else {
                eprintln!("particles: ambient effect #{:08x}: no template", a.template);
                continue;
            };
            for fx in self.lib.of_template(id).to_vec() {
                let ok = if a.kind == 0 {
                    self.sim
                        .spawn_about_camera(&self.lib, fx, a.radius, a.height)
                } else {
                    self.sim
                        .spawn_on_ground_about_camera(&self.lib, fx, a.radius, a.height, a.variance)
                };
                if ok {
                    started += 1;
                    if let Some(names) = templates.model_emitters.get(&id) {
                        self.sim.as_models(names);
                    }
                }
            }
        }
        started
    }

    /// The template whose name hashes to `h` (of twins, the lowest id).
    fn template_by_hash(&mut self, h: u32, templates: &Templates) -> Option<u32> {
        let by_hash = self.by_hash.get_or_insert_with(|| {
            let mut ids: Vec<(&u32, &String)> = templates.names.iter().collect();
            ids.sort_unstable_by_key(|&(&id, _)| std::cmp::Reverse(id));
            ids.into_iter()
                .map(|(&id, n)| (m2_assets::name_hash(n), id))
                .collect()
        });
        by_hash.get(&h).copied()
    }

    /// Starts the terrain effects the scripts asked for and puts every
    /// running one's ground patch under it for this frame; `ground` gives
    /// the ground's height and normal at an (x, z).
    pub fn run_terrain(
        &mut self,
        templates: &Templates,
        ground: &dyn Fn(f32, f32) -> Option<(f32, Vec3)>,
    ) {
        for ask in std::mem::take(&mut self.terrain_asks) {
            let started = self
                .template_by_hash(ask.template, templates)
                .map_or(0, |id| {
                    self.sim.spawn_terrain(
                        &self.lib,
                        id,
                        Vec3::from(ask.at),
                        ask.radius,
                        ask.density,
                    )
                });
            eprintln!(
                "effects: terrain effect {:08x} at {:.0?}, radius {}, density {}: {started} started",
                ask.template, ask.at, ask.radius, ask.density
            );
        }
        for ask in std::mem::take(&mut self.wash_asks) {
            if let Some(id) = self.template_by_hash(ask.template, templates) {
                self.washes.0 += self.sim.spawn_terrain(
                    &self.lib,
                    id,
                    Vec3::from(ask.at),
                    ask.radius,
                    ask.density,
                );
            }
        }
        self.sim.update_terrain(ground);
    }

    /// Logs the washes started over the last 10 s, with the effects
    /// running now.
    pub fn log_washes(&mut self, dt: f32) {
        self.washes.1 += dt;
        if self.washes.1 >= 10.0 {
            if self.washes.0 > 0 {
                eprintln!(
                    "effects: {} rotor-wash effects started in 10 s; {} effects running",
                    self.washes.0,
                    self.sim.running()
                );
            }
            self.washes = (0, 0.0);
        }
    }

    /// Stops the effects of template `template` (name hash) started on
    /// `owner` (`ObjectState.StopEmitter`): how many were running.
    pub fn stop(&mut self, owner: u64, template: u32) -> usize {
        self.objects
            .retain(|o| o.asked != template || o.owner.is_none_or(|(w, _)| w != owner));
        let Some(effects) = self.owned.get(&(owner, template)) else {
            return 0;
        };
        self.sim.stop_owned(owner, &|e| effects.contains(&e))
    }

    /// Object `guid` is taken out of the world: every effect started on it,
    /// by a script or by its model's states, gives off no more, and its
    /// sound ends. The particles in the air run out: from the 360 code,
    /// they lie in their emitter's buffer, which other effects share
    /// (0x821DABF0), and neither the removal nor the effect's release
    /// (0x821D8BF0) touches it; that they then live out their lives is
    /// inferred. How many effects were on it.
    pub fn object_gone(&mut self, guid: u32) -> usize {
        use crate::combat::{prop_owner, prop_state_owner};
        [prop_owner(guid), prop_state_owner(guid)]
            .into_iter()
            .map(|owner| {
                self.objects
                    .retain(|o| o.owner.is_none_or(|(w, _)| w != owner));
                self.owned.retain(|&(w, _), _| w != owner);
                self.sim.stop_owned(owner, &|_| true)
            })
            .sum()
    }

    /// Drops every effect and the lights they lit, as a load does
    /// ([`Particles::clear`]): how many effects ran.
    pub fn drop_all(&mut self) -> usize {
        self.owned.clear();
        self.flashes.clear();
        self.held_asks.clear();
        self.stand_in_asks.clear();
        self.objects.clear();
        self.sim.clear()
    }

    /// Moves the effects riding on objects to where `place` says their
    /// owners are now ([`Particles::follow`]).
    pub fn follow(&mut self, place: &dyn Fn(u64) -> Option<(Vec3, Quat)>) {
        self.sim.follow(place);
        for o in &mut self.objects {
            if let Some((owner, local)) = o.owner
                && let Some((p, q)) = place(owner)
            {
                o.at = p + q * local;
            }
        }
    }

    /// Lets the effects riding on `owner` go ([`Particles::let_go`]).
    pub fn let_go(&mut self, owner: u64) {
        self.sim.let_go(owner);
        for o in &mut self.objects {
            o.owner = o.owner.filter(|w| w.0 != owner);
        }
        self.owned.retain(|k, _| k.0 != owner);
    }

    /// The effects the explosions' templates show, themselves or through
    /// their `GenericLOD` stand-ins, with one such template's name; none
    /// that another kind of template shows too (for `--blast-repeat-check`).
    pub fn explosion_effects(&self, templates: &Templates) -> HashMap<u32, String> {
        explosion_effects(&self.lib, templates)
    }

    /// The running effects near `at` ([`Particles::near`]).
    pub fn near(&self, at: Vec3, reach: f32) -> impl Iterator<Item = (u32, bool, f32)> + '_ {
        self.sim.near(at, reach)
    }

    /// The effect objects there are now, for their sounds.
    pub fn sounding(&self) -> &[EffectObject] {
        &self.objects
    }

    /// The plants' push sources for the next step
    /// ([`Particles::set_push_sources`]).
    pub fn set_push_sources(&mut self, pool: &m2_engine::foliage_push::Pool) {
        self.sim.set_push_sources(pool);
    }

    pub fn step(&mut self, dt: f32) {
        self.sim.step(&self.lib, dt);
        self.clock += dt;
        let now = self.clock;
        self.held_asks.retain(|_, at| now - *at <= HOLD);
        self.stand_in_asks.retain(|_, at| now - *at <= HOLD);
        let held = &self.held_asks;
        self.objects.retain_mut(|o| {
            o.age += dt;
            match o.end {
                EffectEnd::After(life) => o.age < life,
                EffectEnd::Held(key) => held.contains_key(&key),
                EffectEnd::Never => true,
            }
        });
        for f in &mut self.flashes {
            f.age += dt;
            f.since_call += dt;
        }
        // A held one burns while its source calls; a flash runs its
        // envelope; a steady light set off once (a rocket's contrail light,
        // set off as it flies) goes out as a held one does when its source
        // stops (inferred: the data gives it no time).
        self.flashes.retain(|f| match (f.key, f.spec.ends()) {
            (None, Some(end)) => f.age < end,
            _ => f.since_call < m2_engine::particles::HOLD,
        });
    }

    /// The lights burning now, in the order they came on.
    pub fn point_lights(&self) -> impl Iterator<Item = PointLight> + '_ {
        self.flashes.iter().filter_map(|f| {
            let level = f.spec.level(f.age);
            (level > 0.0).then(|| PointLight {
                position: f.at,
                color: f.spec.color * level,
                inner: f.spec.inner,
                outer: f.spec.outer,
            })
        })
    }

    /// How many lights burn now.
    pub fn lights_lit(&self) -> usize {
        self.flashes
            .iter()
            .filter(|f| f.spec.level(f.age) > 0.0)
            .count()
    }

    /// Particles alive.
    pub fn live(&self) -> usize {
        self.sim.live()
    }

    /// How far the particles sit from `centre` on average, metres
    /// ([`Particles::mean_distance`]).
    pub fn mean_distance(&self, centre: Vec3) -> f32 {
        self.sim.mean_distance(centre)
    }

    /// Queues every particle: writes this frame's squares and draws them
    /// in two batches.
    pub fn draw(
        &mut self,
        backend: &mut dyn RenderBackend,
        queue: &mut DrawQueue,
        view: &View,
    ) -> anyhow::Result<()> {
        self.sprites.clear();
        self.sim.sprites(&self.lib, &mut self.sprites);
        self.queue_sprites(backend, queue, view)
    }

    /// Queues the sprites gathered for this frame.
    fn queue_sprites(
        &mut self,
        backend: &mut dyn RenderBackend,
        queue: &mut DrawQueue,
        view: &View,
    ) -> anyhow::Result<()> {
        if self.sprites.is_empty() {
            return Ok(());
        }
        let v = view.view;
        // Back to front, whatever each one's blend: a fireball's smoke is
        // drawn behind its glow where it is behind and over it where it
        // is in front. The two blends then alternate in runs, each a draw.
        // By depth along the camera's forward, not by distance to the eye:
        // from the 360 code (0x821E3440 takes each particle's offset from
        // the camera along its forward, 0x821E4238 sorts them all by it),
        // and what the draw queue orders the runs by.
        let depth = |s: &Sprite| -v.transform_point3(s.at).z;
        self.sprites.sort_by(|a, b| depth(b).total_cmp(&depth(a)));
        self.sprites.truncate(CAPACITY);
        let right = Vec3::new(v.x_axis.x, v.y_axis.x, v.z_axis.x);
        let up = Vec3::new(v.x_axis.y, v.y_axis.y, v.z_axis.y);
        self.vertices.clear();
        self.vertices.reserve(self.sprites.len() * 4 * VERTEX);
        // Smoke and dust take the effects' own lights (a blast's flash
        // lights its smoke white and orange, as Brendan's footage of a
        // satellite bomb shows), as a surface facing every way would:
        // each light's colour times its reach, no N.L (inferred).
        let lights: Vec<PointLight> = self.point_lights().collect();
        for s in &self.sprites {
            let light = if s.glow {
                Vec3::ZERO
            } else {
                sprite_light(&lights, s.at)
            };
            // The view looks down -z: the particle's depth along the
            // camera's forward. Both blends weigh colour by alpha.
            let depth = depth(s);
            let mut s = *s;
            s.colour[3] *= m2_engine::particles::camera_fade(depth, self.camera_fade);
            quad(&mut self.vertices, &s, right, up, light);
        }
        let bytes: Vec<u8> = self.vertices.iter().flat_map(|f| f.to_le_bytes()).collect();
        backend.write_vertex_buffer(self.vb, 0, &bytes)?;
        // Each run of one blend is a draw, sorted by its nearest sprite:
        // the draw queue orders translucent draws by their sort origins'
        // depth, the same one the sprites are sorted by, and no sprite of
        // the next run is farther than this run's nearest, so the runs
        // keep their order through it.
        let run_list = runs(&self.sprites);
        self.draw_runs = run_list.len();
        for (first, end, glow) in run_list {
            queue.push(Primitive {
                call: DrawCall {
                    material: if glow { self.glowing } else { self.blended },
                    topology: TOPOLOGY,
                    vertex_buffer: self.vb,
                    geometry: Geometry::Indexed {
                        buffer: self.ib,
                        first: (first * 6) as u32,
                        count: ((end - first) * 6) as u32,
                        base_vertex: 0,
                    },
                    world: Mat4::IDENTITY,
                    skin: None,
                    instances: None,
                    uv_offset: [0.0; 2],
                    tint: [1.0; 4],
                    beams_lit: false,
                    moved: false,
                    surface: m2_render::SurfaceOverride::NONE,
                },
                layer: Layer::WORLD,
                translucent: true,
                sort_origin: self.sprites[end - 1].at,
                user: 0,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
impl ParticleDraw {
    /// Knows one effect, `effect`, that template `id` shows for good: a
    /// steady 100 particles a second, each living 0.05 s.
    pub(crate) fn endless(backend: &mut dyn RenderBackend, id: u32, effect: u32) -> Self {
        use m2_engine::particles::{EmitterSpec, Spread};
        let plain = |v: f32| m2_assets::effect::Attr {
            name: None,
            kind: 1,
            flags: 0,
            value: v.to_le_bytes(),
            keys: Vec::new(),
        };
        let none = Spread::default();
        let emitter = EmitterSpec {
            name: 1,
            offset: Vec3::ZERO,
            pose: Quat::IDENTITY,
            axis: Vec3::Y,
            scale3: Vec3::ONE,
            keyed: None,
            shape: Vec::new(),
            size: plain(1.0),
            size_var: 0.0,
            life: plain(0.05),
            life_var: 0.0,
            rate: plain(100.0),
            rate_var: 0.0,
            speed: plain(0.0),
            speed_var: 0.0,
            spread: plain(0.0),
            spread_var: 0.0,
            inherit: plain(0.0),
            inherit_var: 0.0,
            mass: Spread {
                value: 1.0,
                var: 0.0,
            },
            gravity: none,
            drag: none,
            wind: none,
            attract: none,
            swirl: none,
            turn: 0.0,
            spin: 0.0,
            frames: vec![[0.0, 0.0, 1.0, 1.0]],
            textures: 1,
            found: 1,
            colour: Vec::new(),
        };
        let run = m2_engine::particles::EffectRun {
            duration: f32::INFINITY,
            var: 0.0,
            auto_delete: false,
            per_metre: 0.0,
            mesh: None,
        };
        let spec = m2_engine::particles::EffectSpec {
            hash: effect,
            emitters: vec![emitter],
            forces: Vec::new(),
        };
        let lib = Library {
            effects: HashMap::from([(effect, spec)]),
            by_template: HashMap::from([(id, vec![effect])]),
            runs: HashMap::from([(id, vec![run])]),
            ..Library::default()
        };
        let desc = m2_render::TextureDesc {
            width: 1,
            height: 1,
            format: m2_render::TextureFormat::Rgba8Srgb,
        };
        let atlas = backend.create_texture(&desc, &[&[255; 4]]).unwrap();
        Self::new(backend, &mut MaterialCache::default(), lib, atlas).unwrap()
    }
}

/// How deep a template's links are followed (an explosion, its frag
/// explosion, that one's effects). Invented: no link chain in the data
/// goes deeper than three on the explosions looked at.
const LINK_DEPTH: usize = 3;

/// `--back-blast-check`: the RPG's shot effect
/// (`global_particle_muzzleflash_rpg`) set off from the install's records
/// as [`crate::combat`] does on a shot, offscreen and without a world,
/// level along four ways and 45 degrees up. Its back blast
/// (`global_particle_shellrpg`, which the flash links) must blow straight
/// out of the back of the tube. Prints `back-blast-check: PASS ...` or
/// `FAIL ...` lines and `back-blast-check: RESULT PASS` (or `FAIL`);
/// whether all passed.
pub fn back_blast_check(install: &m2_engine::Install) -> anyhow::Result<bool> {
    use crate::combat::{fx, fx_turn};
    let mut source = install.open_world()?;
    let (templates, _) = Templates::read(&mut source, &Default::default());
    let mut backend = m2_render::NullBackend::new();
    let mut draw = ParticleDraw::load(
        &mut backend,
        &mut MaterialCache::default(),
        &mut source,
        &templates,
    )?;
    let blast = templates
        .names
        .iter()
        .find(|(_, n)| n.eq_ignore_ascii_case("global_particle_shellrpg"))
        .and_then(|(id, _)| draw.lib.of_template(*id).first().copied())
        .context("the RPG's back blast")?;
    let mut ok = true;
    for dir in [
        Vec3::Z,
        Vec3::X,
        Vec3::NEG_Z,
        Vec3::NEG_X,
        (Vec3::Z + Vec3::Y).normalize(),
    ] {
        draw.sim.clear();
        draw.take(
            vec![GameFx {
                template: FxTemplate::Name(fx::BACK_BLAST.to_owned()),
                at: Vec3::ZERO,
                hold: None,
                turn: fx_turn(dir),
                owner: None,
                surface: None,
            }],
            &templates,
        );
        // Two frames: the burst is out, and gravity has not bent it.
        for _ in 0..2 {
            draw.sim.step(&draw.lib, 1.0 / 60.0);
        }
        let (way, n) = draw.sim.drift(blast);
        let off = way.angle_between(-dir).to_degrees();
        let pass = n > 0 && off < 10.0;
        ok &= pass;
        eprintln!(
            "back-blast-check: {} shot along {dir:.2?}: {n} particles at {:.1} m/s along {:.2?}, {off:.0} degrees off straight back (allowed 10)",
            if pass { "PASS" } else { "FAIL" },
            way.length(),
            way.normalize_or_zero(),
        );
    }
    eprintln!(
        "back-blast-check: RESULT {}",
        if ok { "PASS" } else { "FAIL" }
    );
    Ok(ok)
}

/// What `--papers-check` counts of an ambient effect after [`PAPERS_RUN`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Papers {
    /// Effects started about the camera.
    started: usize,
    /// Particles in the air.
    live: usize,
    /// Squares to draw.
    squares: usize,
}

/// How long `--papers-check` runs the effect, steps of a 60th of a second.
const PAPERS_RUN: u32 = 20 * 60;

impl ParticleDraw {
    /// Keeps `papers` about a camera 1.6 m over flat ground for
    /// [`PAPERS_RUN`] and counts what came of it. An ambient effect gives
    /// nothing off without a camera to be about.
    fn papers_about_her(
        &mut self,
        papers: m2_engine::atmosphere::AmbientEffect,
        templates: &Templates,
    ) -> Papers {
        self.set_camera(Vec3::Y * 1.6, Vec3::X, Vec3::Y, Vec3::NEG_Z);
        let started = self.set_ambient(&[papers], templates);
        for _ in 0..PAPERS_RUN {
            self.sim.update_terrain(&|_, _| Some((0.0, Vec3::Y)));
            self.sim.step(&self.lib, 1.0 / 60.0);
        }
        let mut squares = Vec::new();
        self.sim.sprites(&self.lib, &mut squares);
        Papers {
            started,
            live: self.live(),
            squares: squares.len(),
        }
    }
}

/// What is wrong with the papers, if anything: `drawn` as play draws them,
/// `plain` with no emitter named as a model's, which must show squares: if
/// it has none, there was nothing to leave out and `drawn` shows nothing.
fn papers_fault(drawn: Papers, plain: Papers) -> Option<&'static str> {
    if drawn.started == 0 || plain.started == 0 {
        Some("the effect did not start")
    } else if drawn.live == 0 || plain.live == 0 {
        Some("not judged, no papers in the air")
    } else if plain.squares == 0 {
        Some("not judged, no squares even without the models' names")
    } else if drawn.squares > 0 {
        Some("papers drawn as squares")
    } else {
        None
    }
}

/// `--papers-check`: the ambient effect of drifting papers
/// (`global_particle_flotsum_papers`) kept about the camera from the
/// install's records for 20 s over flat ground, without a world or a
/// window. The game draws its particles as a model (0x821DD0D8), never as
/// squares (0x826F57A8), so it must give some off and none may be a square
/// to draw. It is run once more with the models' names left out, where
/// the same papers must be squares ([`papers_fault`]). Prints
/// `papers-check: PASS ...` or `FAIL ...`; whether it passed.
pub fn papers_check(install: &m2_engine::Install) -> anyhow::Result<bool> {
    let mut source = install.open_world()?;
    let (mut templates, _) = Templates::read(&mut source, &Default::default());
    let mut draw = ParticleDraw::load(
        &mut m2_render::NullBackend::new(),
        &mut MaterialCache::default(),
        &mut source,
        &templates,
    )?;
    let papers = m2_engine::atmosphere::AmbientEffect {
        kind: 1,
        template: m2_assets::name_hash("global_particle_flotsum_papers"),
        radius: 25.0,
        height: 0.5,
        variance: 0.25,
    };
    let drawn = draw.papers_about_her(papers, &templates);
    templates.model_emitters.clear();
    let plain = draw.papers_about_her(papers, &templates);
    let wrong = papers_fault(drawn, plain);
    eprintln!(
        "papers-check: {}{} effects started, {} papers in the air, {} drawn as squares (the game: none); without the models' names {} of {} are squares",
        wrong.map_or("PASS ".to_owned(), |w| format!("FAIL {w}: ")),
        drawn.started,
        drawn.live,
        drawn.squares,
        plain.squares,
        plain.live,
    );
    Ok(wrong.is_none())
}

/// Template `id` and everything its links set off, each with its place and
/// turn in `id`'s frame (each link's is in its parent's), `id` first, each
/// template once.
pub(crate) fn link_tree(
    id: u32,
    links: &HashMap<u32, Vec<m2_engine::lights::Link>>,
) -> Vec<(u32, Vec3, Quat)> {
    let mut out = vec![(id, Vec3::ZERO, Quat::IDENTITY)];
    let mut level = out.clone();
    for _ in 0..LINK_DEPTH {
        let mut next = Vec::new();
        for (t, at, turn) in level {
            for l in links.get(&t).map_or(&[][..], Vec::as_slice) {
                if out.iter().all(|&(c, ..)| c != l.child) {
                    let placed = (l.child, at + turn * l.offset, turn * l.turn);
                    out.push(placed);
                    next.push(placed);
                }
            }
        }
        level = next;
    }
    out
}

/// The runs of one blend in `sprites` (sorted back to front): `(first,
/// end, glow)` of each, in order; each is one draw.
fn runs(sprites: &[Sprite]) -> Vec<(usize, usize, bool)> {
    let mut out = Vec::new();
    let mut first = 0;
    while first < sprites.len() {
        let glow = sprites[first].glow;
        let mut end = first + 1;
        while end < sprites.len() && sprites[end].glow == glow {
            end += 1;
        }
        out.push((first, end, glow));
        first = end;
    }
    out
}

/// The light `lights` throw on a point: each one's colour times its
/// reach there (1 within `inner`, 0 at `outer`).
fn sprite_light(lights: &[PointLight], at: Vec3) -> Vec3 {
    lights
        .iter()
        .filter(|l| l.outer > 0.0)
        .map(|l| {
            let d = l.position.distance(at);
            let reach = ((l.outer - d) / (l.outer - l.inner).max(1e-3)).clamp(0.0, 1.0);
            l.color * reach
        })
        .sum()
}

/// Sprite `s` as four vertices facing the camera (`right`, `up`).
fn quad(out: &mut Vec<f32>, s: &Sprite, right: Vec3, up: Vec3, light: Vec3) {
    let (sin, cos) = s.turn.sin_cos();
    // The corners at plus or minus half the width, as the game's particle
    // vertex shaders put them (the PC's 346; the 360's PgFXVP).
    let half = s.size * 0.5;
    let r = (right * cos + up * sin) * half;
    let u = (up * cos - right * sin) * half;
    let [l, t, w, h] = s.uv;
    let shade = if s.glow { 1.0 } else { SHADE };
    let [cr, cg, cb, ca] = s.colour;
    let colour = [
        cr * (shade + light.x),
        cg * (shade + light.y),
        cb * (shade + light.z),
        ca,
    ];
    for (corner, uv) in [
        (-r + u, [l, t]),
        (r + u, [l + w, t]),
        (r - u, [l + w, t + h]),
        (-r - u, [l, t + h]),
    ] {
        let p = s.at + corner;
        out.extend([p.x, p.y, p.z, uv[0], uv[1]]);
        out.extend(colour);
    }
}

/// A draw of 0 to 1 for the `n`th effect object: even over any run of
/// them.
fn spread_of(n: u64) -> f32 {
    (n as f64 * 0.618_033_988_749_894_9).fract() as f32
}

/// Whether the held effect `key`, asked for at `now` (seconds), comes
/// into being afresh: when it was not asked for in the last [`HOLD`]
/// seconds, the time a held effect outlives its last ask. Records the
/// ask. Inferred: a held effect stands for the 360's emitter object
/// living on while its state lasts, so it is created, and heard, once.
fn fresh_hold<K: std::hash::Hash + Eq>(asks: &mut HashMap<K, f32>, key: K, now: f32) -> bool {
    let fresh = asks.get(&key).is_none_or(|&at| now - at > HOLD);
    asks.insert(key, now);
    fresh
}

/// The `GenericLOD` stand-in an effect of template `id`, `away` m from the
/// camera, shows for itself: none when that one would never end by itself
/// (a smoke plume's: the port has nothing that takes it away with its
/// owner, GAPS.md).
fn shown_stand_in(templates: &Templates, id: u32, away: f32) -> Option<u32> {
    let band = m2_engine::particles::stand_in(templates.lod_bands.get(&id)?, away)?;
    let ends = |r: &m2_engine::particles::EffectRun| r.auto_delete;
    templates
        .effect_runs
        .get(&band)
        .is_some_and(|r| !r.is_empty() && r.iter().all(ends))
        .then_some(band)
}

/// [`ParticleDraw::explosion_effects`].
fn explosion_effects(lib: &Library, templates: &Templates) -> HashMap<u32, String> {
    let explodes = |id: &u32| {
        templates
            .names
            .get(id)
            .is_some_and(|n| n.to_ascii_lowercase().contains("explosion"))
    };
    // A stand-in belongs to the templates it stands in for.
    let mut owners: HashMap<u32, Vec<u32>> = HashMap::new();
    for (&owner, bands) in &templates.lod_bands {
        for b in bands {
            owners.entry(b.template).or_default().push(owner);
        }
    }
    let mut shown = HashMap::new();
    let mut others = std::collections::HashSet::new();
    let mut ids: Vec<u32> = lib.by_template.keys().copied().collect();
    ids.sort_unstable();
    for id in ids {
        let by = std::iter::once(&id)
            .chain(owners.get(&id).into_iter().flatten())
            .find(|id| explodes(id));
        for &h in lib.of_template(id) {
            match by {
                Some(by) => {
                    shown
                        .entry(h)
                        .or_insert_with(|| templates.names[by].clone());
                }
                None => {
                    others.insert(h);
                }
            }
        }
    }
    shown.retain(|h, _| !others.contains(h));
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first smoke and the first glow a run draws build no pipeline:
    /// with no list from an earlier run, they were built ahead. (What a
    /// build took, timed outside the game:
    /// `docs/fidelity/gaps/strike-first-use-stalls.md`.)
    #[test]
    fn a_first_runs_first_smoke_and_glow_build_no_pipeline() {
        use m2_render::gpu::WgpuBackend;
        let mut backend = match WgpuBackend::headless(64, 64) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("skipping: no GPU adapter ({e})");
                return;
            }
        };
        let dir = std::env::temp_dir().join(format!("m2-first-sprites-{}", std::process::id()));
        crate::warmup::set_dir(dir.clone());
        crate::warmup::start(&mut backend, true);
        let texture = backend
            .create_texture(
                &m2_render::TextureDesc {
                    width: 1,
                    height: 1,
                    format: m2_render::TextureFormat::Rgba8Srgb,
                },
                &[&[255; 4]],
            )
            .unwrap();
        let mut draw = ParticleDraw::new(
            &mut backend,
            &mut MaterialCache::default(),
            Library::default(),
            texture,
        )
        .unwrap();
        let sprite = |glow, z| Sprite {
            at: Vec3::new(0.0, 0.0, z),
            size: 1.0,
            turn: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            colour: [1.0; 4],
            glow,
        };
        draw.sprites = vec![sprite(false, -6.0), sprite(true, -5.0)];
        let view = View::perspective(Vec3::ZERO, Vec3::NEG_Z, 1.0, 1.0, 1.0, 100.0);
        let mut queue = DrawQueue::new();
        let _ = backend.take_pipeline_work();
        backend.begin_frame(&view).unwrap();
        draw.queue_sprites(&mut backend, &mut queue, &view).unwrap();
        let drawn = queue.flush(&view, &mut backend).unwrap().draws;
        backend.end_frame().unwrap();
        let made = backend.take_pipeline_work().made;
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!((drawn, made), (2, 0), "(draws, pipelines they built)");
    }

    fn puff(glow: bool, at: Vec3, size: f32) -> Sprite {
        let c = if glow { 1.0 } else { 0.0 };
        Sprite {
            at,
            size,
            turn: 0.0,
            uv: [0.0, 0.0, 1.0, 1.0],
            colour: [c, c, c, 1.0],
            glow,
        }
    }

    fn drawer(backend: &mut dyn RenderBackend) -> ParticleDraw {
        let desc = m2_render::TextureDesc {
            width: 1,
            height: 1,
            format: m2_render::TextureFormat::Rgba8Srgb,
        };
        let atlas = backend.create_texture(&desc, &[&[255; 4]]).unwrap();
        let mut cache = MaterialCache::default();
        ParticleDraw::new(backend, &mut cache, Library::default(), atlas).unwrap()
    }

    /// Smoke and flame mixed in a column, off the middle of the view, as
    /// the camera turns: every run is drawn in the order the sprites were
    /// sorted in, farthest along the view first, and as long as no two
    /// sprites change places the order stays as it is.
    #[test]
    fn smoke_and_glow_keep_their_order_as_the_camera_turns() {
        let mut backend = m2_render::RecordingBackend::new();
        let mut draw = drawer(&mut backend);
        // Even over a 3 m column, no two alike.
        let part = |k: usize, step: f32| (k as f32 * step).fract() - 0.5;
        let column: Vec<Sprite> = (0..100)
            .map(|k| {
                let off = Vec3::new(part(k, 0.618_034), part(k, 0.414_214), part(k, 0.732_051));
                puff(k % 3 == 0, Vec3::new(6.0, 0.0, -10.0) + off * 3.0, 1.0)
            })
            .collect();
        for turn in 0..120 {
            let angle = (turn as f32 * 0.05).to_radians();
            let forward = Vec3::new(angle.sin(), 0.0, -angle.cos());
            let view = View::perspective(Vec3::ZERO, forward, 1.2, 1.0, 0.2, 1000.0);
            draw.sprites = column.clone();
            let mut queue = DrawQueue::new();
            let before = backend.draws().count();
            backend.begin_frame(&view).unwrap();
            draw.queue_sprites(&mut backend, &mut queue, &view).unwrap();
            queue.flush(&view, &mut backend).unwrap();
            backend.end_frame().unwrap();
            let firsts: Vec<u32> = (backend.draws().skip(before))
                .map(|d| match d.geometry {
                    Geometry::Indexed { first, .. } => first,
                    Geometry::Vertices { first, .. } => first,
                })
                .collect();
            assert!(firsts.len() > 10, "{} runs", firsts.len());
            assert!(firsts.is_sorted(), "turned {turn}: {firsts:?}");
            let depths = draw.sprites.iter().map(|s| s.at.dot(forward));
            assert!(depths.rev().is_sorted(), "turned {turn}");
        }
    }

    /// In the picture: a flame off to the side, nearer along the view than
    /// the smoke behind it though farther from the eye, shows over that
    /// smoke, whatever puff of smoke stands in front of both elsewhere.
    #[test]
    fn a_flame_off_the_axis_shows_over_the_smoke_behind_it() {
        use m2_render::gpu::WgpuBackend;
        const SIDE: u32 = 64;
        let mut backend = match WgpuBackend::headless(SIDE, SIDE) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("skipping: no GPU adapter ({e})");
                return;
            }
        };
        let mut draw = drawer(&mut backend);
        let view = View::perspective(
            Vec3::ZERO,
            Vec3::NEG_Z,
            100f32.to_radians(),
            1.0,
            0.1,
            100.0,
        );
        let flame = puff(true, Vec3::new(8.0, 0.0, -5.0), 12.0);
        let behind = puff(false, Vec3::new(0.0, 0.0, -8.0), 10.0);
        let front = puff(false, Vec3::new(0.0, 0.0, -4.0), 1.0);
        // Half a metre right of the axis at 1 m: in the flame and the smoke
        // behind it, clear of the puff in front.
        let c = view.projection.project_point3(Vec3::new(0.5, 0.0, -1.0));
        let x = ((c.x * 0.5 + 0.5) * SIDE as f32) as usize;
        let mut shade = |sprites: Vec<Sprite>| {
            draw.sprites = sprites;
            let mut queue = DrawQueue::new();
            backend.begin_frame(&view).unwrap();
            draw.queue_sprites(&mut backend, &mut queue, &view).unwrap();
            queue.flush(&view, &mut backend).unwrap();
            backend.end_frame().unwrap();
            let px = backend.read_pixels().unwrap();
            px[((SIDE / 2) as usize * SIDE as usize + x) * 4]
        };
        let smoke = shade(vec![behind, front]);
        let both = shade(vec![flame, behind, front]);
        assert!(
            both > smoke.saturating_add(60),
            "smoke {smoke}, with the flame {both}"
        );
    }

    /// A vehicle's splash that has deleted itself is started again while
    /// it is still in the water (0x82257B70); a wrecked part's smoke is
    /// started once (0x8222FA68).
    #[test]
    fn a_held_splash_is_put_back_when_its_time_is_up_and_a_parts_smoke_is_not() {
        let mut backend = m2_render::NullBackend::new();
        let (id, effect) = (0x8000_0001, 9);
        let templates = Templates::default();
        for (key, starts) in [(0xd000_0000_0000_0001, 3), (5 << 32, 1)] {
            let mut draw = ParticleDraw::endless(&mut backend, id, effect);
            for run in draw.lib.runs.get_mut(&id).unwrap() {
                run.auto_delete = true;
                run.duration = 1.0;
            }
            for _ in 0..25 {
                let ask = GameFx {
                    template: FxTemplate::Id(id),
                    at: Vec3::ZERO,
                    hold: Some(key),
                    turn: None,
                    owner: None,
                    surface: None,
                };
                draw.take(vec![ask], &templates);
                draw.step(0.1);
            }
            assert_eq!(draw.sim.started.get(&effect), Some(&starts), "{key:#x}");
        }
    }

    /// An explosion's effects are its own and its stand-ins'; one that a
    /// fire shows too tells nothing.
    #[test]
    fn explosion_effects_are_those_only_explosions_show() {
        use m2_engine::particles::LodBand;
        let lib = Library {
            by_template: [(1, vec![100, 101]), (2, vec![102]), (3, vec![101, 103])].into(),
            ..Library::default()
        };
        let templates = Templates {
            names: [
                (1, "fx_Explosion_Large".to_owned()),
                (2, "far".to_owned()),
                (3, "fire".to_owned()),
            ]
            .into(),
            lod_bands: [(
                1,
                vec![LodBand {
                    start: 0.0,
                    end: 50.0,
                    template: 2,
                }],
            )]
            .into(),
            ..Templates::default()
        };
        let mut shown: Vec<u32> = explosion_effects(&lib, &templates).into_keys().collect();
        shown.sort_unstable();
        assert_eq!(shown, [100, 102]);
    }

    /// A tree top's fire shows nothing itself and lives as long as its
    /// stand-in (`GenericLOD`); one that deletes itself its `Duration` give
    /// or take its `DurationVar`; any other stays.
    #[test]
    fn an_effect_goes_when_its_time_or_its_stand_ins_is_up() {
        use m2_engine::particles::{EffectRun, LodBand, stand_in};
        let run = |duration, var, auto_delete| {
            vec![EffectRun {
                duration,
                var,
                auto_delete,
                per_metre: 0.0,
                mesh: None,
            }]
        };
        let band = |start, end, template| LodBand {
            start,
            end,
            template,
        };
        let bands = vec![band(0.0, 50.0, 11), band(50.0, 1000.0, 12)];
        let templates = Templates {
            effect_runs: [
                (1, run(15.0, 5.0, true)),
                (2, run(10.0, 0.0, false)),
                (11, run(7.5, 2.5, true)),
                (12, run(7.5, 2.5, true)),
            ]
            .into(),
            lod_bands: [(10, bands.clone())].into(),
            ..Templates::default()
        };
        assert_eq!(effect_end(&templates, 1, 0.0), EffectEnd::After(20.0));
        assert_eq!(effect_end(&templates, 1, 1.0), EffectEnd::After(10.0));
        assert_eq!(effect_end(&templates, 2, 0.5), EffectEnd::Never);
        assert_eq!(effect_end(&templates, 10, 0.5), EffectEnd::After(7.5));
        assert_eq!(stand_in(&bands, 49.0), Some(11));
        assert_eq!(stand_in(&bands, 50.0), Some(12));
        assert_eq!(stand_in(&bands, 1000.0), None);
        // It shows the one for its distance.
        assert_eq!(shown_stand_in(&templates, 10, 20.0), Some(11));
        assert_eq!(shown_stand_in(&templates, 10, 80.0), Some(12));
        assert_eq!(shown_stand_in(&templates, 1, 20.0), None);
        // One whose stand-in never ends shows none.
        let endless = Templates {
            effect_runs: [(21, run(10.0, 0.0, false))].into(),
            lod_bands: [(20, vec![band(0.0, 50.0, 21)])].into(),
            ..Templates::default()
        };
        assert_eq!(shown_stand_in(&endless, 20, 20.0), None);
    }

    #[test]
    fn a_held_effect_comes_into_being_once_while_asked_for() {
        let mut asks = HashMap::new();
        assert!(fresh_hold(&mut asks, 7, 0.0));
        assert!(!fresh_hold(&mut asks, 7, 0.3));
        assert!(!fresh_hold(&mut asks, 7, 0.6));
        // Another source's is its own.
        assert!(fresh_hold(&mut asks, 8, 0.6));
        // Asked for again after it went out: anew.
        assert!(fresh_hold(&mut asks, 7, 0.6 + HOLD + 0.1));
    }

    #[test]
    fn a_quad_faces_the_camera_and_covers_its_atlas_cell() {
        let s = Sprite {
            at: Vec3::new(1.0, 2.0, 3.0),
            size: 2.0,
            turn: 0.0,
            uv: [0.25, 0.5, 0.125, 0.25],
            colour: [2.0, 1.0, 0.5, 0.75],
            glow: true,
        };
        let mut v = Vec::new();
        quad(&mut v, &s, Vec3::X, Vec3::Y, Vec3::ZERO);
        assert_eq!(v.len(), 4 * VERTEX);
        // Top left, then clockwise; 1 m each way from the middle of a 2 m
        // sprite.
        assert_eq!(&v[0..5], &[0.0, 3.0, 3.0, 0.25, 0.5]);
        assert_eq!(
            &v[2 * VERTEX..2 * VERTEX + 5],
            &[2.0, 1.0, 3.0, 0.375, 0.75]
        );
        // A glow keeps its colour; a blended one is shaded.
        assert_eq!(&v[5..9], &[2.0, 1.0, 0.5, 0.75]);
        let mut b = Vec::new();
        quad(
            &mut b,
            &Sprite { glow: false, ..s },
            Vec3::X,
            Vec3::Y,
            Vec3::ZERO,
        );
        assert_eq!(b[5], 2.0 * SHADE);
    }

    /// Sorted back to front, a glow between two smokes makes three runs;
    /// neighbours of one blend share a run.
    /// `Explosion (Grenade)` (1) sets off its flash (2), its light 2 m up
    /// (3) and its frag explosion (4), which links back to the flash and
    /// on to its own debris 1 m along x (5): each once, offsets added.
    #[test]
    fn a_templates_links_set_off_a_tree_each_once() {
        use m2_engine::lights::Link;
        let link = |child, offset| Link {
            child,
            offset,
            turn: Quat::IDENTITY,
        };
        let links = HashMap::from([
            (
                1,
                vec![
                    link(2, Vec3::ZERO),
                    link(3, Vec3::Y * 2.0),
                    link(4, Vec3::ZERO),
                ],
            ),
            (4, vec![link(2, Vec3::ZERO), link(5, Vec3::X)]),
            (5, vec![link(1, Vec3::ZERO)]),
        ]);
        assert_eq!(
            link_tree(1, &links),
            vec![
                (1, Vec3::ZERO, Quat::IDENTITY),
                (2, Vec3::ZERO, Quat::IDENTITY),
                (3, Vec3::Y * 2.0, Quat::IDENTITY),
                (4, Vec3::ZERO, Quat::IDENTITY),
                (5, Vec3::X, Quat::IDENTITY),
            ]
        );
        assert_eq!(link_tree(9, &links), vec![(9, Vec3::ZERO, Quat::IDENTITY)]);
    }

    /// The RPG's flash (1) links its back blast (2) 1 m behind it, turned a
    /// quarter about x (from samples): the blast's +Y, the way its
    /// particles go, points back out of the tube. What that one links is
    /// placed in its turned frame.
    #[test]
    fn a_link_turns_what_it_sets_off() {
        use m2_engine::lights::Link;
        let h = std::f32::consts::FRAC_1_SQRT_2;
        let back = Link {
            child: 2,
            offset: Vec3::NEG_Z,
            turn: Quat::from_xyzw(h, 0.0, 0.0, -h),
        };
        let on = Link {
            child: 3,
            offset: Vec3::Y,
            turn: Quat::IDENTITY,
        };
        let links = HashMap::from([(1, vec![back]), (2, vec![on])]);
        let tree = link_tree(1, &links);
        let (_, at, turn) = tree[1];
        assert_eq!(at, Vec3::NEG_Z);
        assert!((turn * Vec3::Y).distance(Vec3::NEG_Z) < 1e-5);
        assert!(tree[2].1.distance(Vec3::NEG_Z * 2.0) < 1e-5);
    }

    /// A 12-times-white flash 6 m across lights smoke beside it fully,
    /// half-way out by half, and none past its reach; an unlit slot adds
    /// nothing.
    #[test]
    fn smoke_takes_the_flash_by_its_reach() {
        let flash = PointLight {
            position: Vec3::new(0.0, 2.0, 0.0),
            color: Vec3::splat(12.0),
            inner: 0.0,
            outer: 6.0,
        };
        let lights = [flash, PointLight::default()];
        assert_eq!(sprite_light(&lights, flash.position), Vec3::splat(12.0));
        assert!((sprite_light(&lights, Vec3::new(3.0, 2.0, 0.0)).x - 6.0).abs() < 1e-4);
        assert_eq!(sprite_light(&lights, Vec3::new(0.0, 9.0, 0.0)), Vec3::ZERO);
    }

    #[test]
    fn runs_split_the_sorted_sprites_by_blend() {
        let s = |glow: bool| Sprite {
            at: Vec3::ZERO,
            size: 1.0,
            turn: 0.0,
            uv: [0.0; 4],
            colour: [1.0; 4],
            glow,
        };
        let sprites = [s(false), s(false), s(true), s(false), s(true), s(true)];
        assert_eq!(
            runs(&sprites),
            vec![(0, 2, false), (2, 3, true), (3, 4, false), (4, 6, true)]
        );
        assert!(runs(&[]).is_empty());
    }

    /// `--papers-check` on a made-up effect kept as the papers are, on the
    /// ground about the camera: it gives papers off, they pass with the
    /// emitter named as a model's, and fail as squares without.
    #[test]
    fn the_papers_check_sees_papers_and_fails_them_as_squares() {
        let (id, effect) = (0x8000_0001, 9);
        let mut draw = ParticleDraw::endless(&mut m2_render::NullBackend::new(), id, effect);
        let e = &mut draw.lib.effects.get_mut(&effect).unwrap().emitters[0];
        e.colour = vec![m2_assets::effect::ColourKey {
            bgra: [255; 4],
            intensity: 1.0,
            unknown_6: 0.0,
        }];
        let mut templates = Templates {
            names: HashMap::from([(id, "papers".to_owned())]),
            model_emitters: HashMap::from([(id, vec![1])]),
            ..Templates::default()
        };
        let papers = m2_engine::atmosphere::AmbientEffect {
            kind: 1,
            template: m2_assets::name_hash("papers"),
            radius: 25.0,
            height: 0.5,
            variance: 0.25,
        };
        let drawn = draw.papers_about_her(papers, &templates);
        templates.model_emitters.clear();
        let plain = draw.papers_about_her(papers, &templates);
        assert!(drawn.live > 0, "{drawn:?}");
        assert_eq!((drawn.started, drawn.squares), (1, 0));
        assert_eq!((plain.started, plain.squares), (1, plain.live));
        assert_eq!(papers_fault(drawn, plain), None);
        // The fix undone: the models' names have no effect.
        assert_eq!(papers_fault(plain, plain), Some("papers drawn as squares"));
    }

    #[test]
    fn the_papers_check_cannot_pass_without_papers() {
        let of = |started, live, squares| Papers {
            started,
            live,
            squares,
        };
        let (good, plain) = (of(1, 12, 0), of(1, 11, 11));
        assert_eq!(papers_fault(good, plain), None);
        // What both rides of 2027-01-01 counted.
        assert!(papers_fault(of(1, 0, 0), of(1, 0, 0)).is_some());
        assert!(papers_fault(of(0, 0, 0), plain).is_some());
        assert!(papers_fault(of(1, 0, 0), plain).is_some());
        assert!(papers_fault(good, of(1, 11, 0)).is_some(), "never squares");
        assert!(papers_fault(of(1, 12, 1), plain).is_some());
    }

    /// In the picture: an ambient effect whose emitter the game draws as a
    /// model leaves the middle of the view as it was, where its white
    /// squares stood; one without such a record still shows there.
    #[test]
    fn ambient_papers_draw_no_white_squares_round_the_camera() {
        use m2_engine::atmosphere::AmbientEffect;
        use m2_render::gpu::WgpuBackend;
        const SIDE: u32 = 64;
        let mut backend = match WgpuBackend::headless(SIDE, SIDE) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("skipping: no GPU adapter ({e})");
                return;
            }
        };
        let mut middle = |shown: bool, model_emitters: HashMap<u32, Vec<u32>>| {
            let (id, effect) = (0x8000_0001, 9);
            let mut draw = ParticleDraw::endless(&mut backend, id, effect);
            let e = &mut draw.lib.effects.get_mut(&effect).unwrap().emitters[0];
            e.colour = vec![m2_assets::effect::ColourKey {
                bgra: [255; 4],
                intensity: 1.0,
                unknown_6: 0.0,
            }];
            let templates = Templates {
                names: HashMap::from([(id, "papers".to_owned())]),
                model_emitters,
                ..Templates::default()
            };
            // All of it in a point 5 m in front of the camera.
            let papers = AmbientEffect {
                kind: 0,
                template: m2_assets::name_hash("papers"),
                radius: 0.0,
                height: 0.0,
                variance: 0.0,
            };
            let ahead = Vec3::NEG_Z * 5.0;
            draw.set_camera(ahead, Vec3::X, Vec3::Y, Vec3::NEG_Z);
            assert_eq!(draw.set_ambient(&[papers], &templates), 1);
            draw.step(0.04);
            assert!(draw.live() > 0);
            let view = View::perspective(Vec3::ZERO, Vec3::NEG_Z, 0.2, 1.0, 0.1, 100.0);
            let mut queue = DrawQueue::new();
            backend.begin_frame(&view).unwrap();
            if shown {
                draw.draw(&mut backend, &mut queue, &view).unwrap();
            }
            queue.flush(&view, &mut backend).unwrap();
            backend.end_frame().unwrap();
            let px = backend.read_pixels().unwrap();
            let at = ((SIDE / 2 * SIDE + SIDE / 2) * 4) as usize;
            [px[at], px[at + 1], px[at + 2]]
        };
        let empty = middle(false, HashMap::new());
        let squares = middle(true, HashMap::new());
        let model = middle(true, HashMap::from([(0x8000_0001, vec![1])]));
        assert!(squares[0] > empty[0] + 40, "{squares:?} over {empty:?}");
        assert_eq!(model, empty, "squares: {squares:?}");
    }
}
