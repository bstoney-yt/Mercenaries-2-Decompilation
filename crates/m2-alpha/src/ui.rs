//! The HUD and the pause menu, drawn with egui over the finished frame.
//!
//! Health, ammo and weapon, the reticle, hit arcs and messages are the
//! game's own HUD ([`GameHud`]) once its scripts have started; until then,
//! or without the game's files, a stand-in of our own draws health, weapon
//! and a crosshair, and the mission's objectives and markers. The markers
//! are then the game's icons. What the player can do next and loading
//! lines are ours, in egui's bundled fonts.

use std::time::Duration;

use std::f32::consts::TAU;

use egui::{Align2, Color32, FontId, RawInput, Rect, Shape, Stroke, StrokeKind, pos2, vec2};
use egui_wgpu::{Renderer, RendererOptions, ScreenDescriptor};
use m2_render::gpu::OverlayTarget;
use m2_render::gpu::wgpu;

use m2_math::glam::{Mat4, Vec3};

use crate::combat::Weapon;
use crate::config::Config;
use crate::gamehud::{GameHud, HudState, flash_key};
use crate::mission::MissionView;
use crate::pickup_marker::PickupMarker;
use crate::support::{SupportHud, WheelHud};

/// What the HUD shows this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HudInfo {
    /// On foot or driving (not flying the free camera).
    pub playing: bool,
    pub hp: f32,
    pub down: bool,
    pub weapon: Weapon,
    /// Her rifle's template name (`Carbine`, `Bullpup Rifle`).
    pub rifle: String,
    /// What she carries in the launcher's place, if anything.
    pub second: Option<Weapon>,
    /// What she carries in the launcher's place, by its template's name
    /// (`RPG`, `Stinger`); empty, by its kind.
    pub launcher: String,
    /// Grenades she has; or of the explosive she has chosen to throw
    /// (`explosive`: its template's name, empty for grenades).
    pub grenades: u32,
    pub explosive: String,
    /// The rounds of the weapon up when it runs out (the rifle's and the
    /// grenade launcher's): in its clip, and stored.
    pub rounds: Option<(u32, u32)>,
    /// What the use key takes from within reach, as the game words it
    /// ("Equip Grenade Launcher").
    pub prompt: Option<String>,
    /// The scripts' context action in reach, by its text
    /// (`[ContextAction.Talk]`): the game's HUD draws its prompt itself
    /// ([`crate::gamehud::HudState::context_action`]), so [`Self::prompt`]
    /// is drawn here only without it.
    pub context_action: Option<String>,
    /// A homing launcher is up ([`crate::combat::Combat::homing`]): how
    /// far its lock has come (0 to 1) and where its target is, if it is
    /// locking on.
    pub homing: Option<Option<(f32, Vec3)>>,
    /// The engine's own prompt for what the use key does in reach, as its
    /// kind (the HUD's priority) and text
    /// ([`crate::action_prompt::Action`]); the game's HUD draws it, so
    /// [`Self::prompt`] and [`Self::can_enter`] are drawn here only
    /// without it.
    pub action: Option<(u32, String)>,
    /// A hijack's button prompt is up and the keyboard plays: the keys
    /// that press it ("Space"), under the game's icon
    /// ([`crate::hijack::key_hint`]).
    pub hijack_keys: Option<String>,
    /// Driving: the vehicle's name and speed (m/s), and whether it is
    /// wrecked.
    pub driving: Option<(String, f32, bool)>,
    /// The point the crosshair is on: on foot, or driving a vehicle with
    /// a gun.
    pub crosshair: Option<Vec3>,
    /// A vehicle in reach to get into.
    pub can_enter: Option<String>,
    /// The island, its vehicles and people, or her arrival are still
    /// loading: the game's loading screen is wanted ([`crate::loading`]).
    /// Nothing of ours is written over the world for it: the game shows
    /// only its loading screen.
    pub loading: bool,
    /// What a loading screen that is up waits for before it wipes back.
    pub scene: crate::loading::Scene,
    /// The mission's objectives and markers (`--mission`).
    pub mission: Option<MissionView>,
    /// World to clip, for placing markers.
    pub view_proj: Option<Mat4>,
    /// The on-screen touch controls to draw over play, once a finger has
    /// touched the screen ([`crate::touch`]).
    pub touch: Option<crate::touch::Picture>,
    /// What the game's HUD is told, if it runs.
    pub game: Option<HudState>,
    /// Her support: the item ready, the designator, the satellite's view,
    /// the timing wheel, the bomb's flash.
    pub support: SupportHud,
    /// The hero she is (the pause menu marks them).
    pub hero: crate::hero::Hero,
    /// The markers over the pickups lying near her.
    pub pickups: Vec<PickupMarker>,
    /// The markers over the vehicles' entrances near her, on foot.
    pub entrance_markers: Vec<crate::entrance_marker::EntranceMarker>,
    /// Where she is: the blips nearest her are drawn of each group
    /// ([`crate::blip::within_limit`]; the 360 measures from the player's
    /// character, 0x82377B08).
    pub her_at: Option<Vec3>,
    /// Her binoculars are up: the HUD's second view of its settings
    /// (pickups' and entrances' markers to 100 m; from the 360 code, the
    /// binocular camera is kind 4, 0x820EC8D8).
    pub binoculars: bool,
}

/// What the pause menu asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAction {
    Resume,
    /// Write the settings file.
    SaveSettings,
    /// Save the game, or load the saved game.
    SaveGame,
    LoadGame,
    /// Play as another mercenary (also kept in the settings).
    Hero(crate::hero::Hero),
    /// Show the window another way (also kept in the settings).
    Display(crate::config::DisplayMode),
    Quit,
    /// Open the test cheat menu in the pause menu's place (a touch screen
    /// has no F7 and no keyboard for its code).
    Cheats,
    /// Something done in the cheat menu.
    Cheat(crate::cheats::CheatAction),
}

/// Seconds the controls hint shows at the start.
const HINT_TIME: f64 = 12.0;

/// The HUD and menu.
pub struct Hud {
    pub ctx: egui::Context,
    /// The loading screens' hint counter is the profile's (the playing
    /// app; harnesses neither read nor write it).
    pub profile: bool,
    /// The loading screen took the profile's hint counter up.
    hint_taken: bool,
    renderer: Option<Renderer>,
    /// Textures handed to the renderer and not freed (for `M2_PAINT_LOG`).
    uploaded: std::collections::HashSet<egui::TextureId>,
    /// The pause menu is open.
    pub menu: bool,
    /// The cheat menu is up, in the pause menu's place.
    pub cheats: Option<crate::cheats::CheatScreen>,
    /// Tessellated and waiting to paint: shapes, texture changes, scale.
    frame: Option<(Vec<egui::ClippedPrimitive>, egui::TexturesDelta, f32)>,
    /// The game's own HUD, if its files are there.
    pub game: Option<GameHud>,
    /// The game's loading screen, if `Loading.wad` reads.
    pub loading: Option<crate::loading::LoadingScreen>,
    /// The new game's cover is up ([`crate::cover`]): black over the
    /// whole frame, under the loading screen, so no world shows.
    pub blackout: bool,
    /// Each frame waits for the game's HUD to draw it (play run offscreen,
    /// faster than the HUD's scripts would keep up with).
    pub wait: bool,
    /// The developer's keys work (`--dev`, or a test launch): the menu
    /// names F5/F9 for saving and loading, and loads while the mission
    /// scripts run, though a load puts the world back without their state.
    pub dev: bool,
    /// What the open menu says of the resolution last chosen in it
    /// ([`crate::display::Display::note`]), over everything.
    pub note: Option<String>,
    /// The player's settings and saves for the game's own pause menu
    /// ([`crate::pause`]), set as it opens.
    pub pause_settings: crate::pause::Settings,
    /// Keys and mouse buttons for the pause menu's keyboard table, not yet
    /// passed on.
    pub pause_captured: Vec<crate::input::Control>,
    /// The pad, for the pause menu's joystick screen.
    pub pause_pad: crate::pause::PadReport,
    /// Shift was held at the last frame fed to the HUD's movies
    /// ([`crate::gamehud::shift_edge`]).
    shift: bool,
}

impl std::fmt::Debug for Hud {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hud")
            .field("menu", &self.menu)
            .finish_non_exhaustive()
    }
}

impl Drop for Hud {
    fn drop(&mut self) {
        // Texture changes never painted are dropped on purpose.
        if let Some((_, delta, _)) = &mut self.frame {
            delta.clear();
        }
    }
}

impl Default for Hud {
    fn default() -> Self {
        Self::new()
    }
}

impl Hud {
    pub fn new() -> Self {
        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        Self {
            ctx,
            renderer: None,
            uploaded: Default::default(),
            menu: false,
            cheats: None,
            frame: None,
            game: None,
            loading: None,
            blackout: false,
            wait: false,
            profile: false,
            hint_taken: false,
            dev: true,
            note: None,
            pause_settings: crate::pause::Settings::default(),
            pause_captured: Vec::new(),
            pause_pad: crate::pause::PadReport::default(),
            shift: false,
        }
    }

    /// The player's options as the HUD's scripts are told them from now on
    /// (`Sys.SubtitlesEnabled` and the rest), as the settings have them.
    /// The window's items and the profile's name stay: the pause menu fills
    /// them as it opens.
    pub fn keep_options(&mut self, config: &Config) {
        let s = &mut self.pause_settings;
        *s = crate::pause::Settings {
            profile: std::mem::take(&mut s.profile),
            video: s.video,
            modes: std::mem::take(&mut s.modes),
            saves: std::mem::take(&mut s.saves),
            ..config.menu_settings()
        };
    }

    /// Steps the game's HUD for this frame, if it runs.
    fn feed(&mut self, input: &RawInput, info: &HudInfo) {
        let (Some(game), Some(state)) = (&mut self.game, &info.game) else {
            return;
        };
        let mut state = state.clone();
        state.size = input
            .screen_rect
            .map_or([0.0; 2], |r| [r.width(), r.height()]);
        state.dt = game.frame_time(input.time);
        // The menu is the game's own pause menu.
        state.pause = self.menu;
        state.pause_settings = self.pause_settings.clone();
        state.pause_captured = std::mem::take(&mut self.pause_captured);
        state.pause_pad = self.pause_pad.clone();
        self.pause_pad.captured.clear();
        // The pause menu takes the mouse, as does the PDA.
        if state.pause || info.support.pda {
            let at = input.events.iter().rev().find_map(|e| match e {
                egui::Event::PointerMoved(p) => Some(*p),
                _ => None,
            });
            (state.pointer, state.clicks) = crate::gamehud::pointer_input(&input.events, at);
        }
        let message = info.mission.as_ref().and_then(|m| m.game_message.as_ref());
        state.messages.extend(game.message(message));
        state.blips = blips(info);
        state.textures = marker_textures(info);
        state.reticle = reticle(info);
        state.homing = info
            .homing
            .map(|lock| lock.and_then(|(share, at)| Some((share, on_screen(info, at)?))));
        state.support = info.support.clone();
        state.cash = info.mission.as_ref().and_then(|m| m.cash);
        state.fuel = info.mission.as_ref().and_then(|m| m.fuel);
        state.stock = info
            .mission
            .as_ref()
            .map(|m| m.stock.clone())
            .unwrap_or_default();
        state.radar_regions = info
            .mission
            .as_ref()
            .map_or_else(Vec::new, |m| m.radar_regions.clone());
        state.tutorial = info.mission.as_ref().and_then(|m| m.game_tutorial.clone());
        state.support_notice = info.mission.as_ref().and_then(|m| m.support_notice.clone());
        state.action = info.action.clone();
        if let Some(m) = &info.mission {
            state.hud_calls = game.hud_calls(&m.hud_calls);
            state.key_names = m.key_names.clone();
            state.pda_objectives = m.pda_objectives.clone();
            state.trespass = m.trespass.clone();
            state.context_action = info.context_action.clone();
            state.vehicle_faction = m.vehicle_faction;
            state.vehicle_disguise = m.vehicle_disguise;
            state.disguise = m.disguise;
        }
        // The HUD's movies take them while they hold the controls (the
        // PDA, a fanfare).
        {
            state.keys = input
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key {
                        key,
                        pressed,
                        repeat: false,
                        ..
                    } => Some((flash_key(*key)?, *pressed)),
                    _ => None,
                })
                .collect();
            // Shift comes only as a modifier change, never a key event.
            // Focus lost lets it go (egui-winit clears its modifiers then
            // without a change event).
            for e in &input.events {
                let now = match e {
                    egui::Event::ModifiersChanged(m) => m.shift,
                    egui::Event::WindowFocused(false) => false,
                    _ => continue,
                };
                state
                    .keys
                    .extend(crate::gamehud::shift_edge(&mut self.shift, now));
            }
        }
        if self.wait {
            game.update_and_wait(&self.ctx, state, Duration::from_secs(10));
        } else {
            game.update(&self.ctx, state);
        }
    }

    /// Runs the game's HUD `seconds` on `info`, waiting for each step (and
    /// up to `timeout` for its scripts to start): for screenshots, which
    /// draw one frame. `keys` (Flash key codes) are pressed half way and
    /// held to the end; `typed`, they are typed one by one from a quarter
    /// of the way, a third of a second apart (a menu walked through).
    pub fn settle(
        &mut self,
        info: &HudInfo,
        size: (u32, u32),
        seconds: f64,
        (keys, clicks): (&[i32], &[(usize, [f32; 2])]),
        typed: bool,
        timeout: Duration,
    ) {
        let (Some(game), Some(state)) = (&mut self.game, &info.game) else {
            return;
        };
        let mut state = state.clone();
        state.size = [size.0 as f32, size.1 as f32];
        let message = info.mission.as_ref().and_then(|m| m.game_message.as_ref());
        state.messages.extend(game.message(message));
        state.blips = blips(info);
        state.textures = marker_textures(info);
        state.reticle = reticle(info);
        state.homing = info
            .homing
            .map(|lock| lock.and_then(|(share, at)| Some((share, on_screen(info, at)?))));
        state.support = info.support.clone();
        state.cash = info.mission.as_ref().and_then(|m| m.cash);
        state.fuel = info.mission.as_ref().and_then(|m| m.fuel);
        state.stock = info
            .mission
            .as_ref()
            .map(|m| m.stock.clone())
            .unwrap_or_default();
        state.radar_regions = info
            .mission
            .as_ref()
            .map_or_else(Vec::new, |m| m.radar_regions.clone());
        state.tutorial = info.mission.as_ref().and_then(|m| m.game_tutorial.clone());
        state.support_notice = info.mission.as_ref().and_then(|m| m.support_notice.clone());
        state.action = info.action.clone();
        if let Some(m) = &info.mission {
            state.hud_calls = game.hud_calls(&m.hud_calls);
            state.key_names = m.key_names.clone();
            state.pda_objectives = m.pda_objectives.clone();
            state.trespass = m.trespass.clone();
            state.context_action = info.context_action.clone();
            state.vehicle_faction = m.vehicle_faction;
            state.vehicle_disguise = m.vehicle_disguise;
            state.disguise = m.disguise;
        }
        let step = 1.0 / 30.0;
        game.update_and_wait(
            &self.ctx,
            HudState {
                dt: 0.0,
                ..state.clone()
            },
            timeout,
        );
        // Hurts and messages once; then time passes.
        state.hurts.clear();
        state.messages.clear();
        state.hud_calls.clear();
        state.dt = step;
        let steps = (seconds / step).ceil() as usize;
        for i in 0..steps {
            if !game.ready() {
                break;
            }
            // Held from half way to the last step (the PDA's map moves
            // while its keys are held).
            state.pointer = None;
            state.clicks.clear();
            state.keys = if typed {
                const GAP: usize = 10;
                match i.checked_sub(steps / 4) {
                    // A click (key -1): the pointer there, then the
                    // button down and up.
                    Some(j) if j / GAP < keys.len() && keys[j / GAP] == -1 => {
                        if let Some(&(_, p)) = clicks.iter().find(|(n, _)| *n == j / GAP)
                            && j % GAP < 3
                        {
                            state.pointer = Some(p);
                            if j % GAP > 0 {
                                state.clicks.push(j % GAP == 1);
                            }
                        }
                        Vec::new()
                    }
                    Some(j) if j / GAP < keys.len() && j % GAP < 2 => {
                        vec![(keys[j / GAP], j % GAP == 0)]
                    }
                    _ => Vec::new(),
                }
            } else {
                match i.checked_sub(steps / 2) {
                    Some(0) => keys.iter().map(|&k| (k, true)).collect(),
                    Some(_) if i + 1 == steps => keys.iter().map(|&k| (k, false)).collect(),
                    _ => Vec::new(),
                }
            };
            game.update_and_wait(&self.ctx, state.clone(), Duration::from_secs(10));
        }
    }

    /// Lays out this frame's HUD (and menu, if open) for `input`, editing
    /// `config` from the menu's settings. Returns what the menu asked for
    /// and egui's requests to the window (cursor, clipboard).
    pub fn build(
        &mut self,
        input: RawInput,
        info: &HudInfo,
        config: &mut Config,
    ) -> (Option<MenuAction>, egui::PlatformOutput) {
        let mut action = None;
        let menu = self.menu;
        self.feed(&input, info);
        let game = self.game.as_ref().filter(|g| g.ready());
        // Without the developer's keys, no load while the scripts run: it
        // would put the world back without their state.
        let load = self.dev || info.mission.is_none();
        let dev = self.dev;
        let cheats = self.cheats.as_ref();
        // The game's own pause menu, once its scripts run: ours keeps the
        // alpha's own settings beside it.
        let own = self.game.as_ref().is_some_and(GameHud::pause_available);
        // The loading screen: up while the island loads and over the
        // scripts' fades to black.
        let mut loading = self.loading.as_mut();
        if let Some(screen) = loading.as_deref_mut() {
            // The profile's hint counter: taken up once, and kept when a
            // screen that moved it on goes ([`crate::loading`]).
            if self.profile && !self.hint_taken {
                self.hint_taken = true;
                screen
                    .cycle
                    .show_next(usize::from(config.options.loading_hint));
            }
            let was_up = screen.showing();
            let black = info.mission.as_ref().map_or(0.0, |m| m.black);
            let mut scene = info.scene;
            scene.paused |= menu;
            screen.update(info.loading, scene, black, input.time.unwrap_or(0.0));
            crate::warmup::screen(screen.showing());
            let counter = screen.cycle.counter();
            if self.profile && counter != config.options.loading_hint && !screen.showing() && was_up
            {
                config.options.loading_hint = counter;
                config.save("loading screen");
            }
            for line in screen.take_log() {
                eprintln!("{line}");
            }
        }
        let blackout = self.blackout;
        let note = self.note.as_deref();
        let covered = blackout
            || loading
                .as_deref()
                .is_some_and(crate::loading::LoadingScreen::showing);
        // A fade held black past the screen's limit goes with the screen:
        // drawn on, it would hide the game all the same.
        let no_fade = covered || loading.as_deref().is_some_and(|s| s.cycle.overdue());
        let output = self.ctx.run_ui(input, |ui| {
            hud(ui, info, game, no_fade);
            if let (false, false, Some(touch)) = (menu, covered, &info.touch) {
                let ctx = ui.ctx().clone();
                let painter = ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    "touch controls".into(),
                ));
                crate::touch::paint(touch, &painter, ctx.content_rect(), ctx.pixels_per_point());
            }
            let ctx = ui.ctx().clone();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                "loading screen".into(),
            ));
            if blackout {
                // Opaque, under the loading screen in its own layer.
                painter.rect_filled(ctx.content_rect(), 0.0, egui::Color32::BLACK);
            }
            if let Some(screen) = loading.as_deref_mut() {
                screen.paint(&ctx, &painter);
            }
            if let (true, Some(cheats)) = (menu, cheats) {
                action = cheat_window(ui.ctx(), cheats).map(MenuAction::Cheat);
            } else if menu {
                action = pause_menu(ui.ctx(), config, info.hero, dev, load, own);
            }
            paint_note(ui.ctx(), note);
        });
        let ppp = output.pixels_per_point;
        let shapes = self.ctx.tessellate(output.shapes, ppp);
        // Texture changes accumulate until painted.
        let delta = match self.frame.take() {
            Some((_, mut old, _)) => {
                old.append(output.textures_delta);
                old
            }
            None => output.textures_delta,
        };
        self.frame = Some((shapes, delta, ppp));
        (action, output.platform_output)
    }

    /// Lays out a screen of its own in place of the HUD (the movies and
    /// the front end, [`crate::flow`]), for [`paint`](Self::paint).
    pub fn build_screen(
        &mut self,
        input: RawInput,
        mut screen: impl FnMut(&mut egui::Ui),
    ) -> egui::PlatformOutput {
        let note = self.note.as_deref();
        let output = self.ctx.run_ui(input, |ui| {
            screen(ui);
            paint_note(ui.ctx(), note);
        });
        let ppp = output.pixels_per_point;
        let shapes = self.ctx.tessellate(output.shapes, ppp);
        let delta = match self.frame.take() {
            Some((_, mut old, _)) => {
                old.append(output.textures_delta);
                old
            }
            None => output.textures_delta,
        };
        self.frame = Some((shapes, delta, ppp));
        output.platform_output
    }

    /// Lets the HUD's parts go a step at a time ([`crate::unload`]), in
    /// the order the fields stand in. With the backend gone the renderer's
    /// textures should be the last hold on the graphics device (inferred),
    /// which then goes with them.
    pub fn let_go(&mut self, unload: &crate::unload::Unload) {
        unload.run("the HUD's renderer and the graphics device", || {
            drop(self.renderer.take());
        });
        unload.run("the HUD's scripts", || drop(self.game.take()));
        unload.run("the loading screen", || drop(self.loading.take()));
    }

    /// How strong a red (its alpha, 0 to 255) the frame laid out has over
    /// most of the screen, 0 for none (`--low-health-check`).
    pub fn red_over_all(&self) -> u8 {
        let Some((shapes, _, _)) = &self.frame else {
            return 0;
        };
        let mut most = 0;
        for shape in shapes {
            let egui::epaint::Primitive::Mesh(mesh) = &shape.primitive else {
                continue;
            };
            let screen = shape.clip_rect.area();
            for t in mesh.indices.chunks_exact(3) {
                let v = [t[0], t[1], t[2]].map(|i| mesh.vertices[i as usize]);
                let red = |c: Color32| c.r() > 0 && c.g() == 0 && c.b() == 0;
                let (a, b) = (v[1].pos - v[0].pos, v[2].pos - v[0].pos);
                // One of the two halves of a cover, or near it.
                let half = (a.x * b.y - a.y * b.x).abs() / 2.0 > 0.45 * screen;
                if half && v.iter().all(|v| red(v.color)) {
                    most = most.max(v[0].color.a());
                }
            }
        }
        most
    }

    /// Paints what [`build`](Self::build) laid out.
    pub fn paint(&mut self, t: OverlayTarget<'_>) {
        let Some((shapes, mut delta, ppp)) = self.frame.take() else {
            return;
        };
        let renderer = self.renderer.get_or_insert_with(|| {
            // An sRGB format blends the HUD's see-through parts (the
            // minimap's backdrop) lighter than a plain one.
            eprintln!("ui: the HUD is drawn in {:?}", t.format);
            let mut r = Renderer::new(t.device, t.format, RendererOptions::default());
            crate::multiply::Resources::install(&mut r.callback_resources, t.device, t.format);
            r
        });
        for (id, images) in &delta.set {
            for image in images {
                renderer.update_texture(t.device, t.queue, *id, image);
            }
            self.uploaded.insert(*id);
        }
        if std::env::var_os("M2_PAINT_LOG").is_some() {
            log_primitives(&shapes, &delta, &self.uploaded, t.format, t.size);
        }
        let screen = ScreenDescriptor {
            size_in_pixels: [t.size.0, t.size.1],
            pixels_per_point: ppp,
        };
        let extra = renderer.update_buffers(t.device, t.queue, t.encoder, &shapes, &screen);
        if !extra.is_empty() {
            t.queue.submit(extra);
        }
        {
            let pass = t.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hud"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: t.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            renderer.render(&mut pass.forget_lifetime(), &shapes, &screen);
        }
        for id in &delta.free {
            self.uploaded.remove(id);
            renderer.free_texture(id);
        }
        delta.clear();
    }
}

/// Test squares (`M2_PAINT_TEST` set), 100 px each along the top from
/// x 20: opaque magenta, opaque black, black at alpha 0.75, mid grey;
/// to see whether solid fills reach the picture at all.
fn paint_test(painter: &egui::Painter) {
    let colours = [
        Color32::from_rgb(255, 0, 255),
        Color32::BLACK,
        Color32::from_rgba_unmultiplied(0, 0, 0, 192),
        Color32::from_gray(128),
    ];
    for (i, c) in colours.into_iter().enumerate() {
        let x = 20.0 + 120.0 * i as f32;
        painter.rect_filled(
            egui::Rect::from_min_size(pos2(x, 120.0), vec2(100.0, 100.0)),
            0.0,
            c,
        );
    }
}

/// What goes to the GPU (`M2_PAINT_LOG` set): each mesh's texture, its
/// vertices, bounds, clip and colours, to find HUD fills lost on the way.
fn log_primitives(
    shapes: &[egui::ClippedPrimitive],
    delta: &egui::TexturesDelta,
    uploaded: &std::collections::HashSet<egui::TextureId>,
    format: wgpu::TextureFormat,
    size: (u32, u32),
) {
    let set: Vec<_> = delta.set.keys().copied().collect();
    eprintln!(
        "paint: {} primitives to {format:?} {size:?}; textures set {set:?}",
        shapes.len()
    );
    for p in shapes {
        if let egui::epaint::Primitive::Mesh(m) = &p.primitive {
            let b = m.calc_bounds();
            let alpha = m.vertices.iter().map(|v| v.color.a());
            let (lo, hi) = alpha.fold((255, 0), |(lo, hi), a| (lo.min(a), hi.max(a)));
            let dark = m
                .vertices
                .iter()
                .filter(|v| v.color.r() < 16 && v.color.a() > 64)
                .count();
            eprintln!(
                "paint: {:?}{} {} verts {} indices, bounds {:.0?}..{:.0?}, clip {:.0?}..{:.0?}, alpha {lo}..{hi}, {dark} dark",
                m.texture_id,
                if uploaded.contains(&m.texture_id) {
                    ""
                } else {
                    " (NOT UPLOADED)"
                },
                m.vertices.len(),
                m.indices.len(),
                b.min,
                b.max,
                p.clip_rect.min,
                p.clip_rect.max,
            );
        }
    }
}

/// Input for a frame with no window events (screenshots): the screen size
/// in pixels, at one pixel per point.
pub fn headless_input(width: u32, height: u32, time: f64) -> RawInput {
    RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            pos2(0.0, 0.0),
            vec2(width as f32, height as f32),
        )),
        time: Some(time),
        ..RawInput::default()
    }
}

/// Where the reticle goes: the crosshair's point on the screen, -1..=1
/// across and up it. None while she is down, aims at nothing (in a
/// vehicle without a gun) or the point is behind the camera.
pub(crate) fn reticle(info: &HudInfo) -> Option<[f32; 2]> {
    if info.down {
        return None;
    }
    let (at, vp) = info.crosshair.zip(info.view_proj)?;
    let clip = vp * at.extend(1.0);
    if clip.w <= 0.01 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    Some([ndc.x.clamp(-1.0, 1.0), ndc.y.clamp(-1.0, 1.0)])
}

/// Where the world point `at` is on the screen, x right and y up, -1 to
/// 1, if it is in front of the camera and on it.
fn on_screen(info: &HudInfo, at: Vec3) -> Option<[f32; 2]> {
    let clip = info.view_proj? * at.extend(1.0);
    if clip.w <= 0.01 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    (ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0).then_some([ndc.x, ndc.y])
}

/// The textures the world's markers draw: the objective markers' icons,
/// the pickups' markers' backing, and each icon.
fn marker_textures(info: &HudInfo) -> Vec<u32> {
    let mut out = Vec::new();
    for m in info.mission.iter().flat_map(|m| &m.markers) {
        let hash = m2_assets::name_hash(&m.icon);
        if !out.contains(&hash) {
            out.push(hash);
        }
    }
    if !info.pickups.is_empty() {
        out.push(m2_assets::name_hash(crate::pickup_marker::BACKGROUND));
    }
    let entrances = info
        .entrance_markers
        .iter()
        .map(|m| m2_assets::name_hash(crate::entrance_marker::texture(m.role)));
    for icon in info.pickups.iter().map(|p| p.icon).chain(entrances) {
        if !out.contains(&icon) {
            out.push(icon);
        }
    }
    out
}

/// The radar's blips, for the game HUD's minimap.
fn blips(info: &HudInfo) -> Vec<crate::mission::RadarView> {
    info.mission
        .as_ref()
        .map_or_else(Vec::new, |m| m.radar.clone())
}

/// [`Hud::note`], in a box near the top of the screen (ours: the game's
/// video screens have no place for it).
fn paint_note(ctx: &egui::Context, note: Option<&str>) {
    let Some(note) = note else { return };
    let screen = ctx.content_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        "display note".into(),
    ));
    let text = painter.layout(
        note.to_owned(),
        FontId::proportional((screen.height() / 45.0).max(12.0)),
        Color32::from_gray(235),
        screen.width() * 0.6,
    );
    let at = egui::pos2(
        screen.center().x - text.size().x / 2.0,
        screen.top() + screen.height() * 0.04,
    );
    let behind = egui::Rect::from_min_size(at, text.size()).expand(10.0);
    painter.rect_filled(behind, 4.0, Color32::from_black_alpha(220));
    painter.galley(at, text, Color32::WHITE);
}

/// The HUD for `info`; `covered`: the game's loading screen is up in
/// place of the fade, or held it past its limit.
fn hud(ui: &mut egui::Ui, info: &HudInfo, game: Option<&GameHud>, covered: bool) {
    let ctx = ui.ctx().clone();
    let screen = ctx.content_rect();
    let painter = ctx.layer_painter(egui::LayerId::background());
    let text = |at, align, s: &str, size, colour| {
        // A shadow keeps text readable over bright sky.
        painter.text(
            at + vec2(1.5, 1.5),
            align,
            s,
            FontId::proportional(size),
            Color32::from_black_alpha(180),
        );
        painter.text(at, align, s, FontId::proportional(size), colour);
    };
    let white = Color32::from_gray(235);
    // The scripts' fade to black (`MrxGui.GlobalFadeToBlack`), over all,
    // unless its movie (the loading screen) plays it.
    if let Some(black) = info
        .mission
        .as_ref()
        .map(|m| m.black)
        .filter(|&b| b > 0.0 && !covered)
    {
        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, "fade".into()))
            .rect_filled(
                screen,
                0.0,
                Color32::from_black_alpha((black.min(1.0) * 255.0) as u8),
            );
    }
    // The scripts' red at low health, with the game's HUD.
    let cover = info.mission.as_ref().and_then(|m| m.cover);
    let time = ctx.input(|i| i.time);
    if let Some(view) = info.support.satellite {
        // The game's own view (`MrxGuiSatelliteLayout`) once its HUD runs,
        // with the objective under it; ours until then.
        match game.filter(|_| info.playing) {
            // The game's layout writes the target under its crosshair and
            // that target's objective itself (`MrxGuiSatellite`: its
            // `Target text` and `satdesc` boxes, bottom left, filled from
            // `MrxGui.GetObjectiveDescription`), so nothing of ours goes
            // over it.
            Some(game) => game.paint_covered(&painter, cover),
            None => satellite(&painter, screen, info, view, &text),
        }
        return;
    }
    // The PDA over the world: only the game's HUD (its movie) shows, as
    // the wiki's picture of it has it.
    if info.support.pda
        && info.playing
        && let Some(game) = game
    {
        game.paint_covered(&painter, cover);
        return;
    }
    // Ours, until the game's HUD runs.
    if time < HINT_TIME && info.playing && game.is_none() {
        text(
            screen.center_top() + vec2(0.0, 56.0),
            Align2::CENTER_TOP,
            "Click to look around. WASD move, Shift sprint, Space jump, E get in, \
             left button fire, right button aim, 1/2 weapons, G grenade, B bash, Esc menu",
            15.0,
            white,
        );
    }
    if info.playing
        && let Some(game) = game
    {
        // The engine's markers over pickups, then the scripts' markers in
        // the world, under the HUD.
        if let Some(vp) = info.view_proj {
            let style = info
                .mission
                .as_ref()
                .map_or_else(Default::default, |m| m.pickup_markers);
            let view = usize::from(info.binoculars);
            pickup_markers(&painter, screen, vp, (&info.pickups, view), style, game);
            entrance_markers(
                &painter,
                screen,
                vp,
                (&info.entrance_markers, info.binoculars),
                game,
            );
        }
        if let (Some(m), Some(vp)) = (&info.mission, info.view_proj) {
            world_markers(&painter, screen, vp, (m, info.her_at), game);
        }
        game.paint_covered(&painter, cover);
        if std::env::var_os("M2_PAINT_TEST").is_some() {
            paint_test(&painter);
        }
    }
    if let Some(m) = &info.mission {
        // The game's HUD shows the messages in its message buffer, and
        // the markers as the game draws them. Nor, when its fanfare call
        // failed in its scripts, the fanfare.
        let dropped = game.is_some_and(|g| g.dropped_fanfare());
        mission(
            &painter,
            screen,
            info.view_proj,
            m,
            game.is_none(),
            dropped,
            &text,
        );
    }
    if !info.playing {
        text(
            screen.left_bottom() + vec2(20.0, -20.0),
            Align2::LEFT_BOTTOM,
            "Free camera (V to play)",
            16.0,
            white,
        );
        return;
    }
    if game.is_none() {
        stand_in(&painter, screen, info, &text);
        if let Some(cover) = cover {
            crate::gamehud::paint_cover(&painter, cover);
        }
    }
    // What the use key does here: with a pad, after its Y (the layout's
    // `Action`) as the game draws it.
    let use_prompt = |what: &str| {
        let at = screen.center() + vec2(0.0, 60.0);
        let pad = info.game.as_ref().is_some_and(|s| s.pad);
        if let Some(game) = game.filter(|_| pad) {
            let size = 17.0;
            let width = ctx.fonts_mut(|f| {
                f.layout_no_wrap(what.to_owned(), FontId::proportional(size), white)
                    .size()
                    .x
            });
            let icon = size * 1.6;
            let left = at.x - (icon + 6.0 + width) / 2.0;
            let r = egui::Rect::from_min_size(egui::pos2(left, at.y - 4.0), vec2(icon, icon));
            game.paint_texture(&painter, crate::pad::Button::Y.texture(), r, Color32::WHITE);
            text(
                egui::pos2(left + icon + 6.0, at.y),
                Align2::LEFT_TOP,
                what,
                size,
                white,
            );
        } else {
            text(at, Align2::CENTER_TOP, &format!("E: {what}"), 17.0, white);
        }
    };
    if let Some(keys) = &info.hijack_keys {
        // Under the game's own arrow (the HUD's `MrxGuiHudActionHijack`).
        text(
            screen.center() + vec2(0.0, 60.0),
            Align2::CENTER_TOP,
            keys,
            17.0,
            white,
        );
    }
    if let Some(what) = fallback_prompt(info, game.is_some()) {
        use_prompt(&what);
    }
    // Down: nothing of ours. The game's player script (`PlayerDied`)
    // writes nothing on screen for a single player; it cancels the
    // contract and moves her to the sickbay 2 s on.
    // The game's HUD has its own support box; the PDA is ours with
    // either.
    if info.driving.is_none() {
        support(screen, &info.support, game.is_none(), &text);
        support_list(&painter, screen, &info.support, &text);
    }
}

/// Our own line for what the use key does, while the game's HUD doesn't
/// run (`game_hud` false). Once it runs, the engine's prompt goes to its
/// `Context Action Text` widget ([`crate::action_prompt`]) and nothing of
/// ours is drawn: before, our `E: get in the ...` still showed when the
/// engine's prompt was held back (input locked, a cutscene, the support
/// menu busy), where the game shows none.
fn fallback_prompt(info: &HudInfo, game_hud: bool) -> Option<String> {
    if game_hud {
        return None;
    }
    if let Some(prompt) = &info.prompt {
        return Some(prompt.clone());
    }
    info.can_enter
        .as_ref()
        .filter(|_| info.driving.is_none())
        .map(|name| format!("get in the {}", name.trim_start_matches("global_veh_")))
}

/// Our own health bar, weapon line and crosshair, until the game's HUD
/// runs.
fn stand_in<T: Fn(egui::Pos2, Align2, &str, f32, Color32)>(
    painter: &egui::Painter,
    screen: egui::Rect,
    info: &HudInfo,
    text: &T,
) {
    let white = Color32::from_gray(235);
    // Health, bottom left.
    let bar =
        egui::Rect::from_min_size(screen.left_bottom() + vec2(24.0, -44.0), vec2(220.0, 16.0));
    painter.rect_filled(bar.expand(2.0), 3.0, Color32::from_black_alpha(160));
    let frac = (info.hp / 100.0).clamp(0.0, 1.0);
    let colour = if frac < 0.3 {
        Color32::from_rgb(220, 50, 40)
    } else {
        Color32::from_rgb(90, 200, 90)
    };
    painter.rect_filled(
        egui::Rect::from_min_size(bar.min, vec2(bar.width() * frac, bar.height())),
        2.0,
        colour,
    );
    text(
        bar.left_top() + vec2(0.0, -6.0),
        Align2::LEFT_BOTTOM,
        "Health",
        14.0,
        white,
    );

    match &info.driving {
        Some((label, speed, wrecked)) => {
            let name = label.trim_start_matches("global_veh_");
            let line = if *wrecked {
                format!("{name}: wrecked (E to get out)")
            } else {
                format!("{name}  {:.0} km/h", speed.abs() * 3.6)
            };
            text(
                screen.right_bottom() + vec2(-24.0, -28.0),
                Align2::RIGHT_BOTTOM,
                &line,
                18.0,
                white,
            );
            // Its gun's crosshair, where the gun aims.
            if let Some(at) = info
                .crosshair
                .zip(info.view_proj)
                .and_then(|(p, vp)| to_screen(vp, p, screen))
            {
                crosshair(painter, at);
            }
        }
        None => {
            let name = |w: Weapon| match w {
                Weapon::Rifle => "rifle",
                Weapon::Rpg => "RPG",
                Weapon::GrenadeLauncher => "grenade launcher",
            };
            let launcher = |w: Weapon| match (&info.launcher, w) {
                (n, _) if !n.is_empty() => n.clone(),
                (_, Weapon::GrenadeLauncher) => "Grenade launcher".to_owned(),
                _ => "RPG".to_owned(),
            };
            let up = match (info.weapon, info.rounds) {
                (Weapon::Rifle, Some((clip, stored))) => {
                    format!("{} {clip} | {stored}", info.rifle)
                }
                (Weapon::Rifle, None) => info.rifle.clone(),
                (w, Some((clip, stored))) => {
                    format!("{} {clip} | {stored}", launcher(w))
                }
                (w, None) => launcher(w),
            };
            let other = match (info.weapon, info.second) {
                (Weapon::Rifle, Some(_)) if !info.launcher.is_empty() => {
                    format!("   ·   2 {}", info.launcher)
                }
                (Weapon::Rifle, Some(w)) => format!("   ·   2 {}", name(w)),
                (Weapon::Rifle, None) => String::new(),
                _ => "   ·   1 rifle".to_owned(),
            };
            // Holding the designator, it is what is up.
            let (up, other) = match &info.support.designator {
                Some(designator) => (designator.clone(), "   ·   1/2 put it away".to_owned()),
                None => (up, other),
            };
            text(
                screen.right_bottom() + vec2(-24.0, -28.0),
                Align2::RIGHT_BOTTOM,
                &format!(
                    "{up}{other}   ·   G {} ({})",
                    if info.explosive.is_empty() {
                        "grenade"
                    } else {
                        &info.explosive
                    },
                    info.grenades
                ),
                18.0,
                white,
            );
            // Where she aims, a little above the middle.
            if !info.down {
                let at = info
                    .crosshair
                    .zip(info.view_proj)
                    .and_then(|(p, vp)| to_screen(vp, p, screen))
                    .unwrap_or(screen.center());
                crosshair(painter, at);
            }
        }
    }
}

/// The support menu's lines on screen at once, at most.
const MENU_LINES: usize = 7;

/// The lines of a menu of `n` with `selected` chosen that are on screen:
/// [`MENU_LINES`] of them about the chosen one.
fn menu_window(n: usize, selected: usize) -> std::ops::Range<usize> {
    let first = selected
        .saturating_sub(MENU_LINES / 2)
        .min(n.saturating_sub(MENU_LINES));
    first..n.min(first + MENU_LINES)
}

/// The open support menu's list ([`SupportHud::list`]) at the left of the
/// screen: each item's name, over its count, cost and how it is called in;
/// the chosen one bright on a bar, one that would be refused grey.
///
/// Invented: the layout, and that the port draws it. The game's own menu is
/// its scripts' (`"Support Menu"`), which grey such an item too
/// (`docs/fidelity/gaps/support-menu-list.md`).
fn support_list<T: Fn(egui::Pos2, Align2, &str, f32, Color32)>(
    painter: &egui::Painter,
    screen: egui::Rect,
    s: &SupportHud,
    text: &T,
) {
    const ROW: f32 = 42.0;
    let shown = menu_window(s.list.len(), s.selected);
    if shown.is_empty() {
        return;
    }
    let height = ROW * shown.len() as f32;
    let top = screen.left_center() + vec2(24.0, -height / 2.0);
    let panel = egui::Rect::from_min_size(top, vec2(420.0, height));
    painter.rect_filled(panel.expand(6.0), 4.0, Color32::from_black_alpha(150));
    for (row, i) in shown.enumerate() {
        let line = &s.list[i];
        let at = top + vec2(0.0, ROW * row as f32);
        let chosen = i == s.selected;
        if chosen {
            let bar = egui::Rect::from_min_size(at, vec2(panel.width(), ROW));
            painter.rect_filled(bar, 3.0, Color32::from_white_alpha(40));
        }
        let name = match (line.busy.is_some(), chosen) {
            (true, _) => Color32::from_gray(130),
            (false, true) => Color32::WHITE,
            (false, false) => Color32::from_gray(200),
        };
        let details = if line.busy.is_some() {
            Color32::from_gray(130)
        } else {
            Color32::from_rgb(110, 220, 110)
        };
        text(
            at + vec2(8.0, 3.0),
            Align2::LEFT_TOP,
            &line.name,
            16.0,
            name,
        );
        text(
            at + vec2(8.0, 22.0),
            Align2::LEFT_TOP,
            &line.details(),
            13.0,
            details,
        );
    }
}

/// The support box above the health bar (if `boxed`: the game's HUD has
/// its own): the item ready to call (its name, how many, whether free,
/// how it is called in) and the keys for the step the call is at.
fn support<T: Fn(egui::Pos2, Align2, &str, f32, Color32)>(
    screen: egui::Rect,
    s: &SupportHud,
    boxed: bool,
    text: &T,
) {
    let white = Color32::from_gray(235);
    // A bomb on its way: nothing of ours. The bomb's script
    // (`mrxsatelliteguidedbomb`) plays a radio line, flies the jet over
    // and blips the bomb on the radar; no countdown is shown.
    // The game's HUD draws its own PDA.
    if s.pda && boxed {
        pda(screen, s, text);
    }
    // The open menu's list says it all.
    let boxed = boxed && s.list.is_empty();
    let Some((name, method, count, free)) = s.item.as_ref().filter(|_| boxed) else {
        return;
    };
    let at = screen.left_bottom() + vec2(24.0, -78.0);
    let free = if *free { " FREE" } else { "" };
    text(
        at,
        Align2::LEFT_BOTTOM,
        &format!("{count}{free}   ·   {method}"),
        14.0,
        Color32::from_rgb(110, 220, 110),
    );
    text(
        at + vec2(0.0, -18.0),
        Align2::LEFT_BOTTOM,
        name,
        16.0,
        white,
    );
    let keys = if s.menu {
        "E: use support item   ·   T: close"
    } else {
        "T: support menu   ·   P: PDA"
    };
    text(
        at + vec2(0.0, -40.0),
        Align2::LEFT_BOTTOM,
        keys,
        13.0,
        Color32::from_gray(200),
    );
}

/// The PDA, a stand-in until the game's own screens are drawn: what she
/// has in her stockpile, and the key to close it.
fn pda<T: Fn(egui::Pos2, Align2, &str, f32, Color32)>(
    screen: egui::Rect,
    s: &SupportHud,
    text: &T,
) {
    let gold = Color32::from_rgb(255, 200, 0);
    let white = Color32::from_gray(235);
    let at = screen.center() + vec2(-200.0, -110.0);
    text(at, Align2::LEFT_TOP, "PDA", 24.0, gold);
    text(
        at + vec2(0.0, 44.0),
        Align2::LEFT_TOP,
        "Stockpile",
        17.0,
        gold,
    );
    let stock = match &s.item {
        Some((name, method, count, free)) => {
            let free = if *free { "  FREE" } else { "" };
            format!("{name}   x{count}{free}   ·   {method}")
        }
        None => "Nothing to call in".to_owned(),
    };
    text(at + vec2(0.0, 70.0), Align2::LEFT_TOP, &stock, 16.0, white);
    text(
        at + vec2(0.0, 200.0),
        Align2::LEFT_TOP,
        "P: close the PDA",
        14.0,
        Color32::from_gray(200),
    );
}

/// Ruler ticks every this many metres, longer every fifth; the rulers are
/// this wide (points).
const TICK: f32 = 10.0;
const RULER: f32 = 20.0;

/// The satellite's view, as round 93's videos show it (its grey and
/// grain are the post pass's): rulers along the top (x) and the left (z,
/// north up) marking where the view's middle is, a crosshair, the operation's time and cost, the
/// objective, the keys, and once the target is confirmed the timing
/// wheel. `view` is the view's middle on the ground, seconds since it
/// opened and the cost ($K).
fn satellite<T: Fn(egui::Pos2, Align2, &str, f32, Color32)>(
    painter: &egui::Painter,
    screen: egui::Rect,
    info: &HudInfo,
    (middle, open, cost): (Vec3, f32, f32),
    text: &T,
) {
    let white = Color32::from_gray(235);
    let ink = Color32::from_white_alpha(200);
    // Its grey and grain are the post pass's (`game::satellite_look`).

    // The rulers, and on each the view's middle.
    // Short, as round 95 saw them in the videos: a third of the width
    // along the top, 40% of the height a sixth of the way in from the
    // left, their ticks unnumbered.
    let top = Rect::from_center_size(
        pos2(screen.center().x, screen.top() + screen.height() * 0.06),
        vec2(screen.width() / 3.0, RULER),
    );
    let left = Rect::from_center_size(
        pos2(screen.left() + screen.width() * 0.17, screen.center().y),
        vec2(RULER, screen.height() * 0.4),
    );
    for r in [top, left] {
        painter.rect_filled(r, 0.0, Color32::from_black_alpha(150));
    }
    let centre = screen.center();
    if let Some(vp) = info.view_proj {
        let first = |v: f32| (v / TICK).round() as i32;
        for k in first(middle.x) - 60..=first(middle.x) + 60 {
            let x = k as f32 * TICK;
            let Some(p) = project(vp, Vec3::new(x, middle.y, middle.z), screen) else {
                continue;
            };
            if !(top.left()..=top.right()).contains(&p.x) {
                continue;
            }
            let long = if k % 5 == 0 { 12.0 } else { 6.0 };
            painter.line_segment(
                [pos2(p.x, top.bottom() - long), pos2(p.x, top.bottom())],
                Stroke::new(1.0, ink),
            );
        }
        for k in first(middle.z) - 60..=first(middle.z) + 60 {
            let z = k as f32 * TICK;
            let Some(p) = project(vp, Vec3::new(middle.x, middle.y, z), screen) else {
                continue;
            };
            if !(left.top()..=left.bottom()).contains(&p.y) {
                continue;
            }
            let long = if k % 5 == 0 { 12.0 } else { 6.0 };
            painter.line_segment(
                [pos2(left.right() - long, p.y), pos2(left.right(), p.y)],
                Stroke::new(1.0, ink),
            );
        }
    }
    // Triangles on the rulers point at the middle, its coordinates beside
    // them.
    let tri = |a: egui::Pos2, b: egui::Pos2, c: egui::Pos2, colour: Color32| {
        painter.add(Shape::convex_polygon(vec![a, b, c], colour, Stroke::NONE));
    };
    let x = centre.x;
    tri(
        pos2(x, top.bottom() + 1.0),
        pos2(x - 7.0, top.bottom() + 12.0),
        pos2(x + 7.0, top.bottom() + 12.0),
        white,
    );
    text(
        pos2(x, top.bottom() + 14.0),
        Align2::CENTER_TOP,
        &format!("{:.2}", middle.x),
        14.0,
        white,
    );
    let y = centre.y;
    tri(
        pos2(left.right() + 1.0, y),
        pos2(left.right() + 12.0, y - 7.0),
        pos2(left.right() + 12.0, y + 7.0),
        white,
    );
    text(
        pos2(left.right() + 15.0, y),
        Align2::LEFT_CENTER,
        &format!("{:.2}", middle.z),
        14.0,
        white,
    );
    // North, up, just above the left ruler.
    let north = pos2(left.center().x, left.top() - 30.0);
    text(north, Align2::CENTER_TOP, "N", 13.0, white);
    tri(
        north + vec2(0.0, 15.0),
        north + vec2(-5.0, 24.0),
        north + vec2(5.0, 24.0),
        white,
    );

    // The crosshair: a small plus, open in the middle.
    let stroke = Stroke::new(2.0, Color32::from_white_alpha(230));
    for d in [
        vec2(1.0, 0.0),
        vec2(-1.0, 0.0),
        vec2(0.0, 1.0),
        vec2(0.0, -1.0),
    ] {
        painter.line_segment([centre + d * 5.0, centre + d * 16.0], stroke);
    }

    // The operation's time (minutes, seconds and hundredths, as the
    // videos count it) and cost, in boxes below and right of the middle.
    let hundredths = (open.max(0.0) * 100.0) as u32;
    let readouts = [
        (
            "OPERATION TIME",
            format!(
                "{:02}:{:02}:{:02}",
                hundredths / 6000,
                hundredths / 100 % 60,
                hundredths % 100
            ),
        ),
        ("OPERATION COST", format!("${cost:.1} K")),
    ];
    for (i, (label, value)) in readouts.iter().enumerate() {
        let r = Rect::from_min_size(
            pos2(
                screen.left() + screen.width() * 0.6,
                screen.top() + screen.height() * (0.7 + i as f32 * 0.12),
            ),
            vec2(screen.width() * 0.15, 34.0),
        );
        painter.rect_filled(r, 2.0, Color32::from_black_alpha(150));
        painter.rect_stroke(
            r,
            2.0,
            Stroke::new(1.0, Color32::from_white_alpha(150)),
            StrokeKind::Inside,
        );
        text(
            r.left_top() + vec2(0.0, -3.0),
            Align2::LEFT_BOTTOM,
            label,
            11.0,
            ink,
        );
        text(r.center(), Align2::CENTER_CENTER, value, 18.0, white);
    }

    // The objective, bottom left; the keys, right of the middle.
    satellite_objective(painter, screen, info, text);
    let keys: &[&str] = if info.support.wheel.is_some() {
        &["T: back"]
    } else {
        &[
            "WASD or the mouse: move view",
            "Fire or E: confirm target",
            "T: back",
        ]
    };
    for (i, k) in keys.iter().enumerate() {
        text(
            pos2(screen.right() - 24.0, centre.y - 20.0 + i as f32 * 20.0),
            Align2::RIGHT_CENTER,
            k,
            14.0,
            white,
        );
    }

    if let Some(w) = &info.support.wheel {
        wheel(
            painter,
            centre,
            screen.height().min(screen.width()) * 0.13,
            w,
        );
        text(
            centre + vec2(0.0, screen.height() * 0.2),
            Align2::CENTER_TOP,
            "Fire as the marker passes through each grey wedge",
            17.0,
            white,
        );
    }
}

/// The mission's objective at the bottom left of the satellite's view,
/// in gold after a triangle pointing down, as the videos show it.
fn satellite_objective<T: Fn(egui::Pos2, Align2, &str, f32, Color32)>(
    painter: &egui::Painter,
    screen: egui::Rect,
    info: &HudInfo,
    text: &T,
) {
    let Some(objective) = info.mission.as_ref().and_then(|m| m.objectives.first()) else {
        return;
    };
    let gold = Color32::from_rgb(255, 200, 0);
    // The triangle drawn: not every font has the glyph.
    let at = screen.left_bottom() + vec2(24.0, -32.0);
    painter.add(Shape::convex_polygon(
        vec![at, at + vec2(12.0, 0.0), at + vec2(6.0, 9.0)],
        gold,
        Stroke::NONE,
    ));
    text(
        screen.left_bottom() + vec2(42.0, -24.0),
        Align2::LEFT_BOTTOM,
        objective,
        17.0,
        gold,
    );
}

/// The timing wheel centred on `c`, `r` across at its full size: a
/// translucent disc with rings and spokes, its grey wedges (green once
/// pressed in), the marker on the rim, and a check or a cross for the last
/// press.
fn wheel(painter: &egui::Painter, c: egui::Pos2, r: f32, w: &WheelHud) {
    // Clockwise from the top, on the screen (y down).
    let dir = |a: f32| vec2(a.sin(), -a.cos());
    let r = r * w.size.clamp(0.0, 1.0);
    if r < 1.0 {
        return;
    }
    let ring = Stroke::new(1.5, Color32::from_white_alpha(150));
    let lit = w.mark == Some(true);
    painter.circle_filled(
        c,
        r,
        if lit {
            Color32::from_rgba_unmultiplied(90, 210, 90, 70)
        } else {
            Color32::from_white_alpha(40)
        },
    );
    for f in [1.0, 0.68, 0.36] {
        painter.circle_stroke(c, r * f, ring);
    }
    for k in 0..12 {
        let d = dir(k as f32 * TAU / 12.0);
        painter.line_segment(
            [c + d * r * 0.36, c + d * r],
            Stroke::new(1.0, Color32::from_white_alpha(90)),
        );
    }
    for (mid, hit) in w.sectors {
        let mut points = vec![c];
        points
            .extend((0..=12).map(|k| c + dir(mid - w.wedge + 2.0 * w.wedge * k as f32 / 12.0) * r));
        let fill = if hit {
            Color32::from_rgba_unmultiplied(60, 150, 60, 170)
        } else {
            Color32::from_rgba_unmultiplied(60, 60, 60, 190)
        };
        painter.add(Shape::convex_polygon(points, fill, Stroke::NONE));
    }
    let m = c + dir(w.angle) * r;
    painter.circle_filled(m, 12.0, Color32::from_rgb(70, 190, 70));
    painter.circle_stroke(m, 12.0, Stroke::new(2.0, Color32::WHITE));
    match w.mark {
        Some(true) => {
            let s = r * 0.3;
            let green = Stroke::new(7.0, Color32::from_rgb(70, 200, 70));
            painter.line_segment([c + vec2(-0.9, 0.0) * s, c + vec2(-0.3, 0.6) * s], green);
            painter.line_segment([c + vec2(-0.3, 0.6) * s, c + vec2(0.9, -0.7) * s], green);
        }
        Some(false) => {
            let s = r * 0.25;
            let red = Stroke::new(7.0, Color32::from_rgb(220, 50, 40));
            painter.line_segment([c + vec2(-s, -s), c + vec2(s, s)], red);
            painter.line_segment([c + vec2(-s, s), c + vec2(s, -s)], red);
        }
        None => {}
    }
}

/// The mission's objectives (top left), its newest message (top centre),
/// tutorial line (left) and markers over its targets, if `message` (no
/// game HUD to show them). The contract's end shows if `message`, or if
/// `dropped` (the game HUD's fanfare call failed).
fn mission<T: Fn(egui::Pos2, Align2, &str, f32, Color32)>(
    painter: &egui::Painter,
    screen: egui::Rect,
    view_proj: Option<Mat4>,
    m: &MissionView,
    message: bool,
    dropped: bool,
    text: &T,
) {
    let white = Color32::from_gray(235);
    let gold = Color32::from_rgb(255, 200, 0);
    let mut at = screen.left_top() + vec2(20.0, 20.0);
    // Ours, as the rest, until the game's HUD runs (which has no such
    // list on screen).
    if let Some(status) = m.status.as_ref().filter(|_| message) {
        text(at, Align2::LEFT_TOP, status, 15.0, white);
        at.y += 22.0;
    }
    if !m.objectives.is_empty() && message {
        text(at, Align2::LEFT_TOP, "Objectives", 16.0, gold);
        at.y += 22.0;
        for o in &m.objectives {
            text(at, Align2::LEFT_TOP, &format!("•  {o}"), 15.0, white);
            at.y += 20.0;
        }
    }
    // The game's HUD has its own tutorial box.
    if let Some(line) = m.tutorial.as_ref().filter(|_| message) {
        tutorial(painter, screen, line);
    }
    // The game's HUD has its own fanfare (`Hud.Fanfare`), unless its call
    // failed there. Ours stays up while the fanfare waits for Enter, as the
    // game's does.
    if (m.contract_complete || m.fanfare_waiting) && (message || dropped) {
        text(
            screen.center() + vec2(0.0, -60.0),
            Align2::CENTER_CENTER,
            if m.fanfare_waiting && m.fanfare_failed {
                "Contract failed"
            } else {
                "Contract complete"
            },
            40.0,
            gold,
        );
        if m.fanfare_waiting {
            text(
                screen.center() + vec2(0.0, -20.0),
                Align2::CENTER_CENTER,
                "Enter to continue",
                18.0,
                white,
            );
        }
    }
    if let Some((done, line)) = m.message.as_ref().filter(|_| message) {
        let head = if *done {
            "Objective complete"
        } else {
            "New objective"
        };
        text(
            screen.center_top() + vec2(0.0, 90.0),
            Align2::CENTER_TOP,
            &format!("{head}: {line}"),
            20.0,
            gold,
        );
    }
    // The game's HUD draws the markers' icons ([`world_markers`]).
    let Some(vp) = view_proj.filter(|_| message) else {
        return;
    };
    for marker in &m.markers {
        let Some(p) = to_screen(vp, marker.at, screen) else {
            continue;
        };
        let [r, g, b, _] = marker.colour;
        let colour = Color32::from_rgb(r, g, b);
        painter.circle_stroke(p, 9.0, Stroke::new(2.5, colour));
        text(
            p + vec2(0.0, -14.0),
            Align2::CENTER_BOTTOM,
            &marker.label(),
            14.0,
            colour,
        );
    }
}

/// The scripts' markers (`Marker.AddBlip`) over the world, under the
/// game's HUD: each its icon (the HUD's texture) tinted its colour, its
/// alpha scaled by its fade from the camera ([`MarkerView::alpha_from`];
/// from the 360 code: the marker renderer measures from its view's camera
/// position). Placed, held on the screen's edge within its edge distance,
/// limited per group, and ringed while it pulses as the 360's blip drawer
/// does ([`crate::blip`]). Its size is taken as the HUD's 640x480 units
/// (inferred: the call's units aren't known).
///
/// [`MarkerView::alpha_from`]: crate::mission::MarkerView::alpha_from
fn world_markers(
    painter: &egui::Painter,
    screen: egui::Rect,
    view_proj: Mat4,
    (m, her): (&MissionView, Option<Vec3>),
    game: &GameHud,
) {
    let unit = screen.height() / m2_game::gui::VIRTUAL_SIZE.1;
    let eye = camera_position(view_proj);
    let near_her: Vec<(Option<&str>, f32)> = m
        .markers
        .iter()
        .map(|k| {
            let d2 = her.map_or(0.0, |h| h.distance_squared(k.at));
            (k.group.as_deref(), d2)
        })
        .collect();
    let drawn = crate::blip::within_limit(&near_her, crate::blip::DEFAULT_LIMIT);
    // For the game check: the first time the group limit hides any.
    static HIDDEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let hidden = drawn.iter().filter(|d| !**d).count();
    if hidden > 0 && !HIDDEN.swap(true, std::sync::atomic::Ordering::Relaxed) {
        eprintln!(
            "hud: the group limit hides {hidden} of {} blips",
            drawn.len()
        );
    }
    let (grow, ring_alpha) = crate::blip::pulse(painter.ctx().input(|i| i.time));
    for (marker, drawn) in m.markers.iter().zip(drawn) {
        if !drawn {
            continue;
        }
        let fade = eye.map_or(1.0, |e| marker.alpha_from(e));
        let clip = view_proj * marker.at.extend(1.0);
        if clip.w <= 0.01 {
            continue;
        }
        let ndc = clip.truncate() / clip.w;
        let ground2 = eye.map_or(f32::INFINITY, |e| {
            let d = marker.at - e;
            d.x * d.x + d.z * d.z
        });
        let half = marker.size * 0.5 * unit;
        let Some(place) = crate::blip::place(
            ndc,
            ground2,
            marker.edge,
            half,
            (screen.width(), screen.height()),
        ) else {
            continue;
        };
        // For the game check: the first blip seen within its edge
        // distance, where it is held.
        static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if marker.edge > 0.0
            && ground2 <= marker.edge * marker.edge
            && !HELD.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            eprintln!(
                "hud: blip {} within its edge distance ({:.0} of {:.0} m): ndc y {:.2}, drawn at y {:.0} of {:.0}, arrow {}",
                marker.icon,
                ground2.sqrt(),
                marker.edge,
                ndc.y,
                place.y,
                screen.height(),
                place.arrow
            );
        }
        let centre = screen.left_top() + vec2(place.x, place.y);
        if let Some([r, g, b]) = marker.pulse {
            let a = (ring_alpha * 255.0).round() as u8;
            let rect = Rect::from_center_size(centre, vec2(half, half) * 2.0 * grow);
            game.paint_texture(
                painter,
                &marker.icon,
                rect,
                Color32::from_rgba_unmultiplied(r, g, b, a),
            );
        }
        if fade <= 0.0 {
            continue;
        }
        let rect = Rect::from_center_size(centre, vec2(half, half) * 2.0);
        let [r, g, b, a] = marker.colour;
        let a = (f32::from(a) * fade).round() as u8;
        let colour = Color32::from_rgba_unmultiplied(r, g, b, a);
        game.paint_texture(painter, &marker.icon, rect, colour);
    }
}

/// Where the simple-icon renderer draws a marker and how opaque, seen from
/// `eye`; `None` if it doesn't: past its reach, or its point off the
/// screen. Nothing standing in front of it is asked for. From the 360
/// code: neither the queue (0x82378890) nor, in what is mapped of it, the
/// renderer (0x82375590) has a wall test. Whether the renderer's draw state
/// tests depth is not known
/// (`docs/fidelity/gaps/hud-text-areas-and-pickup-icons.md`).
fn icon_shown(
    marker: &PickupMarker,
    eye: Vec3,
    reach: f32,
    view_proj: Mat4,
    screen: egui::Rect,
) -> Option<(egui::Pos2, f32)> {
    let fade = marker.alpha_from(eye, reach);
    if fade <= 0.0 {
        return None;
    }
    let at = project(view_proj, marker.at, screen).filter(|at| screen.contains(*at))?;
    Some((at, fade))
}

/// The engine's markers over pickups ([`crate::pickup_marker`]): for each
/// within reach of the camera (play's: `style`'s first view), the backing
/// and over it the pickup's icon, white at its fade, sized as on the 360's
/// 720 lines and scaled to the window's. One whose point is off
/// the screen isn't drawn (from the 360 code: the renderer skips a point
/// outside -1..1).
fn pickup_markers(
    painter: &egui::Painter,
    screen: egui::Rect,
    view_proj: Mat4,
    (pickups, view): (&[PickupMarker], usize),
    style: m2_game::hud::PickupMarkers,
    game: &GameHud,
) {
    let Some(eye) = camera_position(view_proj) else {
        return;
    };
    // The 360's picture is 720 lines high.
    let unit = screen.height() / 720.0;
    let backing = m2_assets::name_hash(crate::pickup_marker::BACKGROUND);
    for p in pickups {
        let Some((at, fade)) = icon_shown(p, eye, style.reach[view], view_proj, screen) else {
            continue;
        };
        let (under, over) = crate::pickup_marker::squares(at, style.size[view], unit);
        let colour = Color32::from_white_alpha((fade * 255.0).round() as u8);
        game.paint_texture_hash(painter, backing, under, colour);
        game.paint_texture_hash(painter, p.icon, over, colour);
    }
}

/// The engine's markers over vehicles' entrances
/// ([`crate::entrance_marker`]): each within its reach of the camera, its
/// seat's icon white at the pickups' fade, sized as on the 360's 720
/// lines and scaled to the window's; one off the screen isn't drawn.
fn entrance_markers(
    painter: &egui::Painter,
    screen: egui::Rect,
    view_proj: Mat4,
    (markers, binoculars): (&[crate::entrance_marker::EntranceMarker], bool),
    game: &GameHud,
) {
    use crate::entrance_marker::{reach, square, texture};
    let Some(eye) = camera_position(view_proj) else {
        return;
    };
    let unit = screen.height() / 720.0;
    for m in markers {
        let icon = PickupMarker {
            at: m.at,
            icon: 0,
            flat: false,
        };
        let Some((at, fade)) = icon_shown(&icon, eye, reach(binoculars), view_proj, screen) else {
            continue;
        };
        let colour = Color32::from_white_alpha((fade * 255.0).round() as u8);
        game.paint_texture_hash(
            painter,
            m2_assets::name_hash(texture(m.role)),
            square(at, unit),
            colour,
        );
    }
}

/// A tutorial line the scripts put up, in a box on the left, wrapped.
fn tutorial(painter: &egui::Painter, screen: egui::Rect, line: &str) {
    let width = (screen.width() * 0.3).clamp(220.0, 380.0);
    let galley = painter.layout(
        line.to_owned(),
        FontId::proportional(15.0),
        Color32::from_gray(240),
        width,
    );
    let at = screen.left_top() + vec2(20.0, screen.height() * 0.36);
    let back = Rect::from_min_size(at, galley.size()).expand(10.0);
    painter.rect_filled(back, 4.0, Color32::from_black_alpha(160));
    painter.rect_filled(
        Rect::from_min_size(back.min, vec2(4.0, back.height())),
        0.0,
        Color32::from_rgb(255, 200, 0),
    );
    painter.galley(at, galley, Color32::from_gray(240));
}

/// A crosshair centred on `c`.
fn crosshair(painter: &egui::Painter, c: egui::Pos2) {
    let stroke = Stroke::new(2.0, Color32::from_white_alpha(220));
    for (a, b) in [
        (vec2(-12.0, 0.0), vec2(-4.0, 0.0)),
        (vec2(4.0, 0.0), vec2(12.0, 0.0)),
        (vec2(0.0, -12.0), vec2(0.0, -4.0)),
        (vec2(0.0, 4.0), vec2(0.0, 12.0)),
    ] {
        painter.line_segment([c + a, c + b], stroke);
    }
}

/// The camera's position, from its view-projection: the one point it maps
/// to clip-space w = 0 with x = y = 0 (none for an orthographic one).
fn camera_position(view_proj: Mat4) -> Option<Vec3> {
    let eye = view_proj.inverse() * m2_math::glam::Vec4::Z;
    (eye.w.abs() > f32::EPSILON).then(|| eye.truncate() / eye.w)
}

/// Where a world point lands on the screen, if in front of the camera.
fn to_screen(view_proj: Mat4, world: Vec3, screen: egui::Rect) -> Option<egui::Pos2> {
    let clip = view_proj * world.extend(1.0);
    if clip.w <= 0.01 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    // Off to the side: pinned to the screen's edge.
    let x = ndc.x.clamp(-0.95, 0.95);
    let y = ndc.y.clamp(-0.9, 0.9);
    Some(pos2(
        screen.left() + (x + 1.0) * 0.5 * screen.width(),
        screen.top() + (1.0 - y) * 0.5 * screen.height(),
    ))
}

/// Where a world point lands on the screen, on it or off, if in front of
/// the camera.
fn project(view_proj: Mat4, world: Vec3, screen: egui::Rect) -> Option<egui::Pos2> {
    let clip = view_proj * world.extend(1.0);
    if clip.w <= 0.01 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    Some(pos2(
        screen.left() + (ndc.x + 1.0) * 0.5 * screen.width(),
        screen.top() + (1.0 - ndc.y) * 0.5 * screen.height(),
    ))
}

/// The test cheat menu ([`crate::cheats`]): a page each for weapons,
/// vehicles and support (the game's own lists, with a filter) and one for
/// her helpers.
fn cheat_window(
    ctx: &egui::Context,
    cheats: &crate::cheats::CheatScreen,
) -> Option<crate::cheats::CheatAction> {
    use crate::cheats::{CheatAction as A, Tab, shown};
    let mut action = None;
    // Plain black goes under everything egui draws (it would hide the
    // window drawn on the same layer order).
    let (order, dim) = if cheats.plain {
        (egui::Order::Background, Color32::BLACK)
    } else {
        (egui::Order::Middle, Color32::from_black_alpha(120))
    };
    ctx.layer_painter(egui::LayerId::new(order, egui::Id::new("dim")))
        .rect_filled(ctx.content_rect(), 0.0, dim);
    egui::Window::new("Cheats (test)")
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.set_min_width(560.0);
            ui.horizontal(|ui| {
                for tab in Tab::ALL {
                    if ui.selectable_label(cheats.tab == tab, tab.name()).clicked()
                        && cheats.tab != tab
                    {
                        action = Some(A::Tab(tab));
                    }
                }
            });
            ui.separator();
            if cheats.tab != Tab::Player {
                ui.horizontal(|ui| {
                    ui.label("Filter");
                    let mut filter = cheats.filter.clone();
                    if ui.text_edit_singleline(&mut filter).changed() {
                        action = Some(A::Filter(filter));
                    }
                });
            }
            if let Some(said) = &cheats.said {
                ui.label(said);
            }
            let f = cheats.filter.as_str();
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .show(ui, |ui| match cheats.tab {
                    Tab::Weapons => {
                        if cheats.weapons.is_empty() {
                            ui.label("No weapon templates (the island's data isn't loaded).");
                        }
                        egui::Grid::new("cheat weapons")
                            .striped(true)
                            .num_columns(2)
                            .show(ui, |ui| {
                                for name in cheats.weapons.iter().filter(|n| shown(n, f)) {
                                    ui.label(name);
                                    if ui.button("Give").clicked() {
                                        action = Some(A::Weapon(name.clone()));
                                    }
                                    ui.end_row();
                                }
                            });
                    }
                    Tab::Vehicles => {
                        if cheats.vehicles.is_empty() {
                            ui.label("No vehicle templates (the island's data isn't loaded).");
                        }
                        egui::Grid::new("cheat vehicles")
                            .striped(true)
                            .num_columns(3)
                            .show(ui, |ui| {
                                for v in cheats
                                    .vehicles
                                    .iter()
                                    .filter(|v| shown(&v.name, f) || shown(v.kind, f))
                                {
                                    ui.label(&v.name);
                                    ui.label(v.kind);
                                    if ui.button("Spawn").clicked() {
                                        action = Some(A::Vehicle(v.name.clone()));
                                    }
                                    ui.end_row();
                                }
                            });
                    }
                    Tab::Support => {
                        if cheats.support.is_empty() {
                            ui.label("No support catalogue until the mission scripts run.");
                        }
                        egui::Grid::new("cheat support")
                            .striped(true)
                            .num_columns(4)
                            .show(ui, |ui| {
                                for s in cheats.support.iter().filter(|s| {
                                    shown(&s.name, f) || shown(&s.key, f) || shown(&s.kind, f)
                                }) {
                                    ui.label(&s.name).on_hover_text(&s.key);
                                    ui.label(&s.kind);
                                    if ui.button("Stock").clicked() {
                                        action = Some(A::StockSupport(s.key.clone()));
                                    }
                                    if ui.button("Call in").clicked() {
                                        action = Some(A::CallSupport(s.key.clone()));
                                    }
                                    ui.end_row();
                                }
                            });
                    }
                    Tab::Player => {
                        let mut god = cheats.toggles.god;
                        if ui
                            .checkbox(&mut god, "God mode (health kept whole)")
                            .changed()
                        {
                            action = Some(A::God(god));
                        }
                        let mut ammo = cheats.toggles.ammo;
                        if ui
                            .checkbox(&mut ammo, "Infinite ammo (clips, reserves, explosives)")
                            .changed()
                        {
                            action = Some(A::Ammo(ammo));
                        }
                        if ui.button("Heal").clicked() {
                            action = Some(A::Heal);
                        }
                        let money = format!(
                            "Give ${} and {:.0} fuel",
                            thousands(crate::cheats::CASH),
                            crate::cheats::FUEL
                        );
                        if ui.button(money).clicked() {
                            action = Some(A::Money);
                        }
                        let ahead = format!("Teleport {:.0} m ahead", crate::cheats::AHEAD);
                        if ui.button(ahead).clicked() {
                            action = Some(A::TeleportAhead);
                        }
                        if ui.button("Teleport to the nearest objective").clicked() {
                            action = Some(A::TeleportObjective);
                        }
                        if ui.button("Right her vehicle").clicked() {
                            action = Some(A::RightVehicle);
                        }
                        if ui.button("The game's own cheat menu").clicked() {
                            action = Some(A::GameMenu);
                        }
                    }
                });
            ui.separator();
            if ui.button("Close").clicked() {
                action = Some(A::Close);
            }
        });
    action
}

/// A sum of money with its thousands apart: `1,250,000`.
fn thousands(n: f64) -> String {
    let digits = format!("{:.0}", n.abs());
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0.0 { format!("-{out}") } else { out }
}

/// The pause menu, with `playing` (the hero she is) marked under "Play
/// as". `dev`: the save and load buttons name their keys (which work only
/// then); `load`: a saved game can be loaded. `own`: the game's own pause
/// menu is up (the HUD's movie), and this is only the alpha's settings
/// beside it, folded in a corner (its dim and its Resume are the game's).
fn pause_menu(
    ctx: &egui::Context,
    config: &mut Config,
    playing: crate::hero::Hero,
    dev: bool,
    load: bool,
    own: bool,
) -> Option<MenuAction> {
    let mut action = None;
    if !own {
        // Dim the game behind the menu.
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("dim"),
        ))
        .rect_filled(ctx.content_rect(), 0.0, Color32::from_black_alpha(120));
    }
    let window = if own {
        egui::Window::new("Beta settings")
            .anchor(Align2::RIGHT_TOP, vec2(-16.0, 16.0))
            .collapsible(true)
            .default_open(false)
    } else {
        egui::Window::new("Paused")
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .collapsible(false)
    };
    window.resizable(false).show(ctx, |ui| {
        ui.set_min_width(300.0);
        ui.spacing_mut().item_spacing.y = 8.0;
        if !own && ui.button("Resume").clicked() {
            action = Some(MenuAction::Resume);
        }
        ui.horizontal(|ui| {
            let (save, load_label) = if dev {
                ("Save game (F5)", "Load game (F9)")
            } else {
                ("Save game", "Load game")
            };
            if ui.button(save).clicked() {
                action = Some(MenuAction::SaveGame);
            }
            if load && ui.button(load_label).clicked() {
                action = Some(MenuAction::LoadGame);
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Play as");
            for hero in crate::hero::Hero::ALL {
                if ui.selectable_label(playing == hero, hero.name()).clicked() && playing != hero {
                    config.hero = hero;
                    action = Some(MenuAction::Hero(hero));
                }
            }
        });
        ui.separator();
        ui.heading("Settings");
        ui.add(egui::Slider::new(&mut config.camera.fov, 40.0..=100.0).text("Field of view"));
        ui.add(
            egui::Slider::new(&mut config.camera.mouse_sensitivity, 0.0005..=0.01)
                .logarithmic(true)
                .text("Mouse sensitivity"),
        );
        ui.checkbox(&mut config.camera.invert_y, "Invert mouse Y");
        ui.checkbox(&mut config.window.vsync, "Vertical sync");
        ui.horizontal(|ui| {
            ui.label("Display");
            let now = config.window.mode;
            for mode in crate::config::DisplayMode::ALL {
                if ui.selectable_label(now == mode, mode.text()).clicked() && now != mode {
                    action = Some(MenuAction::Display(mode));
                }
            }
        });
        if ui.button("Save settings").clicked() {
            action = Some(MenuAction::SaveSettings);
        }
        // The test cheat menu (and through it the game's own developer
        // menu, with the mission skip) for a phone, which has neither F7
        // nor a keyboard to type its code on (invented).
        if cfg!(target_os = "android") && ui.button("Cheats (test)").clicked() {
            action = Some(MenuAction::Cheats);
        }
        ui.separator();
        ui.collapsing("Controls", |ui| {
            for line in include_str!("usage.txt")
                .lines()
                .skip_while(|l| !l.starts_with("On foot"))
            {
                ui.label(line);
            }
        });
        ui.separator();
        if ui.button("Quit to desktop").clicked() {
            action = Some(MenuAction::Quit);
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the pause menu never opened, the HUD is still told what the
    /// settings file says, and what a menu has kept since.
    #[test]
    fn the_huds_options_are_the_settings_with_the_menu_down() {
        let mut hud = Hud::new();
        let mut config = Config::default();
        assert!(!config.options.subtitles, "a new English profile's");
        for on in [true, false, true] {
            config.options.subtitles = on;
            hud.keep_options(&config);
            assert_eq!(hud.pause_settings.subtitles, on);
        }
    }

    #[test]
    fn markers_in_front_land_on_screen() {
        let screen = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        let vp = Mat4::perspective_rh(1.0, 800.0 / 600.0, 0.1, 100.0);
        let p = to_screen(vp, Vec3::new(0.0, 0.0, -10.0), screen).unwrap();
        assert!((p.x - 400.0).abs() < 0.5 && (p.y - 300.0).abs() < 0.5);
        assert!(to_screen(vp, Vec3::new(0.0, 0.0, 10.0), screen).is_none());
    }

    #[test]
    fn markers_fade_from_the_camera_not_from_her() {
        // A chase camera 6 m behind and 3 m over her: the marker's fade is
        // measured from the camera (from the 360 code), not from her.
        let eye = Vec3::new(10.0, 5.0, 26.0);
        let view = Mat4::look_at_rh(eye, Vec3::new(10.0, 2.0, 20.0), Vec3::Y);
        let vp = Mat4::perspective_rh(1.0, 800.0 / 600.0, 0.1, 1000.0) * view;
        let found = camera_position(vp).unwrap();
        assert!(found.distance(eye) < 1e-3, "{found}");
        let marker = crate::mission::MarkerView {
            at: Vec3::new(10.0, 2.0, 15.0),
            lift: 0.0,
            icon: "HUD_objective_destroy".into(),
            colour: [255, 0, 0, 255],
            near: 5.0,
            far: 175.0,
            flat: false,
            size: 32.0,
            edge: -1.0,
            group: None,
            pulse: None,
        };
        // 5 m from her: opaque from her, but the camera is ~11.4 m off.
        let her = Vec3::new(10.0, 2.0, 20.0);
        assert_eq!(marker.alpha_from(her), 1.0);
        assert!(marker.alpha_from(found) < 1.0);
        assert!(camera_position(Mat4::orthographic_rh(-1.0, 1.0, -1.0, 1.0, 0.1, 10.0)).is_none());
    }

    /// Issue 1548: a pickup's icon shows by its distance and its place on
    /// the screen alone, by what is mapped of the 360's queue and renderer.
    #[test]
    fn a_pickups_icon_shows_by_its_reach_and_its_place_on_the_screen() {
        let screen = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 720.0));
        let vp = Mat4::perspective_rh(1.0, 1280.0 / 720.0, 0.1, 1000.0);
        let shown = |at: Vec3, reach: f32| {
            let marker = PickupMarker {
                at,
                icon: 1,
                flat: false,
            };
            icon_shown(&marker, Vec3::ZERO, reach, vp, screen)
        };
        let ahead = |d: f32| Vec3::new(0.0, 0.0, -d);
        let (at, fade) = shown(ahead(10.0), 20.0).expect("in reach, in view");
        assert!(at.distance(pos2(640.0, 360.0)) < 0.1, "{at}");
        assert_eq!(fade, 1.0);
        let (_, fade) = shown(ahead(19.0), 20.0).expect("fading");
        assert!(fade > 0.0 && fade < 1.0, "{fade}");
        assert_eq!(shown(ahead(20.0), 20.0), None, "at its reach");
        assert!(shown(ahead(20.0), 100.0).is_some(), "the binoculars'");
        // Off the side of the screen, and behind the camera.
        assert_eq!(shown(Vec3::new(12.0, 0.0, -5.0), 20.0), None);
        assert_eq!(shown(ahead(-10.0), 20.0), None);
    }

    #[test]
    fn the_reticle_goes_where_she_aims() {
        let vp = Mat4::perspective_rh(1.0, 800.0 / 600.0, 0.1, 100.0);
        let mut info = HudInfo {
            crosshair: Some(Vec3::new(0.0, 0.0, -10.0)),
            view_proj: Some(vp),
            ..HudInfo::default()
        };
        let [x, y] = reticle(&info).unwrap();
        assert!(x.abs() < 1e-5 && y.abs() < 1e-5);
        // Above the camera's line: up the screen.
        info.crosshair = Some(Vec3::new(0.0, 2.0, -10.0));
        assert!(reticle(&info).unwrap()[1] > 0.1);
        info.down = true;
        assert_eq!(reticle(&info), None);
        info.down = false;
        info.crosshair = None;
        assert_eq!(reticle(&info), None);
    }

    #[test]
    fn hud_and_menu_lay_out() {
        let mut hud = Hud::new();
        let mut config = Config::default();
        let info = HudInfo {
            playing: true,
            hp: 40.0,
            driving: Some(("global_veh_hondacrx".into(), 12.0, false)),
            crosshair: Some(Vec3::new(0.0, 1.0, -40.0)),
            mission: Some(MissionView {
                black: 0.0,
                objectives: vec!["VzaCon001 objective 1".into()],
                tutorial: Some("[P] VzaCon001 tutorial 1\nline 2".into()),
                game_tutorial: Some("[pda] VzaCon001 tutorial 1\nline 2".into()),
                markers: vec![crate::mission::MarkerView {
                    at: Vec3::new(0.0, 0.0, -10.0),
                    lift: 0.0,
                    icon: "HUD_objective_deliverable".into(),
                    colour: [255, 200, 0, 255],
                    near: 5.0,
                    far: 175.0,
                    flat: false,
                    size: 32.0,
                    edge: -1.0,
                    group: None,
                    pulse: None,
                }],
                message: Some((false, "VzaCon001 objective 1".into())),
                game_message: None,
                radar_regions: Vec::new(),
                hud_calls: Vec::new(),
                pda_objectives: Vec::new(),
                status: None,
                contract_complete: true,
                ..MissionView::default()
            }),
            view_proj: Some(Mat4::perspective_rh(1.0, 1.333, 0.1, 100.0)),
            ..HudInfo::default()
        };
        let (action, _) = hud.build(headless_input(800, 600, 0.0), &info, &mut config);
        assert_eq!(action, None);
        hud.menu = true;
        let (action, _) = hud.build(headless_input(800, 600, 0.1), &info, &mut config);
        assert_eq!(action, None);
        let (shapes, delta, _) = hud.frame.as_ref().unwrap();
        assert!(!shapes.is_empty());
        // The font atlas arrives on the first frame and is kept until
        // painted.
        assert!(!delta.set.is_empty());
    }

    /// The scripts' red at low health is in the frame laid out, over the
    /// whole screen at its level, and gone with them.
    #[test]
    fn the_scripts_red_covers_the_frame() {
        let mut hud = Hud::new();
        let mut red = |cover| {
            let info = HudInfo {
                playing: true,
                mission: Some(MissionView {
                    cover,
                    ..MissionView::default()
                }),
                ..HudInfo::default()
            };
            let _ = hud.build(headless_input(800, 600, 0.0), &info, &mut Config::default());
            hud.red_over_all()
        };
        assert_eq!(red(None), 0);
        assert_eq!(red(Some([1.0, 0.0, 0.0, 100.0 / 255.0])), 100);
        assert_eq!(red(None), 0);
    }

    /// The same with the game's own HUD running, as in play: over it, with
    /// the PDA up and in the satellite's view.
    #[test]
    fn the_scripts_red_covers_the_games_own_hud() {
        for (pda, satellite) in [(false, false), (true, false), (false, true)] {
            let mut hud = Hud::new();
            hud.game = Some(crate::gamehud::GameHud::test_ready());
            let mut info = HudInfo {
                playing: true,
                mission: Some(MissionView {
                    cover: Some([1.0, 0.0, 0.0, 100.0 / 255.0]),
                    ..MissionView::default()
                }),
                ..HudInfo::default()
            };
            info.support.pda = pda;
            info.support.satellite = satellite.then_some((Vec3::ZERO, 0.0, 0.0));
            let _ = hud.build(headless_input(800, 600, 0.0), &info, &mut Config::default());
            assert!(hud.game.as_ref().is_some_and(GameHud::ready));
            assert_eq!(hud.red_over_all(), 100, "PDA {pda}, satellite {satellite}");
        }
    }

    /// Every piece of text a frame's shapes write.
    fn texts(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> {
        fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for c in shapes {
            walk(&c.shape, &mut out);
        }
        out
    }

    /// Down, with a bomb on its way and the island still loading, without
    /// the game's loading screen: none of the alpha's own lines for them
    /// (the game shows none), while its other text still draws.
    #[test]
    fn no_text_of_ours_when_down_a_bomb_falls_or_the_island_loads() {
        let info = HudInfo {
            playing: true,
            hp: 0.0,
            down: true,
            loading: true,
            can_enter: Some("global_veh_hondacrx".into()),
            ..HudInfo::default()
        };
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(headless_input(800, 600, 30.0), |ui| {
            hud(ui, &info, None, false);
        });
        // The font atlas, not painted here.
        out.textures_delta.clear();
        let all = texts(&out.shapes);
        assert!(
            all.iter().any(|t| t.contains("hondacrx")),
            "the frame's text is read: {all:?}"
        );
        for gone in [
            "Down!",
            "inbound",
            "Loading the island",
            "Arriving",
            "Finding",
        ] {
            assert!(!all.iter().any(|t| t.contains(gone)), "{gone} in {all:?}");
        }
    }

    /// Our use-key line shows only without the game's HUD; with it the
    /// engine's prompt is the HUD's to draw, and none shows when it is held
    /// back (a cutscene, locked input).
    #[test]
    fn our_use_key_line_only_without_the_games_hud() {
        let info = HudInfo {
            playing: true,
            can_enter: Some("global_veh_hondacrx".into()),
            ..HudInfo::default()
        };
        assert_eq!(
            fallback_prompt(&info, false).as_deref(),
            Some("get in the hondacrx")
        );
        assert_eq!(fallback_prompt(&info, true), None);
        let worded = HudInfo {
            prompt: Some("Take Ammo".into()),
            ..info
        };
        assert_eq!(
            fallback_prompt(&worded, false).as_deref(),
            Some("Take Ammo")
        );
        assert_eq!(fallback_prompt(&worded, true), None);
    }

    /// The open menu's list is drawn, more of it with more items, and the
    /// chosen line is always among those on screen.
    #[test]
    fn the_support_menus_list_is_drawn_around_the_chosen_line() {
        for n in 0..20 {
            for chosen in 0..n {
                let shown = menu_window(n, chosen);
                assert!(shown.contains(&chosen) && shown.end <= n);
                assert_eq!(shown.len(), n.min(MENU_LINES));
            }
        }
        let line = |name: &str| crate::support::MenuLine {
            name: name.into(),
            count: Some(2),
            ..Default::default()
        };
        let texts = |names: &[&str]| {
            let ctx = egui::Context::default();
            let said = std::cell::RefCell::new(Vec::new());
            let s = SupportHud {
                menu: true,
                list: names.iter().map(|n| line(n)).collect(),
                ..SupportHud::default()
            };
            let screen = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 720.0));
            let painter = ctx.debug_painter();
            support_list(&painter, screen, &s, &|_, _, t: &str, _, _| {
                said.borrow_mut().push(t.to_owned());
            });
            said.into_inner()
        };
        assert!(texts(&[]).is_empty());
        assert_eq!(
            texts(&["Cluster Bomb", "Listening Post"]),
            [
                "Cluster Bomb",
                "x2   ·   $0",
                "Listening Post",
                "x2   ·   $0"
            ]
        );
    }

    #[test]
    fn the_satellite_view_and_its_wheel_lay_out() {
        let mut hud = Hud::new();
        let mut config = Config::default();
        let middle = Vec3::new(-1472.0, -18.0, 2825.0);
        let view = crate::support::satellite_view(
            m2_math::glam::Vec2::new(middle.x, middle.z),
            middle.y,
            800.0 / 600.0,
        );
        let mut info = HudInfo {
            playing: true,
            hp: 80.0,
            view_proj: Some(view.projection * view.view),
            support: SupportHud {
                item: Some(("Satellite Guided Bomb".into(), "Satellite".into(), 1, true)),
                designator: Some("Satellite Designator".into()),
                satellite: Some((middle, 13.0, 0.0)),
                wheel: Some(WheelHud {
                    angle: 0.2,
                    sectors: [(0.0, true), (std::f32::consts::PI, false)],
                    wedge: crate::support::WEDGE,
                    mark: Some(true),
                    size: 1.0,
                }),
                ..SupportHud::default()
            },
            ..HudInfo::default()
        };
        // The view's middle is in the middle of the screen.
        let screen = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        let p = project(info.view_proj.unwrap(), middle, screen).unwrap();
        assert!((p.x - 400.0).abs() < 0.5 && (p.y - 300.0).abs() < 0.5);
        hud.build(headless_input(800, 600, 0.0), &info, &mut config);
        // Vertices tessellated: egui batches shapes into few meshes.
        let vertices = |hud: &Hud| -> usize {
            hud.frame
                .as_ref()
                .unwrap()
                .0
                .iter()
                .map(|p| match &p.primitive {
                    egui::epaint::Primitive::Mesh(m) => m.vertices.len(),
                    egui::epaint::Primitive::Callback(_) => 0,
                })
                .sum()
        };
        let viewing = vertices(&hud);
        assert!(viewing > 0);
        info.support.satellite = None;
        info.support.wheel = None;
        hud.build(headless_input(800, 600, 0.1), &info, &mut config);
        // The view's rulers and wheel are more shapes than the HUD on foot
        // (its grain is the post pass's).
        assert!(
            vertices(&hud) * 3 < viewing * 2,
            "{} {viewing}",
            vertices(&hud)
        );
    }
}
