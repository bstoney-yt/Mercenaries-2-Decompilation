//! The game's widget library (`_GuiInternal`) rebuilt as a widget store,
//! so the game's own interface scripts build and drive the HUD.
//!
//! The scripts never draw: `MrxGuiBase` wraps each native widget in a Lua
//! object and calls `_GuiInternal` to create it, place it, colour it, set
//! its texture or text, animate it and tie it into a tree. This module is
//! that native side: a [`Screen`] of widgets the natives change, advanced by
//! [`tick`], and read back as a renderer-neutral [`DrawItem`] list by
//! [`Screen::draw_list`]. A renderer draws the quads and text runs.
//!
//! How the natives behave, as the scripts use them:
//!
//! - Boxes are on the 640 x 480 virtual screen. A child keeps its place
//!   relative to its parent: when the parent's box moves or changes size
//!   (an animation collapsing a frame, the reticle following the aim), the
//!   child's box is mapped the same way. `GetWidgetLocation` answers the
//!   box as mapped.
//! - `SetWidgetVisible` and `SetWidgetColor` with its last argument true
//!   apply to the widget and its current children: the layout loader hides
//!   containers before their children exist (and colours each widget with
//!   the argument false), while the handlers hide or fade whole groups. A
//!   negative colour channel leaves that channel as it is.
//! - `InterpolateWidget` moves a widget's box, colour, texture rectangle
//!   and rotation to a target over a time (a colour channel of -4096, or a
//!   missing value, stays), then calls back; `MrxGuiBase` queues its
//!   animation points on it. Colour changes reach the children as above.
//! - `SetWidgetUpdateCallback` registers a function called every tick with
//!   its data and the time step (the handlers' `GuiUpdate`).
//! - `CorrectWidgetForResolution` fixes a top-level widget's anchor point
//!   for the screen's shape; see [`crate::gui::Correction`].
//! - A widget goes on the screen's drawing list, at its end, the first
//!   time it is activated (`ActivateWidget(id, true)`), and comes off it
//!   at the next tick once deactivated (so activated again after that, it
//!   goes at the end); so the drawing order is the order of activation,
//!   not of creation. Flash movies draw after all the other widgets. `MrxGuiBase.AddWidgetWithChildren`
//!   activates a parent, then each child's subtree in child order, so a
//!   dialog box's frame (made last but added as its first children) draws
//!   under its text. `PushWidgetToFront` moves each active, listed widget
//!   of a subtree (depth first, a parent before its children) to the end
//!   of the list; `PushWidgetToBack` to its start, each in turn, so the
//!   subtree comes out reversed there. One draws if it is visible, active
//!   and not asleep.
//!
//! Natives not implemented answer as the old stand-in did (`Create*` a new
//! plain widget, `Get*` zeros, `Is*` false, anything else nothing) and are
//! listed once in [`Screen::unknown`].
//!
//! Events reach the handlers as the scripts register them: `Widget:
//! SetEventHandler` makes an `Event.CreatePersistent` of the event's name
//! for the engine's events, so [`fire`] delivers through the `Event`
//! library; `MrxGuiBase.Run()`, called by [`tick`], processes the events
//! the scripts queue themselves (`MrxGui.SendEvent`).
//!
//! # Provenance
//!
//! Behaviour read from how the game's scripts call `_GuiInternal`
//! (`MrxGuiBase` and the HUD handler scripts in a legally installed copy)
//! and checked against footage of the game.
//!
//! From the 360 code: the drawing list and its order. `ActivateWidget`'s
//! native (0x8231D448, into 0x82380448) appends a widget to the manager's
//! list the first time it is activated (a flag at +0x55 keeps it listed);
//! `AddWidgetChild` (0x8231E000) appends the child to its parent's
//! children; `PushWidgetToFront` (0x82380580) and `PushWidgetToBack`
//! (0x82380700) move a widget to the list's tail or head and recurse into
//! its children in order, skipping deactivated and unlisted widgets. The
//! manager's update (0x82380868) moves newly activated widgets onto the
//! drawn list in that order and takes deactivated ones off it; its draw
//! (0x82380E50) draws the list in order but holds the Flash widgets (type
//! 6) back until the rest are drawn.
//!
//! From the 360 code: which button glyph each control word in a text is
//! (0x8238D2B8 reads the word, 0x8238EA80 gives its glyph); see
//! [`button_glyph`]. Inferred: `[pda]`, `[pause]` and `[support]`, by
//! picture.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use m2_assets::{Font, StringTable};
use mlua::{Function, IntoLuaMulti, Lua, MultiValue, Table, Value};

use crate::gui::{Anchor, Correction, VIRTUAL_SIZE};
use crate::script::{safe_function, show_arg};

pub mod clock;
pub use clock::Clock;

/// The screen, shared by the natives and the host.
pub type ScreenRef = Rc<RefCell<Screen>>;

/// The screen height the bitmap fonts are drawn for.
pub const FONT_LINES: f32 = 720.0;

/// Colour channels below zero (the scripts pass -255 and -4096) are left
/// as they are.
const KEEP: f64 = 0.0;

/// Registry table of callbacks: handle to `{ function, data }`.
const CALLBACKS: &str = "m2_gui_callbacks";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// A plain widget: groups its children, draws nothing.
    #[default]
    Widget,
    Image,
    Text,
    Sprite,
    Flash,
    Minimap,
    Movie,
}

/// A running `InterpolateWidget`.
#[derive(Clone, Debug, PartialEq)]
struct Interp {
    duration: f32,
    elapsed: f32,
    from_rect: [f32; 4],
    to_rect: [f32; 4],
    /// How much of the move from `from_rect` to `to_rect` is made (0..=1):
    /// the 360 keeps an animation's move as a change still to make (its
    /// native, 0x8238FFD8, stores target minus where the widget is), so the
    /// widget moves by its share each tick and a parent moved meanwhile
    /// (the box centred after its cursor's pulse began) takes it along.
    moved: f32,
    from_colour: [f32; 4],
    /// Per channel; `None` stays.
    to_colour: [Option<f32>; 4],
    from_uv: [f32; 4],
    to_uv: Option<[f32; 4]>,
    from_rotation: f32,
    to_rotation: Option<f32>,
    callback: Option<u32>,
}

/// One widget.
#[derive(Clone, Debug, PartialEq)]
pub struct Widget {
    pub kind: Kind,
    /// What it was created with (the scripts pass nothing, or a name).
    pub name: String,
    pub parent: Option<u32>,
    pub children: Vec<u32>,
    pub visible: bool,
    pub sleeping: bool,
    /// Taken off the screen by `ActivateWidget(id, false)` (as
    /// `WidgetManager.RemoveWidget` does): not drawn. Its update callback
    /// still runs: the PDA's close (`MrxGuiPda.Close`) removes it and then
    /// counts its reopening cooldown down in its `GuiUpdate`.
    pub inactive: bool,
    /// `SetMovieEndCallback`: what runs when its movie ends (`PlayMovie`
    /// plays none here, so it ends at once).
    pub movie_end: Option<u32>,
    /// A line `SplitText` made: its spans as split from the whole text, so
    /// colours and inline icons set before the line's start carry into it.
    pub line_spans: Option<Vec<TextSpan>>,
    /// The box as last set on this widget, and its parent's box then:
    /// the widget's box now is this mapped from that to the parent's box
    /// now.
    own: [f32; 4],
    parent_ref: Option<[f32; 4]>,
    /// RGBA, 0..=255.
    pub colour: [f32; 4],
    pub anchors: (Anchor, Anchor),
    /// The anchor point fixed by `CorrectWidgetForResolution`.
    pub correction: Option<[f32; 2]>,
    pub texture: Option<String>,
    pub uv: [f32; 4],
    /// Degrees.
    pub rotation: f32,
    pub tile: Option<(f32, f32)>,
    pub sprite_texture_size: [f32; 2],
    pub sprite_frame_size: [f32; 2],
    pub sprite_frame: u32,
    /// A sprite run (`AnimateSprite`) under way.
    pub sprite_run: Option<SpriteRun>,
    /// `SetImagePieSliceRender` arguments, as given.
    pub pie_slice: Option<Vec<f32>>,
    /// Its clock wipe (`SetImageClockAnimation`, [`clock`]).
    pub clock: Clock,
    /// `SetImageClockCallback`: called once when the clock ends.
    clock_callback: Option<u32>,
    /// Its text animation under way (`AnimateText`, [`crate::gui_anim`]).
    pub reveal: Option<crate::gui_anim::TextReveal>,
    pub text: String,
    pub font: String,
    pub scale: f32,
    pub justification: Anchor,
    /// Wrapped at the widget's width (`SetTextWrapping`, which the
    /// scripts' `TextWidget:Wrap` turns on).
    pub wraps: bool,
    pub swf: Option<String>,
    /// `CallFlashScriptFunction` calls not yet taken by the host
    /// ([`Screen::take_flash_calls`]): the movie's function and its
    /// arguments.
    pub flash_calls: Vec<(String, Vec<FlashArg>)>,
    /// `SendFlashInput` inputs not yet taken by the host
    /// ([`Screen::take_flash_inputs`]): the key's code and what is done
    /// with it.
    pub flash_inputs: Vec<(i32, FlashInput)>,
    /// `SetFlashPlaySpeed`: the movie's play speed, as given (1 until
    /// set: inferred, the 360's start value was not read).
    pub flash_speed: f32,
    /// `SetWidgetIgnoresPause` and `SetWidgetUseResolutionCorrection`, as
    /// last set (the correction is on until turned off).
    pub ignores_pause: bool,
    pub resolution_correction: bool,
    /// `SetFlashCallback`: the movie's `fscommand` names and the callbacks
    /// they call ([`flash_command`]).
    flash_handlers: BTreeMap<String, u32>,
    /// `PauseFlash` stops the movie's timeline, `PlayFlash` starts it.
    pub flash_paused: bool,
    /// How many times `RestartFlash` (or a new `SetFlashSwfFile`) asked
    /// for the movie from its start.
    pub flash_restarts: u32,
    /// The PDA map's blips as last sent to the movie, by name: the movie's
    /// `UpdateBlip` finds a blip by a name it overwrites on the first
    /// update (`pointsArray[j].splice(0, ..., internalName, ...)`), so it
    /// is sent only what changed, as the engine's per-frame updates must.
    pda_blips: BTreeMap<String, Vec<FlashArg>>,
    pub movie: Option<String>,
    /// `PlayMovie` started its movie and no `StopMovie` has stopped it.
    pub movie_playing: bool,
    /// `SetWidgetFullscreen`: drawn over the whole screen, whatever its box.
    pub fullscreen: bool,
    /// `MinimapCreate` arguments as text.
    pub minimap: Option<Vec<String>>,
    /// The latest arguments of each other `Minimap*` native (range,
    /// player location, rotation, objectives...), as text.
    pub minimap_calls: BTreeMap<String, Vec<String>>,
    update: Option<u32>,
    interp: Option<Interp>,
}

impl Widget {
    fn new(kind: Kind, name: String) -> Self {
        Self {
            kind,
            name,
            parent: None,
            children: Vec::new(),
            visible: true,
            sleeping: false,
            inactive: false,
            movie_end: None,
            line_spans: None,
            own: [0.0; 4],
            parent_ref: None,
            colour: [255.0; 4],
            anchors: (Anchor::Start, Anchor::Start),
            correction: None,
            texture: None,
            uv: [0.0, 0.0, 1.0, 1.0],
            rotation: 0.0,
            tile: None,
            sprite_texture_size: [0.0; 2],
            sprite_frame_size: [0.0; 2],
            sprite_frame: 0,
            sprite_run: None,
            pie_slice: None,
            clock: Clock::default(),
            clock_callback: None,
            reveal: None,
            text: String::new(),
            font: String::new(),
            scale: 1.0,
            justification: Anchor::Start,
            wraps: false,
            swf: None,
            flash_calls: Vec::new(),
            flash_inputs: Vec::new(),
            flash_speed: 1.0,
            ignores_pause: false,
            resolution_correction: true,
            flash_handlers: BTreeMap::new(),
            flash_paused: false,
            flash_restarts: 0,
            pda_blips: BTreeMap::new(),
            movie: None,
            movie_playing: false,
            fullscreen: false,
            minimap: None,
            minimap_calls: BTreeMap::new(),
            update: None,
            interp: None,
        }
    }
}

/// An argument the scripts pass to a Flash movie's function
/// (`FlashWidget:CallActionScriptCallback(name, { ... })`).
#[derive(Clone, Debug, PartialEq)]
pub enum FlashArg {
    Nil,
    Bool(bool),
    Number(f64),
    Text(String),
}

impl FlashArg {
    fn of(v: &Value) -> Self {
        match v {
            Value::Boolean(b) => FlashArg::Bool(*b),
            Value::Integer(n) => FlashArg::Number(*n as f64),
            Value::Number(n) => FlashArg::Number(*n),
            Value::String(s) => FlashArg::Text(s.to_string_lossy()),
            _ => FlashArg::Nil,
        }
    }
}

/// Something to draw, in screen pixels, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawItem {
    /// A textured rectangle. `uv` may run past 0..=1 (tiling) or
    /// backwards (mirroring); `colour` multiplies the texture, 0..=1.
    Quad {
        widget: u32,
        texture: String,
        uv: [f32; 4],
        colour: [f32; 4],
        rect: [f32; 4],
        rotation: f32,
        /// Only the wedge from the centre between these angles shows
        /// (`SetImagePieSliceRender`): degrees clockwise from straight up.
        pie: Option<[f32; 2]>,
    },
    /// An image widget without a texture: a filled rectangle.
    Fill {
        widget: u32,
        colour: [f32; 4],
        rect: [f32; 4],
    },
    /// Text in a bitmap font, in the box `rect`, from its top, each line
    /// justified; `size` is screen pixels per font pixel. `text` is the
    /// whole text (lines split by `\n`), `spans` the same in colours.
    Text {
        widget: u32,
        font: String,
        text: String,
        spans: Vec<TextSpan>,
        rect: [f32; 4],
        size: f32,
        colour: [f32; 4],
        justification: Anchor,
        /// Its text animation, if one is under way: each character drawn
        /// at [`crate::gui_anim::TextReveal::scale`] of its width, about
        /// its middle, counted in order across the spans.
        reveal: Option<crate::gui_anim::TextReveal>,
    },
    /// A Flash movie's place (`swf` once set). A `fullscreen` movie's
    /// rect is the whole screen.
    Flash {
        widget: u32,
        swf: Option<String>,
        rect: [f32; 4],
        fullscreen: bool,
    },
    /// The minimap: its circle's box, and what the scripts last told it
    /// (`MinimapUpdate`, `MinimapSetRange`). The map itself is the
    /// engine's to draw.
    Minimap {
        widget: u32,
        rect: [f32; 4],
        /// Where the player is (world x, y, z), if told.
        player: Option<[f32; 3]>,
        /// The rotation passed on with it, as the host sent it in
        /// `GuiMinimapUpdate`.
        rotation: f32,
        /// Metres from the centre to the rim, if set.
        range: Option<f32>,
    },
    /// A video's place, and whether it plays (`PlayMovie`, until
    /// `StopMovie`).
    Movie {
        widget: u32,
        file: Option<String>,
        rect: [f32; 4],
        playing: bool,
    },
}

/// Where the 360's `Gui.GetReticlePosition` (0x8231AAB8) has the reticle,
/// for every player and at all times: in the middle, a quarter of the way
/// from the screen's middle to its top (0 at 0x820BAF14, 0.25 at
/// 0x820DABDC). -1..=1 across and up.
pub const RETICLE: [f32; 2] = [0.0, 0.25];

/// The player's guid (`Sys.StringToGuid("0x1")`).
const PLAYER: u32 = 1;

/// The widget store.
#[derive(Debug, Default)]
pub struct Screen {
    widgets: BTreeMap<u32, Widget>,
    next_id: u32,
    /// Drawing order: the widgets activated at least once, in the order
    /// of their first activation as the pushes to front and back left it.
    order: Vec<u32>,
    next_callback: u32,
    /// Callbacks due at the next tick: handle and extra arguments.
    due: Vec<(u32, Vec<f64>)>,
    /// Natives called that are not implemented, once each.
    unknown: BTreeSet<String>,
    fonts: BTreeMap<String, Font>,
    strings: Option<StringTable>,
    /// Errors from callbacks and the scripts' event processing.
    log: Vec<String>,
    /// Where the player aims, -1..=1 across the screen and up it
    /// (`Gui.GetReticlePosition`).
    reticle: [f32; 2],
    /// Which way the camera looks, degrees (`Player.GetCameraXZHeading`).
    heading: f32,
    /// The keys bound to control words the fonts have no picture for
    /// (`l-stick up`: `T`), by word in lower case ([`Screen::set_key_names`]).
    key_names: BTreeMap<String, String>,
    /// The player chose key names over the game's pictures (the pause
    /// menu's Key Names row, ours): a control word with a key bound shows
    /// that key in brackets even where the fonts have a picture for it.
    /// Off, as the game draws them ([`Screen::set_key_prompts`]).
    key_prompts: bool,
    /// An Xbox pad plays: control words show its pictures
    /// ([`pad_picture`]), and `Gui.IsXboxController` and
    /// `Gui.ControllerInUse` answer true.
    pad: bool,
    /// `SetPlayerPDAWidget`: the Flash widget that is the player's PDA
    /// while it is open, with the player it was given for.
    pub pda_widget: Option<(u32, u32)>,
    /// The scripts asked for the game state `PDA`, which stops play, and
    /// have not left it: by `SetPlayerPDAWidget` with a widget, or by
    /// `Sys.RequestGameState("PDA")`, as `MrxGuiPda`'s `Open` does after
    /// naming no widget when her place on the map is scripted (in an HQ).
    pub pda_state: bool,
    /// `RegisterForPdaUpdate`: the widgets that asked for the PDA's
    /// updates.
    pub pda_updates: BTreeSet<u32>,
    /// `SetFlashPauseMenu`: the pause menu's movie as last set.
    pub pause_menu: Option<FlashPauseMenu>,
    /// The frame each playing movie widget is on, as the host says
    /// ([`Screen::set_movie_frame`]), for `GetMovieCurrentFrameNumber`.
    movie_frames: BTreeMap<u32, u32>,
    /// The calls made of Flash widgets deleted before the host took them:
    /// the 360 makes them at once, so their movies are to hear them still
    /// (`MrxGuiPda` calls the map's `requestClose`, then deletes it).
    last_calls: Vec<(u32, String, Vec<FlashArg>)>,
}

/// What `SetFlashPauseMenu` keeps (360 `0x82322D50`): the Flash widget,
/// and the progress the pause screen gives it as it opens (whether a
/// mission is on, the last contract, the scripts' time elapsed and their
/// percent completed: [`crate::save_record::PAUSE_STAMP`]), which the 360
/// keeps where `Sys.RequestAutosave` keeps its own, for the next save's
/// record.
#[derive(Clone, Debug, PartialEq)]
pub struct FlashPauseMenu {
    pub widget: u32,
    pub stamp: crate::save_record::AutosaveInfo,
}

impl Screen {
    /// An Xbox pad plays (or the keyboard and mouse again): texts show
    /// the pad's button pictures for their control words, and the
    /// scripts that ask `Gui.IsXboxController` (the hijack's buttons,
    /// `MrxGuiHudActionHijack`) pick their Xbox pictures.
    pub fn set_pad(&mut self, pad: bool) {
        self.pad = pad;
    }

    pub fn pad(&self) -> bool {
        self.pad
    }

    /// Names the keys bound to control words (`[l-stick up]`):
    /// a text shows such a word as its key in brackets (`[T]`) where the
    /// fonts have no button picture for it ([`button_glyph`]).
    pub fn set_key_names(&mut self, names: impl IntoIterator<Item = (String, String)>) {
        self.key_names = names
            .into_iter()
            .map(|(word, key)| (word.to_ascii_lowercase(), key))
            .collect();
    }

    /// Whether control words show the keys bound to them in place of the
    /// game's pictures (an addition of ours; off draws them as the game
    /// does). A pad's pictures are kept while a pad plays.
    pub fn set_key_prompts(&mut self, on: bool) {
        self.key_prompts = on;
    }

    /// Sets where the player aims: -1..=1 from the left edge to the right
    /// and from the bottom to the top (0, 0 is the middle), as
    /// `Gui.GetReticlePosition` answers. Fire `GuiReticlePositionChange`
    /// with `{ nX, nY }` too when it moves.
    pub fn set_reticle(&mut self, x: f32, y: f32) {
        self.reticle = [x, y];
    }

    /// Sets which way the camera looks, as `Player.GetCameraXZHeading`
    /// answers: degrees about the vertical, growing as it turns left. The
    /// hit arcs turn by it each frame (`MrxGuiHudDamageIndicator` draws an
    /// arc at the damage's direction plus this), so they stay on whoever
    /// fired as the camera turns; widgets turn clockwise by their rotation.
    pub fn set_camera_heading(&mut self, degrees: f32) {
        self.heading = degrees;
    }

    /// A widget by id.
    pub fn widget(&self, id: u32) -> Option<&Widget> {
        self.widgets.get(&id)
    }

    pub fn widgets(&self) -> impl Iterator<Item = (u32, &Widget)> {
        self.widgets.iter().map(|(&k, v)| (k, v))
    }

    /// Natives the scripts called that this does not implement.
    pub fn unknown(&self) -> &BTreeSet<String> {
        &self.unknown
    }

    /// The host says which frame a playing movie widget is on (`None`:
    /// not playing), for `GetMovieCurrentFrameNumber`.
    pub fn set_movie_frame(&mut self, id: u32, frame: Option<u32>) {
        match frame {
            Some(f) => self.movie_frames.insert(id, f),
            None => self.movie_frames.remove(&id),
        };
    }

    /// The Flash inputs the scripts sent since the last call
    /// (`SendFlashInput`), by widget, in the order sent.
    pub fn take_flash_inputs(&mut self) -> Vec<(u32, i32, FlashInput)> {
        let mut inputs = Vec::new();
        for (&id, w) in &mut self.widgets {
            for (code, what) in w.flash_inputs.drain(..) {
                inputs.push((id, code, what));
            }
        }
        inputs
    }

    /// The Flash calls the scripts made since the last call, by widget, in
    /// the order made; first those of widgets deleted since.
    pub fn take_flash_calls(&mut self) -> Vec<(u32, String, Vec<FlashArg>)> {
        let mut calls = std::mem::take(&mut self.last_calls);
        for (&id, w) in &mut self.widgets {
            for (name, args) in w.flash_calls.drain(..) {
                calls.push((id, name, args));
            }
        }
        calls
    }

    /// Errors since the last call.
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }

    /// Gives the store a font, for text widths (`GetTextWidth`).
    pub fn set_font(&mut self, name: &str, font: Font) {
        self.fonts.insert(name.to_ascii_lowercase(), font);
    }

    /// Gives the store the language's strings, for texts written as ids
    /// in brackets.
    pub fn set_strings(&mut self, strings: StringTable) {
        self.strings = Some(strings);
    }

    /// A widget's box now, on the virtual screen.
    pub fn rect(&self, id: u32) -> [f32; 4] {
        let Some(w) = self.widgets.get(&id) else {
            return [0.0; 4];
        };
        match (w.parent, w.parent_ref) {
            (Some(p), Some(from)) if self.widgets.contains_key(&p) => {
                map_rect(w.own, from, self.rect(p))
            }
            _ => w.own,
        }
    }

    /// Ids of the widget and all its descendants.
    fn subtree(&self, id: u32) -> Vec<u32> {
        let mut out = vec![id];
        let mut i = 0;
        while i < out.len() {
            if let Some(w) = self.widgets.get(&out[i]) {
                out.extend(w.children.iter().copied());
            }
            i += 1;
        }
        out
    }

    fn create(&mut self, kind: Kind, name: String) -> u32 {
        self.next_id += 1;
        let id = self.next_id;
        self.widgets.insert(id, Widget::new(kind, name));
        id
    }

    /// `ActivateWidget`: an activated widget draws, and goes at the end of
    /// the drawing list the first time; a deactivated one keeps its place.
    fn activate(&mut self, id: u32, active: bool) {
        let Some(w) = self.widgets.get_mut(&id) else {
            return;
        };
        w.inactive = !active;
        if active && !self.order.contains(&id) {
            self.order.push(id);
        }
    }

    /// The widget and its descendants, depth first, each parent before
    /// its children and the children in order.
    fn depth_first(&self, id: u32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut stack = vec![id];
        while let Some(at) = stack.pop() {
            if let Some(w) = self.widgets.get(&at) {
                out.push(at);
                stack.extend(w.children.iter().rev().copied());
            }
        }
        out
    }

    /// The listed, active widgets of `id`'s subtree, depth first: the ones
    /// `PushWidgetToFront` and `PushWidgetToBack` move.
    fn pushed(&self, id: u32) -> Vec<u32> {
        self.depth_first(id)
            .into_iter()
            .filter(|o| self.order.contains(o) && self.widgets.get(o).is_some_and(|w| !w.inactive))
            .collect()
    }

    fn delete(&mut self, id: u32) {
        let Some(w) = self.widgets.remove(&id) else {
            return;
        };
        self.last_calls.extend(
            w.flash_calls
                .into_iter()
                .map(|(name, args)| (id, name, args)),
        );
        if let Some(p) = w.parent.and_then(|p| self.widgets.get_mut(&p)) {
            p.children.retain(|&c| c != id);
        }
        for c in w.children {
            if let Some(cw) = self.widgets.get_mut(&c) {
                cw.parent = None;
                cw.parent_ref = None;
            }
        }
        self.order.retain(|&o| o != id);
    }

    fn set_rect(&mut self, id: u32, rect: [f32; 4]) {
        let parent = self.widgets.get(&id).and_then(|w| w.parent);
        let parent_rect = parent.map(|p| self.rect(p));
        if let Some(w) = self.widgets.get_mut(&id) {
            w.own = rect;
            w.parent_ref = parent_rect;
        }
    }

    fn add_child(&mut self, parent: u32, child: u32) {
        if parent == child
            || !self.widgets.contains_key(&parent)
            || !self.widgets.contains_key(&child)
            || self.subtree(child).contains(&parent)
        {
            return;
        }
        let abs = self.rect(child);
        if let Some(old) = self.widgets.get(&child).and_then(|w| w.parent)
            && let Some(o) = self.widgets.get_mut(&old)
        {
            o.children.retain(|&c| c != child);
        }
        let parent_rect = self.rect(parent);
        if let Some(p) = self.widgets.get_mut(&parent)
            && !p.children.contains(&child)
        {
            p.children.push(child);
        }
        if let Some(c) = self.widgets.get_mut(&child) {
            c.parent = Some(parent);
            c.own = abs;
            c.parent_ref = Some(parent_rect);
        }
    }

    fn remove_child(&mut self, parent: u32, child: u32) {
        let abs = self.rect(child);
        if let Some(p) = self.widgets.get_mut(&parent) {
            p.children.retain(|&c| c != child);
        }
        if let Some(c) = self.widgets.get_mut(&child)
            && c.parent == Some(parent)
        {
            c.parent = None;
            c.parent_ref = None;
            c.own = abs;
        }
    }

    fn set_colour(&mut self, id: u32, colour: [Option<f32>; 4], recursive: bool) {
        let ids = if recursive {
            self.subtree(id)
        } else {
            vec![id]
        };
        for i in ids {
            if let Some(w) = self.widgets.get_mut(&i) {
                for (c, v) in w.colour.iter_mut().zip(colour) {
                    if let Some(v) = v {
                        *c = v;
                    }
                }
            }
        }
    }

    fn set_visible(&mut self, id: u32, visible: bool) {
        for i in self.subtree(id) {
            if let Some(w) = self.widgets.get_mut(&i) {
                w.visible = visible;
            }
        }
    }

    /// Advances animations by `dt` seconds; returns the callbacks now due
    /// (completed animations, then the update callbacks with `dt`).
    fn advance(&mut self, dt: f32) -> Vec<(u32, Vec<f64>)> {
        let mut due = std::mem::take(&mut self.due);
        // The 360's manager update (0x82380868) takes deactivated widgets
        // off its drawing list each frame: activated again later, they go
        // at its end (taken off and put back within a frame, they keep
        // their place).
        let widgets = &self.widgets;
        self.order
            .retain(|id| widgets.get(id).is_some_and(|w| !w.inactive));
        for w in self.widgets.values_mut() {
            if let Some(run) = &mut w.sprite_run {
                run.elapsed += dt;
                let (frame, done) = run.frame();
                w.sprite_frame = frame;
                if done {
                    w.sprite_run = None;
                }
            }
            // The text animation (0x8238A248, done in 0x8238DE68, halted
            // by 0x8238A2B8): over once every character is at its last
            // state; a fade-out's text is put away.
            if let Some(r) = &mut w.reveal {
                r.t += dt;
                if r.done(w.text.chars().count()) {
                    if r.mode == crate::gui_anim::TextMode::FadeOut {
                        w.visible = false;
                    }
                    w.reveal = None;
                }
            }
        }
        // Clocks turn; one that ends may hide its widget and calls back
        // once (0x823856C8).
        let ids: Vec<u32> = self.widgets.keys().copied().collect();
        for &id in &ids {
            let Some(w) = self.widgets.get_mut(&id) else {
                continue;
            };
            if let Some(hide) = w.clock.advance(dt) {
                if let Some(cb) = w.clock_callback.take() {
                    due.push((cb, Vec::new()));
                }
                if hide {
                    self.set_visible(id, false);
                }
            }
        }
        for id in ids {
            let Some(mut it) = self.widgets.get_mut(&id).and_then(|w| w.interp.take()) else {
                continue;
            };
            it.elapsed += dt;
            let t = if it.duration <= 0.0 {
                1.0
            } else {
                (it.elapsed / it.duration).min(1.0)
            };
            self.apply_interp(id, &mut it, t);
            if t >= 1.0 {
                if let Some(cb) = it.callback {
                    due.push((cb, Vec::new()));
                }
            } else if let Some(w) = self.widgets.get_mut(&id) {
                w.interp = Some(it);
            }
        }
        for w in self.widgets.values() {
            if let Some(cb) = w.update
                && !w.sleeping
            {
                due.push((cb, vec![f64::from(dt)]));
            }
        }
        due
    }

    fn apply_interp(&mut self, id: u32, it: &mut Interp, t: f32) {
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        let step = t - it.moved;
        if it.from_rect != it.to_rect && step != 0.0 {
            let now = self.rect(id);
            let rect = [0, 1, 2, 3].map(|i| now[i] + (it.to_rect[i] - it.from_rect[i]) * step);
            self.set_rect(id, rect);
        }
        it.moved = t;
        let colour = [0, 1, 2, 3].map(|i| it.to_colour[i].map(|to| lerp(it.from_colour[i], to)));
        if colour.iter().any(Option::is_some) {
            self.set_colour(id, colour, true);
        }
        if let Some(w) = self.widgets.get_mut(&id) {
            if let Some(to) = it.to_uv {
                w.uv = [0, 1, 2, 3].map(|i| lerp(it.from_uv[i], to[i]));
            }
            if let Some(to) = it.to_rotation {
                w.rotation = lerp(it.from_rotation, to);
            }
        }
    }

    /// The text a text widget shows, without colours (see
    /// [`spans`](Self::spans)); lines are separated by `\n`.
    pub fn display_text(&self, text: &str) -> String {
        self.spans(text).into_iter().map(|s| s.text).collect()
    }

    /// A text as the game shows it, in coloured spans. The markup:
    /// `[n]` a new line; `[green]`, `[white]`... the colour from there on;
    /// `[Id]` the text with that id (`[0x8c4d842e]` by its key hash);
    /// `[Id:a:b]` that text with `%d`, `%s`... filled from the arguments
    /// in order (`[SHELL.Common.Money:125:0:[0xe00c096a]]` is
    /// `$125.0 K`). Unknown ids stay as written.
    pub fn spans(&self, text: &str) -> Vec<TextSpan> {
        let mut out = vec![TextSpan::default()];
        self.expand(text, &mut out, 0);
        out.retain(|s| !s.text.is_empty() || s.icon.is_some());
        out
    }

    fn expand(&self, text: &str, out: &mut Vec<TextSpan>, depth: usize) {
        let push = |out: &mut Vec<TextSpan>, s: &str| {
            if let Some(last) = out.last_mut() {
                last.text.push_str(s);
            }
        };
        let mut rest = text;
        while let Some(open) = rest.find('[') {
            push(out, &rest[..open]);
            let Some(len) = bracket_len(&rest[open..]) else {
                push(out, &rest[open..]);
                return;
            };
            let inner = &rest[open + 1..open + len - 1];
            rest = &rest[open + len..];
            let parts = split_top(inner);
            let id = parts[0];
            if id == "n" && parts.len() == 1 {
                push(out, "\n");
            } else if let Some(c) = colour_name(id).filter(|_| parts.len() == 1) {
                out.push(TextSpan {
                    colour: Some(c),
                    ..TextSpan::default()
                });
            } else if let Some(picture) = pad_picture(id).filter(|_| self.pad && parts.len() == 1) {
                // Inline, as the objective icons are.
                let colour = out.last().and_then(|s| s.colour);
                out.push(TextSpan {
                    colour,
                    icon: Some(picture.to_owned()),
                    ..TextSpan::default()
                });
                out.push(TextSpan {
                    colour,
                    ..TextSpan::default()
                });
            } else if let Some(key) = self
                .key_names
                .get(&id.to_ascii_lowercase())
                .filter(|_| self.key_prompts && parts.len() == 1)
            {
                push(out, &format!("[{key}]"));
            } else if let Some(glyph) = button_glyph(id).filter(|_| parts.len() == 1) {
                push(out, glyph.encode_utf8(&mut [0; 4]));
            } else if let Some(icon) = font_icon(id).filter(|_| parts.len() == 1) {
                push(out, icon.encode_utf8(&mut [0; 4]));
            } else if let Some(key) = self
                .key_names
                .get(&id.to_ascii_lowercase())
                .filter(|_| parts.len() == 1)
            {
                push(out, &format!("[{key}]"));
            } else if let Some(icon) = inline_icon(id).filter(|_| parts.len() == 1) {
                // In the colour so far, which goes on after it.
                let colour = out.last().and_then(|s| s.colour);
                out.push(TextSpan {
                    colour,
                    icon: Some(icon.to_owned()),
                    ..TextSpan::default()
                });
                out.push(TextSpan {
                    colour,
                    ..TextSpan::default()
                });
            } else if let Some(template) = self.tip_for_hands(id).filter(|_| depth < 8) {
                let args: Vec<String> = parts[1..]
                    .iter()
                    .map(|a| {
                        let mut sub = vec![TextSpan::default()];
                        self.expand(a, &mut sub, depth + 1);
                        // A picture is no text: its word stays as written,
                        // for the filled text's own reading below
                        // (`[Tutorial.VehicleDisguise.Key1:[flagvz]]`).
                        if sub.iter().any(|s| s.icon.is_some()) {
                            return (*a).to_owned();
                        }
                        sub.into_iter().map(|s| s.text).collect()
                    })
                    .collect();
                let filled = fill(&template, &args);
                self.expand(&filled, out, depth + 1);
            } else {
                push(out, &format!("[{inner}]"));
            }
        }
        push(out, rest);
    }

    /// Text `id`, or for a tutorial written twice, once for the pad
    /// (`Tutorial.Boat`) and once for the PC's keys
    /// (`SHELL.PCShell.Tutorial_Boat_PC`), the one for what is played with
    /// now. The scripts choose between the two by `Gui.ControllerInUse` as
    /// a tip starts and never again, so taking up the pad with a tip on
    /// screen drew the keys' text with the pad's pictures: a thumbstick to
    /// accelerate where the pad's button is A (playtest 2026-12-16).
    /// Following it while the tip shows is the port's own (the 360 has only
    /// the pad).
    fn tip_for_hands(&self, id: &str) -> Option<String> {
        const KEYS: (&str, &str) = ("SHELL.PCShell.Tutorial_", "_PC");
        let other = if self.pad {
            id.strip_prefix(KEYS.0)
                .and_then(|t| t.strip_suffix(KEYS.1))
                .map(|t| format!("Tutorial.{t}"))
        } else {
            id.strip_prefix("Tutorial.")
                .map(|t| format!("{}{t}{}", KEYS.0, KEYS.1))
        };
        other
            .and_then(|o| self.lookup(&o))
            .or_else(|| self.lookup(id))
    }

    fn lookup(&self, id: &str) -> Option<String> {
        let s = self.strings.as_ref()?;
        id.strip_prefix("0x")
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .and_then(|k| s.get(k))
            .or_else(|| s.lookup(id))
            .map(str::to_owned)
    }

    /// Widget `id`'s text in spans as drawn: wrapped at its width, at
    /// spaces, when it wraps ([`Widget::wraps`]).
    pub fn text_spans(&self, id: u32) -> Vec<TextSpan> {
        let Some(w) = self.widgets.get(&id) else {
            return Vec::new();
        };
        if let Some(line) = &w.line_spans {
            return line.clone();
        }
        let spans = self.spans(&w.text);
        if !w.wraps {
            return spans;
        }
        let r = self.rect(id);
        let font = self.fonts.get(&w.font.to_ascii_lowercase());
        let unit = VIRTUAL_SIZE.1 / FONT_LINES * w.scale;
        let line_px = font.map_or(30.0, |f| f32::from(f.line_height));
        let width =
            |t: &str| unit * font.map_or(t.chars().count() as f32 * 12.0, |f| f.text_width(t));
        wrap_spans(spans, (r[2] - r[0]).max(1.0), width, line_px * unit)
    }

    /// Text width in virtual units, by the font if given one.
    fn text_width(&self, id: u32) -> f32 {
        let Some(w) = self.widgets.get(&id) else {
            return 0.0;
        };
        let text: String = self.text_spans(id).into_iter().map(|s| s.text).collect();
        let font = self.fonts.get(&w.font.to_ascii_lowercase());
        // The widest line.
        let px = text
            .split('\n')
            .map(|line| match font {
                Some(f) => f.text_width(line),
                None => line.chars().count() as f32 * 12.0,
            })
            .fold(0.0, f32::max);
        px * VIRTUAL_SIZE.1 / FONT_LINES * w.scale
    }

    /// Text height in virtual units: a line's for each line (wrapped
    /// ones too: the text buffers size their messages by it).
    fn text_height(&self, id: u32) -> f32 {
        let Some(w) = self.widgets.get(&id) else {
            return 0.0;
        };
        let px = self
            .fonts
            .get(&w.font.to_ascii_lowercase())
            .map_or(30.0, |f| f32::from(f.line_height));
        let text: String = self.text_spans(id).into_iter().map(|s| s.text).collect();
        let lines = text.trim_end_matches('\n').split('\n').count().max(1);
        px * lines as f32 * VIRTUAL_SIZE.1 / FONT_LINES * w.scale
    }

    /// The correction of the widget's nearest corrected ancestor (itself
    /// included). One the scripts never corrected is placed by its own
    /// anchors and box, the left and top unless told otherwise: from the
    /// 360 code, a widget corrects itself whenever its box is set
    /// (0x8238F9F8, 0x8238F8C0, into 0x82390550), so the script's
    /// `CorrectWidgetForResolution` is needed only as the screen changes.
    /// With the correction turned off (`SetWidgetUseResolutionCorrection`)
    /// it draws in the virtual screen centred on the screen (the 360
    /// takes its box as screen pixels). A child of a full-screen
    /// container (the front end's, `SetFullscreen("pan and scan")`) is
    /// placed on the screen by its own anchors, as a top-level widget is:
    /// the container is the screen.
    fn correction(&self, id: u32, width: f32, height: f32) -> Correction {
        let scale = height / VIRTUAL_SIZE.1;
        let mut at = Some(id);
        while let Some(i) = at {
            let Some(w) = self.widgets.get(&i) else {
                break;
            };
            if let Some(p) = w.correction {
                return Correction {
                    scale,
                    offset: [
                        p[0] * width / VIRTUAL_SIZE.0 - p[0] * scale,
                        p[1] * height / VIRTUAL_SIZE.1 - p[1] * scale,
                    ],
                };
            }
            if w.parent
                .and_then(|p| self.widgets.get(&p))
                .is_some_and(|p| p.fullscreen && p.kind == Kind::Widget)
            {
                return Correction::new(self.rect(i), w.anchors, width, height);
            }
            if w.parent.is_none() && w.resolution_correction {
                return Correction::new(self.rect(i), w.anchors, width, height);
            }
            at = w.parent;
        }
        Correction {
            scale,
            offset: [
                (width - VIRTUAL_SIZE.0 * scale) / 2.0,
                (height - VIRTUAL_SIZE.1 * scale) / 2.0,
            ],
        }
    }

    /// What to draw on a `width` x `height` screen, back to front.
    pub fn draw_list(&self, width: f32, height: f32) -> Vec<DrawItem> {
        let mut out = Vec::new();
        for &id in &self.order {
            let Some(w) = self.widgets.get(&id) else {
                continue;
            };
            if !w.visible || w.sleeping || w.inactive {
                continue;
            }
            let c = self.correction(id, width, height);
            let rect = if w.fullscreen {
                [0.0, 0.0, width, height]
            } else {
                c.apply(self.rect(id))
            };
            let colour = w.colour.map(|v| (v / 255.0).clamp(0.0, 1.0));
            match w.kind {
                Kind::Widget => {}
                Kind::Image => match &w.texture {
                    Some(t) => {
                        let uv = match w.tile {
                            Some((tw, th)) => {
                                let r = self.rect(id);
                                [0.0, 0.0, (r[2] - r[0]) / tw, (r[3] - r[1]) / th]
                            }
                            None => w.uv,
                        };
                        out.push(DrawItem::Quad {
                            widget: id,
                            texture: t.clone(),
                            uv,
                            colour,
                            rect,
                            rotation: w.rotation,
                            pie: pie(w),
                        });
                    }
                    None => out.push(DrawItem::Fill {
                        widget: id,
                        colour,
                        rect,
                    }),
                },
                Kind::Sprite => {
                    if let Some(t) = &w.texture {
                        out.push(DrawItem::Quad {
                            widget: id,
                            texture: t.clone(),
                            uv: sprite_uv(w),
                            colour,
                            rect,
                            rotation: w.rotation,
                            pie: None,
                        });
                    }
                }
                Kind::Text => {
                    if !w.text.is_empty() {
                        let spans = self.text_spans(id);
                        out.push(DrawItem::Text {
                            widget: id,
                            font: w.font.clone(),
                            text: spans.iter().map(|s| s.text.as_str()).collect(),
                            spans,
                            rect,
                            size: c.scale * VIRTUAL_SIZE.1 / FONT_LINES * w.scale,
                            colour,
                            justification: w.justification,
                            reveal: w.reveal,
                        });
                    }
                }
                Kind::Flash => out.push(DrawItem::Flash {
                    widget: id,
                    swf: w.swf.clone(),
                    rect,
                    fullscreen: w.fullscreen,
                }),
                Kind::Minimap => {
                    let call = |name: &str| {
                        w.minimap_calls
                            .get(name)
                            .map(|v| v.iter().map(|s| s.parse::<f32>().ok()).collect::<Vec<_>>())
                    };
                    // (centre x, y, player x, y, z, focus x, y, z, rotation).
                    let update = call("MinimapUpdate").unwrap_or_default();
                    let at = |i: usize| update.get(i).copied().flatten();
                    out.push(DrawItem::Minimap {
                        widget: id,
                        rect,
                        player: at(2).zip(at(3)).zip(at(4)).map(|((x, y), z)| [x, y, z]),
                        rotation: at(8).unwrap_or(0.0),
                        range: call("MinimapSetRange").and_then(|r| r.first().copied().flatten()),
                    });
                }
                Kind::Movie => out.push(DrawItem::Movie {
                    widget: id,
                    file: w.movie.clone(),
                    rect,
                    playing: w.movie_playing,
                }),
            }
        }
        // The Flash movies draw after every other widget, in their own
        // order: the 360's draw pass (0x82380E50) holds back widgets of the
        // Flash type (6) and draws them once the rest are drawn. So the
        // fanfare's movie shows over its full-screen fade, though the fade
        // is added after it.
        let (mut first, flash): (Vec<_>, Vec<_>) = out
            .into_iter()
            .partition(|i| !matches!(i, DrawItem::Flash { .. }));
        first.extend(flash);
        first
    }

    fn log_unknown(&mut self, name: &str) {
        self.unknown.insert(name.to_owned());
    }
}

/// Part of a text in one colour (`None`: the widget's colour). `text` may
/// hold `\n`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextSpan {
    pub text: String,
    /// RGB, 0..=1.
    pub colour: Option<[f32; 3]>,
    /// An inline icon in its place instead of text: the texture, a line
    /// high and square, tinted by the colour.
    pub icon: Option<String>,
}

impl TextSpan {
    /// The span's colour and alpha in a widget whose own are `own`. Its
    /// colour leaves the widget's alpha as it is, but for [`NEUTRAL`]'s,
    /// which is no more opaque than its shade.
    pub fn rgba(&self, own: [f32; 4]) -> [f32; 4] {
        let alpha = match self.colour {
            Some(NEUTRAL) => own[3].min(NEUTRAL[0]),
            _ => own[3],
        };
        let [r, g, b] = self.colour.unwrap_or([own[0], own[1], own[2]]);
        [r, g, b, alpha]
    }
}

/// Wrapped spans cut at their new lines: each line's spans, each keeping
/// the colour it had (an empty line has none).
fn span_lines(spans: Vec<TextSpan>) -> Vec<Vec<TextSpan>> {
    let mut lines: Vec<Vec<TextSpan>> = vec![Vec::new()];
    for span in spans {
        if span.icon.is_some() {
            lines
                .last_mut()
                .into_iter()
                .for_each(|l| l.push(span.clone()));
            continue;
        }
        for (i, part) in span.text.split('\n').enumerate() {
            if i > 0 {
                lines.push(Vec::new());
            }
            if !part.is_empty() {
                lines.last_mut().into_iter().for_each(|l| {
                    l.push(TextSpan {
                        text: part.to_owned(),
                        ..span.clone()
                    })
                });
            }
        }
    }
    lines
}

/// `spans` with a new line put for the space before each word that would
/// take its line past `max` (as `width` measures text; an icon is
/// `icon` wide). A word wider than `max` keeps a line to itself.
fn wrap_spans(
    spans: Vec<TextSpan>,
    max: f32,
    width: impl Fn(&str) -> f32,
    icon: f32,
) -> Vec<TextSpan> {
    let mut out: Vec<TextSpan> = Vec::with_capacity(spans.len());
    // The width of the line so far.
    let mut line = 0.0f32;
    for span in spans {
        if span.icon.is_some() {
            line += icon;
            out.push(span);
            continue;
        }
        let mut text = String::with_capacity(span.text.len());
        for (i, para) in span.text.split('\n').enumerate() {
            if i > 0 {
                text.push('\n');
                line = 0.0;
            }
            for (j, word) in para.split(' ').enumerate() {
                let space = if j > 0 { width(" ") } else { 0.0 };
                let w = width(word);
                if line > 0.0 && line + space + w > max {
                    // The break goes where the space was.
                    if j == 0 {
                        // At a span's start: the space ended the last one.
                        if let Some(prev) = out.iter_mut().rev().find(|s| s.icon.is_none())
                            && prev.text.ends_with(' ')
                        {
                            prev.text.pop();
                        }
                    }
                    text.push('\n');
                    line = w;
                } else {
                    if j > 0 {
                        text.push(' ');
                    }
                    line += space + w;
                }
                text.push_str(word);
            }
        }
        out.push(TextSpan { text, ..span });
    }
    out
}

/// The length of the bracketed token `s` starts with, nested brackets
/// included; `None` if it never closes.
pub(crate) fn bracket_len(s: &str) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// Splits a token's inside at the colons outside nested brackets.
pub(crate) fn split_top(s: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0, 0);
    for (i, c) in s.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => depth -= 1,
            ':' if depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

/// Fills `%d`, `%s`, `%S`, `%i`, `%f` (any case) from `args` in order;
/// `%%` is a percent sign.
pub(crate) fn fill(template: &str, args: &[String]) -> String {
    let mut out = String::new();
    let mut args = args.iter();
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.peek().map(char::to_ascii_lowercase) {
            Some('d' | 's' | 'i' | 'f' | 'u') => {
                chars.next();
                out.push_str(args.next().map_or("", String::as_str));
            }
            Some('%') => {
                chars.next();
                out.push('%');
            }
            _ => out.push('%'),
        }
    }
    out
}

/// The colour a markup word names. From the 360 code: the text parser
/// (0x8238D2B8) reads `[green]` and `[yellow]` as colour tokens, and the
/// text draw (0x8238DE68) gives their slots (0.5, 1, 0.5) and (1, 1, 0),
/// `[white]` (1, 1, 1); the other shades here are approximate.
fn colour_name(word: &str) -> Option<[f32; 3]> {
    let rgb = |r: u8, g: u8, b: u8| [r, g, b].map(|v| f32::from(v) / 255.0);
    Some(match word.to_ascii_lowercase().as_str() {
        "white" => [1.0, 1.0, 1.0],
        "green" => [0.5, 1.0, 0.5],
        "red" => rgb(216, 32, 32),
        // Footage agrees: Fiona's menu's "NEW!" ([yellow]) shows at about
        // 234,224,47 where the objectives' FFC800 shows at 225,180,49.
        "yellow" => [1.0, 1.0, 0.0],
        "orange" => rgb(255, 144, 32),
        "blue" => rgb(64, 144, 255),
        "grey" | "gray" => rgb(160, 160, 160),
        "black" => rgb(0, 0, 0),
        // Objectives' colours, as `MrxGuiInterface.tObjectiveMessageConfigs`
        // gives them in hex beside the words (FFC800, 33CC99).
        "objt" => rgb(0xff, 0xc8, 0x00),
        "2ndobjt" => rgb(0x33, 0xcc, 0x99),
        "neut" => NEUTRAL,
        _ => return None,
    })
}

/// `[neut]`, the colour of a prompt that cannot be taken yet (the oil
/// tank's with no pilot to fetch it): red, green and blue, and the most
/// opaque it is drawn ([`TextSpan::rgba`]). From the 360 code: the parser
/// (0x8238D2B8) gives the word its own colour token, the glyph builder
/// (0x8238C358) makes that the draw's fifth colour, and the draw
/// (0x8238DE68) gives it 0.6 (0x82B7D82C) for each of the three and for
/// the alpha, or the widget's own alpha where that is less.
const NEUTRAL: [f32; 3] = [0.6; 3];

/// The button page's glyphs below U+E01C that [`button_glyph`] gives no
/// word: U+E00C is an empty black disc and U+E00F is not on the page (the
/// 360's text code gives it to a word it has no picture for).
pub const UNMATCHED_GLYPHS: [char; 2] = ['\u{e00c}', '\u{e00f}'];

/// The glyph a control word stands for on the PC (`[pfire] Shoot`): the
/// HUD fonts keep the PC's button pictures on a page of their own
/// (`english_18`'s second, `pc\common_18_buttons`), at private-use
/// characters U+E000 on.
///
/// From the 360 code: the text code reads a bracketed word by its name
/// hash (0x8238D2B8) and swaps a control word for one character of the
/// font's button page (0x8238EA80, called for every control word by
/// 0x8238B390): `[jump]` U+E000, `[bash]` and `[honk]` U+E001, `[reload]`
/// U+E002, `[action]` U+E003, `[crouch]` U+E004, `[pfire]` U+E005,
/// `[sfire]` U+E006, `[pswitch]` U+E007, `[move]` and `[left stick]`
/// U+E008, `[aim]` and `[right stick]` U+E009, `[sprint]` U+E00A,
/// `[zoom]` U+E00B; the stick pushes `[l-stick left]`, `right`, `up`,
/// `down` U+E010 to U+E013 (`[left stick up]` and the like are the same
/// words: the hash switch gives both names one id), `[r-stick left]` to
/// `down` U+E014 to U+E017; the d-pad's up, down, right and left U+E018
/// to U+E01B (`[sswitch]` the left's); `[confirm]` U+E000 and `[cancel]`
/// U+E001 (swapped when a setting at 0x82B7C5F8 is 8, unread; taken
/// not to be for English). The PC font's page holds just those code
/// points (U+E000 to U+E01B, no U+E00F) and two more (U+E01C, U+E01D), so
/// it is taken to be drawn by the same table with the PC's pictures. So
/// the PC's car text `[move] Steer [left stick up] Accelerate[n][left
/// stick down] Brake/Reverse` shows three pictures. From footage (a PC
/// frame of that prompt, 360 lines): "Steer" and "Accelerate" are 21
/// pixels apart, about one 30-pixel glyph (at 720 lines) and its spaces,
/// not the 70 or so the written word would take, and both lines' words
/// start level, after glyphs of the same width (U+E008, U+E013).
///
/// Not from that table (inferred, by picture, as before): `[pda]` U+E00D
/// and `[pause]` U+E00E (the 360 has them the other way round), and
/// `[support]` the PC's headset U+E01C, a picture the 360's page has no
/// code for (the 360 gives it the d-pad's up, U+E018).
///
/// Words without a glyph show the key bound to them, if the host named it
/// ([`Screen::set_key_names`]), else stay as written.
pub fn button_glyph(word: &str) -> Option<char> {
    Some(match word.to_ascii_lowercase().as_str() {
        "jump" | "confirm" => '\u{e000}',
        "bash" | "honk" | "cancel" => '\u{e001}',
        "reload" => '\u{e002}',
        "action" => '\u{e003}',
        "crouch" => '\u{e004}',
        "pfire" => '\u{e005}',
        "sfire" => '\u{e006}',
        "pswitch" => '\u{e007}',
        "move" | "left stick" => '\u{e008}',
        "aim" | "right stick" => '\u{e009}',
        "sprint" => '\u{e00a}',
        "zoom" => '\u{e00b}',
        "pda" => '\u{e00d}',
        "pause" => '\u{e00e}',
        "l-stick left" | "left stick left" => '\u{e010}',
        "l-stick right" | "left stick right" => '\u{e011}',
        "l-stick up" | "left stick up" => '\u{e012}',
        "l-stick down" | "left stick down" => '\u{e013}',
        "r-stick left" => '\u{e014}',
        "r-stick right" => '\u{e015}',
        "r-stick up" => '\u{e016}',
        "r-stick down" => '\u{e017}',
        "dpad up" => '\u{e018}',
        "dpad down" => '\u{e019}',
        "dpad right" => '\u{e01a}',
        "dpad left" | "sswitch" => '\u{e01b}',
        "support" => '\u{e01c}',
        _ => return None,
    })
}

/// The character of the HUD fonts' symbol page a word stands for, one
/// inline icon of the text (`[cash] $25.0 K`, a contract's reward line).
///
/// From the 360 code: the text code reads a bracketed word by its name
/// hash (0x8238D2B8, against which all fifteen here were checked) and
/// swaps it for one character (0x8238EA80, called by 0x8238B390), these
/// for U+F100 to U+F10E. Not checked: that the PC's fonts draw the same
/// pictures there. They have symbols at U+F1xx (`m2_assets::font`).
fn font_icon(word: &str) -> Option<char> {
    Some(match word.to_ascii_lowercase().as_str() {
        "vehboat" => '\u{f100}',
        "vehmheavy" => '\u{f101}',
        "vehheli" => '\u{f102}',
        "supply" => '\u{f103}',
        "vehmlight" => '\u{f104}',
        "indent" => '\u{f105}',
        "cash" => '\u{f106}',
        "contract" => '\u{f107}',
        "airstrike" => '\u{f108}',
        "vehcivilian" => '\u{f109}',
        "fuel" => '\u{f10a}',
        "fuelsilo" => '\u{f10b}',
        "check0" => '\u{f10c}',
        "check1" => '\u{f10d}',
        "shop" => '\u{f10e}',
        _ => return None,
    })
}

/// The pad picture a control word stands for while an Xbox pad plays
/// ([`Screen::set_pad`]): one of the console's button textures vz.wad
/// keeps (`button_a`, `button_trigger_r`...), drawn inline as the
/// objective icons are.
///
/// From the game's data, two tables:
/// - the HUD movies' text formatter (`formatText`, as [`button_glyph`]
///   gives it): `[confirm]` A, `[bash]`, `[honk]` and `[cancel]` B,
///   `[reload]` X, `[action]` Y, `[move]` and `[left stick]` the left
///   stick, `[sswitch]` the d-pad's left;
/// - the pause screen's pad layout on foot (`tControlMap.human`, by the
///   scripts' `Joystick.BUTTON_*` numbers, which the shell's
///   `controllerText` puts by the pad's parts: 17 the left trigger, 18
///   the left bumper, 19 the left stick's press, 20 to 22 the right's,
///   23 Start, 24 Back): `[jump]` A, `[crouch]` the left trigger,
///   `[sfire]` (`Use_Explosive`) the left bumper, `[sprint]` the left
///   stick's press, `[pfire]` the right trigger, `[pswitch]` the right
///   bumper, `[zoom]` the right stick's press, `[pause]` Start, `[pda]`
///   Back (the texture `button_select`), `[support]` the d-pad's up
///   (`Support_Menu`, up and down). The formatter has `[support]` on the
///   left stick's press instead; the layout, which also puts sprint there,
///   is taken.
///
/// `[aim]` is the right stick, which the shell's own sample layout labels
/// `Aim Reticle/Camera`. The d-pad words, and the stick pushes the texts
/// name (`[left stick up]`, `[r-stick down]`), are their own pictures
/// (`button_joystick_l_up`...), which the PC font has none of.
pub fn pad_picture(word: &str) -> Option<&'static str> {
    Some(match word.to_ascii_lowercase().as_str() {
        "confirm" | "jump" => "button_a",
        "bash" | "honk" | "cancel" => "button_b",
        "reload" => "button_x",
        "action" => "button_y",
        "move" | "left stick" => "button_joystick_l",
        "left stick up" | "l-stick up" => "button_joystick_l_up",
        "left stick down" | "l-stick down" => "button_joystick_l_down",
        "r-stick up" | "right stick up" => "button_joystick_r_up",
        "r-stick down" | "right stick down" => "button_joystick_r_down",
        "aim" => "button_joystick_r",
        "crouch" => "button_trigger_l",
        "sfire" => "button_bumper_l",
        "sprint" => "button_joystick_l_press",
        "pfire" => "button_trigger_r",
        "pswitch" => "button_bumper_r",
        "zoom" => "button_joystick_r_press",
        "pause" => "button_start",
        "pda" => "button_select",
        "support" | "dpad up" => "button_dpad_up",
        "dpad down" => "button_dpad_down",
        "dpad left" | "sswitch" => "button_dpad_left",
        "dpad right" => "button_dpad_right",
        _ => return None,
    })
}

/// Whether `word` is a token the text draw shows as a picture: a flag, an
/// objective icon, a symbol or a button.
pub(crate) fn is_picture(word: &str) -> bool {
    is_plain_picture(word) || pad_picture(word).is_some() || button_glyph(word).is_some()
}

/// Whether `word` is a flag, an objective icon or a symbol, which stand
/// for no key.
pub(crate) fn is_plain_picture(word: &str) -> bool {
    inline_icon(word).is_some() || font_icon(word).is_some()
}

/// The texture an inline icon word stands for (`MrxUtil.tInlineIcons`:
/// `[objdeliver]`, and `[objdeliver2]` for secondary objectives), by the
/// objective icon textures' names (`HUD_objective_deliverable`...).
fn inline_icon(word: &str) -> Option<&'static str> {
    let w = word.to_ascii_lowercase();
    Some(match w.strip_suffix('2').unwrap_or(&w) {
        "objaction" => "HUD_objective_action",
        "objoutpost" => "HUD_objective_outpost",
        "objdeliver" => "HUD_objective_deliverable",
        "objdestroy" => "HUD_objective_destroy",
        "objdefend" => "HUD_objective_defend",
        "objverify" => "HUD_objective_verify",
        // The factions' flags (`[flagpmc]` in a contract's terms, after
        // `[Briefing.Faction]:`), as the HUD movies' text formatter
        // (`formatText`, topbar) has them: its words and its 32 x 32
        // `faction_*` pictures, paired by name (AN the Allied Nations, CV
        // the civilians, OC Universal Petroleum). Those pictures live only
        // in the movies; drawn here are vz.wad's own `HUD_faction_*` (the
        // HUD's disguise marker's `_tFactionTextures`). Invented: which
        // pictures the native text widget draws is not traced.
        "flagallies" => "HUD_faction_AN",
        "flagchina" => "HUD_faction_CH",
        "flagcivilian" => "HUD_faction_CV",
        "flagguerillas" => "HUD_faction_GR",
        "flagoil" => "HUD_faction_OC",
        "flagpirates" => "HUD_faction_PR",
        "flagpmc" => "HUD_faction_PMC",
        "flagvz" => "HUD_faction_VZ",
        _ => return None,
    })
}

/// An image's pie slice, as `SetImagePieSliceRender(id, from, to)` gives
/// it: `MrxGuiHudReticle` cuts the target-health ring to 130..230 (centred
/// on 180, under the reticle as footage shows it) and shortens it from the
/// first end as health falls. Else, while its clock runs, the clock's
/// wedge (0x82385570 draws a pie slice first).
fn pie(w: &Widget) -> Option<[f32; 2]> {
    match w.pie_slice.as_deref() {
        Some([from, to, ..]) => Some([*from, *to]),
        _ => w.clock.wedge(),
    }
}

/// A sprite run (`AnimateSprite(id, from, to, seconds, loop)`, a sprite
/// widget's `PlayAnimation`): frames `from` to `to` (either way) in
/// `seconds` all told, again and again if `looping`, else stopping at
/// `to`. That `seconds` is the whole run's, not each frame's, is read off
/// the scripts' calls: three frames of sparks in 0.25 s, the laser
/// reticle's 31-frame circle in its lock time.
#[derive(Clone, Debug, PartialEq)]
pub struct SpriteRun {
    pub from: u32,
    pub to: u32,
    pub seconds: f32,
    pub looping: bool,
    pub elapsed: f32,
}

impl SpriteRun {
    /// The frame now, and whether the run is over.
    fn frame(&self) -> (u32, bool) {
        let count = self.from.abs_diff(self.to) + 1;
        let step = if self.seconds > 0.0 {
            (self.elapsed / self.seconds * count as f32).floor() as u32
        } else {
            count
        };
        let (step, done) = if self.looping {
            (step % count, false)
        } else {
            (step.min(count - 1), step >= count)
        };
        let frame = if self.to >= self.from {
            self.from + step
        } else {
            self.from - step
        };
        (frame, done)
    }
}

/// The texture rectangle of a sprite's current frame: frames left to
/// right, then down, from the frame rectangle's corner.
fn sprite_uv(w: &Widget) -> [f32; 4] {
    let [tw, th] = w.sprite_texture_size;
    let [fw, fh] = w.sprite_frame_size;
    if tw <= 0.0 || th <= 0.0 || fw <= 0.0 || fh <= 0.0 {
        return w.uv;
    }
    let cols = ((tw / fw).floor() as u32).max(1);
    let (col, row) = (w.sprite_frame % cols, w.sprite_frame / cols);
    let u = w.uv[0] + col as f32 * fw / tw;
    let v = w.uv[1] + row as f32 * fh / th;
    [u, v, u + fw / tw, v + fh / th]
}

/// Maps `r` as it sat in `from` onto `to`: it moves with the parent's
/// corner, keeping its own size and its offset from that corner.
///
/// It once stretched with the parent too. The game's dialog boxes
/// (`MrxGuiDialogBox._BuildDialogBox`) place their lines one under the
/// other and only then size the box to fit them, so stretched, their
/// lines were squeezed together and drawn over each other. Inferred from
/// the scripts: they size and place each child themselves.
fn map_rect(r: [f32; 4], from: [f32; 4], to: [f32; 4]) -> [f32; 4] {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    [r[0] + dx, r[1] + dy, r[2] + dx, r[3] + dy]
}

/// The anchor a script names (`left`, `center`, `right`, `top`, `bottom`).
/// An anchor as `Widget:SetAnchoring` passes it (-1 left or top, 0 centre,
/// 1 right or bottom), or a justification's name.
fn anchor_of(v: Option<&Value>) -> Anchor {
    let n = match v {
        Some(Value::Integer(i)) => Some(*i as f64),
        Some(Value::Number(n)) => Some(*n),
        _ => None,
    };
    if let Some(n) = n {
        return match n {
            n if n < 0.0 => Anchor::Start,
            n if n > 0.0 => Anchor::End,
            _ => Anchor::Centre,
        };
    }
    let Some(Value::String(s)) = v else {
        return Anchor::Start;
    };
    let s = s.to_string_lossy().to_ascii_lowercase();
    if s.contains("cent") || s.contains("mid") {
        Anchor::Centre
    } else if s.contains("right") || s.contains("bottom") {
        Anchor::End
    } else {
        Anchor::Start
    }
}

fn anchor_name(a: Anchor, horizontal: bool) -> &'static str {
    match (a, horizontal) {
        (Anchor::Start, true) => "left",
        (Anchor::Start, false) => "top",
        (Anchor::Centre, _) => "center",
        (Anchor::End, true) => "right",
        (Anchor::End, false) => "bottom",
    }
}

/// A native's arguments.
struct Args(Vec<Value>);

impl Args {
    fn get(&self, i: usize) -> Option<&Value> {
        self.0.get(i)
    }

    fn num(&self, i: usize) -> Option<f64> {
        match self.0.get(i) {
            Some(Value::Integer(n)) => Some(*n as f64),
            Some(Value::Number(n)) => Some(*n),
            _ => None,
        }
    }

    fn f(&self, i: usize) -> Option<f32> {
        self.num(i).map(|v| v as f32)
    }

    fn id(&self, i: usize) -> u32 {
        self.num(i).map_or(0, |v| v as u32)
    }

    fn text(&self, i: usize) -> Option<String> {
        match self.0.get(i) {
            Some(Value::String(s)) => Some(s.to_string_lossy()),
            Some(Value::Integer(n)) => Some(n.to_string()),
            Some(Value::Number(n)) => Some(n.to_string()),
            _ => None,
        }
    }

    fn truthy(&self, i: usize) -> bool {
        !matches!(
            self.0.get(i),
            None | Some(Value::Nil) | Some(Value::Boolean(false))
        )
    }

    /// Everything from `i` on, as text (for recorded calls).
    fn texts(&self, i: usize) -> Vec<String> {
        self.0
            .iter()
            .skip(i)
            .map(|v| match v {
                Value::String(s) => s.to_string_lossy(),
                Value::Integer(n) => n.to_string(),
                Value::Number(n) => n.to_string(),
                Value::Boolean(b) => b.to_string(),
                Value::Nil => "nil".to_owned(),
                other => format!("<{}>", other.type_name()),
            })
            .collect()
    }
}

/// The box `SetWidgetLocation(id, x1, y1, x2, y2)` asks for, as the 360's
/// native (0x8231CA30) reads it: with `x1` and `y1` and neither `x2` nor
/// `y2` the widget moves there and keeps its size (the reticle follows
/// the aim so); otherwise each coordinate not given keeps its value (the
/// dialog box's cursor takes an option's `nil, y1, nil, y2`).
fn new_location(s: &Screen, a: &Args) -> [f32; 4] {
    let old = s.rect(a.id(0));
    match [a.f(1), a.f(2), a.f(3), a.f(4)] {
        [Some(x1), Some(y1), None, None] => [x1, y1, x1 + old[2] - old[0], y1 + old[3] - old[1]],
        [x1, y1, x2, y2] => [
            x1.unwrap_or(old[0]),
            y1.unwrap_or(old[1]),
            x2.unwrap_or(old[2]),
            y2.unwrap_or(old[3]),
        ],
    }
}

/// Keeps a `Minimap*` call's latest arguments on its widget.
fn record_minimap(s: &mut Screen, name: &str, a: &Args) -> mlua::Result<MultiValue> {
    if let Some(w) = s.widgets.get_mut(&a.id(0)) {
        w.minimap_calls.insert(name.to_owned(), a.texts(1));
    }
    Ok(MultiValue::new())
}

fn ret<T: IntoLuaMulti>(lua: &Lua, v: T) -> mlua::Result<MultiValue> {
    v.into_lua_multi(lua)
}

/// Keeps a function and its data for calling later; `None` if `f` is not
/// a function.
fn keep_callback(
    screen: &mut Screen,
    lua: &Lua,
    f: Option<&Value>,
    data: Option<&Value>,
) -> mlua::Result<Option<u32>> {
    let Some(Value::Function(f)) = f else {
        return Ok(None);
    };
    screen.next_callback += 1;
    let handle = screen.next_callback;
    let table: Table = lua.named_registry_value(CALLBACKS)?;
    let entry = lua.create_table()?;
    entry.raw_set(1, f.clone())?;
    if let Some(d @ Value::Table(_)) = data {
        entry.raw_set(2, d.clone())?;
    }
    table.raw_set(handle, entry)?;
    Ok(Some(handle))
}

/// Calls a kept callback with its data then `extra`.
fn call_back(lua: &Lua, handle: u32, extra: &[f64]) -> mlua::Result<()> {
    let extra: Vec<Value> = extra.iter().map(|v| Value::Number(*v)).collect();
    call_back_with(lua, handle, extra)
}

/// Calls a kept callback with its data then `extra`.
fn call_back_with(lua: &Lua, handle: u32, extra: Vec<Value>) -> mlua::Result<()> {
    let table: Table = lua.named_registry_value(CALLBACKS)?;
    let Some(entry) = table.raw_get::<Option<Table>>(handle)? else {
        return Ok(());
    };
    let f: Function = entry.raw_get(1)?;
    let mut args: Vec<Value> = match entry.raw_get::<Option<Table>>(2)? {
        Some(d) => d.sequence_values::<Value>().collect::<mlua::Result<_>>()?,
        None => Vec::new(),
    };
    args.extend(extra);
    f.call::<()>(MultiValue::from_vec(args))
}

fn forget_callback(lua: &Lua, handle: u32) -> mlua::Result<()> {
    let table: Table = lua.named_registry_value(CALLBACKS)?;
    table.raw_set(handle, Value::Nil)
}

/// The screen installed in `lua`, if any.
pub fn screen(lua: &Lua) -> Option<ScreenRef> {
    lua.app_data_ref::<ScreenRef>().map(|s| Rc::clone(&s))
}

/// The names the scripts gave their widgets, by id. The natives are
/// created without one (`_GuiInternal.CreateImageWidget()`); the layout's
/// `name` stays on the scripts' side, in the widget object MrxGuiBase's
/// `WidgetIdIndex[uId]` holds (`BasicData.name`).
pub fn script_names(lua: &Lua) -> BTreeMap<u32, String> {
    let mut names = BTreeMap::new();
    let index = lua
        .globals()
        .get::<Option<Table>>("MrxGuiBase")
        .ok()
        .flatten()
        .and_then(|m| m.get::<Option<Table>>("WidgetIdIndex").ok().flatten());
    let Some(index) = index else {
        return names;
    };
    for (id, widget) in index.pairs::<Value, Table>().flatten() {
        let id = match id {
            Value::Integer(i) => i as u32,
            Value::Number(n) => n as u32,
            _ => continue,
        };
        let name = widget
            .get::<Option<Table>>("BasicData")
            .ok()
            .flatten()
            .and_then(|b| b.get::<Option<String>>("name").ok().flatten());
        if let Some(name) = name {
            names.insert(id, name);
        }
    }
    names
}

/// The name the scripts' screen fades have (`MrxGui`'s `_sFadeWidgetName`).
const FADE_WIDGET: &str = "Fullscreen Fade Effect Widget";

/// The colour (RGBA, 0 to 1) a player's own screen fade covers the screen
/// with now, if it shows at all: `MrxGui.FadeToColor` and `FadeFromColor`
/// called with a player, as the hero's survival mode does (red, 100 of
/// 255).
///
/// From the 360's scripts: with a player, the fade is an untextured image
/// widget over the whole screen that the player owns, apart from the one
/// global fade (black, for the movies and moves), which has no owner and
/// is not told here.
pub fn player_cover(lua: &Lua) -> Option<[f32; 4]> {
    let screen = screen(lua)?;
    let covers: Vec<(u32, [f32; 4])> = screen
        .borrow()
        .draw_list(VIRTUAL_SIZE.0, VIRTUAL_SIZE.1)
        .into_iter()
        .filter_map(|item| match item {
            DrawItem::Fill { widget, colour, .. } if colour[3] > 0.0 => Some((widget, colour)),
            _ => None,
        })
        .filter(|(id, _)| screen.borrow().widget(*id).is_some_and(|w| w.fullscreen))
        .collect();
    if covers.is_empty() {
        return None;
    }
    let index = lua
        .globals()
        .get::<Option<Table>>("MrxGuiBase")
        .ok()??
        .get::<Option<Table>>("WidgetIdIndex")
        .ok()??;
    covers.into_iter().rev().find_map(|(id, colour)| {
        let widget = index.get::<Option<Table>>(id).ok()??;
        let basic = widget.get::<Option<Table>>("BasicData").ok()??;
        let name = basic.get::<Option<String>>("name").ok()??;
        let owned = !basic.get::<Value>("uOwnerGuid").ok()?.is_nil();
        (name == FADE_WIDGET && owned).then_some(colour)
    })
}

type Native = fn(&mut Screen, &Lua, &Args) -> mlua::Result<MultiValue>;

/// Installs `_GuiInternal` over a new [`Screen`] (kept as the Lua state's
/// app data, see [`screen`]) and returns it.
pub fn install(lua: &Lua) -> mlua::Result<ScreenRef> {
    let screen: ScreenRef = Rc::new(RefCell::new(Screen {
        reticle: RETICLE,
        ..Screen::default()
    }));
    lua.set_named_registry_value(CALLBACKS, lua.create_table()?)?;
    let g = lua.create_table()?;
    for (name, f) in NATIVES {
        let s = Rc::clone(&screen);
        let f: Native = *f;
        g.raw_set(
            *name,
            safe_function(lua, move |lua, args| {
                let args = Args(args.into_iter().collect());
                // Natives never call back into Lua while borrowed.
                f(&mut s.borrow_mut(), lua, &args)
            })?,
        )?;
    }
    // The current engine: `Widget:SetVisible` leaves the children to the
    // native.
    g.raw_set("nVersion", 1)?;
    let s = Rc::clone(&screen);
    let fallback = safe_function(lua, move |lua, args| {
        let Some(Value::String(k)) = args.into_iter().nth(1) else {
            return Ok(MultiValue::new());
        };
        let k = k.to_string_lossy();
        s.borrow_mut().log_unknown(&k);
        let s = Rc::clone(&s);
        let f = if k.starts_with("Create") {
            safe_function(lua, move |lua, _| {
                let id = s.borrow_mut().create(Kind::Widget, String::new());
                ret(lua, id)
            })?
        } else if k.starts_with("Get") {
            safe_function(lua, |lua, _| ret(lua, (0, 0, 0, 0)))?
        } else if k.starts_with("Is") {
            safe_function(lua, |lua, _| ret(lua, false))?
        } else {
            safe_function(lua, |_, _| Ok(MultiValue::new()))?
        };
        ret(lua, f)
    })?;
    let meta = lua.create_table()?;
    meta.raw_set("__index", fallback)?;
    g.set_metatable(Some(meta))?;
    lua.globals().raw_set("_GuiInternal", g)?;
    // `Gui.GetReticlePosition(owner)`: the aim point, in the plain `Gui`
    // library table (made here if the host has none yet).
    let gui = match lua.globals().raw_get::<Value>("Gui")? {
        Value::Table(t) if t.metatable().is_none() => t,
        _ => {
            let t = lua.create_table()?;
            lua.globals().raw_set("Gui", &t)?;
            t
        }
    };
    let s = Rc::clone(&screen);
    gui.raw_set(
        "GetReticlePosition",
        safe_function(lua, move |lua, _| {
            let [x, y] = s.borrow().reticle;
            ret(lua, (x, y))
        })?,
    )?;
    // `Gui.IsXboxController()`: whether an Xbox pad plays. The PC's own
    // hijack HUD asks it to pick `icon_hijack_xbox_button_*` over its
    // keyboard pictures.
    let s = Rc::clone(&screen);
    gui.raw_set(
        "IsXboxController",
        safe_function(lua, move |lua, _| ret(lua, s.borrow().pad))?,
    )?;
    // `Gui.ControllerInUse()`: the same, as the PC's own scripts ask it
    // (the 360 registers no such native: its scripts find it missing).
    // The vehicle and handbrake tutorials (`WifTutorialBoat`,
    // `WifTutorialWheeledVehicleBasic`, the handbrake hint) call it when
    // it is there and pick the pad's texts by it, `[Tutorial.Boat]`'s
    // `[jump] Accelerate [reload] Brake/Reverse` over the PC's `[left
    // stick up] Accelerate`.
    let s = Rc::clone(&screen);
    gui.raw_set(
        "ControllerInUse",
        safe_function(lua, move |lua, _| ret(lua, s.borrow().pad))?,
    )?;
    // `Player.GetCameraXZHeading(owner)`, likewise in `Player`.
    let player = match lua.globals().raw_get::<Value>("Player")? {
        Value::Table(t) if t.metatable().is_none() => t,
        _ => {
            let t = lua.create_table()?;
            lua.globals().raw_set("Player", &t)?;
            t
        }
    };
    let s = Rc::clone(&screen);
    player.raw_set(
        "GetCameraXZHeading",
        safe_function(lua, move |lua, _| ret(lua, s.borrow().heading))?,
    )?;
    // `String.GetHash(name)`, likewise in `String`: the support scripts
    // key their recruits by it (`MrxSupportManager.IsRecruitAvailable`;
    // the support menu greys out an item whose recruit it can't find).
    // The engine's hash, as light userdata (`crate::script_hash`).
    let string = match lua.globals().raw_get::<Value>("String")? {
        Value::Table(t) if t.metatable().is_none() => t,
        _ => {
            let t = lua.create_table()?;
            lua.globals().raw_set("String", &t)?;
            t
        }
    };
    string.raw_set(
        "GetHash",
        safe_function(lua, |_, args| {
            let args: Vec<Value> = args.into_iter().collect();
            Ok(crate::script_hash::get_hash_native(&args))
        })?,
    )?;
    lua.set_app_data(Rc::clone(&screen));
    Ok(screen)
}

/// Advances the screen by `dt` seconds: animations step and call back when
/// done, update callbacks run, and `MrxGuiBase.Run()` processes the events
/// the scripts queued. Errors are kept in the log ([`Screen::take_log`]).
pub fn tick(lua: &Lua, dt: f64) {
    let Some(screen) = screen(lua) else {
        return;
    };
    let due = screen.borrow_mut().advance(dt as f32);
    let mut errors = Vec::new();
    for (handle, extra) in due {
        let once = extra.is_empty();
        if let Err(e) = call_back(lua, handle, &extra) {
            errors.push(format!("gui callback: {e}"));
        }
        if once {
            let _ = forget_callback(lua, handle);
        }
    }
    let run = lua
        .globals()
        .get::<Option<Table>>("MrxGuiBase")
        .ok()
        .flatten()
        .and_then(|m| m.get::<Option<Function>>("Run").ok().flatten());
    if let Some(run) = run
        && let Err(e) = run.call::<()>(())
    {
        errors.push(format!("MrxGuiBase.Run: {e}"));
    }
    screen.borrow_mut().log.extend(errors);
}

/// Delivers a Flash movie's `fscommand(command, argument)` from widget
/// `widget` to the callback the scripts set for `command`
/// (`FlashWidget:SetFlashEventHandler(command, handler, data)` sets
/// `_FlashCallback` with `{ widget, handler, data }`, which calls
/// `handler(widget, argument, unpack(data))`). Returns whether one was
/// set.
pub fn flash_command(lua: &Lua, widget: u32, command: &str, argument: &str) -> mlua::Result<bool> {
    let Some(screen) = screen(lua) else {
        return Ok(false);
    };
    let handle = screen
        .borrow()
        .widgets
        .get(&widget)
        .and_then(|w| w.flash_handlers.get(command).copied());
    let Some(handle) = handle else {
        return Ok(false);
    };
    call_back_with(
        lua,
        handle,
        vec![Value::String(lua.create_string(argument)?)],
    )?;
    Ok(true)
}

/// Delivers an engine event to the handlers registered for it, with
/// `args` after each handler's own data (`GuiHealthUpdate` with health,
/// maximum and whether in a vehicle). Returns how many handlers ran.
///
/// Don't fire `GuiInitialization`: the game's own loading initialises
/// every widget, and handlers run twice record wrong animation points.
///
/// From the 360 code: only the kinds of the script events' table
/// ([`crate::events::KINDS`]) come through `Event`. Anything else the
/// engine tells the screen it sends as a table with its `EventType`
/// (0x82372980, 0x8236EB60: `TogglePDA`, `ShowSaveIcon`), and the scripts
/// hand that to the widgets filed for it
/// (`MrxGuiBase.ProcessEventImmediate`): [`send`].
pub fn fire(lua: &Lua, event: &str, args: impl IntoLuaMulti) -> mlua::Result<usize> {
    let args = args.into_lua_multi(lua)?;
    if crate::events::kind_index(event).is_none() {
        let shown = show_args(&args);
        let table = match args.into_iter().next() {
            Some(Value::Table(t)) => t,
            _ => lua.create_table()?,
        };
        let heard = send(lua, event, &table)?;
        note_fired(event, shown, heard);
        return Ok(heard);
    }
    let event_lib: Option<Table> = lua.globals().get("Event")?;
    let Some(fire) =
        event_lib.and_then(|e| e.raw_get::<Option<Function>>("__m2_fire").ok().flatten())
    else {
        return Ok(0);
    };
    let shown = show_args(&args);
    let mut call = vec![Value::String(lua.create_string(event)?)];
    call.extend(args);
    let heard = fire.call::<usize>(MultiValue::from_vec(call))?;
    note_fired(event, shown, heard);
    Ok(heard)
}

/// The screen's events the engine sends with their `EventType` alone, no
/// player named (0x8239BBD8, the save manager's).
const FOR_NO_PLAYER: [&str; 2] = ["ShowSaveIcon", "HideSaveIcon"];

/// Sends the screen an event table of `EventType` `event` through the
/// scripts' own `MrxGuiBase.ProcessEventImmediate`, which calls each
/// widget filed under it in `WidgetManager.WidgetEventIndex` (by
/// `Widget:SetEventHandler`, for a name `Event` has no kind of) with the
/// widget and the table; `ControllerInput` goes to the widget that holds
/// the controls alone. The player's guid goes with it (`uPlayerGuid`), as
/// in the engine's own, but not with the save icon's ([`FOR_NO_PLAYER`]):
/// a widget owned by no one is passed over when a player is named. Returns
/// how many widgets are filed for it (0 before the scripts are loaded).
fn send(lua: &Lua, event: &str, table: &Table) -> mlua::Result<usize> {
    let names_player = !FOR_NO_PLAYER.contains(&event);
    let Some(base) = lua.globals().get::<Option<Table>>("MrxGuiBase")? else {
        return Ok(0);
    };
    let Some(process) = base.get::<Option<Function>>("ProcessEventImmediate")? else {
        return Ok(0);
    };
    table.raw_set("EventType", event)?;
    if names_player && !table.contains_key("uPlayerGuid")? {
        table.raw_set("uPlayerGuid", crate::events::guid_value(PLAYER))?;
    }
    let filed = base
        .get::<Option<Table>>("WidgetManager")?
        .and_then(|m| m.get::<Option<Table>>("WidgetEventIndex").ok().flatten())
        .and_then(|i| i.get::<Option<Table>>(event).ok().flatten())
        .map_or(0, |w| w.pairs::<Value, Value>().count());
    process.call::<()>(table)?;
    Ok(filed)
}

/// How often an engine event went to the scripts, how many handlers heard
/// it in all, and what it passed the first and the last time: the HUD's
/// measurement log ([`fired_summary`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FiredTally {
    pub count: u64,
    pub heard: u64,
    pub first: String,
    pub last: String,
}

thread_local! {
    static FIRED: RefCell<BTreeMap<String, FiredTally>> = const { RefCell::new(BTreeMap::new()) };
}

/// Counts one firing of `event` ([`FiredTally`]); `shown` is its
/// arguments as [`show_args`] words them.
pub fn note_fired(event: &str, shown: String, heard: usize) {
    FIRED.with(|f| {
        let mut f = f.borrow_mut();
        let t = f.entry(event.to_owned()).or_default();
        if t.count == 0 {
            t.first.clone_from(&shown);
        }
        t.count += 1;
        t.heard += heard as u64;
        t.last = shown;
    });
}

/// The events fired on this thread so far, by name.
pub fn fired_tallies() -> BTreeMap<String, FiredTally> {
    FIRED.with(|f| f.borrow().clone())
}

/// One line per event fired so far: `name count/heard first=(..) last=(..)`.
pub fn fired_summary() -> Vec<String> {
    fired_tallies()
        .into_iter()
        .map(|(name, t)| {
            format!(
                "{name} {}/{} first=({}) last=({})",
                t.count, t.heard, t.first, t.last
            )
        })
        .collect()
}

/// An event's arguments in a line: tables one level deep, by sorted key.
pub fn show_args(args: &MultiValue) -> String {
    args.iter()
        .map(|v| match v {
            Value::Table(t) => {
                let mut pairs: Vec<String> = t
                    .clone()
                    .pairs::<Value, Value>()
                    .filter_map(Result::ok)
                    .map(|(k, v)| {
                        let k = match &k {
                            Value::String(s) => s.to_string_lossy(),
                            other => show_arg(other),
                        };
                        format!("{k}={}", show_arg(&v))
                    })
                    .collect();
                pairs.sort();
                format!("{{{}}}", pairs.join(" "))
            }
            other => show_arg(other),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// What `SendFlashInput` asks done with a key. From the 360 code
/// (`0x823223F8`): its third argument's first letter picks it, `h` hold
/// (2), `r` release (3), anything else or nothing press (1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlashInput {
    Press,
    Hold,
    Release,
}

/// How many inputs a Flash widget keeps till its next update (the 360's
/// queue holds 32; more are dropped).
const FLASH_INPUTS: usize = 32;

/// `SendFlash...AnalogInput(widget, x, y)`: the movie's `function(x, y)`.
fn analog(s: &mut Screen, a: &Args, function: &str) -> mlua::Result<MultiValue> {
    let args = a.0.iter().skip(1).take(2).map(FlashArg::of).collect();
    if let Some(w) = s.widgets.get_mut(&a.id(0)) {
        w.flash_calls.push((function.to_owned(), args));
    }
    Ok(MultiValue::new())
}

macro_rules! natives {
    ($($name:literal => $f:expr,)*) => {
        const NATIVES: &[(&str, Native)] = &[$(($name, $f),)*];
    };
}

fn create(kind: Kind) -> impl Fn(&mut Screen, &Lua, &Args) -> mlua::Result<MultiValue> {
    move |s, lua, a| {
        let id = s.create(kind, a.text(0).unwrap_or_default());
        // Not drawn until added: the scripts' widget objects start
        // disabled (`bEnabled = false`), and `MrxGui.AddWidget` activates
        // them (`ActivateWidget(id, true)`), `RemoveWidget` deactivates.
        // The text buffers make each message's widget as it is queued
        // and add it only when its turn comes.
        if let Some(w) = s.widgets.get_mut(&id) {
            w.inactive = true;
        }
        ret(lua, id)
    }
}

natives! {
    "CreateWidget" => |s, l, a| create(Kind::Widget)(s, l, a),
    "CreateImageWidget" => |s, l, a| create(Kind::Image)(s, l, a),
    "CreateTextWidget" => |s, l, a| create(Kind::Text)(s, l, a),
    "CreateSpriteWidget" => |s, l, a| create(Kind::Sprite)(s, l, a),
    "CreateFlashWidget" => |s, l, a| create(Kind::Flash)(s, l, a),
    "CreateMovieWidget" => |s, l, a| create(Kind::Movie)(s, l, a),
    "DeleteWidget" => |s, _, a| {
        s.delete(a.id(0));
        Ok(MultiValue::new())
    },
    "ActivateWidget" => |s, _, a| {
        // `WidgetManager.AddWidget` activates, `RemoveWidget` deactivates.
        let active = a.get(1).is_none_or(|v| !matches!(v, Value::Nil | Value::Boolean(false)));
        s.activate(a.id(0), active);
        Ok(MultiValue::new())
    },
    "SetWidgetVisible" => |s, _, a| {
        s.set_visible(a.id(0), a.truthy(1));
        Ok(MultiValue::new())
    },
    "GetWidgetVisible" => |s, l, a| ret(l, s.widget(a.id(0)).is_some_and(|w| w.visible)),
    "SetWidgetSleep" => |s, _, a| {
        let sleep = a.truthy(1);
        for i in s.subtree(a.id(0)) {
            if let Some(w) = s.widgets.get_mut(&i) {
                w.sleeping = sleep;
            }
        }
        Ok(MultiValue::new())
    },
    "GetWidgetSleep" => |s, l, a| ret(l, s.widget(a.id(0)).is_some_and(|w| w.sleeping)),
    "SetWidgetLocation" => |s, _, a| {
        let r = new_location(s, a);
        s.set_rect(a.id(0), r);
        Ok(MultiValue::new())
    },
    "GetWidgetLocation" => |s, l, a| {
        let r = s.rect(a.id(0));
        ret(l, (r[0], r[1], r[2], r[3]))
    },
    // The corrected box is the box: corrections apply when drawing.
    "SetWidgetCorrectedLocation" => |s, _, a| {
        let r = new_location(s, a);
        s.set_rect(a.id(0), r);
        Ok(MultiValue::new())
    },
    "GetWidgetCorrectedLocation" => |s, l, a| {
        let r = s.rect(a.id(0));
        ret(l, (r[0], r[1], r[2], r[3]))
    },
    "SetWidgetColor" => |s, _, a| {
        let ch = |i| a.num(i).filter(|v| *v >= KEEP).map(|v| v as f32);
        s.set_colour(a.id(0), [ch(1), ch(2), ch(3), ch(4)], a.truthy(5));
        Ok(MultiValue::new())
    },
    "GetWidgetColor" => |s, l, a| {
        let c = s.widget(a.id(0)).map_or([255.0; 4], |w| w.colour);
        ret(l, (c[0], c[1], c[2], c[3]))
    },
    "SetWidgetAnchoring" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.anchors = (anchor_of(a.get(1)), anchor_of(a.get(2)));
        }
        Ok(MultiValue::new())
    },
    "GetWidgetAnchoring" => |s, l, a| {
        let (h, v) = s.widget(a.id(0)).map_or((Anchor::Start, Anchor::Start), |w| w.anchors);
        // As `SetWidgetAnchoring` takes them: `Widget:SetAnchoring` passes
        // back what this answers for a side it is not given.
        let n = |a| match a {
            Anchor::Start => -1,
            Anchor::Centre => 0,
            Anchor::End => 1,
        };
        ret(l, (n(h), n(v)))
    },
    "CorrectWidgetForResolution" => |s, _, a| {
        // A widget with a parent moves with it: `MrxGuiBase` corrects every
        // widget on a resolution change, and children corrected by their
        // own anchors would come apart from their frames.
        let id = a.id(0);
        let r = s.rect(id);
        if let Some(w) = s.widgets.get_mut(&id)
            && w.parent.is_none()
        {
            let point = |anchor, lo: f32, hi: f32| match anchor {
                Anchor::Start => lo,
                Anchor::Centre => (lo + hi) / 2.0,
                Anchor::End => hi,
            };
            w.correction = Some([point(w.anchors.0, r[0], r[2]), point(w.anchors.1, r[1], r[3])]);
        }
        Ok(MultiValue::new())
    },
    "AddWidgetChild" => |s, _, a| {
        s.add_child(a.id(0), a.id(1));
        Ok(MultiValue::new())
    },
    "SetWidgetChild" => |s, _, a| {
        s.add_child(a.id(0), a.id(1));
        Ok(MultiValue::new())
    },
    "RemoveWidgetChild" => |s, _, a| {
        s.remove_child(a.id(0), a.id(1));
        Ok(MultiValue::new())
    },
    "RemoveAllWidgetChildren" => |s, _, a| {
        let id = a.id(0);
        let children = s.widget(id).map(|w| w.children.clone()).unwrap_or_default();
        for c in children {
            s.remove_child(id, c);
        }
        Ok(MultiValue::new())
    },
    "GetWidgetChildren" => |s, l, a| {
        let children = s.widget(a.id(0)).map(|w| w.children.clone()).unwrap_or_default();
        let t = l.create_sequence_from(children.iter().copied())?;
        ret(l, (t, children.len()))
    },
    "PushWidgetToFront" => |s, _, a| {
        let ids = s.pushed(a.id(0));
        s.order.retain(|o| !ids.contains(o));
        s.order.extend(ids);
        Ok(MultiValue::new())
    },
    "PushWidgetToBack" => |s, _, a| {
        // Each goes before the list's first in turn: the subtree reversed.
        let mut ids = s.pushed(a.id(0));
        s.order.retain(|o| !ids.contains(o));
        ids.reverse();
        ids.append(&mut s.order);
        s.order = ids;
        Ok(MultiValue::new())
    },
    "SetWidgetUpdateCallback" => |s, l, a| {
        let id = a.id(0);
        let old = s.widget(id).and_then(|w| w.update);
        if let Some(h) = old {
            forget_callback(l, h)?;
        }
        let cb = keep_callback(s, l, a.get(1), a.get(2))?;
        if let Some(w) = s.widgets.get_mut(&id) {
            w.update = cb;
        }
        Ok(MultiValue::new())
    },
    "InterpolateWidget" => |s, l, a| {
        // (id, time, x1, y1, x2, y2, r, g, b, a, callback, data, u1, v1,
        //  u2, v2, rotation, rotation direction, elapsed)
        let id = a.id(0);
        let Some(w) = s.widget(id) else {
            return Ok(MultiValue::new());
        };
        let from_rect = s.rect(id);
        let (from_colour, from_uv, from_rotation) = (w.colour, w.uv, w.rotation);
        let (x1, y1) = (a.f(2).unwrap_or(from_rect[0]), a.f(3).unwrap_or(from_rect[1]));
        let to_rect = match (a.f(4), a.f(5)) {
            (Some(x2), Some(y2)) => [x1, y1, x2, y2],
            // Moved, same size.
            _ => [
                x1,
                y1,
                x1 + from_rect[2] - from_rect[0],
                y1 + from_rect[3] - from_rect[1],
            ],
        };
        let ch = |i| a.num(i).filter(|v| *v >= KEEP).map(|v| v as f32);
        let to_uv = match (a.f(12), a.f(13), a.f(14), a.f(15)) {
            (Some(u1), Some(v1), Some(u2), Some(v2)) => Some([u1, v1, u2, v2]),
            _ => None,
        };
        let to_rotation = a.f(16).map(|r| {
            let mut d = r - from_rotation;
            match a.f(17) {
                Some(dir) if dir > 0.0 && d < 0.0 => d += 360.0,
                Some(dir) if dir < 0.0 && d > 0.0 => d -= 360.0,
                _ => {}
            }
            from_rotation + d
        });
        let callback = keep_callback(s, l, a.get(10), a.get(11))?;
        let it = Interp {
            duration: a.f(1).unwrap_or(0.0).max(0.0),
            elapsed: a.f(18).unwrap_or(0.0).max(0.0),
            from_rect,
            to_rect,
            moved: 0.0,
            from_colour,
            to_colour: [ch(6), ch(7), ch(8), ch(9)],
            from_uv,
            to_uv,
            from_rotation,
            to_rotation,
            callback,
        };
        if let Some(w) = s.widgets.get_mut(&id) {
            // A new animation replaces a running one, which never calls
            // back.
            if let Some(old) = w.interp.replace(it).and_then(|o| o.callback) {
                forget_callback(l, old)?;
            }
        }
        Ok(MultiValue::new())
    },
    "SetImageTexture" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.texture = a.text(1).filter(|t| !t.is_empty());
        }
        Ok(MultiValue::new())
    },
    "SetSpriteTexture" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.texture = a.text(1).filter(|t| !t.is_empty());
        }
        Ok(MultiValue::new())
    },
    "SetImageTextureCoordinates" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            let old = w.uv;
            w.uv = [
                a.f(1).unwrap_or(old[0]),
                a.f(2).unwrap_or(old[1]),
                a.f(3).unwrap_or(old[2]),
                a.f(4).unwrap_or(old[3]),
            ];
        }
        Ok(MultiValue::new())
    },
    "GetImageTextureCoordinates" => |s, l, a| {
        let uv = s.widget(a.id(0)).map_or([0.0, 0.0, 1.0, 1.0], |w| w.uv);
        ret(l, (uv[0], uv[1], uv[2], uv[3]))
    },
    "SetImageRotation" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.rotation = a.f(1).unwrap_or(0.0);
        }
        Ok(MultiValue::new())
    },
    "GetImageRotation" => |s, l, a| ret(l, s.widget(a.id(0)).map_or(0.0, |w| w.rotation)),
    "SetImageTiling" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.tile = match (a.f(1), a.f(2)) {
                (Some(x), Some(y)) if x > 0.0 && y > 0.0 => Some((x, y)),
                _ => None,
            };
        }
        Ok(MultiValue::new())
    },
    // A pie slice also stops the image's clock (0x8231F3F8).
    "SetImagePieSliceRender" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.clock.state = 0;
            w.pie_slice = Some((1..a.0.len()).filter_map(|i| a.f(i)).collect());
        }
        Ok(MultiValue::new())
    },
    "DisableImagePieSliceRender" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.pie_slice = None;
        }
        Ok(MultiValue::new())
    },
    "SetImageTextureTransience" => |_, _, _| Ok(MultiValue::new()),
    // The text cut into lines that fit the widget's width, at spaces
    // (`TextWidget:SplitIntoLines` makes a widget of each).
    "SplitText" => |s, _, a| {
        let id = a.id(0);
        let Some(w) = s.widget(id) else {
            return Ok(MultiValue::new());
        };
        let r = s.rect(id);
        let max = (r[2] - r[0]).max(1.0);
        let font = s.fonts.get(&w.font.to_ascii_lowercase());
        let unit = VIRTUAL_SIZE.1 / FONT_LINES * w.scale;
        let width =
            |t: &str| unit * font.map_or(t.chars().count() as f32 * 12.0, |f| f.text_width(t));
        let icon = unit * font.map_or(30.0, |f| f32::from(f.line_height));
        // Wrapped as the widget's own text is, the colours and the inline
        // icons (a contract's `[flagpmc]`) kept with each line.
        let lines = span_lines(wrap_spans(s.spans(&w.text), max, width, icon));
        // A new text widget for each line, in the widget's font, scale,
        // colour and justification: `SplitIntoLines` wraps each id it is
        // given in a `TextWidget` (`TextWidget.new(nil, uId)`), and the
        // text buffers show the lines one after another.
        let (font, scale, colour, justification) =
            (w.font.clone(), w.scale, w.colour, w.justification);
        let mut out = MultiValue::new();
        for line in lines {
            let line_id = s.create(Kind::Text, String::new());
            if let Some(n) = s.widgets.get_mut(&line_id) {
                n.text = line.iter().map(|s| s.text.as_str()).collect();
                n.line_spans = Some(line);
                n.font = font.clone();
                n.scale = scale;
                n.colour = colour;
                n.justification = justification;
            }
            out.push_back(Value::Integer(line_id as mlua::Integer));
        }
        Ok(out)
    },
    // (widget, mode): a text widget with text starts its animation
    // ([`crate::gui_anim`], 0x82320250); an unknown mode does nothing.
    "AnimateText" => |s, _, a| {
        let mode = a.text(1).and_then(|m| crate::gui_anim::TextMode::named(&m));
        if let (Some(mode), Some(w)) = (mode, s.widgets.get_mut(&a.id(0)))
            && w.kind == Kind::Text
            && !w.text.is_empty()
        {
            w.reveal = Some(crate::gui_anim::TextReveal::new(mode));
        }
        Ok(MultiValue::new())
    },
    // (widget): ends its text animation (0x82320398, 0x8238AB68); the text
    // shows whole, a fade-out's goes.
    "HaltTextAnimation" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0))
            && let Some(r) = w.reveal.take()
            && r.mode == crate::gui_anim::TextMode::FadeOut
        {
            w.visible = false;
        }
        Ok(MultiValue::new())
    },
    "AnimateSprite" => |s, _, a| {
        let run = SpriteRun {
            from: a.num(1).map_or(0, |f| f.max(0.0) as u32),
            to: a.num(2).map_or(0, |f| f.max(0.0) as u32),
            seconds: a.f(3).unwrap_or(0.0),
            looping: a.truthy(4),
            elapsed: 0.0,
        };
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.sprite_frame = run.from;
            w.sprite_run = Some(run);
        }
        Ok(MultiValue::new())
    },
    "HaltSpriteAnimation" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.sprite_run = None;
        }
        Ok(MultiValue::new())
    },
    // (image, start, seconds, keep, forwards): see [`clock`].
    "SetImageClockAnimation" => |s, _, a| {
        let id = a.id(0);
        let (Some(start), Some(seconds)) = (a.f(1), a.f(2)) else {
            return Ok(MultiValue::new());
        };
        // Booleans only: forwards unless false; `keep` not given is read
        // as false here (the 360 leaves it unset).
        let flag = |i: usize, unset: bool| match a.get(i) {
            Some(Value::Boolean(b)) => *b,
            _ => unset,
        };
        let (keep, forwards) = (flag(3, false), flag(4, true));
        let shows = match s.widgets.get_mut(&id) {
            Some(w) if w.kind == Kind::Image => w.clock.start(start, seconds, keep, forwards),
            _ => return Ok(MultiValue::new()),
        };
        s.set_visible(id, shows);
        Ok(MultiValue::new())
    },
    // (image, function, data): called once when the clock ends; nil
    // clears it (0x8231F1E0).
    "SetImageClockCallback" => |s, l, a| {
        let id = a.id(0);
        if !s.widgets.get(&id).is_some_and(|w| w.kind == Kind::Image) {
            return Ok(MultiValue::new());
        }
        let handle = keep_callback(s, l, a.get(1), a.get(2))?;
        let old = s
            .widgets
            .get_mut(&id)
            .and_then(|w| std::mem::replace(&mut w.clock_callback, handle));
        if let Some(old) = old {
            forget_callback(l, old)?;
        }
        Ok(MultiValue::new())
    },
    "GetImageClockElapsed" => |s, l, a| match s.widgets.get(&a.id(0)) {
        Some(w) if w.kind == Kind::Image => ret(l, w.clock.elapsed()),
        _ => Ok(MultiValue::new()),
    },
    // Settings with nothing to draw differently here.
    "SetWidgetViewport" => |_, _, _| Ok(MultiValue::new()),
    // (widget, flag): the widget's ignores-pause flag; read back by
    // `GetWidgetIgnoresPause` (0x8231D3A8: a boolean for a widget, nothing
    // without one).
    "SetWidgetIgnoresPause" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.ignores_pause = a.truthy(1);
        }
        Ok(MultiValue::new())
    },
    // (widget) (0x8231DF60): the viewport the widget is drawn in, a
    // number; there is one viewport here, 0. Nothing without a widget.
    "GetWidgetViewport" => |s, l, a| match s.widgets.get(&a.id(0)) {
        Some(_) => ret(l, 0),
        None => Ok(MultiValue::new()),
    },
    // (movie widget) (0x82323A78): the frame its movie is on while it
    // plays, else -1. Nothing for other widgets.
    "GetMovieCurrentFrameNumber" => |s, l, a| {
        let id = a.id(0);
        match s.widgets.get(&id) {
            Some(w) if w.kind == Kind::Movie => {
                let frame = s.movie_frames.get(&id).filter(|_| w.movie_playing);
                ret(l, frame.map_or(-1, |&f| i64::from(f)))
            }
            _ => Ok(MultiValue::new()),
        }
    },
    // (player, flash widget or 0) (0x82321D40): the player's PDA is that
    // widget (the engine then enters its PDA state), or with 0 no widget
    // (it leaves the state). Any other widget kind: nothing kept.
    "SetPlayerPDAWidget" => |s, _, a| {
        let player = a.get(0).and_then(crate::events::as_guid).unwrap_or(0);
        let id = a.id(1);
        if id == 0 {
            s.pda_widget = None;
            s.pda_state = false;
        } else if s.widgets.get(&id).is_some_and(|w| w.kind == Kind::Flash) {
            s.pda_widget = Some((player, id));
            s.pda_state = true;
        }
        Ok(MultiValue::new())
    },
    // (widget, flag) (0x82323CA0): the widget is told of the PDA's
    // updates, or no longer.
    "RegisterForPdaUpdate" => |s, _, a| {
        let id = a.id(0);
        if let (true, Some(Value::Boolean(on))) = (s.widgets.contains_key(&id), a.get(1)) {
            if *on {
                s.pda_updates.insert(id);
            } else {
                s.pda_updates.remove(&id);
            }
        }
        Ok(MultiValue::new())
    },
    // (flash widget, mission on, last contract, seconds played, share)
    // (0x82322D50): the pause menu's movie and the progress to stamp the
    // next save with.
    "SetFlashPauseMenu" => |s, _, a| {
        let id = a.id(0);
        let (true, Some(Value::Boolean(on)), Some(name), Some(value)) = (
            s.widgets.get(&id).is_some_and(|w| w.kind == Kind::Flash),
            a.get(1),
            a.text(2),
            a.f(3),
        ) else {
            return Ok(MultiValue::new());
        };
        s.pause_menu = Some(FlashPauseMenu {
            widget: id,
            stamp: crate::save_record::AutosaveInfo::from_args(
                Some(*on),
                Some(name.as_str()),
                Some(value),
                a.f(4),
            ),
        });
        Ok(MultiValue::new())
    },
    "GetWidgetIgnoresPause" => |s, l, a| match s.widgets.get(&a.id(0)) {
        Some(w) => ret(l, w.ignores_pause),
        None => Ok(MultiValue::new()),
    },
    // (widget, flag) (0x8231E780): whether the widget is corrected for the
    // screen's shape; the lock-on reticle's target box turns it off.
    "SetWidgetUseResolutionCorrection" => |s, _, a| {
        if let (Some(w), Some(Value::Boolean(on))) = (s.widgets.get_mut(&a.id(0)), a.get(1)) {
            w.resolution_correction = *on;
        }
        Ok(MultiValue::new())
    },
    // (flash widget, key code[, "p" | "h" | "r"]) (0x823223F8): queues a
    // key for the movie's next update, pressed, held or released.
    "SendFlashInput" => |s, _, a| {
        let (Some(w), Some(code)) = (s.widgets.get_mut(&a.id(0)), a.num(1)) else {
            return Ok(MultiValue::new());
        };
        if w.kind == Kind::Flash && w.flash_inputs.len() < FLASH_INPUTS {
            let what = match a.text(2).as_deref().and_then(|t| t.chars().next()) {
                Some('h') => FlashInput::Hold,
                Some('r') => FlashInput::Release,
                _ => FlashInput::Press,
            };
            w.flash_inputs.push((code as i32, what));
        }
        Ok(MultiValue::new())
    },
    // (flash widget, speed) and (flash widget) (0x82322020, 0x823220F0):
    // the movie's play speed, kept and read back as given.
    "SetFlashPlaySpeed" => |s, _, a| {
        if let (Some(w), Some(speed)) = (s.widgets.get_mut(&a.id(0)), a.f(1))
            && w.kind == Kind::Flash
        {
            w.flash_speed = speed;
        }
        Ok(MultiValue::new())
    },
    "GetFlashPlaySpeed" => |s, l, a| match s.widgets.get(&a.id(0)) {
        Some(w) if w.kind == Kind::Flash => ret(l, w.flash_speed),
        _ => Ok(MultiValue::new()),
    },
    "SetWidgetFullscreen" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.fullscreen = a.truthy(1);
        }
        Ok(MultiValue::new())
    },
    "SetWidgetHighlightable" => |_, _, _| Ok(MultiValue::new()),
    "SetWidgetUseNewRescale" => |_, _, _| Ok(MultiValue::new()),
    // (widget, command, function, data): `fscommand(command, arg)` from
    // the movie calls `function(unpack(data), arg)`.
    "SetFlashCallback" => |s, l, a| {
        let id = a.id(0);
        let Some(command) = a.text(1) else {
            return Ok(MultiValue::new());
        };
        let handle = keep_callback(s, l, a.get(2), a.get(3))?;
        let old = match s.widgets.get_mut(&id) {
            Some(w) => match handle {
                Some(h) => w.flash_handlers.insert(command, h),
                None => w.flash_handlers.remove(&command),
            },
            None => handle,
        };
        if let Some(old) = old {
            forget_callback(l, old)?;
        }
        Ok(MultiValue::new())
    },
    "SetFlashTesselationAllowed" => |_, _, _| Ok(MultiValue::new()),
    "PlayFlash" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.flash_paused = false;
        }
        Ok(MultiValue::new())
    },
    "PauseFlash" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.flash_paused = true;
        }
        Ok(MultiValue::new())
    },
    "RestartFlash" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.flash_restarts += 1;
            w.flash_calls.clear();
            w.pda_blips.clear();
        }
        Ok(MultiValue::new())
    },
    // The movie ends at once: its end callback runs at the next tick
    // (the cinematics' scripts wait on it, as 02_AOB_M does).
    "PlayMovie" => |s, _, a| {
        let w = s.widgets.get_mut(&a.id(0));
        let cb = w.and_then(|w| {
            w.movie_playing = true;
            w.movie_end.take()
        });
        if let Some(cb) = cb {
            s.due.push((cb, Vec::new()));
        }
        Ok(MultiValue::new())
    },
    // (widget, list): the PDA map's blips, which the engine hands its
    // movie one `AddBlip` each; logged too.
    "AddPdaMapBlips" => |s, _, a| {
        let mut shown = Vec::new();
        if let Some(Value::Table(list)) = a.get(1) {
            for entry in list.clone().sequence_values::<Value>().flatten() {
                let Value::Table(entry) = entry else { continue };
                let mut fields: Vec<String> = entry
                    .pairs::<Value, Value>()
                    .flatten()
                    .map(|(k, v)| format!("{}={}", show_arg(&k), show_arg(&v)))
                    .collect();
                fields.sort();
                shown.push(format!("{{{}}}", fields.join(" ")));
            }
        }
        s.log.push(format!(
            "AddPdaMapBlips({}): {} blips {}",
            a.id(0),
            shown.len(),
            shown.join(" ")
        ));
        // Each entry is `AddBlip`'s arguments in order (internal name,
        // texture, x, y, rotation, label, description, faction...).
        if let (Some(Value::Table(list)), Some(w)) = (a.get(1), s.widgets.get_mut(&a.id(0))) {
            for entry in list.clone().sequence_values::<Value>().flatten() {
                if let Value::Table(entry) = entry {
                    let args: Vec<FlashArg> = entry
                        .sequence_values::<Value>()
                        .flatten()
                        .map(|v| FlashArg::of(&v))
                        .collect();
                    if let Some(FlashArg::Text(name)) = args.first() {
                        w.pda_blips.insert(name.clone(), args.clone());
                    }
                    w.flash_calls.push(("AddBlip".to_owned(), args));
                }
            }
        }
        Ok(MultiValue::new())
    },
    // (widget, entry): one blip moved or changed, its entry as in
    // `AddPdaMapBlips`; the movie's `UpdateBlip` takes the same arguments.
    "UpdatePdaBlip" => |s, _, a| {
        if let (Some(Value::Table(entry)), Some(w)) = (a.get(1), s.widgets.get_mut(&a.id(0))) {
            let args: Vec<FlashArg> = entry
                .clone()
                .sequence_values::<Value>()
                .flatten()
                .map(|v| FlashArg::of(&v))
                .collect();
            let name = match args.first() {
                Some(FlashArg::Text(n)) => n.clone(),
                _ => String::new(),
            };
            if w.pda_blips.get(&name) != Some(&args) {
                w.pda_blips.insert(name, args.clone());
                w.flash_calls.push(("UpdateBlip".to_owned(), args));
            }
        }
        Ok(MultiValue::new())
    },
    // (widget, name).
    "RemovePdaBlip" => |s, _, a| {
        if let (Some(v), Some(w)) = (a.get(1), s.widgets.get_mut(&a.id(0))) {
            if let FlashArg::Text(name) = FlashArg::of(v) {
                w.pda_blips.remove(&name);
            }
            w.flash_calls
                .push(("RemoveBlip".to_owned(), vec![FlashArg::of(v)]));
        }
        Ok(MultiValue::new())
    },
    // (widget, function, data).
    // Set after its movie started (`MrxGuiCinematic.ShowMovie` sets it
    // once the movie is up: PmcCon002's 10_BRV_J, round 5), the movie
    // ends at the next tick all the same.
    "SetMovieEndCallback" => |s, l, a| {
        let cb = keep_callback(s, l, a.get(1), a.get(2))?;
        let playing = s.widgets.get(&a.id(0)).is_some_and(|w| w.movie_playing);
        let old = match s.widgets.get_mut(&a.id(0)) {
            Some(w) if playing => w.movie_end.take(),
            Some(w) => std::mem::replace(&mut w.movie_end, cb),
            None => cb,
        };
        if playing && let Some(cb) = cb {
            s.due.push((cb, Vec::new()));
        }
        if let Some(old) = old {
            forget_callback(l, old)?;
        }
        Ok(MultiValue::new())
    },
    "PauseMovie" => |_, _, _| Ok(MultiValue::new()),
    "StopMovie" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.movie_playing = false;
        }
        Ok(MultiValue::new())
    },
    "SetMinimapBorder" => |_, _, _| Ok(MultiValue::new()),
    "SetMinimapOwner" => |_, _, _| Ok(MultiValue::new()),
    "SetSpriteTextureSize" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.sprite_texture_size = [a.f(1).unwrap_or(0.0), a.f(2).unwrap_or(0.0)];
        }
        Ok(MultiValue::new())
    },
    "SetSpriteFrameSize" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.sprite_frame_size = [a.f(1).unwrap_or(0.0), a.f(2).unwrap_or(0.0)];
        }
        Ok(MultiValue::new())
    },
    "SetSpriteFrame" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.sprite_frame = a.num(1).map_or(0, |f| f.max(0.0) as u32);
        }
        Ok(MultiValue::new())
    },
    "SetTextText" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.text = a.text(1).unwrap_or_default();
            w.line_spans = None;
        }
        Ok(MultiValue::new())
    },
    "GetTextText" => |s, l, a| ret(l, s.widget(a.id(0)).map(|w| w.text.clone()).unwrap_or_default()),
    "SetTextFont" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.font = a.text(1).unwrap_or_default();
        }
        Ok(MultiValue::new())
    },
    "SetTextScale" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.scale = a.f(1).unwrap_or(1.0);
        }
        Ok(MultiValue::new())
    },
    "GetTextScale" => |s, l, a| ret(l, s.widget(a.id(0)).map_or(1.0, |w| w.scale)),
    "SetTextJustification" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.justification = anchor_of(a.get(1));
        }
        Ok(MultiValue::new())
    },
    "GetTextJustification" => |s, l, a| {
        let j = s.widget(a.id(0)).map_or(Anchor::Start, |w| w.justification);
        ret(l, anchor_name(j, true))
    },
    "SetTextWrapping" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.wraps = a.truthy(1);
        }
        Ok(MultiValue::new())
    },
    "GetTextWidth" => |s, l, a| ret(l, s.text_width(a.id(0))),
    "GetTextHeight" => |s, l, a| ret(l, s.text_height(a.id(0))),
    "SetFlashSwfFile" => |s, l, a| {
        let id = a.id(0);
        if let Some(w) = s.widgets.get_mut(&id) {
            w.swf = a.text(1);
            w.flash_restarts += 1;
            w.flash_calls.clear();
            w.pda_blips.clear();
        }
        // Loaded at once: the callback runs at the next tick.
        if let Some(cb) = keep_callback(s, l, a.get(2), a.get(3))? {
            s.due.push((cb, Vec::new()));
        }
        Ok(MultiValue::new())
    },
    // (widget, x, y): a stick's push to the movie, which `MrxGui`'s
    // `HandleLeftAnalogInput` sends (the PDA map's cursor). Inferred: as
    // the movie's own `leftAnalog(x, y)` (`rightAnalog`), which the GUI
    // base's other path calls by name (`CallActionScriptCallback(
    // "leftAnalog", { x, y })`, script d00fdf05) and the PDA's movies
    // define.
    "SendFlashLeftAnalogInput" => |s, _, a| analog(s, a, "leftAnalog"),
    "SendFlashRightAnalogInput" => |s, _, a| analog(s, a, "rightAnalog"),
    // (widget, function, arguments...), as `CallActionScriptCallback`
    // unpacks them; a table in their place is taken as the arguments.
    "CallFlashScriptFunction" => |s, _, a| {
        let id = a.id(0);
        let name = a.text(1).unwrap_or_default();
        let rest = match a.get(2) {
            // Up to its last whole-number key, holes passed as undefined
            // (`{ bRetry, nil, nPlayers, sMessage, bHost }`).
            Some(Value::Table(t)) if a.0.len() == 3 => {
                let n = t
                    .pairs::<Value, Value>()
                    .filter_map(Result::ok)
                    .filter_map(|(k, _)| match k {
                        Value::Integer(i) if i >= 1 => Some(i),
                        _ => None,
                    })
                    .max()
                    .unwrap_or(0);
                (1..=n)
                    .map(|i| FlashArg::of(&t.raw_get::<Value>(i).unwrap_or(Value::Nil)))
                    .collect()
            }
            _ => a.0.iter().skip(2).map(FlashArg::of).collect(),
        };
        if let Some(w) = s.widgets.get_mut(&id) {
            w.flash_calls.push((name, rest));
        }
        Ok(MultiValue::new())
    },
    "SetMovieFile" => |s, _, a| {
        if let Some(w) = s.widgets.get_mut(&a.id(0)) {
            w.movie = a.text(1);
        }
        Ok(MultiValue::new())
    },
    "MinimapSetRange" => |s, _, a| record_minimap(s, "MinimapSetRange", a),
    "MinimapSetPlayerLocation" => |s, _, a| record_minimap(s, "MinimapSetPlayerLocation", a),
    "MinimapSetRotation" => |s, _, a| record_minimap(s, "MinimapSetRotation", a),
    "MinimapSetFocusLocation" => |s, _, a| record_minimap(s, "MinimapSetFocusLocation", a),
    "MinimapUpdate" => |s, _, a| record_minimap(s, "MinimapUpdate", a),
    "MinimapAddObjective" => |s, _, a| record_minimap(s, "MinimapAddObjective", a),
    "MinimapRemoveObjective" => |s, _, a| record_minimap(s, "MinimapRemoveObjective", a),
    // (x, y, radius, texture, texture width, height, horizontal and
    // vertical anchor, world x min, max, z min, max): makes the minimap,
    // its circle centred on (x, y), and answers its id
    // (`MinimapWidget:SetUpMinimap`).
    // (minimap): the scripts' `MinimapWidget:Delete`. From the 360 code
    // (0x82321C60): a minimap widget (type 3) is taken off the manager's
    // list and its slot, and destroyed at once; any other widget is left
    // as it is (the native answers with its error).
    "MinimapDelete" => |s, _, a| {
        let id = a.id(0);
        if s.widgets.get(&id).is_some_and(|w| w.kind == Kind::Minimap) {
            s.delete(id);
        }
        Ok(MultiValue::new())
    },
    "MinimapCreate" => |s, l, a| {
        let id = s.create(Kind::Minimap, String::new());
        let (x, y, r) = (a.f(0).unwrap_or(0.0), a.f(1).unwrap_or(0.0), a.f(2).unwrap_or(0.0));
        s.set_rect(id, [x - r, y - r, x + r, y + r]);
        if let Some(w) = s.widgets.get_mut(&id) {
            w.anchors = (anchor_of(a.get(6)), anchor_of(a.get(7)));
            w.minimap = Some(a.texts(0));
        }
        ret(l, id)
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::ScriptHost;

    fn plain(spans: &[TextSpan]) -> String {
        spans.iter().map(|s| s.text.as_str()).collect()
    }

    /// The measurement log keeps each event's count, handlers heard, and
    /// its first and last arguments.
    #[test]
    fn fired_events_are_tallied_with_their_first_and_last_arguments() {
        let lua = Lua::new();
        let t = lua.create_table().unwrap();
        t.raw_set("b", 2).unwrap();
        t.raw_set("a", true).unwrap();
        let args = (1.5, Value::Table(t)).into_lua_multi(&lua).unwrap();
        note_fired("TestEventA", show_args(&args), 2);
        let args = (Value::Nil,).into_lua_multi(&lua).unwrap();
        note_fired("TestEventA", show_args(&args), 3);
        let tally = fired_tallies()["TestEventA"].clone();
        assert_eq!(
            tally,
            FiredTally {
                count: 2,
                heard: 5,
                first: "1.50, {a=true b=2}".into(),
                last: "nil".into(),
            }
        );
    }

    /// An event the script events' table has no kind of reaches the widgets
    /// filed for it through the scripts' own `ProcessEventImmediate`, with
    /// its name and the player's guid; one it has a kind of does not. The
    /// satellite view, the reticle's circle and the HQ's menu heard nothing
    /// while these went through `Event` alone (#1521, #1533, #1539).
    #[test]
    fn an_event_of_no_kind_reaches_the_widgets_filed_for_it() {
        let (host, _) = host();
        let lua = host.lua();
        // Before the scripts are loaded: nobody.
        assert_eq!(fire(lua, "SatelliteStateChange", ()).unwrap(), 0);
        run(
            &host,
            r#"
            heard = {}
            MrxGuiBase = { WidgetManager = { WidgetEventIndex = {
                SatelliteStateChange = { one = true, two = true },
            } } }
            function MrxGuiBase.ProcessEventImmediate(t) heard[#heard + 1] = t end
            "#,
        );
        let t = lua.create_table().unwrap();
        t.raw_set("bActivate", true).unwrap();
        assert_eq!(fire(lua, "SatelliteStateChange", t).unwrap(), 2);
        assert_eq!(fire(lua, "ControllerInput", ()).unwrap(), 0);
        fire(lua, "GuiHealthUpdate", (50, 100, false)).unwrap();
        lua.globals()
            .set("HER", crate::events::guid_value(PLAYER))
            .unwrap();
        run(
            &host,
            r#"
            assert(#heard == 2, #heard)
            assert(heard[1].EventType == "SatelliteStateChange" and heard[1].bActivate)
            assert(heard[2].EventType == "ControllerInput")
            for _, t in ipairs(heard) do
                assert(t.uPlayerGuid == HER)
            end
            "#,
        );
    }

    #[test]
    fn wrapping_breaks_at_the_spaces_that_would_overflow() {
        let span = |t: &str, c: Option<[f32; 3]>| TextSpan {
            text: t.into(),
            colour: c,
            icon: None,
        };
        let width = |t: &str| t.chars().count() as f32;
        let one = vec![span("aaa bbb ccc ddd", None)];
        assert_eq!(plain(&wrap_spans(one, 7.0, width, 1.0)), "aaa bbb\nccc ddd");
        // Across colours, the space that ended a span is the break.
        let two = vec![span("aaa bbb ", None), span("ccc", Some([1.0, 0.0, 0.0]))];
        let wrapped = wrap_spans(two, 8.0, width, 1.0);
        assert_eq!(plain(&wrapped), "aaa bbb\nccc");
        assert_eq!(wrapped[1].colour, Some([1.0, 0.0, 0.0]));
        // Lines already short enough, and a word too long, stay as they are.
        let three = vec![span("a\nlongword b", None)];
        assert_eq!(plain(&wrap_spans(three, 4.0, width, 1.0)), "a\nlongword\nb");
    }

    fn host() -> (ScriptHost, ScreenRef) {
        let host = ScriptHost::new().unwrap();
        let screen = install(host.lua()).unwrap();
        (host, screen)
    }

    fn run(host: &ScriptHost, code: &str) {
        host.lua().load(code).exec().unwrap();
    }

    /// A player's own fade tells its colour as it comes in, is held and
    /// goes, or is ended at once (her death); the global fade, which no
    /// player owns, does not count.
    #[test]
    fn a_players_fade_covers_the_screen_as_the_scripts_time_it() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            MrxGuiBase = { WidgetIdIndex = {} }
            local function fade(owner)
                local w = G.CreateImageWidget()
                G.SetWidgetFullscreen(w, true)
                G.SetWidgetColor(w, 255, 0, 0, 0)
                MrxGuiBase.WidgetIdIndex[w] = { BasicData = {
                    name = "Fullscreen Fade Effect Widget", uOwnerGuid = owner } }
                return w
            end
            hers, global = fade(1), fade(nil)
            function to(w, seconds, alpha)
                local k = -4096
                G.InterpolateWidget(w, seconds, k, k, k, k, k, k, k, alpha)
            end
            "#,
        );
        let lua = host.lua();
        let alpha = || player_cover(lua).map_or(0.0, |c| c[3] * 255.0);
        let near = |a: f32, b: f32| assert!((a - b).abs() < 0.5, "{a}, not {b}");
        added(&screen);
        near(alpha(), 0.0);
        run(&host, "to(global, 0, 255)");
        tick(lua, 0.1);
        near(alpha(), 0.0);
        run(&host, "to(global, 0, 0) to(hers, 0.3, 100)");
        tick(lua, 0.15);
        near(alpha(), 50.0);
        tick(lua, 0.15);
        near(alpha(), 100.0);
        assert_eq!(player_cover(lua).unwrap()[..3], [1.0, 0.0, 0.0]);
        tick(lua, 2.7);
        near(alpha(), 100.0);
        run(&host, "to(hers, 3, 0)");
        tick(lua, 1.5);
        near(alpha(), 50.0);
        tick(lua, 1.5);
        assert_eq!(player_cover(lua), None);
        run(&host, "to(hers, 0, 100)");
        tick(lua, 0.1);
        near(alpha(), 100.0);
        run(&host, "to(hers, 0, 0)");
        tick(lua, 0.1);
        assert_eq!(player_cover(lua), None);
    }

    /// Activates every widget made so far, as the scripts'
    /// `MrxGui.AddWidget` does for the ones they show.
    fn added(screen: &ScreenRef) {
        let mut s = screen.borrow_mut();
        let ids: Vec<u32> = s.widgets.keys().copied().collect();
        for id in ids {
            s.activate(id, true);
        }
    }

    #[test]
    fn widgets_draw_once_added() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            queued = G.CreateTextWidget()
            shown = G.CreateTextWidget()
            G.SetTextText(queued, "later")
            G.SetTextText(shown, "now")
            G.ActivateWidget(shown, true)
            "#,
        );
        let texts = || {
            screen
                .borrow()
                .draw_list(640.0, 480.0)
                .into_iter()
                .filter_map(|i| match i {
                    DrawItem::Text { text, .. } => Some(text),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(texts(), ["now"]);
        run(&host, "_GuiInternal.ActivateWidget(queued, true)");
        // Drawn in the order first activated, not made.
        assert_eq!(texts(), ["now", "later"]);
        // Taken off and put back, it keeps its place.
        run(
            &host,
            "_GuiInternal.ActivateWidget(shown, false) _GuiInternal.ActivateWidget(shown, true)",
        );
        assert_eq!(texts(), ["now", "later"]);
    }

    /// A contract's terms split into lines for the scrolling box: the
    /// faction's flag stays an icon, and a colour carries onto later lines.
    #[test]
    fn split_lines_keep_their_icons_and_colours() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            t = G.CreateTextWidget()
            G.SetWidgetLocation(t, 0, 0, 600, 20)
            G.SetTextText(t, "Faction: [flagpmc] PMC[n][green]Go[n]On")
            lines = { G.SplitText(t) }
            "#,
        );
        let ids: Vec<u32> = host
            .lua()
            .load("return unpack(lines)")
            .eval::<mlua::Variadic<u32>>()
            .unwrap()
            .to_vec();
        assert_eq!(ids.len(), 3);
        let s = screen.borrow();
        let first = s.text_spans(ids[0]);
        assert!(
            first
                .iter()
                .any(|p| p.icon.as_deref() == Some("HUD_faction_PMC")),
            "{first:?}"
        );
        let green = colour_name("green");
        assert_eq!(s.text_spans(ids[2])[0].colour, green);
        assert_eq!(s.widget(ids[2]).unwrap().text, "On");
    }

    /// `SetWidgetLocation` with coordinates left out, as the 360 reads it.
    #[test]
    fn a_location_left_out_keeps_its_value() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            bar = G.CreateImageWidget()
            G.SetWidgetLocation(bar, 180, 1, 458, 2)
            -- The dialog box's cursor onto an option's row.
            G.SetWidgetLocation(bar, nil, 150, nil, 170)
            moved = G.CreateImageWidget()
            G.SetWidgetLocation(moved, 10, 10, 30, 20)
            G.SetWidgetLocation(moved, 100, 50)
            "#,
        );
        let s = screen.borrow();
        let id = |name: &str| host.lua().globals().get::<u32>(name).unwrap();
        assert_eq!(s.rect(id("bar")), [180.0, 150.0, 458.0, 170.0]);
        assert_eq!(s.rect(id("moved")), [100.0, 50.0, 120.0, 60.0]);
    }

    /// The contract's fanfare: its movie, then the full-screen fade added
    /// after it; the movie still draws over the fade. A widget taken off
    /// for a tick and put back goes to the end of the list.
    #[test]
    fn flash_movies_draw_last_and_a_widget_put_back_later_goes_last() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            fan = G.CreateFlashWidget()
            G.ActivateWidget(fan, true)
            fade = G.CreateImageWidget()
            G.ActivateWidget(fade, true)
            label = G.CreateTextWidget()
            G.SetTextText(label, "x")
            G.ActivateWidget(label, true)
            "#,
        );
        let kinds = |s: &Screen| {
            s.draw_list(640.0, 480.0)
                .into_iter()
                .map(|i| match i {
                    DrawItem::Flash { .. } => "flash",
                    DrawItem::Fill { .. } => "fill",
                    DrawItem::Text { .. } => "text",
                    _ => "other",
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(kinds(&screen.borrow()), ["fill", "text", "flash"]);
        run(&host, "_GuiInternal.ActivateWidget(fade, false)");
        tick(host.lua(), 0.1);
        run(&host, "_GuiInternal.ActivateWidget(fade, true)");
        assert_eq!(kinds(&screen.borrow()), ["text", "fill", "flash"]);
    }

    /// `MrxGuiDialogBox._BuildDialogBox` as it orders its widgets: the
    /// container, its title, then the frame made last but added as the
    /// container's first child; `AddWidgetWithChildren` activates the
    /// container and then each child's subtree in child order.
    #[test]
    fn a_dialog_box_frame_draws_under_its_text() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            box = G.CreateWidget()
            title = G.CreateTextWidget()
            G.SetTextText(title, "Select an option:")
            frame = G.CreateImageWidget()
            G.AddWidgetChild(box, frame)
            G.AddWidgetChild(box, title)
            local function add(w)
                G.ActivateWidget(w, true)
                for _, c in ipairs(G.GetWidgetChildren(w)) do add(c) end
            end
            add(box)
            "#,
        );
        let kinds = |s: &Screen| {
            s.draw_list(640.0, 480.0)
                .into_iter()
                .map(|i| match i {
                    DrawItem::Fill { .. } | DrawItem::Quad { .. } => "frame",
                    DrawItem::Text { .. } => "text",
                    _ => "other",
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(kinds(&screen.borrow()), ["frame", "text"]);
        // To the back, the subtree goes in reversed: the title, then the
        // frame, then the box, ahead of what was there.
        run(
            &host,
            r#"
            local G = _GuiInternal
            other = G.CreateTextWidget()
            G.SetTextText(other, "x")
            G.ActivateWidget(other, true)
            G.PushWidgetToBack(box)
            "#,
        );
        assert_eq!(kinds(&screen.borrow()), ["text", "frame", "text"]);
        assert_eq!(screen.borrow().order.last(), Some(&4));
        // To the front, in order again, a parent before its children.
        run(&host, "_GuiInternal.PushWidgetToFront(box)");
        assert_eq!(screen.borrow().order, [4, 1, 3, 2]);
    }

    /// `MinimapDelete` takes a minimap away, and only a minimap.
    #[test]
    fn a_minimap_is_deleted_and_nothing_else() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            map = G.MinimapCreate(100, 100, 50)
            pic = G.CreateImageWidget()
            G.MinimapDelete(pic)
            G.MinimapDelete(map)
            "#,
        );
        let id = |name: &str| host.lua().globals().get::<u32>(name).unwrap();
        let s = screen.borrow();
        assert!(s.widget(id("map")).is_none(), "the minimap is gone");
        assert!(s.widget(id("pic")).is_some(), "an image is not a minimap");
    }

    /// The tutorial's typewriter: the text comes out a character each
    /// 1/30 s and the animation ends once it is all out.
    #[test]
    fn a_text_animation_runs_its_time() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            words = G.CreateTextWidget()
            G.SetTextText(words, "Get to the gate")
            G.AnimateText(words, "typewriter")
            "#,
        );
        let id = |name: &str| host.lua().globals().get::<u32>(name).unwrap();
        let words = id("words");
        let reveal = || screen.borrow().widget(words).unwrap().reveal;
        tick(host.lua(), 0.1);
        let r = reveal().expect("under way");
        assert_eq!(r.mode, crate::gui_anim::TextMode::Typewriter);
        // Three characters out at 0.1 s, not the fourth.
        assert_eq!((r.scale(2), r.scale(3)), (1.0, 0.0));
        // 15 characters: all out by 0.5 s.
        tick(host.lua(), 0.45);
        assert_eq!(reveal(), None);
        assert!(screen.borrow().widget(words).unwrap().visible);
        // An unknown mode does nothing.
        run(&host, "_GuiInternal.AnimateText(words, 'scroll')");
        assert_eq!(reveal(), None);
    }

    #[test]
    fn sprite_runs_step_through_their_frames() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            spark = G.CreateSpriteWidget()
            arrow = G.CreateSpriteWidget()
            G.AnimateSprite(spark, 0, 2, 0.3, true)
            G.AnimateSprite(arrow, 0, 3, 0.4, false)
            "#,
        );
        let id = |name: &str| host.lua().globals().get::<u32>(name).unwrap();
        let (spark, arrow) = (id("spark"), id("arrow"));
        let frame = |w: u32| screen.borrow().widget(w).unwrap().sprite_frame;
        tick(host.lua(), 0.15);
        // Halfway through the three frames, and through the four.
        assert_eq!((frame(spark), frame(arrow)), (1, 1));
        tick(host.lua(), 0.2);
        // The spark loops round to its first frame; the arrow stops at its
        // last and stays.
        assert_eq!((frame(spark), frame(arrow)), (0, 3));
        tick(host.lua(), 1.0);
        assert_eq!(frame(arrow), 3);
        assert!(screen.borrow().widget(arrow).unwrap().sprite_run.is_none());
        run(&host, "_GuiInternal.HaltSpriteAnimation(spark)");
        let halted = frame(spark);
        tick(host.lua(), 0.1);
        assert_eq!(frame(spark), halted);
    }

    #[test]
    fn a_clock_wipes_its_image_and_calls_back_once() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            img = G.CreateImageWidget()
            G.SetWidgetLocation(img, 100, 100, 140, 140, true)
            G.SetImageTexture(img, "countdown_circle")
            calls = 0
            G.SetImageClockCallback(img, function(n) calls = calls + n end, { 7 })
            -- Four seconds, hiding at the end, forwards.
            G.SetImageClockAnimation(img, 0, 4, false, true)
            "#,
        );
        added(&screen);
        let pie = || {
            let s = screen.borrow();
            match s.draw_list(640.0, 480.0).first() {
                Some(DrawItem::Quad { pie, .. }) => *pie,
                other => panic!("{other:?}"),
            }
        };
        let elapsed = || {
            host.lua()
                .load("return _GuiInternal.GetImageClockElapsed(img)")
                .eval::<f32>()
                .unwrap()
        };
        tick(host.lua(), 1.0);
        // A quarter gone: the wedge still to sweep, from the hand at 90.
        let [from, to] = pie().unwrap();
        assert!((from - 90.0).abs() < 0.01 && to == 360.0, "{from} {to}");
        assert!((elapsed() - 1.0).abs() < 1e-3);
        tick(host.lua(), 3.5);
        let calls = || host.lua().globals().get::<i64>("calls").unwrap();
        assert_eq!(calls(), 7);
        let img: u32 = host.lua().globals().get("img").unwrap();
        assert!(!screen.borrow().widget(img).unwrap().visible);
        // Stopped: the whole time; no second call.
        assert!((elapsed() - 4.0).abs() < 1e-3);
        tick(host.lua(), 1.0);
        assert_eq!(calls(), 7);
        // A pie slice wins over a clock and stops it.
        run(
            &host,
            r#"
            G = _GuiInternal
            G.SetWidgetVisible(img, true)
            G.SetImageClockAnimation(img, 0, 4, true)
            G.SetImagePieSliceRender(img, 130, 230)
            "#,
        );
        assert_eq!(pie(), Some([130.0, 230.0]));
        assert_eq!(screen.borrow().widget(img).unwrap().clock.state, 0);
    }

    #[test]
    fn natives_build_place_and_colour_widgets() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            box = G.CreateWidget()
            img = G.CreateImageWidget()
            G.SetWidgetLocation(box, 100, 100, 200, 140, true)
            G.SetWidgetLocation(img, 110, 110, 150, 130, true)
            G.SetImageTexture(img, "global_gui_hud02")
            G.SetImageTextureCoordinates(img, 0.5, 0, 0.25, 1)
            G.SetWidgetColor(img, 255, 128, 0, 200, false)
            G.AddWidgetChild(box, img)
            G.SetWidgetVisible(box, false)
            G.SetWidgetVisible(box, true)
            G.SetWidgetColor(box, -255, -255, -255, 64, true)
            local list, n = G.GetWidgetChildren(box)
            assert(n == 1 and list[1] == img)
            local x1, y1, x2, y2 = G.GetWidgetLocation(img)
            assert(x1 == 110 and y2 == 130)
            G.Frobnicate(img)
            "#,
        );
        added(&screen);
        let s = screen.borrow();
        let items = s.draw_list(640.0, 480.0);
        assert_eq!(items.len(), 1);
        let DrawItem::Quad {
            texture,
            uv,
            colour,
            rect,
            ..
        } = &items[0]
        else {
            panic!("{items:?}");
        };
        assert_eq!(texture, "global_gui_hud02");
        assert_eq!(*uv, [0.5, 0.0, 0.25, 1.0]);
        assert_eq!(*rect, [110.0, 110.0, 150.0, 130.0]);
        // Colour kept, alpha set through the parent.
        assert!((colour[1] - 128.0 / 255.0).abs() < 1e-6);
        assert!((colour[3] - 64.0 / 255.0).abs() < 1e-6);
        assert!(s.unknown().contains("Frobnicate"));
    }

    #[test]
    fn children_follow_their_parent() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            p = G.CreateWidget()
            c = G.CreateImageWidget()
            G.SetWidgetLocation(p, 0, 0, 100, 100)
            G.SetWidgetLocation(c, 10, 20, 30, 40)
            G.AddWidgetChild(p, c)
            -- Moved and squashed to zero height: it moves with the corner,
            -- keeping its size; then back.
            G.SetWidgetLocation(p, 50, 50, 150, 50)
            local _, y1, _, y2 = G.GetWidgetLocation(c)
            assert(y1 == 70 and y2 == 90)
            G.SetWidgetLocation(p, 50, 0, 150, 100)
            "#,
        );
        let s = screen.borrow();
        let c: u32 = host.lua().globals().get("c").unwrap();
        assert_eq!(s.rect(c), [60.0, 20.0, 80.0, 40.0]);
    }

    #[test]
    fn interpolation_steps_and_calls_back() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            w = G.CreateImageWidget()
            G.SetWidgetLocation(w, 0, 0, 10, 10)
            done = 0
            G.InterpolateWidget(w, 1, 100, 0, nil, nil, -4096, -4096, -4096, 0,
                function(x) done = done + x end, { 5 })
            ticks = 0
            G.SetWidgetUpdateCallback(w, function(tag, dt) ticks = ticks + dt end, { "w" })
            "#,
        );
        tick(host.lua(), 0.5);
        {
            let s = screen.borrow();
            let w = s.widget(1).unwrap();
            assert_eq!(s.rect(1), [50.0, 0.0, 60.0, 10.0]);
            assert!((w.colour[3] - 127.5).abs() < 1e-3);
            assert_eq!(w.colour[0], 255.0);
        }
        tick(host.lua(), 0.5);
        tick(host.lua(), 0.5);
        let g = host.lua().globals();
        assert_eq!(g.get::<f64>("done").unwrap(), 5.0);
        assert!((g.get::<f64>("ticks").unwrap() - 1.5).abs() < 1e-9);
        assert_eq!(screen.borrow().rect(1), [100.0, 0.0, 110.0, 10.0]);
        assert!(screen.borrow_mut().take_log().is_empty());
    }

    /// A dialog box's cursor pulses (its colour only, its box given as
    /// where it is) and then the box is centred: the cursor goes with the
    /// box, as the 360 keeps an animation's move as a change still to make.
    #[test]
    fn an_animation_keeps_to_its_parent_moved_meanwhile() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            box = G.CreateWidget()
            G.SetWidgetLocation(box, 0, 0, 300, 200)
            cursor = G.CreateImageWidget()
            G.SetWidgetLocation(cursor, 10, 150, 150, 190)
            G.AddWidgetChild(box, cursor)
            local x1, y1, x2, y2 = G.GetWidgetLocation(cursor)
            G.InterpolateWidget(cursor, 1, x1, y1, x2, y2, -4096, -4096, -4096, 100)
            G.SetWidgetLocation(box, 170, 140)
            "#,
        );
        tick(host.lua(), 0.5);
        let s = screen.borrow();
        assert_eq!(s.rect(2), [180.0, 290.0, 320.0, 330.0]);
    }

    #[test]
    fn text_markup_expands_ids_arguments_lines_and_colours() {
        let mut s = Screen::default();
        let mut strings = StringTable::default();
        strings.strings.insert(
            m2_assets::name_hash("SHELL.Common.Money"),
            "$%D.%D %S".to_owned(),
        );
        strings.strings.insert(0xe00c_096a, "K".to_owned());
        strings
            .strings
            .insert(m2_assets::name_hash("Generic.Credit"), "Credit".to_owned());
        s.set_strings(strings);
        let text =
            "[green]+[SHELL.Common.Money:25:0:[0xe00c096a]][n][white][Generic.Credit] [nope]";
        assert_eq!(s.display_text(text), "+$25.0 K\nCredit [nope]");
        let spans = s.spans(text);
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].text, "+$25.0 K\n");
        assert!(spans[0].colour.is_some_and(|c| c[1] > c[0]));
        assert_eq!(spans[1].colour, Some([1.0; 3]));
        assert_eq!(fill("%d%%-%s", &["5".to_owned()]), "5%-");
    }

    #[test]
    fn fullscreen_widgets_cover_the_screen() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            f = G.CreateFlashWidget()
            G.SetWidgetFullscreen(f, true)
            "#,
        );
        added(&screen);
        let items = screen.borrow().draw_list(1280.0, 720.0);
        let Some(DrawItem::Flash {
            rect, fullscreen, ..
        }) = items.first()
        else {
            panic!("{items:?}");
        };
        assert!(*fullscreen);
        assert_eq!(*rect, [0.0, 0.0, 1280.0, 720.0]);
    }

    #[test]
    fn draw_list_corrects_top_level_widgets_and_orders() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            top = G.CreateWidget()
            G.SetWidgetLocation(top, 460, 40, 600, 110)
            G.SetWidgetAnchoring(top, "right", "top")
            t = G.CreateTextWidget()
            G.SetWidgetLocation(t, 500, 50, 590, 70)
            G.SetTextText(t, "[Ammo.Clip]")
            G.SetTextFont(t, "english_20")
            G.SetTextScale(t, 0.5)
            G.SetTextJustification(t, "right")
            G.AddWidgetChild(top, t)
            G.CorrectWidgetForResolution(top)
            back = G.CreateImageWidget()
            G.SetWidgetLocation(back, 0, 0, 640, 480)
            G.ActivateWidget(top, true)
            G.ActivateWidget(t, true)
            G.ActivateWidget(back, true)
            G.PushWidgetToBack(back)
            "#,
        );
        added(&screen);
        let mut s = screen.borrow_mut();
        let mut strings = StringTable::default();
        strings
            .strings
            .insert(m2_assets::name_hash("Ammo.Clip"), "29".to_owned());
        s.set_strings(strings);
        let items = s.draw_list(1280.0, 720.0);
        assert!(matches!(items[0], DrawItem::Fill { .. }));
        let DrawItem::Text {
            text,
            rect,
            size,
            justification,
            ..
        } = &items[1]
        else {
            panic!("{items:?}");
        };
        assert_eq!(text, "29");
        // The right edge at 600/640 of the width; the child 10 in from it.
        assert_eq!(*rect, [1200.0 - 150.0, 75.0, 1200.0 - 15.0, 105.0]);
        assert!((size - 0.5).abs() < 1e-6);
        assert_eq!(*justification, Anchor::End);
    }

    #[test]
    fn objective_messages_have_their_colour_and_icon() {
        let s = Screen::default();
        let spans = s.spans("[objt][objdeliver] Go");
        let yellow = Some([1.0, 200.0 / 255.0, 0.0]);
        assert_eq!(spans.len(), 2, "{spans:?}");
        assert_eq!(spans[0].icon.as_deref(), Some("HUD_objective_deliverable"));
        assert_eq!(spans[0].colour, yellow);
        assert_eq!((spans[1].text.as_str(), spans[1].colour), (" Go", yellow));
        assert_eq!(s.display_text("[2ndobjt][objverify2] x"), " x");
        // The 360 text draw's slots: [yellow] (1, 1, 0), as the footage of
        // Fiona's menu's "NEW!" shows; [green] (0.5, 1, 0.5).
        assert_eq!(s.spans("[green]+")[0].colour, Some([0.5, 1.0, 0.5]));
        assert_eq!(s.spans("[yellow]NEW!")[0].colour, Some([1.0, 1.0, 0.0]));
        // A contract's faction, its flag.
        let spans = s.spans("Faction: [flagpmc] PMC");
        assert_eq!(
            spans[1].icon.as_deref(),
            Some("HUD_faction_PMC"),
            "{spans:?}"
        );
        assert_eq!(s.display_text("Faction: [flagpmc] PMC"), "Faction:  PMC");
    }

    /// Playtest item 23: the reward line read `[cash] $25.0 K`.
    #[test]
    fn symbol_words_are_the_fonts_symbols() {
        let s = Screen::default();
        assert_eq!(s.display_text("[cash] $25.0 K"), "\u{f106} $25.0 K");
        assert_eq!(s.display_text("[fuel] 50"), "\u{f10a} 50");
        assert_eq!(s.display_text("[Cash]"), "\u{f106}");
        // Each a symbol of its own, U+F100 to U+F10E.
        let words = [
            "vehboat",
            "vehmheavy",
            "vehheli",
            "supply",
            "vehmlight",
            "indent",
            "cash",
            "contract",
            "airstrike",
            "vehcivilian",
            "fuel",
            "fuelsilo",
            "check0",
            "check1",
            "shop",
        ];
        for (word, code) in words.into_iter().zip(0xf100..) {
            assert_eq!(font_icon(word).map(u32::from), Some(code), "{word}");
        }
        // It keeps the colour it stands in.
        let spans = s.spans("[green][cash] 5");
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert_eq!(spans[0].colour, colour_name("green"));
    }

    /// The prompt at an oil tank with no pilot to fetch it.
    #[test]
    fn a_neutral_text_is_grey_and_no_more_than_so_opaque() {
        let s = Screen::default();
        let spans = s.spans("[neut]Tag Fuel");
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert_eq!(spans[0].text, "Tag Fuel");
        assert_eq!(spans[0].rgba([1.0; 4]), [0.6; 4]);
        // Fading out with its widget all the same.
        assert_eq!(spans[0].rgba([1.0, 1.0, 1.0, 0.25]), [0.6, 0.6, 0.6, 0.25]);
        // The others' alpha is the widget's.
        let green = &s.spans("[green]+")[0];
        assert_eq!(green.rgba([1.0; 4]), [0.5, 1.0, 0.5, 1.0]);
        let plain = &s.spans("+")[0];
        assert_eq!(plain.rgba([0.1, 0.2, 0.3, 0.4]), [0.1, 0.2, 0.3, 0.4]);
    }

    /// Issue 1748: a flag given as a text's argument was dropped with
    /// everything of it that was no text ("Disguised as .").
    #[test]
    fn a_picture_given_as_an_argument_stays_a_picture() {
        let mut s = Screen::default();
        let mut strings = StringTable::default();
        for (id, text) in [
            ("T.Key", "[green]Disguised as %s."),
            ("T.Two", "%s and %s"),
            ("T.Name", "VZ"),
        ] {
            strings
                .strings
                .insert(m2_assets::name_hash(id), text.to_owned());
        }
        s.set_strings(strings);
        let spans = s.spans("[T.Key:[flagvz]]");
        let parts: Vec<_> = spans
            .iter()
            .map(|p| (p.text.as_str(), p.icon.as_deref()))
            .collect();
        assert_eq!(
            parts,
            [
                ("Disguised as ", None),
                ("", Some("HUD_faction_VZ")),
                (".", None)
            ]
        );
        let green = colour_name("green");
        assert!(spans.iter().all(|p| p.colour == green), "{spans:?}");
        // Text arguments are filled in as before, beside a picture too.
        assert_eq!(s.display_text("[T.Key:[T.Name]]"), "Disguised as VZ.");
        assert_eq!(s.display_text("[T.Two:[T.Name]:4]"), "VZ and 4");
        let spans = s.spans("[T.Two:[flagvz] [T.Name]:[flagoil]]");
        let icons: Vec<_> = spans.iter().filter_map(|p| p.icon.as_deref()).collect();
        assert_eq!(icons, ["HUD_faction_VZ", "HUD_faction_OC"]);
        assert_eq!(s.display_text("[T.Two:[flagvz] [T.Name]:4]"), " VZ and 4");
    }

    #[test]
    fn control_words_are_the_fonts_button_glyphs() {
        let s = Screen::default();
        assert_eq!(
            s.display_text("Press [pfire] at[n][move] Move view"),
            "Press \u{e005} at\n\u{e008} Move view"
        );
        // Not a control word: as written.
        assert_eq!(s.display_text("[beep] Beep"), "[beep] Beep");
        // The face buttons, by the HUD movies' formatter: A B X Y.
        assert_eq!(
            s.display_text("[jump] Handbrake[n][reload] Reload"),
            "\u{e000} Handbrake\n\u{e002} Reload"
        );
        for (w, g) in [
            ("bash", '\u{e001}'),
            ("honk", '\u{e001}'),
            ("cancel", '\u{e001}'),
            ("action", '\u{e003}'),
            ("left stick", '\u{e008}'),
            ("right stick", '\u{e009}'),
            ("sswitch", '\u{e01b}'),
            ("support", '\u{e01c}'),
            // The 360's table: the confirm is the jump's face button.
            ("confirm", '\u{e000}'),
        ] {
            assert_eq!(button_glyph(w), Some(g), "{w}");
        }
        // One word for each of the page's glyphs the 360's table gives,
        // U+E000 to U+E01B, each its own, and none of the unmatched ones.
        let words = [
            "jump",
            "bash",
            "reload",
            "action",
            "crouch",
            "pfire",
            "sfire",
            "pswitch",
            "move",
            "aim",
            "sprint",
            "zoom",
            "pda",
            "pause",
            "l-stick left",
            "l-stick right",
            "l-stick up",
            "l-stick down",
            "r-stick left",
            "r-stick right",
            "r-stick up",
            "r-stick down",
            "dpad up",
            "dpad down",
            "dpad right",
            "dpad left",
        ];
        let mut given: Vec<char> = words.iter().filter_map(|w| button_glyph(w)).collect();
        assert_eq!(given.len(), words.len());
        for g in UNMATCHED_GLYPHS {
            assert!(!given.contains(&g), "{g:?}");
        }
        given.extend(UNMATCHED_GLYPHS);
        given.sort_unstable();
        let page: Vec<char> = ('\u{e000}'..='\u{e01b}').collect();
        assert_eq!(given, page);
    }

    /// The PC's vehicle texts name the stick's pushes as `[left stick up]`
    /// and `[left stick down]`, which the 360's text code takes as
    /// `[l-stick up]` and `[l-stick down]`: their glyphs, not the words.
    #[test]
    fn the_pcs_vehicle_prompts_show_the_stick_pushes_as_glyphs() {
        let s = Screen::default();
        assert_eq!(
            s.display_text(
                "[move] Steer [left stick up] Accelerate[n][left stick down] Brake/Reverse"
            ),
            "\u{e008} Steer \u{e012} Accelerate\n\u{e013} Brake/Reverse"
        );
        for (a, b) in [
            ("left stick left", "l-stick left"),
            ("left stick right", "l-stick right"),
            ("Left Stick Up", "l-stick up"),
            ("left stick down", "L-Stick Down"),
        ] {
            assert_eq!(button_glyph(a), button_glyph(b), "{a}");
            assert!(button_glyph(a).is_some(), "{a}");
        }
        assert_eq!(s.display_text("[r-stick down] Look"), "\u{e017} Look");
    }

    #[test]
    fn with_a_pad_control_words_are_its_button_textures() {
        let mut s = Screen::default();
        s.set_pad(true);
        let spans = s.spans("[green][reload] Reload[n][jump] Handbrake");
        let icons: Vec<_> = spans.iter().filter_map(|s| s.icon.as_deref()).collect();
        assert_eq!(icons, ["button_x", "button_a"]);
        // The pad's own texts at the wheel: the car's and the boat's
        // (`[Tutorial.WheeledVehicleBasic]`, `[Tutorial.Boat]`) and the
        // handbrake's (`[Tutorial.Handbrake]`), as the pause screen's car
        // layout has them: A forward, X reverse, the left trigger the
        // handbrake.
        let car = s.spans("[move] Steer [confirm] Accelerate[n][reload] Brake/Reverse");
        let boat = s.spans("[move] Steer [jump] Accelerate[n][reload] Brake/Reverse");
        let brake = s.spans("[crouch] Handbrake");
        let icons =
            |t: &[TextSpan]| -> Vec<String> { t.iter().filter_map(|s| s.icon.clone()).collect() };
        let joy = "button_joystick_l".to_owned();
        let (a, x) = ("button_a".to_owned(), "button_x".to_owned());
        assert_eq!(icons(&car), [joy.clone(), a.clone(), x.clone()]);
        assert_eq!(icons(&boat), [joy, a, x]);
        assert_eq!(icons(&brake), ["button_trigger_l"]);
        // In the colour so far, and the text goes on after each.
        assert!(spans.iter().all(|s| s.colour == colour_name("green")));
        assert_eq!(s.display_text("[reload] Reload"), " Reload");
        // The formatter's face buttons, and the pause screen's layout.
        for (w, t) in [
            ("confirm", "button_a"),
            ("bash", "button_b"),
            ("action", "button_y"),
            ("move", "button_joystick_l"),
            ("sswitch", "button_dpad_left"),
            ("pfire", "button_trigger_r"),
            ("crouch", "button_trigger_l"),
            ("sfire", "button_bumper_l"),
            ("pswitch", "button_bumper_r"),
            ("sprint", "button_joystick_l_press"),
            ("zoom", "button_joystick_r_press"),
            ("pause", "button_start"),
            ("pda", "button_select"),
            ("support", "button_dpad_up"),
            ("left stick up", "button_joystick_l_up"),
            ("r-stick down", "button_joystick_r_down"),
        ] {
            assert_eq!(pad_picture(w), Some(t), "{w}");
        }
        // Every word the PC font has a picture for has a pad one too.
        for w in [
            "jump",
            "bash",
            "honk",
            "cancel",
            "reload",
            "action",
            "crouch",
            "pfire",
            "confirm",
            "sfire",
            "pswitch",
            "move",
            "left stick",
            "aim",
            "sprint",
            "zoom",
            "pda",
            "pause",
            "dpad left",
            "sswitch",
            "dpad right",
            "dpad up",
            "dpad down",
            "support",
        ] {
            assert!(button_glyph(w).is_some(), "{w}");
            assert!(pad_picture(w).is_some(), "{w}");
        }
        // Without the pad, the PC font's glyphs as before.
        s.set_pad(false);
        assert_eq!(s.display_text("[reload] Reload"), "\u{e002} Reload");
    }

    #[test]
    fn the_hijack_hud_asks_whether_an_xbox_pad_plays() {
        let (host, screen) = host();
        run(&host, "a = Gui.IsXboxController()");
        assert!(!host.lua().globals().get::<bool>("a").unwrap());
        screen.borrow_mut().set_pad(true);
        run(&host, "b = Gui.IsXboxController()");
        assert!(host.lua().globals().get::<bool>("b").unwrap());
    }

    /// The vehicle tutorials pick the pad's text while a pad plays, as
    /// `WifTutorialBoat` does: `Gui.ControllerInUse and
    /// Gui.ControllerInUse()`.
    #[test]
    fn the_vehicle_tutorials_take_the_pads_text_while_a_pad_plays() {
        let (host, screen) = host();
        let pick = "t = (Gui.ControllerInUse and Gui.ControllerInUse())                     and '[Tutorial.Boat]' or '[SHELL.PCShell.Tutorial_Boat_PC]'";
        run(&host, pick);
        let t: String = host.lua().globals().get("t").unwrap();
        assert_eq!(t, "[SHELL.PCShell.Tutorial_Boat_PC]");
        screen.borrow_mut().set_pad(true);
        run(&host, pick);
        let t: String = host.lua().globals().get("t").unwrap();
        assert_eq!(t, "[Tutorial.Boat]");
    }

    /// A tip already on screen follows the hands: the pad taken up shows
    /// the pad's text, the keys again theirs; a tip with one text keeps it.
    #[test]
    fn a_vehicle_tip_follows_a_change_to_the_pad_and_back() {
        let mut s = Screen::default();
        let mut strings = StringTable::default();
        for (id, text) in [
            ("Tutorial.Boat", "[jump] Accelerate"),
            (
                "SHELL.PCShell.Tutorial_Boat_PC",
                "[left stick up] Accelerate",
            ),
            ("Tutorial.OpenPDA", "[pda] Open PDA"),
        ] {
            strings
                .strings
                .insert(m2_assets::name_hash(id), text.to_owned());
        }
        s.set_strings(strings);
        let icons = |s: &Screen, t: &str| -> Vec<String> {
            s.spans(t).iter().filter_map(|s| s.icon.clone()).collect()
        };
        let keys = "\u{e012} Accelerate";
        for id in ["[Tutorial.Boat]", "[SHELL.PCShell.Tutorial_Boat_PC]"] {
            s.set_pad(false);
            assert_eq!(s.display_text(id), keys, "{id}");
            s.set_pad(true);
            assert_eq!(icons(&s, id), ["button_a"], "{id}");
        }
        s.set_pad(false);
        assert!(s.display_text("[Tutorial.OpenPDA]").ends_with("Open PDA"));
    }

    #[test]
    fn control_words_without_a_picture_name_their_keys() {
        let mut s = Screen::default();
        s.set_key_names([
            ("Lean".to_owned(), "T".to_owned()),
            ("pfire".to_owned(), "F".to_owned()),
        ]);
        assert_eq!(s.display_text("[lean] Lean"), "[T] Lean");
        // A word the fonts have a picture for keeps it; others as written.
        assert_eq!(s.display_text("[pfire] [peek]"), "\u{e005} [peek]");
    }

    #[test]
    fn key_names_chosen_over_the_pictures_name_every_bound_key() {
        let mut s = Screen::default();
        s.set_key_names([("pfire".to_owned(), "Left Mouse".to_owned())]);
        // As the game draws it: its picture.
        assert_eq!(s.display_text("[pfire] Fire"), "\u{e005} Fire");
        s.set_key_prompts(true);
        assert_eq!(s.display_text("[pfire] Fire"), "[Left Mouse] Fire");
        // A word with no key bound keeps its picture.
        assert_eq!(s.display_text("[jump]"), "\u{e000}");
        // A pad playing keeps the pad's pictures.
        s.set_pad(true);
        assert_ne!(s.display_text("[pfire]"), "[Left Mouse]");
    }

    #[test]
    fn a_played_movie_ends_at_the_next_tick() {
        let (host, _screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            movie = G.CreateImageWidget()
            ended = 0
            G.SetMovieEndCallback(movie, function(n) ended = ended + n end, { 2 })
            "#,
        );
        tick(host.lua(), 0.1);
        run(&host, "_GuiInternal.PlayMovie(movie)");
        assert_eq!(host.lua().globals().get::<i64>("ended").unwrap(), 0);
        tick(host.lua(), 0.1);
        tick(host.lua(), 0.1);
        assert_eq!(host.lua().globals().get::<i64>("ended").unwrap(), 2);
    }

    #[test]
    fn a_movie_end_callback_set_after_it_started_runs_too() {
        let (host, _screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            movie = G.CreateImageWidget()
            ended = 0
            G.PlayMovie(movie)
            G.SetMovieEndCallback(movie, function(n) ended = ended + n end, { 3 })
            "#,
        );
        tick(host.lua(), 0.1);
        tick(host.lua(), 0.1);
        assert_eq!(host.lua().globals().get::<i64>("ended").unwrap(), 3);
    }

    #[test]
    fn a_sticks_push_reaches_the_movie_as_its_analog_function() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            pda = G.CreateFlashWidget()
            G.SendFlashLeftAnalogInput(pda, 1, -0.5)
            G.SendFlashRightAnalogInput(pda, 0, 0)
            "#,
        );
        let pda = host.lua().globals().get::<u32>("pda").unwrap();
        let calls = screen.borrow_mut().take_flash_calls();
        let n = FlashArg::Number;
        assert_eq!(
            calls,
            vec![
                (pda, "leftAnalog".to_owned(), vec![n(1.0), n(-0.5)]),
                (pda, "rightAnalog".to_owned(), vec![n(0.0), n(0.0)]),
            ]
        );
    }

    #[test]
    fn pda_blip_updates_reach_the_map_movie() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            pda = G.CreateFlashWidget()
            G.SetFlashSwfFile(pda, "topbar")
            G.UpdatePdaBlip(pda, { "player1_mc", "player1_mc", 35, 40 })
            G.UpdatePdaBlip(pda, { "player1_mc", "player1_mc", 35, 40 })
            G.RemovePdaBlip(pda, "target1_mc")
            "#,
        );
        let pda = host.lua().globals().get::<u32>("pda").unwrap();
        let calls = screen.borrow_mut().take_flash_calls();
        assert_eq!(
            calls,
            vec![
                (
                    pda,
                    "UpdateBlip".to_owned(),
                    vec![
                        FlashArg::Text("player1_mc".into()),
                        FlashArg::Text("player1_mc".into()),
                        FlashArg::Number(35.0),
                        FlashArg::Number(40.0),
                    ]
                ),
                (
                    pda,
                    "RemoveBlip".to_owned(),
                    vec![FlashArg::Text("target1_mc".into())]
                ),
            ]
        );
    }

    /// The Flash input, play speed and flag natives keep what the scripts
    /// give them, for Flash widgets only where the 360 asks for one.
    #[test]
    fn flash_inputs_speeds_and_flags_are_kept() {
        let host = ScriptHost::new().unwrap();
        let screen = install(host.lua()).unwrap();
        host.lua()
            .load(
                r##"
                local g = _GuiInternal
                movie = g.CreateFlashWidget()
                plain = g.CreateWidget()
                g.SendFlashInput(movie, 9, "p")
                g.SendFlashInput(movie, 13)
                g.SendFlashInput(movie, 37, "hold")
                g.SendFlashInput(movie, 37, "r")
                g.SendFlashInput(plain, 9, "p")
                assert(g.GetFlashPlaySpeed(movie) == 1)
                g.SetFlashPlaySpeed(movie, 2.5)
                g.SetFlashPlaySpeed(plain, 9)
                assert(g.GetFlashPlaySpeed(movie) == 2.5)
                assert(select("#", g.GetFlashPlaySpeed(plain)) == 0)
                assert(g.GetWidgetIgnoresPause(plain) == false)
                g.SetWidgetIgnoresPause(plain, true)
                assert(g.GetWidgetIgnoresPause(plain) == true)
                assert(select("#", g.GetWidgetIgnoresPause(9999)) == 0)
                g.SetWidgetUseResolutionCorrection(plain, false)
                for i = 1, 40 do g.SendFlashInput(plain, i) end
                "##,
            )
            .exec()
            .unwrap();
        let (movie, plain): (u32, u32) = host.lua().load("return movie, plain").eval().unwrap();
        let mut s = screen.borrow_mut();
        assert!(!s.widgets[&plain].resolution_correction);
        assert!(s.widgets[&movie].resolution_correction);
        assert_eq!(
            s.take_flash_inputs(),
            [
                (movie, 9, FlashInput::Press),
                (movie, 13, FlashInput::Press),
                (movie, 37, FlashInput::Hold),
                (movie, 37, FlashInput::Release),
            ]
        );
        assert!(s.take_flash_inputs().is_empty());
        // No more than 32 wait at once.
        drop(s);
        host.lua()
            .load("for i = 1, 40 do _GuiInternal.SendFlashInput(movie, i) end")
            .exec()
            .unwrap();
        assert_eq!(screen.borrow_mut().take_flash_inputs().len(), 32);
    }

    /// The PDA widget, the PDA's listeners, the pause menu's movie, the
    /// viewport and a movie's frame, as the scripts set and ask them.
    #[test]
    fn pda_pause_viewport_and_movie_frame_natives() {
        let host = ScriptHost::new().unwrap();
        let screen = install(host.lua()).unwrap();
        host.lua()
            .load(
                r##"
                local g = _GuiInternal
                flash = g.CreateFlashWidget()
                plain = g.CreateWidget()
                film = g.CreateMovieWidget()
                g.SetPlayerPDAWidget(1, plain)
                assert(g.GetWidgetViewport(plain) == 0)
                assert(select("#", g.GetWidgetViewport(9999)) == 0)
                assert(g.GetMovieCurrentFrameNumber(film) == -1)
                assert(select("#", g.GetMovieCurrentFrameNumber(plain)) == 0)
                g.RegisterForPdaUpdate(flash, true)
                g.RegisterForPdaUpdate(plain, true)
                g.RegisterForPdaUpdate(plain, false)
                g.RegisterForPdaUpdate(9999, true)
                g.SetFlashPauseMenu(plain, true, "pause_menu", 2, 0.5)
                "##,
            )
            .exec()
            .unwrap();
        let (flash, film): (u32, u32) = host.lua().load("return flash, film").eval().unwrap();
        {
            let s = screen.borrow();
            // Only a Flash widget can be the PDA, or the pause menu.
            assert_eq!(s.pda_widget, None);
            assert_eq!(s.pause_menu, None);
            assert_eq!(s.pda_updates.iter().copied().collect::<Vec<_>>(), [flash]);
        }
        host.lua()
            .load(
                r#"
                local g = _GuiInternal
                g.SetPlayerPDAWidget(1, flash)
                g.SetFlashPauseMenu(flash, true, "pause_menu", 2, 0.756)
                g.PlayMovie(film)
                "#,
            )
            .exec()
            .unwrap();
        {
            let mut s = screen.borrow_mut();
            assert_eq!(s.pda_widget.map(|p| p.1), Some(flash));
            let p = s.pause_menu.clone().unwrap();
            assert_eq!(
                (p.widget, p.stamp.mission_on, p.stamp.contract.as_str()),
                (flash, true, "pause_menu")
            );
            assert_eq!((p.stamp.played, p.stamp.percent), (2.0, 76));
            s.set_movie_frame(film, Some(42));
        }
        let (frame, closed): (i64, bool) = host
            .lua()
            .load(
                r#"
                local g = _GuiInternal
                local frame = g.GetMovieCurrentFrameNumber(film)
                g.SetPlayerPDAWidget(1, 0)
                return frame, true
                "#,
            )
            .eval()
            .unwrap();
        assert!(closed);
        // Its frame only while it plays.
        let playing = screen.borrow().widgets[&film].movie_playing;
        assert_eq!(frame, if playing { 42 } else { -1 });
        assert_eq!(screen.borrow().pda_widget, None);
    }

    #[test]
    fn flash_calls_reach_the_host_and_fscommands_reach_the_scripts() {
        let (host, screen) = host();
        // As `FlashWidget:CallActionScriptCallback` and
        // `SetFlashEventHandler` call the natives, with `_FlashCallback`
        // doing what the game's does.
        run(
            &host,
            r#"
            local G = _GuiInternal
            function _FlashCallback(widget, handler, data, arg)
                local args = {}
                if type(data) == "table" then
                    for i, v in ipairs(data) do args[i] = v end
                end
                if type(handler) == "function" then
                    table.insert(args, 1, arg)
                    table.insert(args, 1, widget)
                    handler(unpack(args))
                end
            end
            fan = G.CreateFlashWidget()
            G.SetFlashSwfFile(fan, "fanfare_contract")
            G.CallFlashScriptFunction(fan, "setText", "Contract", 3, true)
            got = nil
            G.SetFlashCallback(fan, "done", _FlashCallback,
                { "me", function(w, arg, extra) got = w .. arg .. extra end, { "!" } })
            "#,
        );
        let fan = host.lua().globals().get::<u32>("fan").unwrap();
        let calls = screen.borrow_mut().take_flash_calls();
        assert_eq!(
            calls,
            vec![(
                fan,
                "setText".to_owned(),
                vec![
                    FlashArg::Text("Contract".into()),
                    FlashArg::Number(3.0),
                    FlashArg::Bool(true)
                ]
            )]
        );
        assert!(screen.borrow_mut().take_flash_calls().is_empty());
        assert!(flash_command(host.lua(), fan, "done", "1").unwrap());
        assert!(!flash_command(host.lua(), fan, "other", "1").unwrap());
        let got: String = host.lua().globals().get("got").unwrap();
        assert_eq!(got, "me1!");
        run(&host, "_GuiInternal.PauseFlash(fan)");
        assert!(screen.borrow().widget(fan).unwrap().flash_paused);
    }

    #[test]
    fn the_minimap_is_made_and_told_where_the_player_is() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            map = G.MinimapCreate(534, 386, 50, "VZ", 2800, 2800, "left", "top",
                -4096, 4096, -4096, 4096)
            assert(type(map) == "number")
            -- `MinimapWidget:SetUpMinimap` adds it (`WidgetManager.AddWidget`).
            G.ActivateWidget(map, true)
            G.MinimapUpdate(map, 534, 386, 10, 2, -30, 10, 2, -30, 45)
            G.MinimapSetRange(map, 150)
            "#,
        );
        let items = screen.borrow().draw_list(640.0, 480.0);
        let [
            DrawItem::Minimap {
                rect,
                player,
                rotation,
                range,
                ..
            },
        ] = items.as_slice()
        else {
            panic!("{items:?}");
        };
        assert_eq!(*rect, [484.0, 336.0, 584.0, 436.0]);
        assert_eq!(*player, Some([10.0, 2.0, -30.0]));
        assert_eq!((*rotation, *range), (45.0, Some(150.0)));
    }

    #[test]
    fn removed_widgets_do_not_draw() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            img = G.CreateImageWidget()
            G.SetWidgetLocation(img, 0, 0, 10, 10)
            G.ActivateWidget(img, false)
            "#,
        );
        assert!(screen.borrow().draw_list(640.0, 480.0).is_empty());
        run(&host, "_GuiInternal.ActivateWidget(img, true)");
        assert_eq!(screen.borrow().draw_list(640.0, 480.0).len(), 1);
    }

    #[test]
    fn anchors_come_as_numbers_and_uncorrected_widgets_keep_to_theirs() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            -- As `Widget:SetAnchoring("right", "top")` passes it.
            right = G.CreateWidget()
            G.SetWidgetLocation(right, 460, 40, 600, 110)
            G.SetWidgetAnchoring(right, 1, -1)
            local h, v = G.GetWidgetAnchoring(right)
            assert(h == 1 and v == -1)
            img = G.CreateImageWidget()
            G.SetWidgetLocation(img, 460, 40, 600, 110)
            G.AddWidgetChild(right, img)
            G.CorrectWidgetForResolution(right)
            -- Made later, never corrected, over the screen's middle (the
            -- hit arcs).
            late = G.CreateImageWidget()
            G.SetWidgetLocation(late, 300, 220, 340, 260)
            G.SetWidgetAnchoring(late, 0, 0)
            -- Never corrected nor anchored: the left and top, as "Saving"
            -- at 128, 68 beside the objective box (#1548).
            plain = G.CreateImageWidget()
            G.SetWidgetLocation(plain, 128, 68, 168, 88)
            "#,
        );
        added(&screen);
        let s = screen.borrow();
        let rects: Vec<[f32; 4]> = s
            .draw_list(1280.0, 720.0)
            .iter()
            .map(|i| match i {
                DrawItem::Fill { rect, .. } => *rect,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(rects[0], [1200.0 - 210.0, 60.0, 1200.0, 165.0]);
        assert_eq!(rects[1], [640.0 - 30.0, 330.0, 640.0 + 30.0, 390.0]);
        assert_eq!(rects[2], [256.0, 102.0, 316.0, 132.0]);
    }

    /// Issue 1548: "Saving", at 128, 68, ends left of 396 of 1280, where
    /// the objective box starts, at 1280 x 720 and at the playtest's
    /// 2560 x 1440. Its width of 40 is assumed.
    #[test]
    fn saving_ends_left_of_where_the_objective_box_starts() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            saving = G.CreateImageWidget()
            G.SetWidgetLocation(saving, 128, 68, 168, 88)
            "#,
        );
        added(&screen);
        for (w, h) in [(1280.0, 720.0), (2560.0, 1440.0)] {
            let items = screen.borrow().draw_list(w, h);
            let [DrawItem::Fill { rect, .. }] = items.as_slice() else {
                panic!("{items:?}");
            };
            assert!(rect[2] < 396.0 / 1280.0 * w, "{rect:?}");
        }
    }

    /// Issue 1548: where a subtitle and the use prompt above it go, by the
    /// HUD layout's boxes and the order the scripts make a line in: its box,
    /// then its parent, then its activation, which corrects it again
    /// (0x8238A660 into 0x82390550), a split line as a whole one. The
    /// widgets are made up here; the game's own scripts gave the same places
    /// (`docs/fidelity/gaps/subtitle-place.md`).
    #[test]
    fn a_subtitle_starts_in_the_middle_box_below_the_prompt() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            local function box(x1, y1, x2, y2, h, v)
                local w = G.CreateWidget()
                G.SetWidgetLocation(w, x1, y1, x2, y2)
                G.SetWidgetAnchoring(w, h, v)
                G.CorrectWidgetForResolution(w)
                return w
            end
            local function join(parent, line, x1, y1, x2, y2)
                G.SetWidgetLocation(line, x1, y1, x2, y2)
                G.AddWidgetChild(parent, line)
                G.ActivateWidget(line)
            end
            prompt = box(176, 344, 446, 368, 0, 2)
            use = G.CreateTextWidget()
            G.SetTextText(use, "use")
            join(prompt, use, 176, 344, 446, 360)
            outer = box(164, 368, 464, 438, 0, 2)
            buffer = box(164, 368, 464, 438, 0, 0)
            G.AddWidgetChild(outer, buffer)
            whole = G.CreateTextWidget()
            G.SetTextText(whole, "a line")
            join(buffer, whole, 164, 368, 464, 388)
            split = G.SplitText(whole)
            join(buffer, split, 164, 388, 464, 408)
            "#,
        );
        added(&screen);
        for (w, h) in [(1280.0, 720.0), (2560.0, 1440.0)] {
            let rects: Vec<[f32; 4]> = screen
                .borrow()
                .draw_list(w, h)
                .iter()
                .map(|i| match i {
                    DrawItem::Text { rect, .. } => *rect,
                    other => panic!("{other:?}"),
                })
                .collect();
            let [prompt, whole, split] = rects[..] else {
                panic!("{rects:?}");
            };
            for line in [whole, split] {
                assert!((line[0] / w - 0.3148).abs() < 0.001, "{line:?}");
                assert!((line[2] / w - 0.6664).abs() < 0.001, "{line:?}");
            }
            assert!((whole[1] / h - 368.0 / 480.0).abs() < 0.001, "{whole:?}");
            assert!((prompt[0] / w - 0.3281).abs() < 0.001, "{prompt:?}");
            assert!((prompt[3] / h - 360.0 / 480.0).abs() < 0.001, "{prompt:?}");
        }
    }

    /// Issue 1548: the vehicle's name beside a subtitle, by the HUD layout's
    /// boxes. The name's group is anchored left at 12, so at 16:9 its
    /// children also move right by 6 of 1280. The boxes meet at 4:3, not 16:9
    /// (`docs/fidelity/gaps/subtitle-place.md`).
    #[test]
    fn the_vehicle_name_meets_a_subtitle_at_4_3_not_16_9() {
        let (host, screen) = host();
        run(
            &host,
            r#"
            local G = _GuiInternal
            local function group(x1, y1, x2, y2, h)
                local w = G.CreateWidget()
                G.SetWidgetLocation(w, x1, y1, x2, y2)
                G.SetWidgetAnchoring(w, h, 2)
                G.CorrectWidgetForResolution(w)
                return w
            end
            local function text(parent, x1, y1, x2, y2)
                local t = G.CreateTextWidget()
                G.SetTextText(t, "made up")
                G.SetWidgetLocation(t, x1, y1, x2, y2)
                G.AddWidgetChild(parent, t)
            end
            text(group(12, 280, 212, 390, -1), 90, 360, 184, 376)
            text(group(164, 368, 464, 438, 0), 164, 368, 464, 438)
            "#,
        );
        added(&screen);
        let boxes = |w: f32, h: f32| -> [[f32; 4]; 2] {
            let rects: Vec<[f32; 4]> = screen
                .borrow()
                .draw_list(w, h)
                .iter()
                .map(|i| match i {
                    DrawItem::Text { rect, .. } => *rect,
                    other => panic!("{other:?}"),
                })
                .collect();
            rects.try_into().unwrap()
        };
        let [name, line] = boxes(1280.0, 720.0);
        assert_eq!(name, [141.0, 540.0, 282.0, 564.0]);
        assert_eq!(line, [403.0, 552.0, 853.0, 657.0]);
        // How wide the name's text would have to be to reach the subtitle.
        assert_eq!(line[0] - name[0], 262.0);

        let [name, line] = boxes(640.0, 480.0);
        assert_eq!(name[2] - line[0], 20.0);
        assert_eq!(name[3] - line[1], 8.0);
    }
}
