//! The PDA map's icons, which the engine places and not the movie.
//!
//! **From the 360 code.** The map movie (`map`, on `topbar`'s `_level1`)
//! attaches an icon per blip but only places them itself in its authors'
//! test mode (`positionIcons` and `hitTestFunction` do their work only
//! while `topbar`'s `testingVar` is true, and the shipped movie sets it
//! false). In the game the engine does both, each frame after the movie
//! has played (`0x823831F0` calls `0x82371450` for `topbar`):
//!
//! - It keeps its own list of the blips the scripts add (`0x82370BD0`, at
//!   most 512), move (`0x82371258`) and remove (`0x82371380`); all but the
//!   beacon's `marker_mc`, which the movie places. A blip it knows is only
//!   moved in the list: the movie hears `UpdateBlip` for the beacon and
//!   for blips new to the list (`0x82323E78`).
//! - It reads where the map is (`map_mc`, `insidemap_mc`), its zoom and
//!   the window it shows through (`icons_mask_mc`), and places each icon
//!   (`0x823708F8`): the blip's position over four (`topbar`'s
//!   `scaleNumber`), from the inner map's place, times the zoom, from the
//!   map's place. A sticky one is held at the window's edges; any other
//!   outside the window is hidden until it comes back in.
//! - The blip nearest the window's middle, within 15 of it, is the one
//!   under the crosshair (`0x82370EA0`): the movie is told `updateHit`
//!   and `iconHeader` when that changes, `clearHit` when there is none.
//!   The players', the targets' and the beacon's are never picked.

use m2_assets::flash::avm1::{Runtime, Value};

/// The beacon's texture: the movie's own to place (`0x820DA1A4`).
const MARKER: &str = "marker_mc";
/// Textures never under the crosshair (their name hashes in `0x82370BD0`:
/// F9066E06, 813458CB, 776F3DAA, A4099B6E, D8663633).
const UNPICKED: [&str; 5] = [
    "player1_mc",
    "player2_mc",
    MARKER,
    "target1_mc",
    "target2_mc",
];
/// The most blips kept (`0x82370BD0`).
const MOST: usize = 0x200;
/// World metres to the map's units (`0x820DABDC`).
const SCALE: f64 = 0.25;
/// An icon's middle from its place: right and up (`0x820B7B44`).
const MIDDLE: f64 = 15.0;
/// How near the crosshair an icon's middle must be, squared
/// (`0x820F8C1C`).
const NEAR: f64 = 225.0;

struct Blip {
    name: String,
    at: [f64; 2],
    rotation: f64,
    sticky: bool,
    picks: bool,
    /// Its icon was found in the movie now loaded.
    linked: bool,
    /// Its icon was last left showing.
    shown: bool,
    /// Its middle as last placed.
    middle: [f64; 2],
}

/// Where the map is, as read from the movie each frame.
struct View {
    map: [f64; 2],
    inner: [f64; 2],
    zoom: f64,
    /// The window: least and most x, least and most y.
    window: [[f64; 2]; 2],
}

impl View {
    /// Where a blip's icon goes, and whether it shows.
    fn place(&self, blip: &mut Blip) -> ([f64; 2], bool) {
        let mut to = [0, 1].map(|i| self.map[i] - (blip.at[i] * SCALE - self.inner[i]) * self.zoom);
        blip.middle = [to[0] + MIDDLE, to[1] - MIDDLE];
        let mut shows = true;
        for (v, [least, most]) in to.iter_mut().zip(self.window) {
            if blip.sticky {
                *v = v.min(most).max(least);
            } else if *v < least || *v > most {
                shows = false;
            }
        }
        (to, shows)
    }
}

/// The engine's list of the PDA map's blips (`0x82DE4070`), one per
/// `topbar` movie: the scripts restart the movie as the PDA opens, and
/// then register it, which empties the list (`0x82372230`).
#[derive(Default)]
pub struct PdaMap {
    blips: Vec<Blip>,
    /// The blip under the crosshair (`0x82DE48E0`).
    picked: Option<usize>,
    /// Her beacon as the scripts last gave it to this movie: its name and
    /// place (the movie places it; kept for `--gps-check`).
    beacon: Option<(String, [f64; 2])>,
    /// The map the icons were found in.
    map: Option<m2_assets::flash::ClipId>,
}

/// Whether a call the scripts make of the movie is about her beacon.
pub fn is_beacon(args: &[Value]) -> bool {
    args.iter().take(2).any(|a| text(Some(a)) == MARKER)
}

fn text(v: Option<&Value>) -> &str {
    match v {
        Some(Value::Str(s)) => s,
        _ => "",
    }
}

fn number(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => *n,
        _ => 0.0,
    }
}

impl PdaMap {
    /// A call the scripts make of the movie: kept in the list. Whether the
    /// movie hears it.
    pub fn hears(&mut self, name: &str, args: &[Value]) -> bool {
        let blip = text(args.first());
        if matches!(name, "AddBlip" | "UpdateBlip") && text(args.get(1)) == MARKER {
            let at = [number(args.get(2)), number(args.get(3))];
            self.beacon = Some((blip.to_owned(), at));
        } else if name == "RemoveBlip" && self.beacon.as_ref().is_some_and(|b| b.0 == blip) {
            self.beacon = None;
        }
        match name {
            "AddBlip" => {
                self.add(args);
                true
            }
            "UpdateBlip" => {
                if text(args.get(1)) == MARKER {
                    return true;
                }
                if let Some(b) = self.blips.iter_mut().find(|b| b.name == blip) {
                    b.at = [number(args.get(2)), number(args.get(3))];
                    b.rotation = number(args.get(4));
                    return false;
                }
                self.add(args);
                true
            }
            "RemoveBlip" => {
                if let Some(i) = self.blips.iter().position(|b| b.name == blip) {
                    self.blips.remove(i);
                }
                true
            }
            _ => true,
        }
    }

    fn add(&mut self, args: &[Value]) {
        let texture = text(args.get(1));
        if texture == MARKER || self.blips.len() >= MOST {
            return;
        }
        self.blips.push(Blip {
            name: text(args.first()).to_owned(),
            at: [number(args.get(2)), number(args.get(3))],
            rotation: number(args.get(4)),
            sticky: matches!(args.get(12), Some(Value::Bool(true))),
            picks: !texture.is_empty() && !UNPICKED.contains(&texture),
            linked: false,
            shown: false,
            middle: [0.0; 2],
        });
    }

    /// One frame, after the movie has played: places every icon and tells
    /// the movie which is under the crosshair.
    pub fn frame(&mut self, rt: &mut Runtime) {
        let Some(level) = rt.level(1) else {
            return;
        };
        let get = |rt: &mut Runtime, of: &Value, name: &str| rt.avm.get(&mut rt.player, of, name);
        let map = get(rt, &level, "map_mc");
        let inner = get(rt, &map, "insidemap_mc");
        let mask = get(rt, &level, "icons_mask_mc");
        let holders = ["iconsMaster_mc", "iconsStickyMaster_mc"].map(|n| get(rt, &level, n));
        let Some(id) = map.clip() else { return };
        if [&inner, &mask, &holders[0], &holders[1]]
            .iter()
            .any(|v| v.clip().is_none())
        {
            return;
        }
        // Another map loaded: its icons are found again (`0x82371450`).
        if self.map != Some(id) {
            self.map = Some(id);
            for b in &mut self.blips {
                b.linked = false;
            }
        }
        let read = |rt: &mut Runtime, of: &Value, name: &str| number(Some(&get(rt, of, name)));
        let pair = |rt: &mut Runtime, of: &Value| ["_x", "_y"].map(|n| read(rt, of, n));
        let least = pair(rt, &mask);
        let size = ["_width", "_height"].map(|n| read(rt, &mask, n));
        let view = View {
            map: pair(rt, &map),
            inner: pair(rt, &inner),
            zoom: read(rt, &map, "_xscale") * 0.01,
            window: [0, 1].map(|i| [least[i], least[i] + size[i]]),
        };
        let crosshair = view.window.map(|[least, most]| (least + most) * 0.5);

        let mut nearest: Option<(usize, f64)> = None;
        for (i, b) in self.blips.iter_mut().enumerate() {
            place(rt, &holders, &view, b);
            let d = [0, 1].map(|i| b.middle[i] - crosshair[i]);
            let d = d[0] * d[0] + d[1] * d[1];
            if b.picks && d < NEAR && nearest.is_none_or(|(_, best)| d < best) {
                nearest = Some((i, d));
            }
        }
        let now = nearest.map(|(i, _)| i);
        if now == self.picked {
            return;
        }
        // Picked or let go, its icon is found and placed again: the movie
        // may have put another in its place.
        let was = self.picked.filter(|&i| i < self.blips.len());
        if let Some(i) = now {
            let name = Value::Str(self.blips[i].name.as_str().into());
            rt.call_on(&level, "updateHit", &[name, Value::Number(i as f64)]);
            if let Some(b) = was.and_then(|i| self.blips.get_mut(i)) {
                b.linked = false;
            }
            self.blips[i].linked = false;
            place(rt, &holders, &view, &mut self.blips[i]);
            rt.call_on(&level, "iconHeader", &[]);
        } else if let Some(i) = was {
            rt.call_on(&level, "clearHit", &[]);
            self.blips[i].linked = false;
            place(rt, &holders, &view, &mut self.blips[i]);
        }
        self.picked = now;
    }

    /// Where the map's picture is under its window, if the map is loaded:
    /// what a pan moves.
    pub fn place(&self, rt: &mut Runtime) -> Option<[f64; 2]> {
        let level = rt.level(1)?;
        let map = rt.avm.get(&mut rt.player, &level, "map_mc");
        let inner = rt.avm.get(&mut rt.player, &map, "insidemap_mc");
        inner.clip()?;
        Some(["_x", "_y"].map(|n| number(Some(&rt.avm.get(&mut rt.player, &inner, n)))))
    }

    /// What shows, for `--pda-check`: read back from the movie.
    pub fn marks(&self, rt: &mut Runtime) -> Marks {
        let Some(level) = rt.level(1) else {
            return Marks::default();
        };
        let mut shown = Vec::new();
        let mut seen = Vec::new();
        for holder in ["iconsMaster_mc", "iconsStickyMaster_mc"] {
            let holder = rt.avm.get(&mut rt.player, &level, holder);
            for b in &self.blips {
                let icon = rt.avm.get(&mut rt.player, &holder, &b.name);
                let Some(id) = icon.clip().filter(|id| !seen.contains(id)) else {
                    continue;
                };
                seen.push(id);
                let Some(clip) = rt.player.clip(id) else {
                    continue;
                };
                if clip.visible {
                    shown.push((b.name.clone(), [clip.matrix.tx, clip.matrix.ty]));
                }
            }
        }
        let mask = rt.avm.get(&mut rt.player, &level, "icons_mask_mc");
        let window = ["_x", "_y", "_width", "_height"]
            .map(|n| number(Some(&rt.avm.get(&mut rt.player, &mask, n))) as f32);
        let map = rt.avm.get(&mut rt.player, &level, "map_mc");
        let inner = rt.avm.get(&mut rt.player, &map, "insidemap_mc");
        // The GPS route's lines: the movie draws them all in one clip
        // under its holder, each a stroked segment of two triangles.
        let holder = rt.avm.get(&mut rt.player, &inner, "GPSholder_mc");
        let gps_lines = holder
            .clip()
            .and_then(|h| rt.player.clip(h))
            .map_or(0, |h| {
                h.children
                    .values()
                    .filter_map(|&k| rt.player.clip(k))
                    .map(|k| k.drawing.len() / 2)
                    .sum()
            });
        let cover = rt.bounds(&inner).zip(rt.bounds(&mask));
        Marks {
            blips: self.blips.len(),
            beacon: self.beacon.as_ref().map(|b| b.1),
            shown,
            window,
            cover,
            gps_lines,
            picked: self
                .picked
                .and_then(|i| self.blips.get(i))
                .map(|b| b.name.clone()),
        }
    }
}

/// The PDA map's blips as its movie has them now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    /// How many the engine's list has.
    pub blips: usize,
    /// Where the scripts last put her beacon in this movie (world x, z).
    pub beacon: Option<[f64; 2]>,
    /// The icons not hidden, and where, in the map movie's units.
    pub shown: Vec<(String, [f32; 2])>,
    /// The window they show through: x, y, width and height.
    pub window: [f32; 4],
    /// The map's picture and the window, in stage pixels (left, top,
    /// right, bottom): what of the window the map leaves bare.
    pub cover: Option<([f32; 4], [f32; 4])>,
    /// The GPS route's lines the map draws (stroked segments).
    pub gps_lines: usize,
    /// The one under the crosshair.
    pub picked: Option<String>,
}

/// Places one blip's icon (`0x823708F8`), under whichever holder it is.
fn place(rt: &mut Runtime, holders: &[Value; 2], view: &View, b: &mut Blip) {
    let (to, shows) = view.place(b);
    let mut icons: Vec<Value> = Vec::new();
    for h in holders {
        let icon = rt.avm.get(&mut rt.player, h, &b.name);
        if icon.clip().is_some() && icons.iter().all(|i| i.clip() != icon.clip()) {
            icons.push(icon);
        }
    }
    if icons.is_empty() {
        return;
    }
    // Found (`0x82370D58`): taken as showing.
    if !b.linked {
        b.linked = true;
        b.shown = true;
    }
    for icon in &icons {
        let mut set = |name, v| rt.avm.set(&mut rt.player, icon, name, v);
        if b.shown != shows {
            set("_visible", Value::Bool(shows));
        }
        if shows {
            set("_x", Value::Number(to[0]));
            set("_y", Value::Number(to[1]));
            set("_rotation", Value::Number(b.rotation));
        }
    }
    b.shown = shows;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blip(name: &str, texture: &str, at: [f64; 2], sticky: bool) -> Vec<Value> {
        let mut args = vec![
            Value::Str(name.into()),
            Value::Str(texture.into()),
            Value::Number(at[0]),
            Value::Number(at[1]),
            Value::Number(0.0),
        ];
        args.resize(12, Value::Undefined);
        args.extend([Value::Bool(sticky), Value::Bool(false), Value::Bool(false)]);
        args
    }

    fn view() -> View {
        View {
            map: [400.0, 300.0],
            inner: [500.0, 250.0],
            zoom: 2.0,
            window: [[100.0, 700.0], [100.0, 500.0]],
        }
    }

    #[test]
    fn a_blip_is_placed_from_the_maps_place_and_zoom() {
        let mut map = PdaMap::default();
        assert!(map.hears("AddBlip", &blip("a", "icon", [2040.0, 1020.0], false)));
        // A quarter of it, from the inner map's place, doubled: 10 left
        // and 5 up, 20 and 10 on the screen.
        let (to, shows) = view().place(&mut map.blips[0]);
        assert_eq!((to, shows), ([380.0, 290.0], true));
        assert_eq!(map.blips[0].middle, [395.0, 275.0]);
    }

    #[test]
    fn past_the_window_a_sticky_one_is_held_and_the_rest_hide() {
        let mut map = PdaMap::default();
        map.hears("AddBlip", &blip("a", "icon", [4000.0, 1000.0], false));
        map.hears("AddBlip", &blip("b", "player1_mc", [4000.0, 1000.0], true));
        assert!(!view().place(&mut map.blips[0]).1);
        assert_eq!(view().place(&mut map.blips[1]), ([100.0, 300.0], true));
        assert!(map.blips[0].picks);
        assert!(!map.blips[1].picks);
    }

    #[test]
    fn only_the_beacon_and_new_blips_reach_the_movie_as_updates() {
        let mut map = PdaMap::default();
        assert!(map.hears("UpdateBlip", &blip("a", "icon", [1.0, 2.0], false)));
        assert!(!map.hears("UpdateBlip", &blip("a", "icon", [3.0, 4.0], false)));
        assert_eq!(map.blips[0].at, [3.0, 4.0]);
        assert!(map.hears("UpdateBlip", &blip(MARKER, MARKER, [1.0, 2.0], true)));
        assert_eq!(map.beacon, Some((MARKER.to_owned(), [1.0, 2.0])));
        assert_eq!(map.blips.len(), 1);
        assert!(map.hears("RemoveBlip", &[Value::Str("a".into())]));
        assert!(map.blips.is_empty());
        for i in 0..MOST + 5 {
            map.hears("AddBlip", &blip(&i.to_string(), "icon", [0.0; 2], false));
        }
        assert_eq!(map.blips.len(), MOST);
    }
}
