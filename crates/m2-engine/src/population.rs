//! The island's traffic and spawned people, as the layers and the template
//! database place them: a `PopulationSimpleSpawner` names a list (a
//! `PopulationList` template: what it spawns, each with a weight), how
//! often it spawns (`SecondsPerCycle`) and how near the player must be
//! (`ActiveRadius`). Placed traffic (`PointTraffic_*`, `PathSpawner_*`
//! entities) drives its own patrol path (`AiPatrol`: the path entity and a
//! `Haste`), not the road network.
//!
//! Field offsets were read off the database's schema on the install
//! (2026-10-06): the spawner's list at 44, `SecondsPerCycle` at 52,
//! `ActiveRadius` at 60, `SpawnerType` at 84; a list entry is a template
//! id and a weight; `AiPatrol` has its path entity at 8 and `Haste` at 12.
//! The names are found by hash first, so a schema that moves them still
//! reads.
//!
//! The spawner's other fields, named by hashing guesses (2026-10-14/15):
//! `SpawnerName` (32), `UnitList` (44, the list above), `PathSpacing`
//! (64, 0 on every template), `SpawnerRadiusType` (76), `SpawnerGroup`
//! (88), the bytes `SkipPercentChance` (92), `ChanceNotActive` (95),
//! `ChanceToDeactivate` (96) and `PathCount` (99), and `TrafficSpawner`
//! (108). Still unnamed: 56 (`d192b18a`, the leash, [`Spawner::far`]),
//! 68 (a template, on 7 records), 72 (`87f967e5`: 1 on 1,368 of 1,411
//! records, 4, 0, 5, 7, 9 or 2 on the rest), 80 (`a57afeeb`: 0 to 4), the
//! bytes at 93, 94, 97 and 98, and the flags at 100 and 104. Which of
//! them, if any, says how many a spawner keeps out is not known: the
//! alpha's one at a time stands.

use std::collections::HashMap;

use m2_assets::layer::Component;
use m2_assets::{Layer, name_hash};
use m2_math::glam::{Quat, Vec2, Vec3};

/// A spawner's settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spawner {
    /// The `PopulationList` template it spawns from, by id.
    pub list: u32,
    /// Seconds between spawns.
    pub seconds_per_cycle: f32,
    /// It spawns while the player is this near, metres.
    pub active_radius: f32,
    /// `SpawnerType`: 2 at the roadblocks' point traffic, 0 on the path
    /// spawners (meaning not known yet).
    pub kind: u32,
    /// The field named only by its hash d192b18a (56 -> +0x70): the
    /// leash, how far the one sent may get before the spawner lets it go
    /// (`Spawner_OccupantGone` 0x82243320). 1500 on the path spawners.
    pub far: Option<f32>,
    /// `PathCount` (byte 99) and `PathSpacing` (64): over 0, the spawner
    /// puts what it spawns on its path, not at its own place.
    ///
    /// From the 360 code: the spawner's set-up (0x82242048) keeps them
    /// (+0x8D, +0x84, and the path at +0x38); its update (0x822413A0)
    /// then makes `PathCount` people along the path from a random point
    /// (0x8215E260), each `1 / PathCount` of its length on (or
    /// `PathSpacing` metres, where that is the shorter), wrapping round
    /// (0x8285ED38), each at the path's point there (0x8223B8C8).
    pub path_count: u8,
    pub path_spacing: f32,
    /// How it looks to send the next ([`crate::spawner_look`]): the
    /// record's fields its live spawner keeps.
    pub looks: Looks,
}

/// A spawner record's fields for its looks ([`crate::spawner_look`]).
///
/// From the 360 code: `Spawner_InitFromRecord` 0x82242048 copies each
/// record field to its live spawner (record offset, live offset):
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Looks {
    /// 76 -> +0x88: 0 always, 1 to 4 within `ActiveRadius`, 5 and 6
    /// beyond it (`Spawner_InRadius` 0x82243200).
    pub radius_type: u8,
    /// 80 -> +0x89: 0 off, 1 on, 2 to 4 held by the owner's damage, 5
    /// used up.
    pub state: u8,
    /// 92 -> +0x78, a hundredth: `SkipPercentChance`.
    pub skip_chance: f32,
    /// 93 -> +0x8F and 94 -> +0x90: the most skips and the most spawns
    /// in a row, each at most 100 (0: no limit).
    pub skip_limit: u8,
    pub spawn_limit: u8,
    /// 96 -> +0x80, a hundredth: `ChanceToDeactivate`.
    pub deactivate_chance: f32,
    /// 97 and 98 -> +0x60: the start delay, 97 + random x 98 seconds.
    pub delay: (f32, f32),
    /// 68 -> +0x3C: the template spawned once when the start delay ends
    /// (0: none).
    pub start_template: u32,
    /// 72 -> +0x8E: how a template is picked from its list
    /// ([`crate::spawner_look::pick`]).
    pub pick: u8,
    /// 100 -> flag 0x80: it spawns at its own place, not on a hardpoint.
    pub free_standing: bool,
    /// 104 -> flag 0x40: a hardpoint spawner whose one rises into place.
    pub rise_in: bool,
    /// 108 -> flag 0x10: what it sends joins traffic, never let go.
    pub traffic: bool,
    /// 36 -> +0x28: the hardpoint on its owner it spawns at (a hardpoint
    /// or seat spawner), a name hash.
    pub hardpoint: u32,
    /// 40 -> +0x30: a door of the owner opened on each spawn (0: none;
    /// from samples, no record names one).
    pub door: u32,
    /// 48 -> +0x34: `SpawnerType` 3's squad source.
    pub squad: u32,
}

impl Spawner {
    /// Its settings for its looks ([`crate::spawner_look::Rules`]).
    pub fn rules(&self) -> crate::spawner_look::Rules {
        crate::spawner_look::Rules {
            looks: self.looks,
            kind: self.kind,
            cycle: self.seconds_per_cycle,
            radius: self.active_radius,
            leash: self.far,
            list: self.list,
            attached: !self.looks.free_standing && self.path_count == 0,
        }
    }
}

/// The field after `ActiveRadius` whose name isn't known, by its hash.
const FAR_HASH: u32 = 0xd192_b18a;

/// What the template database says of spawning.
#[derive(Clone, Debug, Default)]
pub struct Population {
    /// Spawner templates, by id.
    pub spawners: HashMap<u32, Spawner>,
    /// Every spawner record of each template, by id
    /// ([`template_spawner_records`]).
    pub spawner_records: HashMap<u32, Vec<(Spawner, SpawnerSlot)>>,
    /// List templates, by id: each entry's template id and weight.
    pub lists: HashMap<u32, Vec<(u32, f32)>>,
    /// `AiPatrol` templates' `Haste`, by id.
    pub haste: HashMap<u32, f32>,
    /// Who rides in a vehicle template, by id: each `Rider` record's seat
    /// (its name's hash) and person template id (empty seats left out).
    pub riders: HashMap<u32, Vec<(u32, u32)>>,
    /// `Squad` templates' sizes (the most members), by id.
    pub squad_sizes: HashMap<u32, u32>,
    /// The road kinds, by the hash of their template's name without its
    /// leading underscore (`commercial_road10`), the name a placed
    /// `Road` gives at 4: [`RoadKind`].
    pub road_kinds: HashMap<u32, RoadKind>,
}

/// What a kind of road is, as its template says: its name and its
/// `LaneData`, if it has one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoadKind {
    pub name: String,
    pub lanes: Option<RoadLanes>,
}

/// A road template's `LaneData` (read off the install, 2026-10-15: 105
/// templates). Four strips, each a kind and a width (the record's
/// 16-byte groups: kind at 0, a word always 0, the width at 8, a float
/// always 0 but once); and `LaneZeroDirection`'s `LaneDirection` (name
/// found by hash) where the template has one: only the five `road5`s.
///
/// What the strips mean is inferred from samples, not from the code:
/// - The kinds: 0 on the carriageways only (two on the `road20`s and
///   freeways, one on the `road10`s), 1 on every sidewalk template and
///   at the edge of the town roads but none of the freeways, the
///   bridges or the runway, 2 only in the first strip of the `road20`s,
///   freeways and bridges (a median), and 3 the rest, with a width of 5
///   or 0 alike (none: the curbs', walls' and driveways' four strips are
///   all 3). So 0 is a lane of traffic, 1 a walkway, 2 a median.
/// - The strips go out from the road's line, each side alike (the
///   median first; a sidewalk template is one walkway strip).
/// - The widths don't add up to the road's own (its box, see
///   [`crate::world::Road`]: `commercial_road10`'s strips 8 + 4, its
///   half-width 13; `commercial_road20`'s 4 + 7.5 + 7.5 + 4, its 22). Its
///   lanes of traffic lie in metres all the same
///   ([`RoadLanes::traffic_strips`]). Its walkways are still taken as shares
///   of the half-width, which is the port's own.
/// - `LaneDirection` makes a `road5` one way ([`RoadLanes::one_way`]).
///   A placed road can have a record of its own, which goes before its
///   template's (124 roads of the 360 disc do).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoadLanes {
    pub strips: [(u32, f32); 4],
    pub direction: Option<u32>,
}

/// [`RoadLanes`] strip kinds.
pub const LANE_TRAFFIC: u32 = 0;
pub const LANE_WALKWAY: u32 = 1;
pub const LANE_MEDIAN: u32 = 2;
pub const LANE_NONE: u32 = 3;

impl RoadLanes {
    /// The one way its traffic goes: `Some(true)` from its path's first
    /// point to its last, `Some(false)` back; `None` both ways. From the
    /// 360 code: a road with a `LaneDirection` whose first strip, and no
    /// other, is a lane of traffic has a class (0x8223E9D8), 1 for a
    /// direction of 0 and 2 for any other, and a car put out on it faces
    /// that way (0x8226C618).
    pub fn one_way(&self) -> Option<bool> {
        let others = self.strips[1..].iter().any(|s| s.0 == LANE_TRAFFIC);
        self.entered().filter(|_| !others)
    }

    /// The one way it may be entered at a junction (0x8223DC58): not from
    /// its last point with a direction of 0, nor from its first with
    /// another. Looser than [`one_way`](Self::one_way): it asks of the first
    /// strip alone that it is a lane of traffic. No road of the 360 disc
    /// has another lane of traffic beside that one.
    pub fn entered(&self) -> Option<bool> {
        self.direction
            .filter(|_| self.strips[0].0 == LANE_TRAFFIC)
            .map(|d| d == 0)
    }

    /// The number of each of its lanes of traffic, inner first: its place
    /// among the four strips, by which the 360 tells lanes apart.
    pub fn numbers(&self) -> Vec<usize> {
        (0..self.strips.len())
            .filter(|&i| self.strips[i].0 == LANE_TRAFFIC && self.strips[i].1 > 0.0)
            .collect()
    }

    /// Each strip that is something, with how far out from the road's
    /// line its middle is, for a road `half` metres from its line to its
    /// edge: the strips' widths as shares of it.
    pub fn layout(&self, half: f32) -> Vec<(u32, f32)> {
        let used: Vec<(u32, f32)> = self
            .strips
            .iter()
            .copied()
            .filter(|&(k, w)| k != LANE_NONE && w > 0.0)
            .collect();
        let total: f32 = used.iter().map(|&(_, w)| w).sum();
        if total <= 0.0 {
            return Vec::new();
        }
        let mut from = 0.0;
        used.into_iter()
            .map(|(k, w)| {
                let w = w / total * half;
                let mid = from + w / 2.0;
                from += w;
                (k, mid)
            })
            .collect()
    }

    /// How far out from the road's line each of its lanes of traffic runs,
    /// inner first: from and to, metres. From the 360 code (0x8223E508):
    /// each strip begins where the last one that is something ended, its own
    /// width on, the first lying half to each side of the line (a median). It
    /// then adds an offset of the strip's own (the record's group +0xC), which
    /// is 0 in the data but once and is not read here. A first strip of
    /// traffic is a one-way road's, asked of [`one_way`](Self::one_way); on the
    /// 8 roads that have one and no direction it is laid out from the line
    /// (the port's own).
    pub fn traffic_strips(&self) -> Vec<(f32, f32)> {
        let mut end = 0.0;
        let mut out = Vec::new();
        for (i, &(kind, width)) in self.strips.iter().enumerate() {
            if kind == LANE_NONE {
                continue;
            }
            let from = if i == 0 && kind != LANE_TRAFFIC {
                -width / 2.0
            } else {
                end
            };
            end = from + width;
            if kind == LANE_TRAFFIC && width > 0.0 {
                out.push((from, end));
            }
        }
        out
    }

    /// How far out from the line the middles of its lanes of traffic
    /// are, inner first, metres (`Lane_Offset` 0x822E5308).
    pub fn traffic(&self) -> Vec<f32> {
        self.traffic_strips()
            .into_iter()
            .map(|(from, to)| (from + to) / 2.0)
            .collect()
    }

    /// How far out from the line the middles of its walkways are.
    pub fn walkways(&self, half: f32) -> Vec<f32> {
        self.layout(half)
            .into_iter()
            .filter(|&(k, _)| k == LANE_WALKWAY)
            .map(|(_, at)| at)
            .collect()
    }
}

/// A layer's `LaneZeroDirection` records, or the template database's:
/// each road's or template's `LaneDirection` ([`RoadLanes::one_way`]).
pub fn lane_directions(layer: &Layer<'_>) -> HashMap<u32, u32> {
    let Some(c) = layer.component("LaneZeroDirection") else {
        return HashMap::new();
    };
    let at = field_at(c, "LaneDirection").unwrap_or(0);
    c.records()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(id, r)| Some((id, word(r, at)?)))
        .collect()
}

/// Every road kind of the database, by its name's hash without the
/// leading underscore: the templates with `LaneData`, and the others
/// whose name holds "road". Of templates sharing that hash, one with
/// `LaneData` first, then one whose name has the underscore (the
/// model's own template, `_commercial_road5`, not the test template
/// `commercial_road5` that shares the generic `Road`'s strips), then the
/// lowest id.
pub fn road_kinds(db: &Layer<'_>) -> HashMap<u32, RoadKind> {
    let direction = lane_directions(db);
    let lanes: HashMap<u32, RoadLanes> = db
        .component("LaneData")
        .map(|c| {
            c.records()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|(id, r)| {
                    let strip = |i: usize| Some((word(r, i * 16)?, float(r, i * 16 + 8)?));
                    Some((
                        id,
                        RoadLanes {
                            strips: [strip(0)?, strip(1)?, strip(2)?, strip(3)?],
                            direction: direction.get(&id).copied(),
                        },
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let rank = |k: &RoadKind| (k.lanes.is_some(), k.name.starts_with('_'));
    let mut out: HashMap<u32, RoadKind> = HashMap::new();
    let mut names: Vec<(u32, &str)> = db.names().into_iter().collect();
    names.sort_unstable();
    for (id, name) in names {
        let kind = RoadKind {
            name: name.to_owned(),
            lanes: lanes.get(&id).copied(),
        };
        if kind.lanes.is_none() && !name.to_ascii_lowercase().contains("road") {
            continue;
        }
        let key = name_hash(name.trim_start_matches('_'));
        match out.get(&key) {
            Some(had) if rank(had) >= rank(&kind) => {}
            _ => {
                out.insert(key, kind);
            }
        }
    }
    out
}

const LIST_AT: usize = 44;
const CYCLE_AT: usize = 52;
const RADIUS_AT: usize = 60;
const KIND_AT: usize = 84;
/// `AiPatrol`'s path entity and `Haste`.
pub const PATROL_PATH_AT: usize = 8;
const HASTE_AT: usize = 12;

impl Population {
    pub fn read(db: &Layer<'_>) -> Self {
        let mut lists: HashMap<u32, Vec<(u32, f32)>> = HashMap::new();
        if let Some(c) = db.component("PopulationList") {
            for (id, r) in c.records().unwrap_or_default() {
                if let (Some(template), Some(weight)) = (word(r, 0), r.get(4..8)) {
                    lists
                        .entry(id)
                        .or_default()
                        .push((template, weight_of(weight)));
                }
            }
        }
        Self {
            spawners: db
                .component("PopulationSimpleSpawner")
                .map(spawners)
                .unwrap_or_default(),
            spawner_records: db
                .component("PopulationSimpleSpawner")
                .map(template_spawner_records)
                .unwrap_or_default(),
            lists,
            haste: db.component("AiPatrol").map(haste).unwrap_or_default(),
            riders: db.component("Rider").map(riders).unwrap_or_default(),
            road_kinds: road_kinds(db),
            squad_sizes: db
                .component("Squad")
                .and_then(|c| c.records())
                .unwrap_or_default()
                .into_iter()
                .filter_map(|(id, r)| Some((id, word(r, 0)?)))
                .collect(),
        }
    }
}

/// A squad a layer places: an entity with a `Squad` (its own or its
/// template's: the most members, at 0) and `SquadSource` records, each
/// naming an object (at 0) whose `SpawnerType` 3 spawners feed it.
///
/// From the 360 code: 0x823FFAD0 maps each object a squad's
/// `SquadSource` records name to that squad (`Squad_MapAdd` 0x82245A50,
/// at most 8 squads an object), for an entity with a `Squad` component
/// only; `SquadSource_PickSquad` 0x822405A8 reads its size from it.
#[derive(Clone, Debug, PartialEq)]
pub struct Squad {
    /// The most members.
    pub size: u32,
    /// Where the squad entity stands.
    pub at: Vec3,
    /// The objects whose spawners feed it.
    pub owners: Vec<u32>,
}

/// A layer's squads, by entity ([`Squad`]); a squad's size its own
/// `Squad` record's, else its template's in `sizes`.
pub fn layer_squads(layer: &Layer<'_>, sizes: &HashMap<u32, u32>) -> HashMap<u32, Squad> {
    let placements = layer.placements();
    let own: HashMap<u32, u32> = layer
        .component("Squad")
        .and_then(|c| c.records())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(id, r)| Some((id, word(r, 0)?)))
        .collect();
    let mut out: HashMap<u32, Squad> = HashMap::new();
    let sources = layer
        .component("SquadSource")
        .and_then(|c| c.records())
        .unwrap_or_default();
    for (id, r) in sources {
        let (Some(owner), Some(p)) = (word(r, 0), placements.get(&id)) else {
            continue;
        };
        let Some(size) = own.get(&id).or_else(|| sizes.get(&p.parent)).copied() else {
            continue;
        };
        let squad = out.entry(id).or_insert_with(|| Squad {
            size,
            at: Vec3::from(p.position),
            owners: Vec::new(),
        });
        if squad.owners.len() < 8 && !squad.owners.contains(&owner) {
            squad.owners.push(owner);
        }
    }
    out
}

/// Where a spawner record stands with the scripts' changes to an object's
/// attached spawners (`Ai.TweakAttachedSpawners`). From the 360 code (the
/// spawners' start test, 82241C38, reads these off the record): the
/// spawner belongs to the entity that carries its record, its
/// `SpawnerGroup` (0 to 7; a record with another value never takes a
/// change) says which of the object's groups it is in, its state (the
/// field at 80, 0 for off) whether it sends anyone before the scripts
/// say so, and its `ChanceNotActive` (a percent) how likely it is to
/// stay out when it would start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpawnerSlot {
    /// The entity carrying the record.
    pub owner: u32,
    pub group: u32,
    pub state: u32,
    pub chance_not_active: u8,
    /// Its `SpawnerType`: one of type
    /// [`crate::ai_anchor::ANCHORING_SPAWNER`] anchors whom it sends.
    pub kind: u32,
    /// Its `SpawnerName` (field 32): an object has one spawner of each
    /// name, its own record's before its template's (from the 360 code,
    /// 82242BD8, which skips a name it already has).
    pub name: u32,
    /// It comes from the owner's template, not from the owner itself.
    pub template: bool,
}

impl SpawnerSlot {
    /// Whether the data has it send anyone before a script says so: its
    /// state is not off (from the 360 code, 82241C38: states 2 to 4 start
    /// as 1 does). The buildings' spawners that are off are turned on by
    /// their `DangerousBuilding` script.
    pub fn sends_by_data(&self) -> bool {
        self.state != 0
    }
}

/// An entity's spawner records: its own (`own`, as they come), then those
/// of its template (`template`) whose `SpawnerName` none of its own has,
/// each made the entity's. From the 360 code (82242BD8, gathering an
/// object's spawner definitions for 82242DC8).
pub fn entity_spawners(
    entity: u32,
    own: &[(Spawner, SpawnerSlot)],
    template: &[(Spawner, SpawnerSlot)],
) -> Vec<(Spawner, SpawnerSlot)> {
    let named: std::collections::HashSet<u32> = own.iter().map(|(_, s)| s.name).collect();
    let mut out: Vec<(Spawner, SpawnerSlot)> = own.to_vec();
    for (spawner, slot) in template {
        if named.contains(&slot.name) {
            continue;
        }
        out.push((
            *spawner,
            SpawnerSlot {
                owner: entity,
                template: true,
                ..*slot
            },
        ));
    }
    out
}

/// The template database's spawner records, by template: each template's
/// in the data's order, except that its last comes first, the one the
/// port's single spawner per template ([`Population::spawners`]) has
/// always been.
pub fn template_spawner_records(c: &Component<'_>) -> HashMap<u32, Vec<(Spawner, SpawnerSlot)>> {
    let mut out: HashMap<u32, Vec<(Spawner, SpawnerSlot)>> = HashMap::new();
    for record in spawner_records(c) {
        out.entry(record.1.owner).or_default().push(record);
    }
    for records in out.values_mut() {
        records.rotate_right(1);
    }
    out
}

/// Spawn entities for an entity's second and later spawner records start
/// here: no layer uses these.
pub const EXTRA_SPAWNERS: u32 = 0xf300_0000;

/// The field at 80, by its hash: the spawner's state.
const STATE_HASH: u32 = 0xa57a_feeb;
const GROUP_AT: usize = 88;
const STATE_AT: usize = 80;
const CHANCE_NOT_ACTIVE_AT: usize = 95;
const NAME_AT: usize = 32;
/// `PathCount` (a byte) and `PathSpacing`, where the schema doesn't name
/// them (read off the install, 2026-10-14/15).
const PATH_COUNT_AT: usize = 99;
const PATH_SPACING_AT: usize = 64;

/// Every spawner record of a component, in the data's order, each with
/// the entity carrying it: an entity may carry several (a guard tower's
/// two rooftop spawners, a building's ground, balcony and rooftop ones).
pub fn spawner_records(c: &Component<'_>) -> Vec<(Spawner, SpawnerSlot)> {
    let at = |name: &str, fallback: usize| field_at(c, name).unwrap_or(fallback);
    let (cycle, radius, kind, group, chance, name) = (
        at("SecondsPerCycle", CYCLE_AT),
        at("ActiveRadius", RADIUS_AT),
        at("SpawnerType", KIND_AT),
        at("SpawnerGroup", GROUP_AT),
        at("ChanceNotActive", CHANCE_NOT_ACTIVE_AT),
        at("SpawnerName", NAME_AT),
    );
    let by_hash = |h: u32| {
        c.fields
            .iter()
            .find(|f| f.name_hash == h)
            .map(|f| usize::from(f.offset))
    };
    let far = by_hash(FAR_HASH);
    let state = by_hash(STATE_HASH).unwrap_or(STATE_AT);
    let (path_count, path_spacing) = (
        at("PathCount", PATH_COUNT_AT),
        at("PathSpacing", PATH_SPACING_AT),
    );
    c.records()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(id, r)| {
            Some((
                Spawner {
                    list: word(r, LIST_AT)?,
                    seconds_per_cycle: float(r, cycle)?,
                    active_radius: float(r, radius)?,
                    kind: word(r, kind)?,
                    far: far.and_then(|at| float(r, at)),
                    path_count: r.get(path_count).copied().unwrap_or(0),
                    path_spacing: float(r, path_spacing).unwrap_or(0.0),
                    looks: looks(r, state),
                },
                SpawnerSlot {
                    owner: id,
                    group: word(r, group).unwrap_or(0),
                    state: word(r, state).unwrap_or(1),
                    chance_not_active: r.get(chance).copied().unwrap_or(0),
                    kind: word(r, kind).unwrap_or(0),
                    name: word(r, name).unwrap_or(0),
                    template: false,
                },
            ))
        })
        .collect()
}

/// A record's [`Looks`] (`state` is where its state word lies). The
/// offsets are the 360's (0x82242048); the bytes are signed there.
fn looks(r: &[u8], state: usize) -> Looks {
    let byte = |at: usize| r.get(at).map_or(0, |&b| b as i8);
    let limit = |at: usize| byte(at).clamp(0, 100) as u8;
    let flag = |at: usize| word(r, at).is_some_and(|w| w != 0);
    Looks {
        radius_type: word(r, 76).map_or(0, |w| w as u8),
        state: word(r, state).map_or(1, |w| w as u8),
        skip_chance: f32::from(byte(92)) * 0.01,
        skip_limit: limit(93),
        spawn_limit: limit(94),
        deactivate_chance: f32::from(byte(96)) * 0.01,
        delay: (f32::from(byte(97)), f32::from(byte(98))),
        start_template: word(r, 68).unwrap_or(0),
        pick: word(r, 72).map_or(1, |w| w as u8),
        free_standing: flag(100),
        rise_in: flag(104),
        traffic: flag(108),
        hardpoint: word(r, 36).unwrap_or(0),
        door: word(r, 40).unwrap_or(0),
        squad: word(r, 48).unwrap_or(0),
    }
}

/// The spawn entity of each of `owners`' records, in order: an owner's
/// first record is the owner itself, its later ones new entities from
/// [`EXTRA_SPAWNERS`] on, after the `taken` already given out.
pub fn spawn_entities(owners: &[u32], taken: u32) -> Vec<u32> {
    let mut seen = std::collections::HashSet::new();
    let mut extra = taken;
    owners
        .iter()
        .map(|&owner| {
            if seen.insert(owner) {
                owner
            } else {
                extra += 1;
                EXTRA_SPAWNERS + extra - 1
            }
        })
        .collect()
}

/// Every spawner record of a component (a layer's or the database's).
pub fn spawners(c: &Component<'_>) -> HashMap<u32, Spawner> {
    let at = |name: &str, fallback: usize| field_at(c, name).unwrap_or(fallback);
    let (cycle, radius, kind) = (
        at("SecondsPerCycle", CYCLE_AT),
        at("ActiveRadius", RADIUS_AT),
        at("SpawnerType", KIND_AT),
    );
    let far = c
        .fields
        .iter()
        .find(|f| f.name_hash == FAR_HASH)
        .map(|f| usize::from(f.offset));
    let (path_count, path_spacing) = (
        at("PathCount", PATH_COUNT_AT),
        at("PathSpacing", PATH_SPACING_AT),
    );
    c.records()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(id, r)| {
            Some((
                id,
                Spawner {
                    list: word(r, LIST_AT)?,
                    seconds_per_cycle: float(r, cycle)?,
                    active_radius: float(r, radius)?,
                    kind: word(r, kind)?,
                    far: far.and_then(|at| float(r, at)),
                    path_count: r.get(path_count).copied().unwrap_or(0),
                    path_spacing: float(r, path_spacing).unwrap_or(0.0),
                    looks: looks(r, STATE_AT),
                },
            ))
        })
        .collect()
}

/// Every `Rider` record: one per seat, the seat's name hash and the
/// person template id riding there (0: nobody). Read off the install
/// (2026-10-07): seat at 0 (field ee6a83a3), person at 4 (f55054b8); the
/// crewed templates (`M151 (MG) (GR) (DriverGunner)`, the civilian
/// `Thunder (white)`) differ from their plain twins by this alone.
pub fn riders(c: &Component<'_>) -> HashMap<u32, Vec<(u32, u32)>> {
    let by_hash = |h: u32, fallback: usize| {
        c.fields
            .iter()
            .find(|f| f.name_hash == h)
            .map_or(fallback, |f| usize::from(f.offset))
    };
    let (seat, person) = (by_hash(SEAT_HASH, 0), by_hash(PERSON_HASH, 4));
    let mut out: HashMap<u32, Vec<(u32, u32)>> = HashMap::new();
    for (id, r) in c.records().unwrap_or_default() {
        if let (Some(seat), Some(person)) = (word(r, seat), word(r, person))
            && person != 0
        {
            out.entry(id).or_default().push((seat, person));
        }
    }
    out
}

const SEAT_HASH: u32 = 0xee6a_83a3;
const PERSON_HASH: u32 = 0xf550_54b8;

/// The seat names the install's `Rider` records were seen to use, for
/// naming a seat by its hash.
pub const SEATS: [&str; 6] = [
    "seat_driver",
    "seat_gunner",
    "seat_gunner_rearcenter",
    "seat_gunner_rightfront",
    "seat_front_right",
    "seat_passenger",
];

/// A seat's name from its hash: a known one, else the hash in hex.
pub fn seat_name(hash: u32) -> String {
    SEATS
        .iter()
        .find(|s| name_hash(s) == hash)
        .map_or_else(|| format!("{hash:08x}"), |s| (*s).to_owned())
}

/// Every `Anchor` record's `AnchorDist`, metres, by id: the radius an AI
/// placed with one is anchored within, about where it was made.
///
/// From the 360 code: the component's parse (0x823ED9D8, store
/// 0x83653630) reads `AnchorDist` and `AnchorResetDist` (each -1 when
/// absent), six flags (`bCanScriptDisable`, `bPercieveThreat`,
/// `bThreatIsAware`, `bEnemyShouts`, `bExplosion`, `bThreatWithinRange`)
/// and `ThreatRange` (0). As an AI is set up (0x822D7778 -> 0x822D7310)
/// they fill its anchor (the same one `Ai.Anchor` writes): the point and
/// heading its place (0x822D7428), no anchor object, the radius
/// `AnchorDist`, so a record without one (-1) holds nothing
/// ([`crate::ai_anchor::Anchor::holds`]), and `AnchorResetDist`
/// ([`anchor_resets`]). Not ported: the flags and `ThreatRange` (every
/// record in the install has the flags clear and `ThreatRange` 0).
pub fn anchor_dists(c: &Component<'_>) -> HashMap<u32, f32> {
    let Some(at) = field_at(c, "AnchorDist") else {
        return HashMap::new();
    };
    c.records()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(id, r)| Some((id, float(r, at)?)))
        .collect()
}

/// Every `Anchor` record's `AnchorResetDist`, metres, by id: how far an
/// AI may get from its anchor before the anchor is moved to it
/// ([`crate::ai_anchor::Anchor::reset`]). In the install: mostly 100 m,
/// 150 and 200 m on the templates, some 0 (the anchor follows the AI).
pub fn anchor_resets(c: &Component<'_>) -> HashMap<u32, f32> {
    let Some(at) = field_at(c, "AnchorResetDist") else {
        return HashMap::new();
    };
    c.records()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(id, r)| Some((id, float(r, at)?)))
        .collect()
}

/// Every `AiPatrol` record's `Haste`.
pub fn haste(c: &Component<'_>) -> HashMap<u32, f32> {
    let at = field_at(c, "Haste").unwrap_or(HASTE_AT);
    c.records()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(id, r)| Some((id, float(r, at)?)))
        .collect()
}

/// Each record's `HibernationControl` `Distance` (a u16, metres), by id:
/// an object wakes when a player comes within [`HIBERNATION_WAKE`] x it,
/// flat (from the 360 code, research notes section 26; [`HIBERNATION_DEFAULT`]
/// without the component).
pub fn hibernation(c: &Component<'_>) -> HashMap<u32, f32> {
    let Some(at) = field_at(c, "Distance") else {
        return HashMap::new();
    };
    c.records()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(id, r)| {
            let b = r.get(at..at + 2)?;
            Some((id, f32::from(u16::from_le_bytes([b[0], b[1]]))))
        })
        .collect()
}

/// The templates whose objects are deleted as they hibernate, by id, and
/// for each whether a placed one is kept (its `HibernationControl`
/// `Flags` bit set; `NoDelOnHibernateIfPreplaced`). From the 360 code
/// (0x823FF5C0, its trigger on hibernation inferred): an object whose
/// record has `Flags` (+5 bit 7) goes to the removal queue (0x822567D0)
/// when it was spawned (guid bit 0x40000000) or its record lacks
/// `NoDelOnHibernateIfPreplaced` (+5 bit 6); see
/// [`deleted_on_hibernation`]. From samples: every `_DebrisPhysics`
/// template has `Flags` (96), 68 of the 567 `_PropPhysics` ones (weapons
/// and pickups kept when placed; projectiles and the parts props send
/// off, `detach`, `PropDestructTemplate`, not), 8 helicopters (the
/// deliveries') and no car, tank or boat.
pub fn hibernation_deletes(c: &Component<'_>) -> HashMap<u32, bool> {
    let bit = |name: &str| {
        let h = name_hash(name);
        c.fields
            .iter()
            .find(|f| f.name_hash == h)
            .map(|f| (usize::from(f.offset), f.bit_shift))
    };
    let (Some(flags), Some(keep)) = (bit("Flags"), bit("NoDelOnHibernateIfPreplaced")) else {
        return HashMap::new();
    };
    let on = |r: &[u8], (at, shift): (usize, u8)| r.get(at).is_some_and(|b| b >> shift & 1 == 1);
    c.records()
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, r)| on(r, flags))
        .map(|(id, r)| (id, on(r, keep)))
        .collect()
}

/// Whether an object hibernation deletes: its template's entry in
/// [`hibernation_deletes`] (`keep_placed`, `None` for a template without
/// `Flags`), and whether it was `spawned` rather than placed.
pub fn deleted_on_hibernation(keep_placed: Option<bool>, spawned: bool) -> bool {
    keep_placed.is_some_and(|keep| spawned || !keep)
}

/// An object's `HibernationControl` `Distance` without one, metres, and
/// how much farther than it a player wakes it in single player (the 360
/// code; split-screen doubles it).
pub const HIBERNATION_DEFAULT: f32 = 100.0;
pub const HIBERNATION_WAKE: f32 = 1.2;

/// How much farther than its wake radius a player must be before an awake
/// object goes back to sleep, metres (the 360 grid job's hysteresis,
/// 0x820D329C, read by `HibGrid_TestCellSlots` 0x8285B030).
pub const HIBERNATION_SLEEP_MARGIN: f32 = 7.0;

/// Whether an object whose template's `HibernationControl` `Distance` is
/// `distance` is awake next, `flat` metres (x, z) from the nearest player,
/// `awake` now: it wakes inside 1.2 x `distance` and sleeps again only past
/// that plus [`HIBERNATION_SLEEP_MARGIN`] (from the 360 code,
/// `HibGrid_TestCellSlots` 0x8285B030, single player).
pub fn hibernation_awake(awake: bool, flat: f32, distance: f32) -> bool {
    let wake = distance * HIBERNATION_WAKE;
    if awake {
        flat <= wake + HIBERNATION_SLEEP_MARGIN
    } else {
        flat < wake
    }
}

/// The distances, metres, inside which a template's model is asked for at
/// its finer quality levels: `HibernationControl` `Q2Distance`,
/// `Q1Distance` and `Q0Distance`, a byte each (record +2, +3, +4; from the
/// 360 code, `HibernationControl_Parse` 0x823F17D8, which also gives the
/// defaults 160, 60 and 20).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QualityDistances {
    pub q2: f32,
    pub q1: f32,
    pub q0: f32,
}

impl Default for QualityDistances {
    fn default() -> Self {
        Self {
            q2: 160.0,
            q1: 60.0,
            q0: 20.0,
        }
    }
}

/// Each record's [`QualityDistances`], by id. A field the component's
/// schema lacks takes its default.
pub fn quality_distances(c: &Component<'_>) -> HashMap<u32, QualityDistances> {
    let d = QualityDistances::default();
    let at = |name: &str| field_at(c, name);
    let (q2, q1, q0) = (at("Q2Distance"), at("Q1Distance"), at("Q0Distance"));
    let byte = |r: &[u8], at: Option<usize>, or: f32| {
        at.and_then(|a| r.get(a).copied()).map_or(or, f32::from)
    };
    c.records()
        .unwrap_or_default()
        .into_iter()
        .map(|(id, r)| {
            let q = QualityDistances {
                q2: byte(r, q2, d.q2),
                q1: byte(r, q1, d.q1),
                q0: byte(r, q0, d.q0),
            };
            (id, q)
        })
        .collect()
}

/// The quality band an object is in next (0 to 4), from the band it is in
/// (`old`), the flat (x, z) and 3D distances to the nearest player,
/// metres, its wake radius (1.2 x `HibernationControl` `Distance`), its
/// model's bounding radius and its [`QualityDistances`]. From the 360
/// code, `HibGrid_TestCellSlots` 0x8285B030 (single player, one viewer):
///
/// - past the wake radius plus [`HIBERNATION_SLEEP_MARGIN`]: 0 (asleep);
/// - past the wake radius but inside the margin: 1 if it has a band now,
///   else still 0;
/// - inside the wake radius, by the 3D distance `d` against each edge
///   (Q2, Q1, Q0, each plus the bounding radius), from the coarsest: past
///   an edge plus the margin is that edge's band (1 past Q2, 2 past Q1, 3
///   past Q0); inside the margin it keeps the finer band only if it is in
///   one now, so it goes coarser only once `d` is 7 m past the edge; inside
///   the Q0 edge it is 4.
pub fn quality_band(old: u8, flat: f32, d: f32, wake: f32, bound: f32, q: QualityDistances) -> u8 {
    let m = HIBERNATION_SLEEP_MARGIN;
    if flat >= wake + m {
        return 0;
    }
    if flat >= wake {
        return u8::from(old != 0);
    }
    // (edge, band past it with the margin, band inside it)
    for (edge, past) in [(q.q2, 1), (q.q1, 2), (q.q0, 3)] {
        let edge = edge + bound;
        if edge + m <= d {
            return past;
        }
        if edge <= d {
            return if old <= past { past } else { past + 1 };
        }
    }
    4
}

/// The quality level a band asks the object's model for: 4 - band, so
/// band 4 is level 0 (the archive's `_Q0` blocks, finest) and band 1 level
/// 3 (`_Q3`, coarsest); `None` for band 0, which releases the model (from
/// the 360 code, the frame update 0x8221E340 with `ObjModel_SetLevelTree`
/// 0x8226D6B0).
pub fn quality_level(band: u8) -> Option<u8> {
    (1..=4).contains(&band).then(|| 4 - band)
}

/// Where the field named `name` is in a record, by its hash.
fn field_at(c: &Component<'_>, name: &str) -> Option<usize> {
    let h = name_hash(name);
    c.fields
        .iter()
        .find(|f| f.name_hash == h)
        .map(|f| usize::from(f.offset))
}

fn word(r: &[u8], at: usize) -> Option<u32> {
    let b = r.get(at..at + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn float(r: &[u8], at: usize) -> Option<f32> {
    word(r, at).map(f32::from_bits).filter(|f| f.is_finite())
}

/// A list entry's weight: the install shows whole numbers (17 to 21, 100);
/// stored as a float they read as one, stored as an integer the float is
/// a tiny denormal, so the integer is taken.
fn weight_of(b: &[u8]) -> f32 {
    let w = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let f = f32::from_bits(w);
    if f.is_normal() && f > 0.0 {
        f
    } else {
        w as f32
    }
}

/// An area's traffic and passers-by: a `LineRegion` entity's outline with
/// its `PopulationDensity` record. Read off the install (2026-10-14, 281
/// records in 80 layers): each names a vehicle list and a people list
/// (`VehList_Mar_Outskirt_Act1`, `PedList_Mar_Outskirt_Act1`; or
/// `VehList_Blank` and `PedList_Blank`, in the `*_DeadTraffic` regions
/// round the mission sites), two counts, a `Priority` (5 to 100) and a
/// `faction`. Inferred from samples, not from the code: the first count
/// is how many vehicles are out (Maracaibo's city centre 8, its
/// outskirts 6, a dead region 1), the second how many people (the city
/// centre 20, the outskirts 2), and where regions overlap the one of
/// highest priority rules (the dead regions are 100, the island-wide
/// `mar_bigA` 5).
#[derive(Clone, Debug, PartialEq)]
pub struct DensityZone {
    pub entity: u32,
    pub name: String,
    /// The layer placing it, by name hash: a state layer
    /// (`vz_state_mar_outskirt_act1`) or a static sub-layer.
    pub layer: u32,
    pub static_layer: bool,
    /// Its outline on the ground (x, z), world space.
    pub outline: Vec<Vec2>,
    pub vehicles: u32,
    pub people: u32,
    /// The lists, by template id (0: none).
    pub vehicle_list: u32,
    pub people_list: u32,
    pub priority: u32,
    pub faction: u32,
}

impl DensityZone {
    /// Whether the column over (`x`, `z`) is inside.
    pub fn contains(&self, x: f32, z: f32) -> bool {
        let mut inside = false;
        let n = self.outline.len();
        for i in 0..n {
            let (a, b) = (self.outline[i], self.outline[(i + n - 1) % n]);
            if (a.y > z) != (b.y > z) && x < (b.x - a.x) * (z - a.y) / (b.y - a.y) + a.x {
                inside = !inside;
            }
        }
        inside
    }
}

/// The zone of `zones` that rules at (`x`, `z`): of those it is inside,
/// the one of highest priority (the lowest entity of equals).
pub fn zone_at<'a>(
    zones: impl IntoIterator<Item = &'a DensityZone>,
    x: f32,
    z: f32,
) -> Option<&'a DensityZone> {
    zones
        .into_iter()
        .filter(|zone| zone.contains(x, z))
        .min_by_key(|zone| (std::cmp::Reverse(zone.priority), zone.entity))
}

/// `PopulationDensity`'s fields by hash: the two counts (names not found
/// in 2- and 3-word guesses of a 450-word list), `VehicleSpawnList` and
/// `PedSpawnList` (names found by hash, 2026-10-15).
const DENSITY_VEHICLES: u32 = 0x263c_1369;
const DENSITY_PEOPLE: u32 = 0xc63c_9abc;
const DENSITY_VEHICLE_LIST: u32 = 0x77e8_38e4;
const DENSITY_PEOPLE_LIST: u32 = 0xafb4_5fd9;

/// A layer's traffic zones: its entities with `PopulationDensity` and a
/// `LineRegion`, whose outline `shape` reads from the region's hash (in
/// the entity's own space).
pub fn read_zones(
    layer: &Layer<'_>,
    layer_hash: u32,
    static_layer: bool,
    mut shape: impl FnMut(u32) -> Option<Vec<[f32; 2]>>,
) -> Vec<DensityZone> {
    let Some(c) = layer.component("PopulationDensity") else {
        return Vec::new();
    };
    let by_hash = |h: u32| {
        c.fields
            .iter()
            .find(|f| f.name_hash == h)
            .map(|f| usize::from(f.offset))
    };
    let at = [
        by_hash(DENSITY_VEHICLES),
        by_hash(DENSITY_PEOPLE),
        by_hash(DENSITY_VEHICLE_LIST),
        by_hash(DENSITY_PEOPLE_LIST),
        field_at(c, "Priority"),
        field_at(c, "faction"),
    ];
    let lines = layer.hashes("LineRegion");
    let placements = layer.placements();
    let names = layer.names();
    let mut out: Vec<DensityZone> = c
        .records()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(entity, r)| {
            let [v, p, vl, pl, pr, f] = at.map(|o| o.and_then(|o| word(r, o)).unwrap_or(0));
            let place = placements.get(&entity)?;
            let corners = shape(*lines.get(&entity)?)?;
            let (centre, q) = (
                Vec3::from(place.position),
                Quat::from_array(place.rotation).normalize(),
            );
            let outline = corners
                .iter()
                .map(|&[x, z]| {
                    let w = centre + q * Vec3::new(x, 0.0, z);
                    Vec2::new(w.x, w.z)
                })
                .collect();
            Some(DensityZone {
                entity,
                name: names.get(&entity).copied().unwrap_or("").to_owned(),
                layer: layer_hash,
                static_layer,
                outline,
                vehicles: v,
                people: p,
                vehicle_list: vl,
                people_list: pl,
                priority: pr,
                faction: f,
            })
        })
        .collect();
    out.sort_unstable_by_key(|z| z.entity);
    out
}

/// Picks an entry by weight; `roll` is in [0, 1).
pub fn pick(entries: &[(u32, f32)], roll: f32) -> Option<u32> {
    let total: f32 = entries.iter().map(|&(_, w)| w.max(0.0)).sum();
    if total <= 0.0 {
        return entries.first().map(|&(t, _)| t);
    }
    let mut left = roll.clamp(0.0, 0.999_999) * total;
    for &(t, w) in entries {
        let w = w.max(0.0);
        if left < w {
            return Some(t);
        }
        left -= w;
    }
    entries.last().map(|&(t, _)| t)
}

/// A passer-by is always kept within this flat distance of the viewer's
/// point, metres (`Population_KeepTest` 0x82263318, kind 0).
pub const PERSON_KEEP: f32 = 50.0;
/// Beyond this flat distance a passer-by is always taken, metres (0x82263318).
pub const PERSON_TAKE: f32 = 100.0;
/// Between the two, a passer-by is taken only when no player sees a ball
/// this wide round them, metres (0x82263318).
pub const PERSON_SEEN_BALL: f32 = 2.0;
/// Passers-by taken at most in one pass (`Population_DespawnPass`
/// 0x82263590).
pub const PERSON_MOST_TAKEN: usize = 2;
/// The far timer's ring: passers-by come out this far from the viewer,
/// metres (`SpawnTimer_Far` 0x8226A968: 62 + 8 x random).
pub const FAR_RING: (f32, f32) = (62.0, 70.0);

/// Whether a passer-by `flat` metres (x and z) from the viewer's point
/// goes, `seen` whether a player sees the ball round them. From the 360
/// code (`Population_KeepTest` 0x82263318, kind 0; that kind 0 is people
/// is inferred: vehicles are kinds 1 and 3): kept within [`PERSON_KEEP`],
/// taken beyond [`PERSON_TAKE`], between taken only unseen.
pub fn person_goes(flat: f32, seen: bool) -> bool {
    flat > PERSON_TAKE || (flat > PERSON_KEEP && !seen)
}

/// How often the far timer may place passers-by, seconds (`SpawnTimer_Far`
/// 0x8226A968: 0.1).
pub const FAR_RING_EVERY: f32 = 0.1;
/// How often the near timer may place them, seconds (`SpawnTimer_Near`
/// 0x8226AAD0: 0.5).
pub const NEAR_RING_EVERY: f32 = 0.5;
/// The near timer's ring, metres along the road from its probe
/// (0x8226AAD0: 8).
pub const NEAR_RING: f32 = 8.0;
/// How far ahead of her the near ring's probe is, metres, and how far
/// from it the road it takes may be (`ViewProbe_Near` 0x822659F0: 50 and
/// 40).
pub const NEAR_PROBE: f32 = 50.0;
pub const PROBE_ROAD: f32 = 40.0;
/// The least flat distance from every player a passer-by comes out,
/// metres (0x8226A438 hands 0x8226C618 35 for people; 0x8226BF00 refuses
/// nearer).
pub const PERSON_LEAST: f32 = 35.0;
/// The most a passer-by's spot may stand above the nearest player,
/// metres (0x8226BF00: 8).
pub const PERSON_MOST_RISE: f32 = 8.0;
/// No passers-by come out for a viewer afloat or flying this high or
/// higher above the ground, metres (`Population_TopUp` 0x82266090: 15).
pub const PEOPLE_LIFTED: f32 = 15.0;
/// The most passers-by placed in a frame (0x82266090: 10).
pub const PEOPLE_MOST_A_FRAME: usize = 10;

/// One ring a people timer asks for (one 0x8226A438 call): `count` more
/// people at most, `radius` metres along the roads from its middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PeopleRing {
    pub radius: f32,
    pub count: usize,
    /// The near ring (on the road by the probe ahead of her), else the far
    /// ring (round her).
    pub near: bool,
}

/// The two people timers of a viewer (0x8380ECD4, 0x8380ECE0).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PeopleTimers {
    far: f32,
    near: f32,
}

impl PeopleTimers {
    /// One frame of `Population_TopUp`'s people part for one viewer, while
    /// `short` people are still wanted: the far timer, then the near one
    /// for any still short, each at most 2 a call, at most
    /// [`PEOPLE_MOST_A_FRAME`] in all. `sparse` is the upkeep's sparse
    /// mode, `roll` gives random numbers 0..1 and `put` places up to a
    /// ring's count, saying how many came out. From the 360 code
    /// (0x82266090, 0x8226A968, 0x8226AAD0): a timer runs only while it is
    /// called; past its time it asks for its ring, then starts again at
    /// -0.25 x random seconds (-2 x random far, -1 x random near, when
    /// sparse). The far ring is 62 + 8 x random metres and holds one
    /// group, none a quarter of the time (a random 0 to 3 held to 1).
    pub fn step(
        &mut self,
        dt: f32,
        sparse: bool,
        short: usize,
        roll: &mut dyn FnMut() -> f32,
        put: &mut dyn FnMut(PeopleRing) -> usize,
    ) -> usize {
        let mut placed = 0;
        let left = |placed: usize| short.min(PEOPLE_MOST_A_FRAME).saturating_sub(placed);
        if left(placed) > 0 {
            self.far += dt;
            if self.far > FAR_RING_EVERY {
                let radius = FAR_RING.0 + (FAR_RING.1 - FAR_RING.0) * roll();
                let count = usize::from(roll() >= 0.25);
                if count > 0 {
                    placed += put(PeopleRing {
                        radius,
                        count,
                        near: false,
                    });
                }
                self.far = -roll() * if sparse { 2.0 } else { 0.25 };
            }
        }
        if left(placed) > 0 {
            self.near += dt;
            if self.near > NEAR_RING_EVERY {
                placed += put(PeopleRing {
                    radius: NEAR_RING,
                    count: 1,
                    near: true,
                });
                self.near = -roll() * if sparse { 1.0 } else { 0.25 };
            }
        }
        placed
    }
}

/// How many come out together at one spot: 1 or 2 (0x8226A438:
/// `rand % 2 + 1`), `roll` 0..1.
pub fn people_group(roll: f32) -> usize {
    1 + usize::from(roll >= 0.5)
}

/// How far apart the members of a group stand along the walkway, metres
/// (0x8226C618: 1.5 + 2 x random).
pub fn group_gap(roll: f32) -> f32 {
    1.5 + 2.0 * roll
}

/// Whether a passer-by may come out at a spot (0x8226C618 and
/// 0x8226BF00 with the people placer's flags 0xA): `flat` metres from the
/// nearest player, `rise` metres above them, `seen` whether a player
/// sees a ball round it, `from_viewer` its flat distance from the
/// viewer's point. It must be at least [`PERSON_LEAST`] off and no
/// farther than 400 m, no more than [`PERSON_MOST_RISE`] up, seen (flag
/// 8), and kept by the people's keep test ([`person_goes`]).
pub fn person_spot(flat: f32, rise: f32, seen: bool, from_viewer: f32) -> bool {
    (PERSON_LEAST..=crate::road_population::FARTHEST).contains(&flat)
        && rise <= PERSON_MOST_RISE
        && seen
        && !person_goes(from_viewer, seen)
}

#[cfg(test)]
mod tests {
    // 0x823FF5C0: only a template with `Flags` deletes; then a spawned
    // object always goes, a placed one unless `NoDelOnHibernateIfPreplaced`.
    #[test]
    fn hibernation_deletes_by_flags_then_spawned_or_not_kept() {
        use super::deleted_on_hibernation as del;
        assert!(!del(None, true) && !del(None, false));
        assert!(del(Some(false), true) && del(Some(false), false));
        assert!(del(Some(true), true) && !del(Some(true), false));
    }

    // A passer-by stays within 50 m, goes past 100 m, and between goes
    // only when nobody sees them (0x82263318).
    #[test]
    fn a_passer_by_goes_past_100_m_or_unseen_past_50() {
        use super::person_goes;
        assert!(!person_goes(49.0, false));
        assert!(!person_goes(50.0, false));
        assert!(!person_goes(80.0, true));
        assert!(person_goes(80.0, false));
        assert!(!person_goes(100.0, true));
        assert!(person_goes(100.5, true));
    }

    // The far timer asks once past 0.1 s for 62 to 70 m and one group,
    // then starts again at -0.25 x random; the near one asks past 0.5 s
    // for 8 m while some are still short (0x8226A968, 0x8226AAD0).
    #[test]
    fn the_people_timers_ask_for_their_rings() {
        use super::{PeopleRing, PeopleTimers};
        let mut t = PeopleTimers::default();
        let asks = std::cell::RefCell::new(Vec::new());
        let mut rolls = [0.5_f32, 0.9, 0.4].into_iter().cycle();
        let mut roll = || rolls.next().unwrap();
        let mut put = |r: PeopleRing| {
            asks.borrow_mut().push(r);
            0
        };
        assert_eq!(t.step(0.05, false, 3, &mut roll, &mut put), 0);
        assert_eq!(t.step(0.06, false, 3, &mut roll, &mut put), 0);
        {
            let asks = asks.borrow();
            assert_eq!(asks.len(), 1);
            assert_eq!(asks[0].radius, 66.0);
            assert_eq!((asks[0].count, asks[0].near), (1, false));
        }
        // Started again at -0.25 x 0.4.
        assert_eq!(t.far, -0.1);
        // The near ring is due once 0.5 s has run on its clock.
        for _ in 0..4 {
            t.step(0.1, false, 3, &mut roll, &mut put);
        }
        assert!(
            asks.borrow()
                .iter()
                .any(|a| a.near && a.radius == 8.0 && a.count == 1)
        );
        // Nobody short: neither timer runs.
        let before = (t.far, t.near);
        t.step(1.0, false, 0, &mut roll, &mut put);
        assert_eq!((t.far, t.near), before);
    }

    // A quarter of the time the far ring holds nobody (rand & 3, held to 1).
    #[test]
    fn the_far_ring_holds_nobody_a_quarter_of_the_time() {
        use super::{PeopleRing, PeopleTimers};
        let mut t = PeopleTimers::default();
        let mut asks = 0;
        let mut rolls = [0.0_f32, 0.2, 0.0].into_iter().cycle();
        let mut roll = || rolls.next().unwrap();
        let mut put = |r: PeopleRing| {
            if !r.near {
                asks += 1;
            }
            1
        };
        t.step(0.2, false, 1, &mut roll, &mut put);
        assert_eq!(asks, 0);
    }

    // A spot must be 35 to 400 m from her, at most 8 m above her, seen,
    // and kept by the keep test (0x8226C618, 0x8226BF00, 0x82263318).
    #[test]
    fn a_passer_by_comes_out_seen_35_m_off_or_more() {
        use super::person_spot;
        assert!(person_spot(66.0, 0.0, true, 66.0));
        assert!(!person_spot(66.0, 0.0, false, 66.0));
        assert!(!person_spot(30.0, 0.0, true, 30.0));
        assert!(!person_spot(66.0, 9.0, true, 66.0));
        assert!(person_spot(66.0, -20.0, true, 66.0));
        assert!(!person_spot(120.0, 0.0, true, 120.0), "taken past 100 m");
        assert_eq!(super::people_group(0.3), 1);
        assert_eq!(super::people_group(0.7), 2);
    }

    use super::*;

    /// The quality band a 2 m object with the default Q distances is in,
    /// coming nearer and going away (0x8285B030).
    #[test]
    fn quality_bands_follow_the_grid_job() {
        let q = QualityDistances::default();
        let band = |old, d| quality_band(old, d, d, 120.0, 2.0, q);
        // A 2 m object waking 119 m off (its wake radius 120 m) is already
        // inside Q2's edge, 162 m, so it wakes at band 2; with a 300 m wake
        // radius it wakes at band 1 (Q3).
        assert_eq!(band(0, 125.0), 0);
        assert_eq!(band(0, 119.0), 2);
        assert_eq!(quality_band(0, 299.0, 299.0, 300.0, 2.0, q), 1);
        let near = |old, d| quality_band(old, 10.0, d, 120.0, 2.0, q);
        assert_eq!(near(1, 161.0), 2);
        assert_eq!(near(2, 61.0), 3);
        assert_eq!(near(3, 21.0), 4);
        // Going away it keeps the finer band 7 m past each edge.
        assert_eq!(near(4, 28.9), 4);
        assert_eq!(near(4, 29.0), 3);
        assert_eq!(near(3, 68.9), 3);
        assert_eq!(near(3, 69.0), 2);
        assert_eq!(near(2, 168.9), 2);
        assert_eq!(near(2, 169.0), 1);
        // Inside an edge's margin from a coarser band it stays coarser.
        assert_eq!(near(1, 165.0), 1);
        assert_eq!(near(2, 25.0), 3);
        // A jump from Q0 into Q2's margin lands on Q2's band.
        assert_eq!(near(4, 165.0), 2);
        // Past the wake radius: band 1 inside the margin if it had a band,
        // asleep past it.
        assert_eq!(band(3, 124.0), 1);
        assert_eq!(band(0, 124.0), 0);
        assert_eq!(band(1, 127.0), 0);
        // Levels: 4 - band, none for band 0.
        let levels: Vec<_> = (0..=4).map(quality_level).collect();
        assert_eq!(levels, [None, Some(3), Some(2), Some(1), Some(0)]);
    }

    /// A truck's `Distance` 250: awake inside 300 m, asleep again only
    /// past 307 m (the 360's 7 m), and between the two it stays as it was.
    #[test]
    fn hibernation_wakes_inside_the_radius_and_sleeps_past_the_margin() {
        assert!(!hibernation_awake(false, 300.5, 250.0));
        assert!(hibernation_awake(false, 299.5, 250.0));
        assert!(hibernation_awake(true, 306.9, 250.0));
        assert!(!hibernation_awake(true, 307.1, 250.0));
        assert!(!hibernation_awake(false, 303.0, 250.0));
        // Without the component: 100 m, so 120 m and 127 m.
        assert!(hibernation_awake(false, 119.0, HIBERNATION_DEFAULT));
        assert!(!hibernation_awake(true, 128.0, HIBERNATION_DEFAULT));
    }

    #[test]
    fn weights_read_as_integers_or_floats() {
        assert_eq!(weight_of(&100u32.to_le_bytes()), 100.0);
        assert_eq!(weight_of(&17.5f32.to_bits().to_le_bytes()), 17.5);
    }

    #[test]
    fn an_entity_has_its_own_spawners_then_its_templates_by_name() {
        let s = Spawner {
            list: 1,
            seconds_per_cycle: 10.0,
            active_radius: 100.0,
            kind: 0,
            far: None,
            path_count: 0,
            path_spacing: 0.0,
            looks: Looks::default(),
        };
        let slot = |owner, name, state| SpawnerSlot {
            owner,
            group: 0,
            state,
            chance_not_active: 0,
            kind: 0,
            name,
            template: false,
        };
        // The template (0x8000_0001) has three, off in the data; the
        // entity (9) has its own of the second name.
        let template = [
            (s, slot(0x8000_0001, 0xa, 0)),
            (s, slot(0x8000_0001, 0xb, 0)),
            (s, slot(0x8000_0001, 0xc, 0)),
        ];
        let own = [(s, slot(9, 0xb, 1))];
        let all = entity_spawners(9, &own, &template);
        let names: Vec<u32> = all.iter().map(|(_, s)| s.name).collect();
        assert_eq!(names, [0xb, 0xa, 0xc]);
        assert!(all.iter().all(|(_, s)| s.owner == 9));
        assert!(!all[0].1.template && all[1].1.template && all[2].1.template);
        // The template's are off in the data: they wait for a script.
        assert!(all[0].1.sends_by_data());
        assert!(!all[1].1.sends_by_data() && !all[2].1.sends_by_data());
        let all = entity_spawners(9, &[], &template);
        assert_eq!(all.len(), 3);
        assert!(all.iter().all(|(_, s)| !s.sends_by_data()));
    }

    #[test]
    fn an_entitys_later_spawner_records_get_entities_of_their_own() {
        // A tower with two spawners, a house with three, one with one.
        let owners = [0x10, 0x20, 0x10, 0x20, 0x30, 0x20];
        let ids = spawn_entities(&owners, 0);
        assert_eq!(
            ids,
            [
                0x10,
                0x20,
                EXTRA_SPAWNERS,
                EXTRA_SPAWNERS + 1,
                0x30,
                EXTRA_SPAWNERS + 2
            ]
        );
        // The next layer's carry on after those given out.
        assert_eq!(spawn_entities(&[0x40, 0x40], 3), [0x40, EXTRA_SPAWNERS + 3]);
    }

    // Its owner's wake radius, less where its radius type asks its
    // `ActiveRadius`; never the leash (field 56, 1500 m on the path
    // spawners, which the port read as a reach until 2026-12-25).
    #[test]
    fn a_vehicle_spawner_reaches_as_far_as_its_owner_is_awake() {
        let mut t = crate::world::TrafficPoint {
            entity: 1,
            name: String::new(),
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            layer: None,
            static_layer: false,
            spawner: Spawner {
                list: 1,
                seconds_per_cycle: 10.0,
                active_radius: 0.0,
                kind: 0,
                far: Some(1500.0),
                path_count: 0,
                path_spacing: 0.0,
                looks: Looks::default(),
            },
            owner_distance: 200.0,
            placed: false,
            vehicles: Vec::new(),
            route: Vec::new(),
            haste: None,
        };
        assert_eq!(t.reach(), 200.0 * HIBERNATION_WAKE);
        t.spawner.looks.radius_type = 1;
        t.spawner.active_radius = 90.0;
        assert_eq!(t.reach(), 90.0);
        t.spawner.active_radius = 900.0;
        assert_eq!(t.reach(), 200.0 * HIBERNATION_WAKE);
    }

    #[test]
    fn seats_are_named_by_their_hash() {
        // The install's hashes.
        assert_eq!(seat_name(0xf8b8_325f), "seat_driver");
        assert_eq!(seat_name(0x1b21_7b8a), "seat_gunner_rearcenter");
        assert_eq!(seat_name(0xd055_9110), "d0559110");
    }

    #[test]
    fn the_zone_of_highest_priority_rules() {
        let square = |x0: f32, z0: f32, side: f32| {
            vec![
                Vec2::new(x0, z0),
                Vec2::new(x0 + side, z0),
                Vec2::new(x0 + side, z0 + side),
                Vec2::new(x0, z0 + side),
            ]
        };
        let zone = |entity, outline, priority| DensityZone {
            entity,
            name: String::new(),
            layer: 0,
            static_layer: false,
            outline,
            vehicles: 6,
            people: 2,
            vehicle_list: 0,
            people_list: 0,
            priority,
            faction: 0,
        };
        // An island-wide zone of 5 and a dead one of 100 inside it.
        let zones = [
            zone(1, square(0.0, 0.0, 1000.0), 5),
            zone(2, square(100.0, 100.0, 50.0), 100),
        ];
        assert_eq!(zone_at(&zones, 500.0, 500.0).map(|z| z.entity), Some(1));
        assert_eq!(zone_at(&zones, 120.0, 130.0).map(|z| z.entity), Some(2));
        assert_eq!(zone_at(&zones, -5.0, 10.0), None);
    }

    #[test]
    fn lanes_lie_in_metres_and_walkways_share_out_the_road() {
        // `commercial_road10`: nothing (5), traffic 8, walkway 4,
        // nothing (5).
        let road10 = RoadLanes {
            strips: [(3, 5.0), (0, 8.0), (1, 4.0), (3, 5.0)],
            direction: None,
        };
        let close = |a: &[f32], b: &[f32]| {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)
        };
        // Its lane 0 to 8 m out whatever the road's width (0x8223E508).
        assert!(close(&road10.traffic(), &[4.0]));
        assert_eq!(road10.traffic_strips(), [(0.0, 8.0)]);
        assert!(close(&road10.walkways(12.0), &[10.0]));
        // `commercial_road20`: median 4, traffic 7.5 and 7.5, walkway 4.
        let road20 = RoadLanes {
            strips: [(2, 4.0), (0, 7.5), (0, 7.5), (1, 4.0)],
            direction: None,
        };
        // The median lies across the line, 2 m to each side.
        assert!(close(&road20.traffic(), &[5.75, 13.25]));
        assert_eq!(road20.traffic_strips(), [(2.0, 9.5), (9.5, 17.0)]);
        assert!(close(&road20.walkways(23.0), &[21.0]));
        // A curb: four strips of nothing.
        let curb = RoadLanes {
            strips: [(3, 5.0); 4],
            direction: None,
        };
        assert!(curb.layout(1.0).is_empty());
    }

    #[test]
    fn picks_go_by_weight() {
        let list = [(1, 20.0), (2, 0.0), (3, 80.0)];
        assert_eq!(pick(&list, 0.0), Some(1));
        assert_eq!(pick(&list, 0.19), Some(1));
        assert_eq!(pick(&list, 0.21), Some(3));
        assert_eq!(pick(&list, 1.0), Some(3));
        assert_eq!(pick(&[], 0.5), None);
    }
}
