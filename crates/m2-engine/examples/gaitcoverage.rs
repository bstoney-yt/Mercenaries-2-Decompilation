//! Checks the gait clips the alpha picks against the on-foot animation
//! table's, for each hero and each `HumanAnimationSet` the templates
//! name, without running the game.
//!
//! ```text
//! cargo run --release -p m2-engine --example gaitcoverage -- "<install dir>"
//! ```
//!
//! For each character and gait it prints three picks:
//!
//! - `speed`: what the alpha picks by root speed
//!   ([`Locomotion::choose_where`]), from the clips the character's rig
//!   holds (a hero's: the shared blocks and the hero's own group; the
//!   people's: every clip on Jennifer's skeleton);
//! - `key`: what the alpha asks the table for, by the gait's key clip
//!   (its first row's handle, then the character's best row, preferring
//!   the key clip; [`table::character_clip`]);
//! - `360`: the table's rows for the handle the 360's locomotion node
//!   names (`Upright_*_Forward`, the node's list at 0x82B4DA98), with
//!   every clip of the best row (the 360 takes one at random, 82801508).
//!
//! and whether they agree: `same` when the key's pick is one of the 360
//! row's clips, `handle` when the key's first row names another handle
//! than the 360's, `none` when the table gives nothing. Ends with a
//! count. Prints names, hashes and numbers only.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use m2_assets::animation_table::{self as table, AnimationTable, Precedence};
use m2_assets::name_hash;
use m2_engine::anim::{BoundClip, Gait, Locomotion, Skeleton, load_clips_where};
use m2_engine::{Install, WorldIndex};

/// Jennifer's model: the people's rig.
const PEOPLE_MODEL: u32 = 0x15d8_9832;

/// The alpha's gait keys (m2-alpha `scene::GAIT_KEYS`).
const GAIT_KEYS: [(Gait, u32); 5] = [
    (Gait::Idle, 0x01ca_8a69),
    (Gait::Walk, 0x067a_b57f),
    (Gait::Run, 0x1091_2665),
    (Gait::Sprint, 0x076a_6136),
    (Gait::FullSprint, 0x50ab_fbf3),
];

/// Jennifer's fight slots and their key clips (m2-alpha
/// `FightClips::TABLE_KEYS`).
const SLOT_KEYS: [(&str, u32); 12] = [
    ("aim", 0x0163_f2aa),
    ("ready", 0x178a_5642),
    ("run", 0xe340_14c3),
    ("jump", 0xc846_e6fd),
    ("take-off", 0xdaf7_966f),
    ("standing take-off", 0x3aee_9ae8),
    ("land", 0xfe10_b04e),
    ("standing land", 0xbe97_1f8f),
    ("throw", 0xec6f_fa31),
    ("bash", 0xfe47_371e),
    ("low bash", 0x0ae1_9446),
    ("die", 0x479c_4a51),
];

/// The 360 locomotion node's handle for each moving gait, as the alpha's
/// gaits play them (`m2_engine::blend`): its jog is the alpha's run, its
/// run the alpha's sprint, its sprint the full sprint. The standing
/// mode's clips are not named by the node: `None`.
fn handle_360(gait: Gait) -> Option<&'static str> {
    match gait {
        Gait::Idle => None,
        Gait::Walk => Some("Upright_Walk_Forward"),
        Gait::Run => Some("Upright_Jog_Forward"),
        Gait::Sprint => Some("Upright_Run_Forward"),
        Gait::FullSprint => Some("Upright_Sprint_Forward"),
    }
}

const HEROES: [(&str, &str); 3] = [
    ("mattias", "mattias"),
    ("Jen", "jennifer"),
    ("Chris", "chris"),
];
const GROUP_PREFIX: &str = "characternameanimgroup_";

/// Whether a clip block is a hero's to use (m2-alpha `hero::block_for`):
/// shared, or the hero's own group, not another hero's.
fn block_for(path: &str, own: &str) -> bool {
    let path = path.to_ascii_lowercase();
    match path.find(GROUP_PREFIX) {
        None => true,
        Some(at) => {
            let rest = &path[at + GROUP_PREFIX.len()..];
            let named = HEROES.iter().any(|(_, h)| rest.starts_with(h));
            !named || rest.starts_with(own)
        }
    }
}

/// The best row's clips for handle `h` and `who` holding `class`, as
/// the 360 ranks them: the row [`table::handle_clip`] settles on, and
/// all its clips that fit.
fn row_360(
    t: &AnimationTable,
    h: u32,
    who: (u32, u32),
    class: u32,
    fits: &dyn Fn(u32) -> bool,
) -> Option<(usize, Precedence, Vec<u32>)> {
    let p = table::handle_clip(t, h, who, class, fits)?;
    let list = t.column(table::ANIMATION)?;
    let clips = t
        .list(p.row, list)
        .iter()
        .copied()
        .filter(|&c| fits(c))
        .collect();
    Some((p.row, p.by, clips))
}

#[derive(Default)]
struct Tally {
    same: usize,
    differ: usize,
    handle: usize,
    none: usize,
    speed_differs: usize,
}

#[allow(clippy::too_many_arguments)]
fn report(
    t: &AnimationTable,
    label: &str,
    who: (u32, u32),
    class: u32,
    clips: &[BoundClip],
    fits: &dyn Fn(u32) -> bool,
    speed: Option<&Locomotion>,
    keeps: bool,
    tally: &mut Tally,
) {
    let hash_of = |i: usize| clips[i].hash;
    let speed_of = |h: u32| {
        clips
            .iter()
            .find(|c| c.hash == h)
            .map_or("?".to_owned(), |c| format!("{:.2}", c.info.speed))
    };
    for (gait, key) in GAIT_KEYS {
        let by_speed = speed.and_then(|l| l.clips.get(&gait)).map(|&i| hash_of(i));
        let by_key = table::character_clip(t, key, who, class, fits);
        let first_handle =
            table::row_listing(t, key).and_then(|r| t.cell(r, t.column(table::HANDLE)?));
        let want = handle_360(gait).map(name_hash);
        let r360 = want.and_then(|h| row_360(t, h, who, class, fits));
        // Where the speed pick is listed: row, character name, class.
        let listed: Vec<String> = by_speed
            .map(|c| {
                let list = t.column(table::ANIMATION);
                let cell = |r: usize, n: &str| {
                    t.column(n)
                        .and_then(|col| t.cell(r, col))
                        .map_or("?".to_owned(), |v| format!("{v:08x}"))
                };
                (1..t.rows())
                    .filter(|&r| list.is_some_and(|l| t.list(r, l).contains(&c)))
                    .map(|r| {
                        format!(
                            "{r}:{}/{}/{}",
                            cell(r, table::HANDLE),
                            cell(r, table::CHARACTER_NAME),
                            cell(r, table::PRIMARY_EQUIPMENT_CLASS)
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        if label.starts_with("hero") {
            eprintln!(
                "{label} {}: speed pick listed in {}",
                format!("{gait:?}").to_lowercase(),
                listed.join(" ")
            );
        }

        // What the alpha plays: the table's, but Jennifer keeps her
        // footage-matched pick where the table gives another (not for the
        // full sprint, which has none of hers).
        let table_pick = by_key.as_ref().map(|k| k.clip);
        let alpha = match (keeps && gait != Gait::FullSprint, table_pick) {
            (true, Some(k)) if by_speed.is_some() && by_speed != Some(k) => by_speed,
            (_, k) => k.or(by_speed),
        };
        if by_speed.is_some() && by_speed != alpha {
            tally.speed_differs += 1;
        }
        let verdict = match (alpha, &r360, want) {
            (_, _, Some(w)) if first_handle != Some(w) => {
                tally.handle += 1;
                "handle"
            }
            (None, _, _) => {
                tally.none += 1;
                "none"
            }
            (Some(a), Some((_, _, list)), _) if list.contains(&a) => {
                tally.same += 1;
                "same"
            }
            (Some(a), None, None) if table_pick == Some(a) => {
                tally.same += 1;
                "same"
            }
            _ => {
                tally.differ += 1;
                "differ"
            }
        };

        let shown = |h: Option<u32>| h.map_or("none".to_owned(), |h| format!("{h:08x}"));
        println!(
            "{label}\t{}\t{}\tspeed {} ({} m/s)\tkey {} {}\talpha {}\t360 {}\t{verdict}",
            format!("{gait:?}").to_lowercase(),
            shown(first_handle),
            shown(by_speed),
            by_speed.map_or("-".to_owned(), speed_of),
            shown(by_key.as_ref().map(|k| k.clip)),
            by_key
                .as_ref()
                .map_or(String::new(), |k| format!("row {} {:?}", k.row, k.by)),
            shown(alpha),
            match (&r360, want) {
                (_, None) => "-".to_owned(),
                (None, Some(w)) => format!("{w:08x}: none"),
                (Some((row, by, list)), Some(w)) => format!(
                    "{w:08x} row {row} {by:?} [{}]",
                    list.iter()
                        .map(|c| format!("{c:08x} {} m/s", speed_of(*c)))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            }
        );
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: gaitcoverage <install dir>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let world = WorldIndex::build(&mut source)?;
    let db = &world.template_db;
    let t = AnimationTable::parse(
        &source.asset(table::CHARACTER_ANIMATIONS, table::ANIMATION_TABLE_TYPE)?,
    )?;
    let mut tally = Tally::default();
    println!("who\tgait\tkey row handle\tspeed pick\tkey pick\talpha plays\t360 row\tverdict");

    // The heroes: their own model, the shared clips and their own group.
    for (template, own) in HEROES {
        let model = db
            .get(template)
            .and_then(|i| i.model)
            .unwrap_or(PEOPLE_MODEL);
        let who = db
            .animation_set(template)
            .unwrap_or((name_hash("Hero"), name_hash(own)));
        let skeleton = Skeleton::from_nodes(&source.model(model)?.parse()?.nodes);
        let index = source.archive().index();
        let allowed: HashSet<u32> = index
            .assets()
            .iter()
            .filter(|a| index.type_hash(a) == m2_assets::animation::ANIMATION_TYPE)
            .filter(|a| block_for(&index.blocks()[usize::from(a.block)].path, own))
            .map(|a| a.name_hash)
            .collect();
        let clips = load_clips_where(&mut source, &skeleton, |_| true)?;
        // Jennifer's gaits were matched by speed from every clip.
        let jennifer = own == "jennifer";
        let speed = if jennifer {
            Locomotion::choose(&clips)
        } else {
            Locomotion::choose_where(&clips, |i| allowed.contains(&clips[i].hash))
        };
        let on_rig: HashSet<u32> = clips
            .iter()
            .map(|c| c.hash)
            .filter(|h| jennifer || allowed.contains(h))
            .collect();
        let fits = |c: u32| on_rig.contains(&c);
        eprintln!(
            "{template}: model {model:08x}, set {:08x} {:08x}, {} clips fit, {} usable",
            who.0,
            who.1,
            clips.len(),
            on_rig.len()
        );
        report(
            &t,
            &format!("hero {template}"),
            who,
            table::RIFLE,
            &clips,
            &fits,
            speed.as_ref(),
            jennifer,
            &mut tally,
        );
    }

    // Jennifer's fight slots: each slot's key clip (her pick by name,
    // the likeliest of its list; m2-alpha `FightClips::TABLE_KEYS`)
    // against what the table gives her: by the slot's action's handle
    // where the 360 code names the action (`hero_action::SLOT_ACTIONS`),
    // else by the key's first row.
    {
        let actions =
            AnimationTable::parse(&source.asset(table::ACTIONS, table::ANIMATION_TABLE_TYPE)?)?;
        let model = db.get("Jen").and_then(|i| i.model).unwrap_or(PEOPLE_MODEL);
        let who = db
            .animation_set("Jen")
            .unwrap_or((name_hash("Hero"), name_hash("Jennifer")));
        let skeleton = Skeleton::from_nodes(&source.model(model)?.parse()?.nodes);
        let clips = load_clips_where(&mut source, &skeleton, |_| true)?;
        let on_rig: HashSet<u32> = clips.iter().map(|c| c.hash).collect();
        let fits = |c: u32| on_rig.contains(&c);
        let (mut same, mut differ, mut none) = (0, 0, 0);
        for (slot, key) in SLOT_KEYS {
            let handle = m2_engine::hero_action::slot_action(slot)
                .and_then(|a| table::action_handle(&actions, a.stance, a.action));
            let pick = match handle {
                Some(h) => table::handle_clip(&t, h, who, table::RIFLE, fits),
                None => table::character_clip(&t, key, who, table::RIFLE, fits),
            };
            let verdict = match &pick {
                None => {
                    none += 1;
                    "none"
                }
                Some(p) if p.clip == key => {
                    same += 1;
                    "same"
                }
                Some(_) => {
                    differ += 1;
                    "differ"
                }
            };
            println!(
                "slot Jen	{slot}	key {key:08x}	{}	{verdict}",
                pick.map_or("table none".to_owned(), |p| format!(
                    "table {:08x} row {} {:?} handle {:08x}{}",
                    p.clip,
                    p.row,
                    p.by,
                    p.handle,
                    if handle.is_some() { " (action)" } else { "" }
                ))
            );
        }
        eprintln!("Jennifer's slots: {same} same, {differ} differ, {none} none");
    }

    // The people: Jennifer's skeleton and every clip, picked by speed,
    // then by the table for each set (m2-alpha `Rig::for_character`).
    let skeleton = Skeleton::from_nodes(&source.model(PEOPLE_MODEL)?.parse()?.nodes);
    let clips = load_clips_where(&mut source, &skeleton, |_| true)?;
    let speed = Locomotion::choose(&clips);
    let on_rig: HashSet<u32> = clips.iter().map(|c| c.hash).collect();
    let fits = |c: u32| on_rig.contains(&c);
    let mut sets: BTreeSet<(u32, u32)> = db.human_sets.values().copied().collect();
    sets.insert((0, 0));
    eprintln!("people: {} sets (with the blank one)", sets.len());
    for who in sets {
        for (class, cname) in [(table::RIFLE, "rifle"), (table::UNARMED, "unarmed")] {
            report(
                &t,
                &format!("set {:08x} {:08x} {cname}", who.0, who.1),
                who,
                class,
                &clips,
                &fits,
                speed.as_ref(),
                false,
                &mut tally,
            );
        }
    }
    eprintln!(
        "gaits: {} same, {} differ, {} on another handle, {} none; {} where the alpha's final pick is not the speed pick",
        tally.same, tally.differ, tally.handle, tally.none, tally.speed_differs
    );
    Ok(())
}
