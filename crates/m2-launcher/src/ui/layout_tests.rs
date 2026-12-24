//! Draws every tab without a window and checks that no text runs over
//! other text or over a button, or off its page. The data is made up and
//! long on purpose: long folder paths, a full save, every faction. With
//! no install here, a stand-in of wide glyphs takes the game fonts'
//! place (**invented** advances); a second pass uses egui's own fonts,
//! as the launcher does without an install.

use std::collections::HashMap;

use egui::{Context, Id, RawInput, Rect, Shape, TextureId, pos2, vec2};
use m2_assets::flash::text::Font;

use super::*;
use crate::save_stats::PlayedFrom;

/// The window the fault was found at, and the smallest the launcher
/// allows (`main`'s `with_min_inner_size`).
const SIZES: [(f32, f32); 2] = [(1280.0, 750.0), (960.0, 600.0)];

const TABS: [Tab; 8] = [
    Tab::Play,
    Tab::Saves,
    Tab::Stats,
    Tab::Achievements,
    Tab::Contracts,
    Tab::Options,
    Tab::WhatsNew,
    Tab::Gallery,
];

const LONG: &str = "/home/somebody/Games/Heroic/Prefixes/default/Mercenaries 2 World in Flames/\
                    drive_c/Program Files (x86)/EA Games/Mercenaries 2 World in Flames";

fn stand_in(advance: f32) -> Font {
    let codes: HashMap<char, u16> = (' '..='~').zip(0u16..).collect();
    Font {
        name: "stand-in".to_owned(),
        bold: false,
        italic: false,
        advances: vec![advance; codes.len()],
        codes,
        ascent: 0.8,
        descent: 0.2,
        leading: 0.0,
        kerning: HashMap::new(),
        texture: None,
    }
}

fn app(ctx: &Context, wide: bool) -> App {
    let dir = std::env::temp_dir().join(format!("m2-launcher-layout-{}", std::process::id()));
    let paths = crate::Paths::new(&dir);
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut app = App::new(&cc, paths, crate::Args::default());
    app.install = None;
    app.loading = None;
    app.upd_started = true;
    app.restart_needed = true;
    app.size_from_monitor = false;
    if wide {
        for (role, advance) in [
            (Role::Heading, 0.75),
            (Role::Body, 0.55),
            (Role::BodyBold, 0.6),
        ] {
            app.fonts.fonts.insert(
                role,
                GameFont {
                    font: stand_in(advance),
                    page: TextureId::default(),
                },
            );
        }
    }
    // The banner, for its caption and dots.
    let blank = ctx.load_texture(
        "blank",
        egui::ColorImage::from_rgba_unmultiplied([2, 1], &[0; 8]),
        TextureOptions::LINEAR,
    );
    for art in assets::BANNER {
        app.art.insert(art.hash, blank.clone());
    }
    app.banner = 3;
    app.paths.saves = PathBuf::from(LONG);
    app.paths.dir = PathBuf::from(LONG);
    app.settings.install = Some(PathBuf::from(LONG));
    app.settings.hero = "jennifer".to_owned();

    let written = SystemTime::now() - Duration::from_secs(3 * 86_400);
    app.slots = (0..12)
        .map(|n| Slot {
            number: n,
            path: PathBuf::from(format!("m2-alpha-save{n}.sav")),
            hero: Some("jennifer".to_owned()),
            cash: 999_999_999.0,
            fuel: 99_999.0,
            written: Some(written),
            played: Some(359_999),
            contract: "Universal Petroleum: Offshore Acquisition".to_owned(),
            percent: Some(100),
            autosave: n == 0,
            problem: (n == 2)
                .then(|| format!("the record at {LONG}/m2-alpha-save2.sav is of another version")),
        })
        .collect();
    app.pick = Pick::Slot(0);
    app.save_stats = app
        .slots
        .iter()
        .map(|s| {
            let stats = SaveStats {
                played: Some(359_999),
                played_from: PlayedFrom::Scripts,
                percent: Some(100),
                cash: 999_999_999,
                fuel: 99_999,
                contracts: Some(52),
                standing: save_stats::FACTIONS
                    .iter()
                    .map(|&(a, _)| (a, -100.0))
                    .collect(),
                earned: Some(Vec::new()),
                problem: None,
            };
            (s.number, Ok(stats))
        })
        .collect();
    app.launcher_stats = LauncherStats {
        total_seconds: 3_599_999,
        sessions: 9999,
        last_played: Some(0),
        longest_seconds: 359_999,
    };
    app.game = Some(std::sync::mpsc::channel().1);
    app.achievements = [
        "ACHIEVEMENT_MILLIONAIRE",
        "ACHIEVEMENT_PLAY_COOP",
        "ACHIEVEMENT_NOTHIN_BUT_GOODTIME",
        "ACHIEVEMENT_EVERYBODY_WANTSSOME",
        "ACHIEVEMENT_RUNNING_WITH_DEVIL",
        "ACHIEVEMENT_SOMETHING_NOBODY_HAS_MATCHED_TO_A_LIST",
    ]
    .iter()
    .map(|id| Entry {
        id: (*id).to_owned(),
        required: 100,
    })
    .collect();
    app.status = Some((
        "The game stopped (exit status: 101). Its log is last-run.log beside it.".to_owned(),
        true,
    ));
    app
}

/// A piece of text on screen: what it says, its box and its clip.
type Item = (String, Rect, Rect);

fn texts(shape: &Shape, clip: Rect, out: &mut Vec<Item>) {
    match shape {
        Shape::Vec(v) => v.iter().for_each(|s| texts(s, clip, out)),
        Shape::Text(t) => out.push((t.galley.text().to_owned(), t.visual_bounding_rect(), clip)),
        _ => {}
    }
}

/// The buttons whose ids the pages give, with names for the failures.
fn buttons(app: &App) -> Vec<(String, Id)> {
    let mut out: Vec<(String, Id)> = ["play", "picker", "new-game", "build-chip", "update-corner"]
        .into_iter()
        .map(|n| (n.to_owned(), Id::new(n)))
        .collect();
    for (key, _) in HEROES {
        out.push((format!("hero {key}"), Id::new(("hero", key))));
    }
    for s in &app.slots {
        for key in ["delete", "copy", "play"] {
            out.push((format!("{key} {}", s.number), Id::new((key, s.number))));
        }
        out.push((
            format!("achievements {}", s.number),
            Id::new(("ach-save", s.number)),
        ));
    }
    for i in 0..8usize {
        out.push((format!("tab {i}"), Id::new(("tab", i))));
        out.push((format!("dot {i}"), Id::new(("dot", i))));
        out.push((format!("chip {i}"), Id::new(("contracts-chip", i))));
    }
    out
}

/// What is wrong with `tab` drawn in a window of `size`, set up further
/// by `with`.
fn faults(size: (f32, f32), tab: Tab, wide: bool, with: fn(&mut App)) -> Vec<String> {
    faults_drawn(size, tab, wide, with, |app, ui, frame| {
        eframe::App::ui(app, ui, frame)
    })
}

/// [`faults`] of whatever `draw` draws.
fn faults_drawn(
    size: (f32, f32),
    tab: Tab,
    wide: bool,
    with: fn(&mut App),
    draw: fn(&mut App, &mut Ui, &mut eframe::Frame),
) -> Vec<String> {
    let ctx = Context::default();
    let mut app = app(&ctx, wide);
    app.tab = tab;
    with(&mut app);
    // One of the two runs with a message too long for the bar.
    if !wide {
        app.status = Some((
            format!("Could not save {LONG}/m2-launcher.toml: permission denied"),
            true,
        ));
    }
    let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(size.0, size.1));
    let mut frame = eframe::Frame::_new_kittest();
    let mut output = None;
    for _ in 0..3 {
        app.fonts.drawn.borrow_mut().clear();
        app.scanned = Instant::now();
        let input = RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let mut full = ctx.run_ui(input, |ui| draw(&mut app, ui, &mut frame));
        // No renderer here to take the textures.
        full.textures_delta.clear();
        output = Some(full);
    }
    let mut items: Vec<Item> = Vec::new();
    // egui's own widgets (and, without the stand-in, ours too).
    for c in &output.expect("drawn").shapes {
        texts(&c.shape, c.clip_rect, &mut items);
    }
    if wide {
        items.extend(app.fonts.drawn.borrow().iter().cloned());
    }
    // Scrolled out of sight is not on screen.
    items.retain(|(t, r, clip)| {
        !t.trim().is_empty()
            && clip.intersect(*r).height() > 1.0
            && r.top() < screen.bottom() + 99.0
    });

    let mut out = Vec::new();
    for (t, r, clip) in &items {
        let right = clip.right().min(screen.right());
        if r.right() > right + 1.0 || r.left() < clip.left().max(0.0) - 1.0 {
            out.push(format!(
                "cut off at the side: {t:?} {:.0}..{:.0}, room to {right:.0}",
                r.left(),
                r.right()
            ));
        }
        if clip.bottom() >= screen.bottom() - 0.5 && r.bottom() > screen.bottom() + 1.0 {
            out.push(format!("off the bottom: {t:?} to {:.0}", r.bottom()));
        }
        // Some of the changelog's own summaries end so.
        let written = super::whats_new::changelog().is_ok_and(|l| {
            l.entries
                .iter()
                .any(|e| e.summary.ends_with("...") && e.summary.ends_with(t.as_str()))
        });
        if t.ends_with("...") && !written {
            out.push(format!("cut short: {t:?}"));
        }
    }
    for (i, (a, ra, ca)) in items.iter().enumerate() {
        for (b, rb, cb) in &items[i + 1..] {
            let both = ra.intersect(*ca).intersect(rb.intersect(*cb));
            // A shadow is the same words a few points off.
            if a != b && both.width() > 3.0 && both.height() > 4.0 {
                out.push(format!("over each other: {a:?} and {b:?}"));
            }
        }
    }
    let widgets: Vec<(String, Rect)> = buttons(&app)
        .into_iter()
        .filter_map(|(n, id)| ctx.read_response(id).map(|r| (n, r.rect)))
        .collect();
    for (i, (a, ra)) in widgets.iter().enumerate() {
        for (b, rb) in &widgets[i + 1..] {
            let both = ra.intersect(*rb);
            if both.width() > 1.0 && both.height() > 1.0 {
                out.push(format!("buttons over each other: {a} and {b}"));
            }
        }
        for (t, r, clip) in &items {
            let r = r.intersect(*clip);
            let both = r.intersect(*ra);
            if both.width() > 3.0 && both.height() > 4.0 && !ra.expand(3.0).contains_rect(r) {
                out.push(format!("{t:?} runs into the {a} button"));
            }
        }
    }
    out.dedup();
    out
}

fn check(size: (f32, f32)) {
    let mut all = Vec::new();
    for wide in [true, false] {
        let fonts = if wide { "wide" } else { "egui" };
        for tab in TABS {
            for f in faults(size, tab, wide, |_| {}) {
                all.push(format!("{tab:?}, {fonts} fonts: {f}"));
            }
        }
    }
    assert!(
        all.is_empty(),
        "{} faults at {size:?}:\n{}",
        all.len(),
        all.join("\n")
    );
}

/// The rows below the fold too: both widths, in a window tall enough for
/// every list.
#[test]
fn every_row_fits_both_widths() {
    for (width, _) in SIZES {
        check((width, 4000.0));
    }
}

#[test]
fn the_cut_scene_list_fits() {
    let movies = |app: &mut App| {
        app.gallery
            .show_movies(vec![crate::gallery_movies::MovieItem {
                name: "01_AOA_J".to_owned(),
                label: "Cut-scene 1 (AOA)".to_owned(),
                hero: Some("Jennifer"),
                group: "Cut-scenes",
                info: None,
            }]);
    };
    for size in SIZES {
        for wide in [true, false] {
            let f = faults(size, Tab::Gallery, wide, movies);
            assert!(f.is_empty(), "{size:?}: {f:?}");
        }
    }
}

/// The music's rows, drawn by themselves: the list is read from the
/// install, which a test has none of. The names are made up, longer than
/// the readable labels and cue names the page makes.
#[test]
fn the_music_list_fits() {
    fn rows(app: &mut App, ui: &mut Ui, _: &mut eframe::Frame) {
        let screen = ui.max_rect();
        let list = Rect::from_min_max(
            pos2(SIDEBAR_W + PAD, HEADER_H + 100.0),
            screen.max - vec2(PAD, 12.0),
        );
        let track = crate::gallery::Track {
            stream: 0,
            cue: 1,
            name: Some("mu_fac_an_explore_combat_intense_01".to_owned()),
            label: "Universal Petroleum: explore, intense 12".to_owned(),
            group: "Universal Petroleum".to_owned(),
            seconds: 3599.0,
        };
        app.music_rows(ui, list, &[track], Some((0, 3599.0)));
    }
    for size in SIZES {
        for wide in [true, false] {
            let f = faults_drawn(size, Tab::Gallery, wide, |_| {}, rows);
            assert!(f.is_empty(), "{size:?}: {f:?}");
        }
    }
}

/// The picker's list lies over the banner, so only its own lines are
/// looked at.
#[test]
fn the_open_picker_cuts_nothing_off() {
    for size in SIZES {
        for wide in [true, false] {
            let f = faults(size, Tab::Play, wide, |app| app.picker_open = true);
            let cut: Vec<_> = f.iter().filter(|f| f.starts_with("cut")).collect();
            assert!(cut.is_empty(), "{size:?}: {cut:?}");
        }
    }
}

#[test]
fn lines_wrap_after_spaces_and_separators_and_keep_every_character() {
    let w = |s: &str| s.chars().count() as f32;
    assert_eq!(wrap("fits as it is", 20.0, w), ["fits as it is"]);
    assert_eq!(wrap("one two three", 8.0, w), ["one two", "three"]);
    assert_eq!(wrap("/home/me/games", 9.0, w), ["/home/me/", "games"]);
    assert_eq!(wrap(r"C:\Games\Mercs", 9.0, w), [r"C:\Games\", "Mercs"]);
    assert_eq!(wrap("abcdefgh", 3.0, w), ["abc", "def", "gh"]);
}

#[test]
fn every_tab_fits_at_1280_by_750() {
    check(SIZES[0]);
}

#[test]
fn every_tab_fits_the_smallest_window() {
    check(SIZES[1]);
}
