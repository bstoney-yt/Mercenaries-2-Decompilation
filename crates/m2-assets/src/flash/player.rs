//! A movie played: its timelines frame by frame, each sprite instance
//! with a playhead of its own.
//!
//! A [`Library`] holds what a movie defines: shapes (with their meshes),
//! the timelines of its sprites and of the movie itself (each frame's
//! placements, removals and scripts, and the frames' labels), the images
//! it names, its text fields and the symbols it exports by name.
//!
//! A [`Player`] keeps the instances on stage in an arena of [`Clip`]s:
//! the movie's own timeline at the root, and under each sprite instance
//! what its timeline (or a script) has placed, by depth. [`Player::step`]
//! advances every playing timeline at the movie's frame rate, looping at
//! the end; [`Player::goto`] moves a playhead: forward by applying the
//! frames passed, backward by clearing what the timeline placed and
//! replaying from the first frame. Only the frame landed on queues its
//! scripts ([`Player::take_scripts`]), as the Flash player runs them.
//! [`Player::draw`] lays out what is on stage as triangles.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use super::text::{EditText, Font, FontBook, layout};
use super::{
    Bits, ColourTransform, Corners, Fill, GradientImage, Image, Matrix, MorphShape, Shape,
    ShapeTriangle, Triangle, bounds, draw_shape, tags,
};
use crate::gfx::{Character, Movie, tag};

/// What a frame of a timeline does, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    Place(Place),
    Remove(u16),
    /// A script (`DoAction`): its action bytes.
    Script(Rc<[u8]>),
}

/// A `PlaceObject`: a new character at a depth, or the one there changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    pub depth: u16,
    pub character: Option<u16>,
    pub matrix: Option<Matrix>,
    pub colour: Option<ColourTransform>,
    pub name: Option<String>,
    pub clip_depth: Option<u16>,
    /// `PlaceObject3`'s blend mode, if set: 1 normal, 2 layer, 3 multiply,
    /// 4 screen, 5 lighten, 6 darken, 7 difference, 8 add, 9 subtract,
    /// 10 invert, 11 alpha, 12 erase, 13 overlay, 14 hard light.
    pub blend: Option<u8>,
    /// `PlaceObject3`'s filters, by id: 0 drop shadow, 1 blur, 2 glow,
    /// 3 bevel, 4 gradient glow, 5 convolution, 6 colour matrix, 7
    /// gradient bevel (not drawn; listed for the census).
    pub filters: Vec<u8>,
    /// A morph shape's point between its start (0) and end (65535).
    pub ratio: Option<u16>,
    /// Changes the character at the depth (with `character`, replaces it).
    pub moving: bool,
}

/// A timeline: what each frame does, and the frames' labels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    pub frames: Vec<Vec<Control>>,
    pub labels: HashMap<String, usize>,
}

impl Timeline {
    /// Reads a timeline's tags.
    pub fn parse(tags: &[(u16, &[u8])]) -> Timeline {
        let mut t = Timeline {
            frames: vec![Vec::new()],
            labels: HashMap::new(),
        };
        for &(code, data) in tags {
            let frame = t.frames.len() - 1;
            let controls = &mut t.frames[frame];
            match code {
                tag::SHOW_FRAME => t.frames.push(Vec::new()),
                tag::FRAME_LABEL => {
                    let name = Bits::new(data).cstr();
                    t.labels.entry(name.to_ascii_lowercase()).or_insert(frame);
                }
                tag::PLACE_OBJECT => controls.push(Control::Place(place1(data))),
                tag::PLACE_OBJECT2 | tag::PLACE_OBJECT3 => {
                    controls.push(Control::Place(place23(data, code == tag::PLACE_OBJECT3)));
                }
                tag::REMOVE_OBJECT => {
                    let mut b = Bits::new(data);
                    b.u16();
                    controls.push(Control::Remove(b.u16()));
                }
                tag::REMOVE_OBJECT2 => controls.push(Control::Remove(Bits::new(data).u16())),
                tag::DO_ACTION => controls.push(Control::Script(data.into())),
                _ => {}
            }
        }
        // What follows the last ShowFrame is no frame.
        if t.frames.len() > 1 && t.frames.last().is_some_and(Vec::is_empty) {
            t.frames.pop();
        }
        t
    }

    /// The frame a label (any case) or a number (1-based) names.
    pub fn frame_of(&self, label: &str) -> Option<usize> {
        self.labels
            .get(&label.to_ascii_lowercase())
            .copied()
            .or_else(|| {
                label
                    .trim()
                    .parse::<usize>()
                    .ok()
                    .map(|n| n.saturating_sub(1))
            })
    }
}

fn place1(data: &[u8]) -> Place {
    let mut b = Bits::new(data);
    let character = b.u16();
    let depth = b.u16();
    let matrix = b.matrix();
    let colour = (!b.done()).then(|| b.cxform(false));
    Place {
        depth,
        character: Some(character),
        matrix: Some(matrix),
        colour,
        ..Place::default()
    }
}

fn place23(data: &[u8], three: bool) -> Place {
    let mut b = Bits::new(data);
    let flags = b.u8();
    let flags3 = if three { b.u8() } else { 0 };
    let depth = b.u16();
    if three && (flags3 & 8 != 0 || (flags3 & 16 != 0 && flags & 2 != 0)) {
        b.cstr();
    }
    let character = (flags & 2 != 0).then(|| b.u16());
    let matrix = (flags & 4 != 0).then(|| b.matrix());
    let colour = (flags & 8 != 0).then(|| b.cxform(true));
    let ratio = (flags & 16 != 0).then(|| b.u16());
    let name = (flags & 32 != 0).then(|| b.cstr());
    let clip_depth = (flags & 64 != 0).then(|| b.u16());
    let filters = if flags3 & 1 != 0 {
        read_filters(&mut b)
    } else {
        Vec::new()
    };
    let blend = (flags3 & 2 != 0).then(|| b.u8());
    Place {
        depth,
        character,
        matrix,
        colour,
        name,
        clip_depth,
        blend,
        filters,
        ratio,
        moving: flags & 1 != 0,
    }
}

/// Reads a `PlaceObject3`'s filter list: the filters' ids.
fn read_filters(b: &mut Bits) -> Vec<u8> {
    let mut ids = Vec::new();
    for _ in 0..b.u8() {
        let id = b.u8();
        ids.push(id);
        let len = match id {
            0 => 23,
            1 => 9,
            2 => 15,
            3 => 27,
            4 | 7 => {
                let n = usize::from(b.u8());
                5 * n + 19
            }
            5 => {
                let (x, y) = (usize::from(b.u8()), usize::from(b.u8()));
                8 + 4 * x * y + 5
            }
            6 => 80,
            _ => return ids,
        };
        for _ in 0..len {
            b.u8();
        }
    }
    ids
}

/// A morph shape drawn at one ratio: the shape and its mesh.
pub type MorphMesh = Rc<(Shape, Vec<ShapeTriangle>)>;

/// What a movie defines.
#[derive(Clone, Debug, Default)]
pub struct Library {
    pub size: [f32; 2],
    pub frame_rate: f32,
    pub shapes: HashMap<u16, (Shape, Vec<ShapeTriangle>)>,
    /// Morph shapes, and the shapes (with meshes) drawn of them at the
    /// ratios placed so far.
    pub morphs: HashMap<u16, MorphShape>,
    pub morphed: RefCell<HashMap<(u16, u16), MorphMesh>>,
    pub sprites: HashMap<u16, Rc<Timeline>>,
    pub images: HashMap<u16, Image>,
    /// Images it defines that aren't drawn: bitmaps embedded in the movie,
    /// and parts of images it doesn't name.
    pub missing_images: Vec<u16>,
    pub texts: HashMap<u16, EditText>,
    /// Fonts by character id: defined here, or imported (by name).
    pub fonts: HashMap<u16, Font>,
    /// Symbols exported by name (`attachMovie`'s linkage names), any case.
    pub exports: HashMap<String, u16>,
    /// Fonts imported from other movies: character id, exported name.
    pub font_imports: Vec<(u16, String)>,
    /// `DoInitAction` scripts: the sprite they belong to, and the bytes.
    pub init_scripts: Vec<(u16, Rc<[u8]>)>,
    pub root: Rc<Timeline>,
    /// The exporter's textures for its gradients, by gradient number, when
    /// its exporter info says gradients were exported (flag 0x02).
    pub gradient_images: HashMap<u16, GradientImage>,
    /// Gradient records its shapes have read so far.
    pub(super) gradients_read: u16,
}

impl Library {
    /// A shape of this movie's drawn through `matrix` and `colour`, its
    /// bitmap fills from the images the movie names ([`super::draw_shape`]).
    pub fn draw_shape(
        &self,
        shape: &Shape,
        mesh: &[ShapeTriangle],
        matrix: &Matrix,
        colour: &ColourTransform,
        out: &mut Vec<Triangle>,
    ) {
        draw_shape(shape, mesh, &self.images, matrix, colour, None, out);
    }

    /// What `movie` defines.
    pub fn new(movie: &Movie) -> Self {
        let (w, h) = movie.frame_size.size_px();
        let mut lib = Library {
            size: [w, h],
            frame_rate: if movie.frame_rate > 0.0 {
                movie.frame_rate
            } else {
                30.0
            },
            ..Library::default()
        };
        let summary = movie.summary();
        for (id, c) in &summary.characters {
            if let Character::ExternalImage(e) = c {
                let stem = e
                    .file_name
                    .rsplit_once('.')
                    .map_or(e.file_name.as_str(), |(s, _)| s);
                let texture = if stem.is_empty() {
                    e.export_name.clone()
                } else {
                    stem.to_owned()
                };
                lib.images.insert(
                    *id,
                    Image {
                        texture,
                        width: f32::from(e.width),
                        height: f32::from(e.height),
                        part: [0.0, 0.0, 1.0, 1.0],
                    },
                );
            }
        }
        // Parts of those images (left, top, right, bottom in its pixels).
        for (id, c) in &summary.characters {
            if let Character::SubImage { image, rect } = c
                && let Some(whole) = lib.images.get(image).cloned()
            {
                let [l, t, r, b] = rect.map(f32::from);
                let (w, h) = (whole.width.max(1.0), whole.height.max(1.0));
                lib.images.insert(
                    *id,
                    Image {
                        texture: whole.texture,
                        width: (r - l).max(1.0),
                        height: (b - t).max(1.0),
                        part: [l / w, t / h, r / w, b / h],
                    },
                );
            }
        }
        lib.missing_images = summary
            .characters
            .iter()
            .filter(|(id, c)| {
                matches!(c, Character::Bitmap { .. } | Character::SubImage { .. })
                    && !lib.images.contains_key(id)
            })
            .map(|(id, _)| *id)
            .collect();
        for (id, name) in summary.exports {
            lib.exports.insert(name.to_ascii_lowercase(), id);
        }
        for (_, id, name) in summary.imports {
            lib.font_imports.push((id, name));
        }
        // The exporter's gradient textures stand in for the movie's
        // gradients when its flags say so (0x8279A640, 0x827864C8).
        let exported = summary.exporter.as_ref().is_some_and(|x| x.1 & 2 != 0);
        if exported {
            for t in movie
                .tags
                .iter()
                .filter(|t| t.code == tag::GFX_DEFINE_EXTERNAL_GRADIENT)
            {
                if let Some((id, image)) = external_gradient(movie.data(t)) {
                    lib.gradient_images.insert(id, image);
                }
            }
        }
        let tags: Vec<(u16, &[u8])> = movie.tags.iter().map(|t| (t.code, movie.data(t))).collect();
        lib.add(&tags);
        lib.root = Rc::new(Timeline::parse(&tags));
        lib
    }

    /// Morph shape `id` at `ratio` (0 to 65535), meshed once per ratio.
    pub fn morph(&self, id: u16, ratio: u16) -> Option<MorphMesh> {
        let morph = self.morphs.get(&id)?;
        let mut cache = self.morphed.borrow_mut();
        let made = cache.entry((id, ratio)).or_insert_with(|| {
            let shape = morph.at(f32::from(ratio) / 65535.0);
            let mesh = shape.mesh();
            Rc::new((shape, mesh))
        });
        Some(Rc::clone(made))
    }

    /// The characters defined in `tags`.
    fn add(&mut self, tags: &[(u16, &[u8])]) {
        for &(code, data) in tags {
            let version = match code {
                tag::DEFINE_SHAPE => 1,
                tag::DEFINE_SHAPE2 => 2,
                tag::DEFINE_SHAPE3 => 3,
                tag::DEFINE_SHAPE4 => 4,
                tag::DEFINE_SPRITE => {
                    let Some(id) = data.get(..2).map(|b| u16::from_le_bytes([b[0], b[1]])) else {
                        continue;
                    };
                    let inner = self::tags(data.get(4..).unwrap_or(&[]));
                    self.add(&inner);
                    self.sprites.insert(id, Rc::new(Timeline::parse(&inner)));
                    continue;
                }
                tag::DEFINE_EDIT_TEXT => {
                    if let Some((id, t)) = EditText::parse(data) {
                        self.texts.insert(id, t);
                    }
                    continue;
                }
                tag::DEFINE_FONT3 | tag::DEFINE_FONT2 => {
                    if let Some((id, f)) = Font::parse(data) {
                        self.fonts.insert(id, f);
                    }
                    continue;
                }
                tag::DEFINE_MORPH_SHAPE | tag::DEFINE_MORPH_SHAPE2 => {
                    let (id, morph) = MorphShape::parse(data, code == tag::DEFINE_MORPH_SHAPE2);
                    self.morphs.insert(id, morph);
                    continue;
                }
                tag::DO_INIT_ACTION => {
                    if let Some(id) = data.get(..2).map(|b| u16::from_le_bytes([b[0], b[1]])) {
                        self.init_scripts.push((id, data[2..].into()));
                    }
                    continue;
                }
                _ => continue,
            };
            let (id, mut shape) = Shape::parse(data, version);
            for f in &mut shape.fills {
                if let Fill::Gradient(g) = f {
                    let n = self.gradients_read.wrapping_add(g.index);
                    g.image = self.gradient_images.get(&n).cloned();
                }
            }
            self.gradients_read = self.gradients_read.wrapping_add(shape.gradients);
            let mesh = shape.mesh();
            self.shapes.insert(id, (shape, mesh));
        }
    }
}

/// A `DefineExternalGradient` tag's gradient number and texture: the
/// number, the bitmap format, the size and the file's name (a length byte
/// and its characters).
fn external_gradient(data: &[u8]) -> Option<(u16, GradientImage)> {
    let word = |i: usize| data.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let id = word(0)?;
    let size = word(4)?;
    let len = usize::from(*data.get(6)?);
    let name = std::str::from_utf8(data.get(7..7 + len)?).ok()?;
    let texture = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    Some((
        id,
        GradientImage {
            texture: texture.to_owned(),
            size,
        },
    ))
}

/// Where scripts see the timeline's depths: depth 1 of a timeline is
/// -16383 to them, leaving 0 and up to what they place.
pub const TIMELINE_DEPTH: i32 = -16384;

/// An instance on stage, by its index in the player's arena.
pub type ClipId = usize;

/// What an instance shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// A sprite or the movie: a timeline (or none, for one a script made).
    Sprite,
    Shape(u16),
    /// A morph shape, drawn at the clip's ratio.
    Morph(u16),
    /// A text field: its definition, and the text it shows.
    Text(u16, String),
    /// A character not drawn (a button...).
    Other,
}

/// An instance on stage.
#[derive(Clone, Debug)]
pub struct Clip {
    /// The movie it belongs to (whose characters it and its children are).
    pub lib: Rc<Library>,
    pub character: u16,
    pub kind: Kind,
    pub parent: Option<ClipId>,
    pub depth: i32,
    pub name: String,
    pub matrix: Matrix,
    pub colour: ColourTransform,
    pub visible: bool,
    pub clip_depth: Option<i32>,
    /// Its blend mode (see [`Place::blend`]), 0 if never set.
    pub blend: u8,
    /// Placed by its parent's timeline (cleared when that goes back).
    pub from_timeline: bool,
    pub timeline: Option<Rc<Timeline>>,
    /// The frame shown (0-based), and whether the playhead moves.
    pub frame: usize,
    pub playing: bool,
    /// Whether its first frame has been entered.
    pub entered: bool,
    pub children: BTreeMap<i32, ClipId>,
    /// What scripts have drawn on it (the drawing API), as triangles in
    /// its own space.
    pub drawing: Vec<Triangle>,
    /// A text field's inline images (`setImageSubstitutions`).
    pub substitutions: Vec<super::text::Substitution>,
    /// A text field's box as its scripts sized it (`_width`, `_height`,
    /// `autoSize`), in place of its definition's.
    pub text_box: Option<[f32; 4]>,
    /// A morph shape's ratio (0 to 65535), as last placed.
    pub ratio: u16,
    /// A text field fits its box to its text (`autoSize`), from its left
    /// edge (0), centre (0.5) or right edge (1), each time its text is set.
    pub auto_size: Option<f32>,
    /// A text field's `wordWrap` and `multiline` as its scripts set them,
    /// over its definition's.
    pub word_wrap: Option<bool>,
    pub multiline: Option<bool>,
}

impl Clip {
    fn new(
        lib: Rc<Library>,
        character: u16,
        kind: Kind,
        parent: Option<ClipId>,
        depth: i32,
    ) -> Self {
        Clip {
            lib,
            character,
            kind,
            parent,
            depth,
            name: String::new(),
            matrix: Matrix::IDENTITY,
            colour: ColourTransform::IDENTITY,
            visible: true,
            clip_depth: None,
            blend: 0,
            from_timeline: false,
            timeline: None,
            frame: 0,
            playing: true,
            entered: false,
            children: BTreeMap::new(),
            drawing: Vec::new(),
            substitutions: Vec::new(),
            text_box: None,
            ratio: 0,
            auto_size: None,
            word_wrap: None,
            multiline: None,
        }
    }

    /// A text field's definition, with its box, `wordWrap` and
    /// `multiline` as its scripts set them.
    pub fn text_def(&self) -> Option<Cow<'_, EditText>> {
        let Kind::Text(def, _) = &self.kind else {
            return None;
        };
        let t = self.lib.texts.get(def)?;
        if self.text_box.is_none() && self.word_wrap.is_none() && self.multiline.is_none() {
            return Some(Cow::Borrowed(t));
        }
        Some(Cow::Owned(EditText {
            bounds: self.text_box.unwrap_or(t.bounds),
            word_wrap: self.word_wrap.unwrap_or(t.word_wrap),
            multiline: self.multiline.unwrap_or(t.multiline),
            ..t.clone()
        }))
    }

    /// Frames in its timeline (1 for one without).
    pub fn frame_count(&self) -> usize {
        self.timeline.as_ref().map_or(1, |t| t.frames.len().max(1))
    }
}

/// At most this many frames are played in one [`Player::step`].
const MAX_FRAMES_PER_STEP: u32 = 4;

/// A movie on stage.
#[derive(Clone, Debug)]
pub struct Player {
    pub lib: Rc<Library>,
    pub clips: Vec<Option<Clip>>,
    pub root: ClipId,
    /// The movies loaded into levels (`_level0` the first), by level.
    pub levels: BTreeMap<i32, ClipId>,
    /// Seconds since the last frame played.
    clock: f32,
    /// Scripts due, in order: the instance they run on, the frame of its
    /// that queued them, and the bytes.
    scripts: Vec<(ClipId, usize, Rc<[u8]>)>,
    /// Sprites on their first frame since the last call, in order: their
    /// load event is due once that frame's scripts have run
    /// ([`Player::take_loaded`]).
    loaded: Vec<ClipId>,
    /// Looks up the text ids in what text fields show (`[0x129ee2f1]`), as
    /// the game's translator does when they draw; the scripts keep the ids.
    pub translate: Option<Translator>,
    /// The fonts its text is drawn with, if the scripts may measure it
    /// (`textWidth`, `textHeight`); else those are estimated.
    pub fonts: Option<Rc<FontBook>>,
    /// Where each removed (named) instance was: its level's root and the
    /// names down to it. The scripts' references to one stand for what
    /// is at that place since, as Flash's do ([`Player::now_at`]).
    gone: HashMap<ClipId, (ClipId, Vec<String>)>,
}

/// Text as drawn from text as set ([`Player::translate`]).
#[derive(Clone)]
pub struct Translator(pub Rc<dyn Fn(&str) -> String>);

impl std::fmt::Debug for Translator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Translator")
    }
}

impl Player {
    /// A player of `lib`, on its first frame.
    pub fn new(lib: Rc<Library>) -> Self {
        let mut root = Clip::new(Rc::clone(&lib), 0, Kind::Sprite, None, 0);
        root.timeline = Some(Rc::clone(&lib.root));
        let mut p = Player {
            lib,
            clips: vec![Some(root)],
            root: 0,
            levels: BTreeMap::from([(0, 0)]),
            clock: 0.0,
            scripts: Vec::new(),
            loaded: Vec::new(),
            translate: None,
            fonts: None,
            gone: HashMap::new(),
        };
        p.goto(0, 0);
        p
    }

    /// The instance now where removed instance `id` was (by its names
    /// from its level's root), if any; `id` itself while it is on stage.
    pub fn now_at(&self, id: ClipId) -> Option<ClipId> {
        if self.clip(id).is_some() {
            return Some(id);
        }
        let (root, names) = self.gone.get(&id)?;
        names
            .iter()
            .try_fold(*root, |at, name| self.child(at, name))
    }

    pub fn clip(&self, id: ClipId) -> Option<&Clip> {
        self.clips.get(id).and_then(Option::as_ref)
    }

    pub fn clip_mut(&mut self, id: ClipId) -> Option<&mut Clip> {
        self.clips.get_mut(id).and_then(Option::as_mut)
    }

    /// The scripts due since the last call, in the order they run, each
    /// with the frame of its instance that queued it.
    pub fn take_scripts(&mut self) -> Vec<(ClipId, usize, Rc<[u8]>)> {
        std::mem::take(&mut self.scripts)
    }

    /// The sprites put on their first frame since the last call, in
    /// order, for their `onLoad`. From the 360 code: a sprite's load event
    /// (its vtable's +0x60, 0x8273A128) queues event 10 (`onLoad`, the
    /// event names at 0x82B4D1D0) with its first frame's actions
    /// (0x82739558), behind them (queue level 5, or 6 with no handler yet),
    /// so a handler that frame's script sets is the one called: the PDA's
    /// map movie sets `this.onLoad` on its first frame, which places its
    /// icons and centres the map.
    pub fn take_loaded(&mut self) -> Vec<ClipId> {
        std::mem::take(&mut self.loaded)
    }

    /// Whether a frame script queued on `frame` of `id` is still due:
    /// not when a script that ran before it sent the instance to another
    /// frame (the PDA stockpile's description fades in from `_intro`,
    /// sent there as the frame its `stop()` is on comes up). Inferred
    /// from footage, where that description shows; Flash's own rule not
    /// read.
    pub fn still_on(&self, id: ClipId, frame: usize) -> bool {
        self.clip(id).is_some_and(|c| c.frame == frame)
    }

    /// Plays `dt` seconds: every playing timeline moves on a frame each
    /// 1 / frame rate, looping at its end. Returns the frames played.
    pub fn step(&mut self, dt: f32) -> u32 {
        let frame = 1.0 / self.lib.frame_rate;
        self.clock += dt.max(0.0);
        let mut played = 0;
        while self.clock >= frame {
            self.clock -= frame;
            if played == MAX_FRAMES_PER_STEP {
                self.clock = 0.0;
                break;
            }
            self.advance();
            played += 1;
        }
        played
    }

    /// One frame of every playing timeline, parents before children.
    pub fn advance(&mut self) {
        for id in self.order() {
            let Some(c) = self.clip(id) else { continue };
            if c.playing && c.timeline.is_some() {
                let n = c.frame_count();
                if n > 1 {
                    let next = (c.frame + 1) % n;
                    self.goto(id, next);
                }
            }
        }
    }

    /// Every instance on stage, parents before their children, children
    /// by depth.
    pub fn order(&self) -> Vec<ClipId> {
        let mut out = Vec::new();
        let mut stack: Vec<ClipId> = self.levels.values().rev().copied().collect();
        while let Some(id) = stack.pop() {
            let Some(c) = self.clip(id) else { continue };
            out.push(id);
            stack.extend(c.children.values().rev());
        }
        out
    }

    /// Moves `id`'s playhead to `frame` (0-based, clamped), its children
    /// placed as the timeline has them there; queues that frame's scripts.
    pub fn goto(&mut self, id: ClipId, frame: usize) {
        let Some(c) = self.clip(id) else { return };
        let Some(timeline) = c.timeline.clone() else {
            return;
        };
        let frame = frame.min(timeline.frames.len().saturating_sub(1));
        let (from, entered) = (c.frame, c.entered);
        if entered && frame == from {
            return;
        }
        // Going back, an instance the timeline has at the same depth with
        // the same character at the target frame stays (with what scripts
        // set on it, such as a text field's text), as Flash keeps it: by
        // depth, the frame its placement there was made on.
        let mut kept: HashMap<i32, usize> = HashMap::new();
        let start = if !entered || frame < from {
            let mut target: HashMap<i32, (u16, usize)> = HashMap::new();
            for (f, controls) in timeline.frames.iter().enumerate().take(frame + 1) {
                for control in controls {
                    match control {
                        Control::Place(p) => {
                            let depth = i32::from(p.depth) + TIMELINE_DEPTH;
                            if let Some(ch) = p.character
                                && (p.moving || !target.contains_key(&depth))
                            {
                                target.insert(depth, (ch, f));
                            }
                        }
                        Control::Remove(d) => {
                            target.remove(&(i32::from(*d) + TIMELINE_DEPTH));
                        }
                        Control::Script(_) => {}
                    }
                }
            }
            // What the timeline placed goes, but for those.
            let placed: Vec<(i32, ClipId)> = c
                .children
                .iter()
                .filter(|(_, k)| self.clip(**k).is_some_and(|k| k.from_timeline))
                .map(|(d, k)| (*d, *k))
                .collect();
            for (depth, child) in placed {
                let same = self.clip(child).map(|k| k.character);
                match target.get(&depth) {
                    Some(&(ch, born)) if entered && same == Some(ch) => {
                        kept.insert(depth, born);
                    }
                    _ => self.remove(id, depth, child),
                }
            }
            0
        } else {
            from + 1
        };
        for f in start..=frame {
            for control in &timeline.frames[f] {
                let depth_of = |d: u16| i32::from(d) + TIMELINE_DEPTH;
                match control {
                    Control::Place(p) => match kept.get(&depth_of(p.depth)) {
                        // Before a kept instance was placed: not its.
                        Some(&born) if f < born => {}
                        // Its placement: only what it sets.
                        Some(&born) if f == born => self.place(
                            id,
                            &Place {
                                character: None,
                                moving: true,
                                ..p.clone()
                            },
                        ),
                        _ => self.place(id, p),
                    },
                    Control::Remove(d) if kept.get(&depth_of(*d)).is_some_and(|&b| f < b) => {}
                    Control::Remove(depth) => {
                        let depth = i32::from(*depth) + TIMELINE_DEPTH;
                        if let Some(child) =
                            self.clip(id).and_then(|c| c.children.get(&depth)).copied()
                        {
                            self.remove(id, depth, child);
                        }
                    }
                    Control::Script(bytes) if f == frame => {
                        self.scripts.push((id, frame, Rc::clone(bytes)))
                    }
                    Control::Script(_) => {}
                }
            }
        }
        if let Some(c) = self.clip_mut(id) {
            c.frame = frame;
            c.entered = true;
        }
        if !entered {
            self.loaded.push(id);
        }
    }

    /// Takes `child` (at `depth`) off `parent`, and everything under it.
    pub fn remove(&mut self, parent: ClipId, depth: i32, child: ClipId) {
        // Where it was, for references to it ([`Player::now_at`]).
        let mut names = Vec::new();
        let mut root = parent;
        while let Some(c) = self.clip(root) {
            let Some(p) = c.parent else { break };
            names.push(c.name.clone());
            root = p;
        }
        names.reverse();
        if let Some(p) = self.clip_mut(parent)
            && p.children.get(&depth) == Some(&child)
        {
            p.children.remove(&depth);
        }
        // Paths through an unnamed instance name nothing.
        let mut stack = vec![(child, Some(names))];
        while let Some((id, path)) = stack.pop() {
            if let Some(c) = self.clips.get_mut(id).and_then(Option::take) {
                let path = path.filter(|_| !c.name.is_empty()).map(|mut p| {
                    p.push(c.name);
                    p
                });
                for &k in c.children.values() {
                    stack.push((k, path.clone()));
                }
                if let Some(p) = path {
                    self.gone.insert(id, (root, p));
                }
            }
        }
    }

    fn place(&mut self, parent: ClipId, p: &Place) {
        let depth = i32::from(p.depth) + TIMELINE_DEPTH;
        let existing = self
            .clip(parent)
            .and_then(|c| c.children.get(&depth))
            .copied();
        match (p.character, existing) {
            // A new character where one is already (not moving): kept.
            (Some(_), Some(_)) if !p.moving => {}
            // A new character, where there is none (or replacing one).
            (Some(character), _) => {
                // The old one's place kept when it is replaced.
                let old = existing.and_then(|e| self.clip(e).cloned());
                if let Some(e) = existing {
                    self.remove(parent, depth, e);
                }
                let id = self.add(parent, depth, character);
                if let Some(c) = self.clip_mut(id) {
                    c.from_timeline = true;
                    let keep = old.filter(|_| p.moving);
                    c.matrix = p
                        .matrix
                        .or(keep.as_ref().map(|o| o.matrix))
                        .unwrap_or(Matrix::IDENTITY);
                    c.colour = p
                        .colour
                        .or(keep.as_ref().map(|o| o.colour))
                        .unwrap_or(ColourTransform::IDENTITY);
                    c.clip_depth = p
                        .clip_depth
                        .map(|d| i32::from(d) + TIMELINE_DEPTH)
                        .or(keep.as_ref().and_then(|o| o.clip_depth));
                    c.blend = p.blend.or(keep.as_ref().map(|o| o.blend)).unwrap_or(0);
                    c.ratio = p.ratio.or(keep.as_ref().map(|o| o.ratio)).unwrap_or(0);
                    c.name = p.name.clone().or(keep.map(|o| o.name)).unwrap_or_default();
                }
                // A sprite shows its first frame as it is placed.
                if self.clip(id).is_some_and(|c| c.timeline.is_some()) {
                    self.goto(id, 0);
                }
            }
            // The one there, changed.
            (None, Some(e)) => {
                if let Some(c) = self.clip_mut(e) {
                    if let Some(m) = p.matrix {
                        c.matrix = m;
                    }
                    if let Some(col) = p.colour {
                        c.colour = col;
                    }
                    if let Some(d) = p.clip_depth {
                        c.clip_depth = Some(i32::from(d) + TIMELINE_DEPTH);
                    }
                    if let Some(b) = p.blend {
                        c.blend = b;
                    }
                    if let Some(r) = p.ratio {
                        c.ratio = r;
                    }
                    if let Some(n) = &p.name {
                        c.name.clone_from(n);
                    }
                }
            }
            _ => {}
        }
    }

    /// A new instance of `character` at `depth` under `parent` (replacing
    /// none: the depth must be free), not yet on its first frame.
    pub fn add(&mut self, parent: ClipId, depth: i32, character: u16) -> ClipId {
        let lib = self
            .clip(parent)
            .map_or_else(|| Rc::clone(&self.lib), |p| Rc::clone(&p.lib));
        let kind = if lib.sprites.contains_key(&character) {
            Kind::Sprite
        } else if lib.shapes.contains_key(&character) {
            Kind::Shape(character)
        } else if lib.morphs.contains_key(&character) {
            Kind::Morph(character)
        } else if let Some(t) = lib.texts.get(&character) {
            Kind::Text(character, t.initial.clone())
        } else {
            Kind::Other
        };
        let timeline = lib.sprites.get(&character).cloned();
        let mut c = Clip::new(lib, character, kind, Some(parent), depth);
        c.timeline = timeline;
        let id = self.clips.len();
        self.clips.push(Some(c));
        if let Some(p) = self.clip_mut(parent) {
            p.children.insert(depth, id);
        }
        id
    }

    /// An empty sprite (no timeline) at `depth` under `parent`, as
    /// `createEmptyMovieClip` makes one.
    pub fn add_empty(&mut self, parent: ClipId, depth: i32, name: &str) -> ClipId {
        if let Some(old) = self
            .clip(parent)
            .and_then(|c| c.children.get(&depth))
            .copied()
        {
            self.remove(parent, depth, old);
        }
        let lib = self
            .clip(parent)
            .map_or_else(|| Rc::clone(&self.lib), |p| Rc::clone(&p.lib));
        let mut c = Clip::new(lib, 0, Kind::Sprite, Some(parent), depth);
        c.name = name.to_owned();
        c.entered = true;
        let id = self.clips.len();
        self.clips.push(Some(c));
        if let Some(p) = self.clip_mut(parent) {
            p.children.insert(depth, id);
        }
        id
    }

    /// The root of the level `id` is in: its `_root`.
    pub fn root_of(&self, id: ClipId) -> ClipId {
        let mut at = id;
        while let Some(p) = self.clip(at).and_then(|c| c.parent) {
            at = p;
        }
        if self.levels.values().any(|&l| l == at) {
            at
        } else {
            self.root
        }
    }

    /// The child of `parent` named `name` (any case).
    pub fn child(&self, parent: ClipId, name: &str) -> Option<ClipId> {
        let p = self.clip(parent)?;
        p.children.values().copied().find(|&k| {
            self.clip(k)
                .is_some_and(|c| c.name.eq_ignore_ascii_case(name))
        })
    }

    /// `id`'s matrix to the stage, through its parents.
    pub fn world_matrix(&self, id: ClipId) -> Matrix {
        let mut m = Matrix::IDENTITY;
        let mut at = Some(id);
        while let Some(i) = at {
            let Some(c) = self.clip(i) else { break };
            m = c.matrix.then(&m);
            at = c.parent;
        }
        m
    }

    /// The clips (to `depth` levels down from the root) whose drawing
    /// covers stage point `at`: each one's path, frame, visibility, alpha
    /// multiplier, blend mode and how many of its triangles cover it. For
    /// finding what hides something.
    pub fn covering(&self, at: [f32; 2], depth: usize, fonts: &FontBook) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![(self.root, String::from("_root"), 0usize)];
        while let Some((id, path, d)) = stack.pop() {
            let Some(c) = self.clip(id) else { continue };
            let mut tris = Vec::new();
            self.draw_from(id, &Matrix::IDENTITY, fonts, &mut tris);
            let covering: Vec<&Triangle> = tris
                .iter()
                .filter(|t| super::inside(at, t.corners))
                .collect();
            let hits = covering.len();
            if hits == 0 {
                continue;
            }
            let top = covering.last().map(|t| (t.colour, t.texture.clone()));
            out.push(format!(
                "{path} #{} frame {} visible {} alpha {:.2} blend {} mask {:?} covers with {hits} of {}, last {top:?}",
                c.character,
                c.frame + 1,
                c.visible,
                c.colour.mult[3],
                c.blend,
                c.clip_depth,
                tris.len()
            ));
            if d < depth {
                for &k in c.children.values() {
                    let name = self.clip(k).map(|kc| kc.name.clone()).unwrap_or_default();
                    stack.push((k, format!("{path}.{name}"), d + 1));
                }
            }
        }
        out
    }

    /// What is on stage as triangles, through `matrix`; text fields in the
    /// fonts `fonts` has.
    pub fn draw(&self, matrix: &Matrix, fonts: &FontBook, out: &mut Vec<Triangle>) {
        for &root in self.levels.values() {
            self.draw_clip(
                root,
                matrix,
                &ColourTransform::IDENTITY,
                None,
                fonts,
                out,
                0,
            );
        }
    }

    /// What instance `id` and its children draw, through `matrix`.
    pub fn draw_from(
        &self,
        id: ClipId,
        matrix: &Matrix,
        fonts: &FontBook,
        out: &mut Vec<Triangle>,
    ) {
        let parent = self.clip(id).and_then(|c| c.parent);
        let m = parent.map_or(*matrix, |p| matrix.then(&self.world_matrix(p)));
        self.draw_clip(id, &m, &ColourTransform::IDENTITY, None, fonts, out, 0);
    }

    /// Loads `lib` into `level` (`loadMovieNum`), replacing what was there.
    pub fn load_level(&mut self, level: i32, lib: Rc<Library>) -> ClipId {
        if let Some(old) = self.levels.remove(&level) {
            self.remove_tree(old);
        }
        let mut root = Clip::new(Rc::clone(&lib), 0, Kind::Sprite, None, level);
        root.timeline = Some(Rc::clone(&lib.root));
        root.name = format!("_level{level}");
        let id = self.clips.len();
        self.clips.push(Some(root));
        self.levels.insert(level, id);
        if level == 0 {
            self.root = id;
            self.lib = lib;
        }
        self.goto(id, 0);
        id
    }

    /// Loads `lib` into instance `id` (`loadMovie`): its children and
    /// timeline replaced by the movie's.
    pub fn load_into(&mut self, id: ClipId, lib: Rc<Library>) {
        let children: Vec<(i32, ClipId)> = self
            .clip(id)
            .map(|c| c.children.iter().map(|(d, k)| (*d, *k)).collect())
            .unwrap_or_default();
        for (depth, child) in children {
            self.remove(id, depth, child);
        }
        if let Some(c) = self.clip_mut(id) {
            c.timeline = Some(Rc::clone(&lib.root));
            c.lib = lib;
            c.kind = Kind::Sprite;
            c.entered = false;
            c.frame = 0;
            c.playing = true;
            c.drawing.clear();
        }
        self.goto(id, 0);
    }

    fn remove_tree(&mut self, id: ClipId) {
        let mut stack = vec![id];
        while let Some(i) = stack.pop() {
            if let Some(c) = self.clips.get_mut(i).and_then(Option::take) {
                stack.extend(c.children.values());
            }
        }
    }

    /// A text field's `textWidth` and `textHeight`: its text as drawn
    /// (the ids looked up, [`Player::translate`]) laid out with its font,
    /// or estimated without the fonts.
    pub fn text_size(&self, id: ClipId) -> Option<(f32, f32)> {
        let c = self.clip(id)?;
        let Kind::Text(_, s) = &c.kind else {
            return None;
        };
        let Some(t) = c.text_def() else {
            return Some((0.0, 12.0 * 1.2));
        };
        let shown = match &self.translate {
            Some(tr) if s.contains('[') => (tr.0)(s),
            _ => s.clone(),
        };
        let font = self
            .fonts
            .as_deref()
            .and_then(|book| t.font.and_then(|f| Self::font_for(&c.lib, f, book)));
        Some(match font {
            Some(font) => super::text::measure(&t, &shown, font),
            None => t.text_size(&shown),
        })
    }

    /// The font a text field's font id stands for: the movie's own if it
    /// is drawn in a texture, else the one it imports by that name, else
    /// the font library's of its style.
    pub fn font_for<'a>(lib: &'a Library, id: u16, book: &'a FontBook) -> Option<&'a Font> {
        if let Some(f) = lib.fonts.get(&id).filter(|f| f.texture.is_some()) {
            return Some(f);
        }
        if let Some(f) = lib
            .font_imports
            .iter()
            .find(|(i, _)| *i == id)
            .and_then(|(_, name)| book.get(name))
        {
            return Some(f);
        }
        let own = lib.fonts.get(&id);
        let style = match own.map(|f| (f.bold, f.italic)) {
            Some((true, true)) => "_bold_italic_font",
            Some((true, false)) => "_bold_font",
            Some((false, true)) => "_italic_font",
            _ => "_normal_font",
        };
        book.get(style)
            .or_else(|| own.and_then(|f| book.get(&f.name)))
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_clip(
        &self,
        id: ClipId,
        parent_matrix: &Matrix,
        parent_colour: &ColourTransform,
        clip: Option<[f32; 4]>,
        fonts: &FontBook,
        out: &mut Vec<Triangle>,
        nesting: usize,
    ) {
        let Some(c) = self.clip(id) else { return };
        if !c.visible || nesting > 64 {
            return;
        }
        let start = out.len();
        let m = parent_matrix.then(&c.matrix);
        let col = parent_colour.then(&c.colour);
        match &c.kind {
            Kind::Shape(s) => {
                if let Some((shape, mesh)) = c.lib.shapes.get(s) {
                    draw_shape(shape, mesh, &c.lib.images, &m, &col, clip, out);
                }
            }
            Kind::Morph(s) => {
                if let Some(morphed) = c.lib.morph(*s, c.ratio) {
                    draw_shape(&morphed.0, &morphed.1, &c.lib.images, &m, &col, clip, out);
                }
            }
            Kind::Text(_, s) => {
                if let Some(t) = c.text_def()
                    && let Some(font) = t.font.and_then(|f| Self::font_for(&c.lib, f, fonts))
                {
                    match &self.translate {
                        Some(tr) if s.contains('[') => {
                            layout(&t, &(tr.0)(s), &c.substitutions, font, &m, &col, clip, out);
                        }
                        _ => layout(&t, s, &c.substitutions, font, &m, &col, clip, out),
                    }
                }
            }
            Kind::Sprite | Kind::Other => {}
        }
        for t in &c.drawing {
            let corners = t.corners.map(|p| m.apply(p));
            super::push_clipped(
                out,
                corners,
                t.uv,
                col.apply(t.colour),
                t.texture.clone(),
                clip,
            );
        }
        // Masks under way among the children: up to which depth, the box
        // round the mask and its triangles. What they cover shows through
        // its own shape, not its box (the loading screen's wipe is a
        // ragged edge, from the movie).
        let mut masks: Vec<(i32, [f32; 4], Vec<Corners>)> = Vec::new();
        for (&depth, &child) in &c.children {
            masks.retain(|(to, ..)| depth <= *to);
            let Some(k) = self.clip(child) else { continue };
            if let Some(to) = k.clip_depth {
                let mut shape = Vec::new();
                self.draw_clip(child, &m, &col, None, fonts, &mut shape, nesting + 1);
                // An empty mask shows nothing (Flash's rule).
                let b = bounds(&shape).unwrap_or([0.0, 0.0, -1.0, -1.0]);
                masks.push((to, b, shape.iter().map(|t| t.corners).collect()));
                continue;
            }
            if masks.is_empty() {
                self.draw_clip(child, &m, &col, clip, fonts, out, nesting + 1);
                continue;
            }
            let inner = masks.iter().fold(clip, |acc, (_, b, _)| {
                Some(match acc {
                    Some(a) => [
                        a[0].max(b[0]),
                        a[1].max(b[1]),
                        a[2].min(b[2]),
                        a[3].min(b[3]),
                    ],
                    None => *b,
                })
            });
            if inner.is_some_and(|b| b[0] > b[2] || b[1] > b[3]) {
                continue;
            }
            // Cut to the boxes first (cheap), then to each mask's shape.
            let mut part = Vec::new();
            self.draw_clip(child, &m, &col, inner, fonts, &mut part, nesting + 1);
            for (_, _, tris) in &masks {
                part = super::cut_to_mask(&part, tris);
            }
            out.extend(part);
        }
        // Multiply: each triangle multiplies what is under it (as the
        // whole would, where they do not overlap).
        if c.blend == 3 {
            for t in &mut out[start..] {
                t.multiply = true;
            }
        }
    }
}

#[cfg(test)]
mod place_tests {
    use super::*;

    #[test]
    fn place_object3_lists_its_filters_and_blend_mode() {
        // Move at depth 5, a filter list (a blur, then a glow) and a blend
        // mode (multiply).
        let mut data = vec![0x01, 0x03, 5, 0, 2];
        data.push(1);
        data.extend([0u8; 9]);
        data.push(2);
        data.extend([0u8; 15]);
        data.push(3);
        let p = place23(&data, true);
        assert_eq!(p.depth, 5);
        assert_eq!(p.filters, vec![1, 2]);
        assert_eq!(p.blend, Some(3));
        assert!(p.moving);
    }
}
