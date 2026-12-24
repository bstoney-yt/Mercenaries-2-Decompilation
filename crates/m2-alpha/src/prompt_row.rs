//! The pause menu's Key Names row: an addition of ours to its Game
//! options page, for the player who wants the keys named where the game
//! draws its pictures. Off by default, so prompts show as the game shows
//! them.
//!
//! **Invented** (a deliberate addition, at the player's request): the
//! setting and its row. The row is built from the page's own: the movie
//! (`pause_menu`) has nothing to add one, so the engine copies the page's
//! last row (`game7_mc`, Subtitles) to `game8_mc` and works it as the
//! movie works its rows.
//!
//! **From the movie** (its Game options page, as it runs): three On/Off
//! rows, `game4_mc` (Autosave), `game5_mc` (Tutorials) and `game7_mc`
//! (Subtitles), 30 pixels apart. The page's list is anchored at its
//! bottom: as the page opens (`buttonHolder_mc`'s `_gametrans`), the rows
//! fan up from the Video item (`options3_mc`) and everything above them
//! (`options1_mc`, `options2_mc`, `button1_mc`...) rises by as much. So a
//! fourth row takes the last row's place, and the rows and items above it
//! rise 30 pixels more, in step with the opening. A row is highlighted by
//! its `_over` label and let go by `_out`; its boxes (`text_mc`'s
//! `crosshair_1_mc`, On, and `crosshair_2_mc`, Off) show the setting by
//! `_default` and `_off`, and a change by `_on` and `_off`, with
//! `soundScroll`. Left picks On and Right Off; Enter does nothing. Down
//! from the last row goes to Video, Up from Video to the last row.
//!
//! The movie's own cursor never learns of the row: going down to it, the
//! engine keeps the key and moves the highlight itself, so the movie's
//! cursor stays on Subtitles; going up to it from Video, the movie first
//! moves its cursor to Subtitles and the engine then moves the highlight
//! on. Either way a key leaving the row finds the movie's cursor where
//! the highlight goes next. The change is kept at once (not on the
//! menu's Accept), and the movie's question about unsaved changes doesn't
//! count it (invented: the movie has no place for it).

use std::collections::HashMap;

use m2_assets::flash::ClipId;
use m2_assets::flash::avm1::{Runtime, Value};

/// The row's name in the movie, next to the page's own `game4_mc`...
pub const ROW: &str = "game8_mc";
/// Its label (invented, in the menu's words: "Autosave", "Subtitles").
pub const LABEL: &str = "Key Names";
/// The page's last row, copied for ours.
const LAST: &str = "game7_mc";
/// The item under the rows (Video).
const UNDER: &str = "options3_mc";
/// The list's holder.
const HOLDER: &str = "buttonHolder_mc";
/// A free depth in the holder (its own clips are at -16383 and up to
/// about -15800).
const DEPTH: f64 = 100.0;
/// The rows' spacing, pixels.
const SPACING: f32 = 30.0;

/// Flash key codes.
const DOWN: i32 = 40;
const UP: i32 = 38;
const LEFT: i32 = 37;
const RIGHT: i32 = 39;
const ENTER: i32 = 13;
const ESCAPE: i32 = 27;
const BACKSPACE: i32 = 8;

/// What a key did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Not the row's: the movie takes it.
    Pass,
    /// The row's: the movie doesn't see it.
    Taken,
    /// The row's, and the setting is now this.
    Set(bool),
}

/// The row's state, kept with the pause movie.
#[derive(Debug, Default)]
pub struct PromptRow {
    /// The row has the highlight.
    selected: bool,
    /// The setting the boxes show, once shown.
    shown: Option<bool>,
    /// The clips moved up: by id, the y their timeline gave them and the
    /// y set.
    moved: HashMap<ClipId, (f32, f32)>,
}

impl PromptRow {
    /// Keeps the row on the Game options page while it is up, showing
    /// `on`, and the page's list arranged around it: after each step of
    /// the movie.
    pub fn sync(&mut self, rt: &mut Runtime, on: bool) {
        let root = rt.player.root;
        let holder = rt.player.child(root, HOLDER);
        let last = holder.and_then(|h| rt.player.child(h, LAST));
        let (Some(holder), Some(last)) = (holder, last) else {
            // Off the page: the row goes with it (the holder too, maybe).
            if let Some(h) = holder
                && rt.player.child(h, ROW).is_some()
            {
                rt.call(&format!("{HOLDER}.{ROW}.removeMovieClip"), &[]);
            }
            *self = Self::default();
            return;
        };
        let row = match rt.player.child(holder, ROW) {
            Some(row) => row,
            None => {
                rt.call(
                    &format!("{HOLDER}.{LAST}.duplicateMovieClip"),
                    &[Value::Str(ROW.into()), Value::Number(DEPTH)],
                );
                let Some(row) = rt.player.child(holder, ROW) else {
                    return;
                };
                goto(rt, "", "_off", false);
                set_text(rt, "text_mc.text_txt", LABEL);
                self.selected = false;
                self.shown = None;
                row
            }
        };
        // Where the timeline has each clip now.
        let base = |rt: &Runtime, moved: &HashMap<ClipId, (f32, f32)>, id: ClipId| {
            let y = rt.player.clip(id).map_or(0.0, |c| c.matrix.ty);
            match moved.get(&id) {
                Some(&(b, set)) if (y - set).abs() < 1e-3 => b,
                _ => y,
            }
        };
        let last_y = base(rt, &self.moved, last);
        let under_y = rt
            .player
            .child(holder, UNDER)
            .map_or(last_y + SPACING, |u| base(rt, &self.moved, u));
        // How far the rows have opened, 0 to 1: the last row rises one
        // row above Video as they do.
        let open = ((under_y - last_y) / SPACING).clamp(0.0, 1.0);
        let children: Vec<ClipId> = rt
            .player
            .clip(holder)
            .map(|c| c.children.values().copied().collect())
            .unwrap_or_default();
        let mut moved = HashMap::new();
        for id in children {
            if id == row {
                continue;
            }
            let b = base(rt, &self.moved, id);
            let y = if b <= last_y + 0.5 {
                b - SPACING * open
            } else {
                b
            };
            if let Some(c) = rt.player.clip_mut(id) {
                c.matrix.ty = y;
            }
            if y != b {
                moved.insert(id, (b, y));
            }
        }
        self.moved = moved;
        // The row in the last row's place, as it shows.
        let (matrix, colour, visible) = match rt.player.clip(last) {
            Some(c) => (c.matrix, c.colour, c.visible),
            None => return,
        };
        if let Some(c) = rt.player.clip_mut(row) {
            c.matrix = m2_assets::flash::Matrix {
                ty: last_y,
                ..matrix
            };
            c.colour = colour;
            c.visible = visible;
        }
        if self.shown != Some(on) {
            let animate = self.shown.is_some();
            let (chosen, other) = boxes(on);
            goto(
                rt,
                chosen,
                if animate { "_on" } else { "_default" },
                animate,
            );
            goto(rt, other, "_off", animate);
            self.shown = Some(on);
        }
        // The movie took the highlight back (the pointer moved onto one of
        // its rows).
        if self.selected && (over(rt, holder, LAST) || over(rt, holder, UNDER)) {
            self.selected = false;
            goto(rt, "", "_out", true);
        }
    }

    /// A key going down while the pause movie is up, `on` the setting:
    /// whether the row takes it.
    pub fn key(&mut self, rt: &mut Runtime, code: i32, on: bool) -> Key {
        let root = rt.player.root;
        let Some(holder) = rt.player.child(root, HOLDER) else {
            return Key::Pass;
        };
        if rt.player.child(holder, ROW).is_none() {
            return Key::Pass;
        }
        if !self.selected {
            if code == DOWN && over(rt, holder, LAST) {
                goto_in(rt, LAST, "_out");
                self.select(rt);
                return Key::Taken;
            }
            if code == UP && over(rt, holder, UNDER) {
                // The movie's cursor to the last row first, then on.
                rt.key_down(code);
                goto_in(rt, LAST, "_out");
                self.select(rt);
                return Key::Taken;
            }
            return Key::Pass;
        }
        match code {
            UP => {
                self.selected = false;
                goto(rt, "", "_out", true);
                goto_in(rt, LAST, "_over");
                rt.call("soundScroll", &[]);
                Key::Taken
            }
            // The movie's cursor is on the last row: it goes on from there.
            DOWN | ESCAPE | BACKSPACE => {
                self.selected = false;
                goto(rt, "", "_out", true);
                Key::Pass
            }
            LEFT | RIGHT => {
                let pick = code == LEFT;
                if pick == on {
                    return Key::Taken;
                }
                rt.call("soundScroll", &[]);
                Key::Set(pick)
            }
            ENTER => Key::Taken,
            _ => Key::Pass,
        }
    }

    /// The pointer at `at` (the movie's pixels), `click` a press there:
    /// over the row it takes the highlight, and a press on a box picks it.
    pub fn pointer(&mut self, rt: &mut Runtime, at: [f32; 2], click: bool, on: bool) -> Key {
        let root = rt.player.root;
        let Some(row) = rt
            .player
            .child(root, HOLDER)
            .and_then(|h| rt.player.child(h, ROW))
        else {
            return Key::Pass;
        };
        let top = rt.player.world_matrix(row).apply([0.0, 0.0]);
        let (Some(on_box), Some(off_box)) = (
            find(rt, row, "text_mc.crosshair_1_mc"),
            find(rt, row, "text_mc.crosshair_2_mc"),
        ) else {
            return Key::Pass;
        };
        let on_x = rt.player.world_matrix(on_box).apply([0.0, 0.0])[0];
        let off_x = rt.player.world_matrix(off_box).apply([0.0, 0.0])[0];
        let inside = at[1] >= top[1]
            && at[1] < top[1] + SPACING
            && at[0] >= top[0]
            && at[0] <= off_x + 2.0 * SPACING;
        if !inside {
            return Key::Pass;
        }
        if !self.selected {
            let holder = rt.player.child(root, HOLDER);
            if let Some(h) = holder {
                for name in [LAST, UNDER] {
                    if over(rt, h, name) {
                        goto_in(rt, name, "_out");
                    }
                }
            }
            self.select(rt);
        }
        if !click {
            return Key::Taken;
        }
        let pick = (at[0] - on_x).abs() <= (at[0] - off_x).abs();
        if pick == on {
            return Key::Taken;
        }
        rt.call("soundScroll", &[]);
        Key::Set(pick)
    }

    fn select(&mut self, rt: &mut Runtime) {
        self.selected = true;
        goto(rt, "", "_over", true);
        rt.call("soundScroll", &[]);
    }
}

/// What the Game options page's Subtitles row shows, on or off, while it
/// has the highlight: the only time the player can change it. `None`
/// otherwise, or while its boxes don't show one of the two.
///
/// From the movie, as the row is worked (see the module's notes): a box
/// last sent to `_on` or `_default` is picked, one sent to `_off` isn't.
pub fn subtitles_shown(rt: &Runtime) -> Option<bool> {
    let holder = rt.player.child(rt.player.root, HOLDER)?;
    if !over(rt, holder, LAST) {
        return None;
    }
    let row = rt.player.child(holder, LAST)?;
    let picked = |path: &str| {
        let c = rt.player.clip(find(rt, row, path)?)?;
        let t = c.timeline.as_ref()?;
        let (_, label) = ["_on", "_off", "_default"]
            .into_iter()
            .filter_map(|l| Some((t.frame_of(l)?, l)))
            .filter(|&(from, _)| from <= c.frame)
            .max()?;
        Some(label != "_off")
    };
    let (on_box, off_box) = boxes(true);
    match (picked(on_box)?, picked(off_box)?) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

/// The boxes for a setting: the one picked, then the other.
fn boxes(on: bool) -> (&'static str, &'static str) {
    if on {
        ("text_mc.crosshair_1_mc", "text_mc.crosshair_2_mc")
    } else {
        ("text_mc.crosshair_2_mc", "text_mc.crosshair_1_mc")
    }
}

/// A clip under `from` by its path of names.
fn find(rt: &Runtime, from: ClipId, path: &str) -> Option<ClipId> {
    path.split('.')
        .filter(|p| !p.is_empty())
        .try_fold(from, |at, name| rt.player.child(at, name))
}

/// Sends a clip of the row (`""` the row itself) to a label.
fn goto(rt: &mut Runtime, part: &str, label: &str, play: bool) {
    let path = if part.is_empty() {
        format!("{HOLDER}.{ROW}")
    } else {
        format!("{HOLDER}.{ROW}.{part}")
    };
    let f = if play { "gotoAndPlay" } else { "gotoAndStop" };
    rt.call(&format!("{path}.{f}"), &[Value::Str(label.into())]);
}

/// Sends one of the page's own items to a label, as its movie does.
fn goto_in(rt: &mut Runtime, name: &str, label: &str) {
    rt.call(
        &format!("{HOLDER}.{name}.gotoAndPlay"),
        &[Value::Str(label.into())],
    );
}

fn set_text(rt: &mut Runtime, part: &str, text: &str) {
    let root = rt.player.root;
    let Some(id) = rt
        .player
        .child(root, HOLDER)
        .and_then(|h| rt.player.child(h, ROW))
        .and_then(|row| find(rt, row, part))
    else {
        return;
    };
    let obj = Value::Object(rt.avm.clip_object(id));
    rt.avm
        .set(&mut rt.player, &obj, "text", Value::Str(text.into()));
}

/// Whether one of the page's items is highlighted: at or past its `_over`
/// label and before its `_out`.
fn over(rt: &Runtime, holder: ClipId, name: &str) -> bool {
    let Some(c) = rt
        .player
        .child(holder, name)
        .and_then(|id| rt.player.clip(id))
    else {
        return false;
    };
    let Some(t) = &c.timeline else {
        return false;
    };
    let (Some(from), Some(to)) = (t.frame_of("_over"), t.frame_of("_out")) else {
        return false;
    };
    (from..to).contains(&c.frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up movie laid out as the page's Subtitles row is: the
    /// list's holder, the row, its text clip and two boxes.
    fn page() -> Runtime {
        use m2_assets::flash::player::{Control, Library, Place, Player, Timeline};
        use std::rc::Rc;
        let place = |depth, character, name: &str| {
            Control::Place(Place {
                depth,
                character: Some(character),
                name: Some(name.into()),
                ..Place::default()
            })
        };
        let timeline = |controls: Vec<Control>, frames: usize, labels: &[(&str, usize)]| {
            let mut all = vec![controls];
            all.resize(frames, Vec::new());
            Rc::new(Timeline {
                frames: all,
                labels: labels.iter().map(|&(l, f)| (l.into(), f)).collect(),
            })
        };
        let mut lib = Library::default();
        lib.root = timeline(vec![place(1, 1, HOLDER)], 1, &[]);
        lib.sprites
            .insert(1, timeline(vec![place(1, 2, LAST)], 1, &[]));
        lib.sprites.insert(
            2,
            timeline(
                vec![place(1, 3, "text_mc")],
                4,
                &[("_over", 1), ("_out", 3)],
            ),
        );
        lib.sprites.insert(
            3,
            timeline(
                vec![place(1, 4, "crosshair_1_mc"), place(2, 4, "crosshair_2_mc")],
                1,
                &[],
            ),
        );
        lib.sprites.insert(
            4,
            timeline(Vec::new(), 6, &[("_on", 1), ("_off", 3), ("_default", 5)]),
        );
        Runtime::new(Player::new(Rc::new(lib)))
    }

    /// Subtitles turned on on the page and the menu closed with no Accept:
    /// the movie reports nothing, and play still gets the change.
    #[test]
    fn the_subtitles_row_is_read_and_kept() {
        let mut rt = page();
        let mut native = crate::pause::Native::default();
        let off = crate::pause::Settings {
            subtitles: false,
            ..crate::pause::Settings::default()
        };
        native.calls(&off);
        let go = |rt: &mut Runtime, path: &str, label: &str| {
            rt.call(
                &format!("{HOLDER}.{LAST}{path}.gotoAndStop"),
                &[Value::Str(label.into())],
            );
        };
        let shows = |rt: &mut Runtime, on: bool| {
            let (chosen, other) = boxes(on);
            go(rt, &format!(".{chosen}"), "_on");
            go(rt, &format!(".{other}"), "_off");
        };
        shows(&mut rt, false);
        assert_eq!(subtitles_shown(&rt), None, "not highlighted");
        go(&mut rt, "", "_over");
        assert_eq!(subtitles_shown(&rt), Some(false));
        assert!(!native.subtitles_row(false), "as it was");
        assert_eq!(native.take_news().settings, None);
        shows(&mut rt, true);
        assert_eq!(subtitles_shown(&rt), Some(true));
        assert!(native.subtitles_row(true));
        assert!(native.take_news().settings.expect("kept").subtitles);
        shows(&mut rt, false);
        assert!(native.subtitles_row(subtitles_shown(&rt).unwrap()));
        assert!(!native.take_news().settings.expect("kept").subtitles);
        // Off the row, whatever its boxes show is left alone.
        go(&mut rt, "", "_out");
        shows(&mut rt, true);
        assert_eq!(subtitles_shown(&rt), None);
    }

    #[test]
    fn the_boxes_follow_the_setting() {
        assert_eq!(boxes(true).0, "text_mc.crosshair_1_mc");
        assert_eq!(boxes(false).0, "text_mc.crosshair_2_mc");
    }

    /// With `M2_INSTALL` set: the game's own pause movie, opened to its
    /// Game options page as a player would (down to Options, in, down to
    /// Game, in): the row is built under Subtitles' place, the page rises
    /// a row for it, and the keys go down to it, pick On and leave it.
    /// `cargo test -p m2-alpha prompt_row -- --ignored`.
    #[test]
    #[ignore = "needs the player's install"]
    fn the_row_sits_in_the_game_options_page_as_its_own() {
        use std::rc::Rc;
        let root = std::env::var_os("M2_INSTALL").expect("M2_INSTALL");
        let install = m2_engine::assets::Install::find(std::path::Path::new(&root)).unwrap();
        let lib = crate::gamehud::pause_library(&install).expect("the pause movie");
        let mut rt = Runtime::new(m2_assets::flash::Player::new(Rc::clone(&lib)));
        let mut row = PromptRow::default();
        let step = |rt: &mut Runtime, row: &mut PromptRow, on: bool, n: u32| {
            for _ in 0..n {
                rt.step(1.0 / 30.0);
                row.sync(rt, on);
            }
        };
        let press = |rt: &mut Runtime, row: &mut PromptRow, code: i32, on: bool| {
            let k = row.key(rt, code, on);
            if k == Key::Pass {
                rt.key_down(code);
            }
            rt.key_up(code);
            k
        };
        step(&mut rt, &mut row, false, 60);
        for code in [DOWN, DOWN, DOWN, ENTER] {
            press(&mut rt, &mut row, code, false);
            step(&mut rt, &mut row, false, 5);
        }
        step(&mut rt, &mut row, false, 25);
        for code in [DOWN, DOWN, ENTER] {
            press(&mut rt, &mut row, code, false);
            step(&mut rt, &mut row, false, 5);
        }
        step(&mut rt, &mut row, false, 40);
        let holder = rt.player.child(rt.player.root, HOLDER).unwrap();
        let y = |rt: &Runtime, name: &str| {
            let id = rt.player.child(holder, name).expect(name);
            rt.player.world_matrix(id).apply([0.0, 0.0])[1].round()
        };
        // As the movie lays the page out: Subtitles at 445 over Video at
        // 475; with the row, it sits at 445 and the rest rise 30.
        assert_eq!(y(&rt, ROW), 445.0);
        assert_eq!(y(&rt, LAST), 415.0);
        assert_eq!(y(&rt, "game4_mc"), 355.0);
        assert_eq!(y(&rt, UNDER), 475.0);
        assert_eq!(y(&rt, "options1_mc"), 295.0);
        let text = |rt: &Runtime, path: &str| {
            let row = rt.player.child(holder, ROW).unwrap();
            match &rt.player.clip(find(rt, row, path).unwrap()).unwrap().kind {
                m2_assets::flash::player::Kind::Text(_, t) => t.clone(),
                _ => String::new(),
            }
        };
        rt.sync_text();
        assert_eq!(text(&rt, "text_mc.text_txt"), LABEL);
        // Down through the page's rows (the page opens with none lit).
        for _ in 0..3 {
            assert_eq!(press(&mut rt, &mut row, DOWN, false), Key::Pass);
            step(&mut rt, &mut row, false, 3);
        }
        assert!(over(&rt, holder, LAST), "on Subtitles");
        // Its own row, read as it is picked.
        for (code, on) in [(LEFT, true), (RIGHT, false)] {
            press(&mut rt, &mut row, code, false);
            step(&mut rt, &mut row, false, 3);
            assert_eq!(subtitles_shown(&rt), Some(on));
        }
        assert_eq!(press(&mut rt, &mut row, DOWN, false), Key::Taken);
        step(&mut rt, &mut row, false, 3);
        assert!(!over(&rt, holder, LAST) && row.selected);
        assert_eq!(press(&mut rt, &mut row, RIGHT, false), Key::Taken);
        assert_eq!(press(&mut rt, &mut row, LEFT, false), Key::Set(true));
        step(&mut rt, &mut row, true, 3);
        let frame = |rt: &Runtime, path: &str| {
            let row = rt.player.child(holder, ROW).unwrap();
            rt.player.clip(find(rt, row, path).unwrap()).unwrap().frame
        };
        assert!(frame(&rt, "text_mc.crosshair_1_mc") >= 19, "On picked");
        // Down leaves it for Video, through the movie's own cursor.
        assert_eq!(press(&mut rt, &mut row, DOWN, true), Key::Pass);
        step(&mut rt, &mut row, true, 3);
        assert!(over(&rt, holder, UNDER), "on Video");
        // And Up from Video comes back to it.
        assert_eq!(press(&mut rt, &mut row, UP, true), Key::Taken);
        step(&mut rt, &mut row, true, 3);
        assert!(row.selected && !over(&rt, holder, UNDER));
        assert!(!over(&rt, holder, LAST));
        // Up again: Subtitles, where the movie's cursor is.
        assert_eq!(press(&mut rt, &mut row, UP, true), Key::Taken);
        step(&mut rt, &mut row, true, 3);
        assert!(over(&rt, holder, LAST));
        assert_eq!(press(&mut rt, &mut row, UP, true), Key::Pass);
        step(&mut rt, &mut row, true, 3);
        assert!(over(&rt, holder, "game5_mc"), "on Tutorials");
    }
}
