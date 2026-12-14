//! Runs one of the object scripts the port runs (`OBJECT_SCRIPTS`) of
//! your own installation headless: counts the layer entities it runs on,
//! loads their layers, lets time pass, and prints how many markers the
//! scripts put up and what failed.
//!
//! ```text
//! cargo run -p m2-game --example objscript -- <vz.wad> <module>
//! ```
//!
//! For `crate` it then stands the player beside the first one, hangs it
//! on a winch, lets it go and destroys it, printing the marker count
//! after each. For `collectable` it stands her beside the first one and
//! takes its context action; for `pmcgate` and `repairpad` it counts
//! what they ask of the first one. For `paradroplocation` it stands her
//! by the first location and prints the flyby it asks for; for
//! `paradrop` (or `paratrooper`) it puts the paradrop plane (an optional
//! third argument names its template) 100 m over her, counts the men it
//! drops in 20 s, sets their health to 0 and counts the soldiers put in
//! their places.
//! For `AntiAir` it spawns a crewed
//! `M113 AA (VZ) (Driver)` where the first stands, comes near it, has it
//! lock on her and fire, and counts the radar calls the scripts make
//! (`antiair:` lines). For `Goal` it stands her beside the first,
//! moves it into the goal's boundary (`LR_Goal`) and prints her cash
//! before and after and whether the goal was removed. For `Laptop` it
//! stands her beside the first and
//! has her pick it up, printing the marker count and what it says
//! (headless there is no PDA: the HUD's). For `autogunship` it flies the gunship over her
//! with a hostile vehicle near her and prints the shells it fires
//! (`gunship:` lines). For `C4` and `beacon` it throws one (`C4
//! Projectile`, `ammo_designator_beacon`), leaves it 3 s and takes it
//! away, printing what the scripts ask of it (`thrown:` lines).
//! For a `tree_` script it makes an island tree of a template that runs
//! it, burns it down and prints the material animations it plays. Prints
//! names, counts and the scripts' errors only.

use std::fs::File;
use std::io::BufReader;

use m2_assets::WadArchive;
use m2_game::api::Command;
use m2_game::mission::{GameData, HomingKind, HomingPost, Mission, OBJECT_SCRIPTS};
use m2_game::vehicle_state::VehicleCommand;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(wad), Some(module)) = (args.first(), args.get(1)) else {
        return Err("usage: objscript <vz.wad> <module>".into());
    };
    let Some((name, hash)) = OBJECT_SCRIPTS
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(module))
    else {
        return Err(format!("{module} is not a script the port runs").into());
    };
    let mut archive = WadArchive::open(BufReader::new(File::open(wad)?))?;
    let data = GameData::read(&mut archive)?;
    let mut on: Vec<(String, u32, [f32; 3])> = Vec::new();
    for (layer, entities) in &data.layers {
        for e in entities.iter().filter(|e| e.script == Some(*hash)) {
            on.push((layer.clone(), e.guid, e.at));
        }
    }
    // What they are: template and the data the engine hands the script.
    let mut kinds: std::collections::BTreeMap<(String, Option<u32>), u32> = Default::default();
    for e in data
        .layers
        .values()
        .flatten()
        .filter(|e| e.script == Some(*hash))
    {
        let t = e.template.clone().unwrap_or_else(|| e.name.clone());
        *kinds.entry((t, e.script_data)).or_default() += 1;
    }
    for ((t, d), n) in &kinds {
        println!("  {n} x {t} (data {d:?})");
    }
    let mut layers: Vec<&str> = on.iter().map(|(l, _, _)| l.as_str()).collect();
    layers.dedup();
    println!(
        "{} entities run {name}, in {} layers",
        on.len(),
        layers.len()
    );
    let mut mission = Mission::new(data, "Mattias", [0.0, 0.0, 0.0])?;
    mission.set_hero("Mattias", "mattias", 120.0);
    mission.start();
    mission.take_log();
    let markers = |m: &Mission| m.world().borrow().hud.markers.len();
    let before = markers(&mission);
    for layer in &layers {
        mission.preload(layer);
    }
    let mut failures = 0;
    let mut run = |m: &mut Mission, seconds: f64| {
        let end = m.now() + seconds;
        while m.now() < end {
            m.tick(0.25);
            m.take_commands();
            for line in m.take_log() {
                if line
                    .to_ascii_lowercase()
                    .contains(&name.to_ascii_lowercase())
                {
                    failures += 1;
                    if failures <= 10 {
                        println!("{line}");
                    }
                }
            }
        }
    };
    run(&mut mission, 3.0);
    println!(
        "markers: {before} before, {} once loaded",
        markers(&mission)
    );
    if name.eq_ignore_ascii_case("crate")
        && let Some(&(_, first, at)) = on.first()
    {
        // Beside it, so that it is awake.
        mission.put_player([at[0] + 5.0, at[1], at[2]]);
        run(&mut mission, 1.0);
        println!("markers beside the first: {}", markers(&mission));
        mission.set_winched(first, Some(0x7777));
        run(&mut mission, 1.0);
        println!("markers with one on a winch: {}", markers(&mission));
        mission.set_winched(first, None);
        run(&mut mission, 1.0);
        println!("markers with it let go: {}", markers(&mission));
        mission.kill(first);
        run(&mut mission, 1.0);
        println!("markers with it destroyed: {}", markers(&mission));
    }
    if name.eq_ignore_ascii_case("collectable")
        && let Some(&(_, first, at)) = on.first()
    {
        let offered = |m: &Mission| m.context_text(first).unwrap_or_else(|| "none".into());
        let alive = |m: &Mission| m.world().borrow().objects.get(&first).map(|o| o.alive);
        mission.put_player([at[0] + 1.0, at[1], at[2]]);
        run(&mut mission, 1.0);
        println!(
            "beside the first: offered {}, alive {:?}; {} offered in all",
            offered(&mission),
            alive(&mission),
            mission.context_actions().len()
        );
        mission.take_context_action(first);
        run(&mut mission, 1.0);
        println!(
            "taken: offered {}, alive {:?}",
            offered(&mission),
            alive(&mission)
        );
    }
    if name.eq_ignore_ascii_case("Goal")
        && let Some(&(_, ball, at)) = on.first()
    {
        // Beside it, so that it wakes and sets up its goal; then into the
        // goal's boundary (`LR_Goal`).
        mission.put_player([at[0] + 3.0, at[1], at[2]]);
        run(&mut mission, 1.0);
        let goal = mission.world().borrow().by_name("LR_Goal");
        let cash = |m: &Mission| m.world().borrow().cash;
        let before = cash(&mission);
        println!("beside it: the goal LR_Goal is {goal:?}");
        if let Some(goal) = goal {
            let to = mission
                .world()
                .borrow()
                .objects
                .get(&goal)
                .map(|o| *o.position);
            if let Some(to) = to {
                mission.place(ball, to, 0.0);
            }
            run(&mut mission, 1.0);
            println!(
                "in the goal: cash {before} -> {}, goal still there: {}",
                cash(&mission),
                mission.world().borrow().objects.contains_key(&goal),
            );
        }
    }
    if name.eq_ignore_ascii_case("Laptop")
        && let Some(&(_, first, at)) = on.first()
    {
        // Beside it, so that it wakes and puts its blip up; then the hero
        // picks it up (`WeaponEvent` "pickup"), as the game raises it.
        mission.put_player([at[0] + 2.0, at[1], at[2]]);
        run(&mut mission, 1.0);
        println!("markers beside the first: {}", markers(&mission));
        mission.weapon_event(m2_game::mission::PLAYER, "pickup", first);
        let mut said = Vec::new();
        for _ in 0..4 {
            mission.tick(0.25);
            said.extend(
                mission
                    .take_log()
                    .into_iter()
                    .filter(|l| l.contains("print")),
            );
        }
        println!("picked up: {said:?}");
    }
    if name.starts_with("tree_") {
        // An island tree of a template that runs it, burnt down: what
        // its script plays.
        let template = mission
            .world()
            .borrow()
            .template_scripts
            .iter()
            .find(|(_, (s, _))| s == hash)
            .map(|(t, _)| t.clone());
        println!("a template that runs it: {template:?}");
        if let Some(template) = template {
            let tree = 0xf001_0002;
            mission.put_player([3.0, 0.0, 0.0]);
            let adopted = mission.adopt_scripted(tree, &template, [0.0; 3]);
            // As a burnt tree's part machines go (`m2_engine::part_runner`):
            // a palm's trunk, then a canopy's crown, `Slice00`.
            let trunk = 0x501d_5fd7; // the palm's trunk part's node
            let crown = m2_assets::name_hash("Slice00");
            for (machine, state) in [
                (trunk, 0x0753_c8f7),
                (trunk, 0x0046_41a5),
                (crown, 0x3cc4_e770),
                (crown, 0x0753_c8f7),
            ] {
                mission.object_state_changed(tree, machine, state);
            }
            let mut played = Vec::new();
            for _ in 0..8 {
                mission.tick(0.25);
                for c in mission.take_commands() {
                    if let Command::MaterialAnimation { name, looped, .. } = c {
                        played.push((name, looped));
                    }
                }
            }
            println!("adopted {adopted}; burnt down, it plays {played:?}");
        }
    }
    if name.eq_ignore_ascii_case("AntiAir")
        && let Some(&(_, _, at)) = on.first()
    {
        antiair(&mut mission, at, &mut run)?;
    }
    if ["pmcgate", "repairpad"].contains(&name.to_ascii_lowercase().as_str())
        && let Some(&(_, first, at)) = on.first()
    {
        // Beside the first, for four seconds: what the scripts ask of it.
        mission.put_player([at[0] + 5.0, at[1], at[2]]);
        let (mut opened, mut parts) = (0, 0);
        let end = mission.now() + 4.0;
        while mission.now() < end {
            mission.tick(0.25);
            for c in mission.take_commands() {
                match c {
                    Command::OpenGate(g) if g == first => opened += 1,
                    Command::Vehicle(VehicleCommand::Part { vehicle, on, .. })
                        if vehicle == first && on =>
                    {
                        parts += 1;
                    }
                    _ => {}
                }
            }
        }
        println!("beside the first: {opened} gate openings, {parts} parts turned on");
    }
    if name.eq_ignore_ascii_case("pursuitcopter") {
        // One comes in as a pursuit's air unit does: 350 m off her, 70 m up.
        let template = args
            .get(2)
            .map_or("Alouette3 Transport (VZ) (Pursuit)", String::as_str);
        mission.put_player([100.0, 0.0, 100.0]);
        let copter = mission.spawn(template, [450.0, 70.0, 100.0]);
        println!("spawned {template}: {copter:?}");
        let mut seen: Vec<String> = Vec::new();
        let end = mission.now() + 20.0;
        while mission.now() < end {
            mission.tick(0.25);
            for c in mission.take_commands() {
                let text = format!("{c:?}");
                let short: String = text.chars().take(150).collect();
                if !matches!(c, Command::Spawn { .. }) || seen.len() < 12 {
                    seen.push(format!("t={:.2} {short}", mission.now()));
                }
            }
            for line in mission.take_log() {
                if seen.len() < 60 {
                    seen.push(format!(
                        "log {}",
                        line.chars().take(150).collect::<String>()
                    ));
                }
            }
        }
        // The game reports the landing, as m2-alpha does once it is down.
        let pilot = copter.and_then(|c| mission.world().borrow().driver_of(c));
        if let Some(p) = pilot {
            mission.arrived(p, [100.0, 0.0, 100.0]);
            seen.push(format!("t={:.2} arrived {p}", mission.now()));
            let end = mission.now() + 10.0;
            while mission.now() < end {
                mission.tick(0.25);
                for c in mission.take_commands() {
                    let short: String = format!("{c:?}").chars().take(150).collect();
                    seen.push(format!("t={:.2} {short}", mission.now()));
                }
            }
        }
        let exists = copter.is_some_and(|c| mission.world().borrow().objects.contains_key(&c));
        seen.push(format!("copter still in the scripts' world: {exists}"));
        for s in seen.iter().rev().take(40).rev() {
            println!("{s}");
        }
    }
    if name.eq_ignore_ascii_case("dropoff")
        && let Some(&(_, first, at)) = on.first()
    {
        dropoff(&mut mission, first, at);
    }
    if name.eq_ignore_ascii_case("islandfortress")
        && let Some(&(_, first, at)) = on.first()
    {
        fortress(&mut mission, first, at, args.get(2).map(String::as_str))?;
    }
    if name.eq_ignore_ascii_case("autogunship") {
        let level = args.get(3).is_some_and(|a| a == "level");
        autogunship(&mut mission, args.get(2).map(String::as_str), level)?;
    }
    if name.eq_ignore_ascii_case("paradroplocation") {
        // What the locations fly once awake: stood beside the first.
        if let Some(&(_, _, at)) = on.first() {
            mission.put_player([at[0] + 5.0, at[1], at[2]]);
        }
        let end = mission.now() + 2.0;
        while mission.now() < end {
            mission.tick(0.25);
            for c in mission.take_commands() {
                if let Command::Flyby {
                    what,
                    from,
                    to,
                    speed,
                    ..
                } = c
                {
                    println!("flyby of {what:?} from {from:.0?} to {to:.0?} at {speed} m/s");
                }
            }
        }
    }
    if name.eq_ignore_ascii_case("paradrop") || name.eq_ignore_ascii_case("paratrooper") {
        paradrop(&mut mission, args.get(2).map(String::as_str));
    }
    if ["c4", "beacon"].contains(&name.to_ascii_lowercase().as_str()) {
        thrown(&mut mission, name);
    }
    if name.eq_ignore_ascii_case("mine") {
        mines(&mut mission, &on, &mut run);
    }
    if name.eq_ignore_ascii_case("proximitymine") {
        planted(&mut mission);
    }
    println!("{name} lines logged: {failures}");
    Ok(())
}

/// `dropoff`: she stands 20 m from the first drop point for 70 s (its
/// wait is 30 to 60 s). Prints what the scripts spawn and fly there and
/// their errors (`dropoff:` lines).
fn dropoff(mission: &mut Mission, first: u32, at: [f32; 3]) {
    let name = mission
        .world()
        .borrow()
        .objects
        .get(&first)
        .map(|o| o.name.clone());
    println!("dropoff: {first:#x} {name:?} at {at:?}");
    mission.put_player([at[0] + 20.0, at[1], at[2]]);
    mission.take_commands();
    mission.take_log();
    let start = mission.now();
    let mut shown = 0;
    while mission.now() < start + 70.0 {
        mission.tick(0.25);
        for c in mission.take_commands() {
            let line = match &c {
                Command::Spawn { what, position, .. } => format!("spawn {what} at {position:.0?}"),
                Command::Goal { .. } => format!("{c:?}").chars().take(140).collect(),
                _ => continue,
            };
            if shown < 20 {
                shown += 1;
                println!("dropoff: t={:.1} {line}", mission.now() - start);
            }
        }
        for l in mission.take_log() {
            if l.contains("rror") || l.contains("Dropoff") || l.contains("DropOff") {
                println!("dropoff: log {}", l.chars().take(160).collect::<String>());
            }
        }
    }
}

/// The paradrop plane (`template`, the Allied one by default) put 100 m
/// over her: counts the paratroopers it drops in 20 s, then has each
/// land hurt (health 0, as a deadly fall leaves him) and counts the
/// soldiers put in their places.
fn paradrop(mission: &mut Mission, template: Option<&str>) {
    let template = template.unwrap_or("Support Vehicle (Paradrop_AL)");
    mission.put_player([0.0, 0.0, 0.0]);
    let plane = mission.spawn(template, [0.0, 100.0, 0.0]);
    println!("spawned {template}: {plane:?}");
    let mut jumpers: Vec<(u32, String, [f32; 3])> = Vec::new();
    let end = mission.now() + 20.0;
    while mission.now() < end {
        mission.tick(0.25);
        for c in mission.take_commands() {
            if let Command::Spawn {
                guid,
                what,
                position,
                ..
            } = c
            {
                jumpers.push((guid, what, position));
            }
        }
    }
    println!("{} dropped in 20 s", jumpers.len());
    for (_, what, at) in jumpers.iter().take(3) {
        println!("  {what} at {at:.1?}");
    }
    let mut soldiers: Vec<String> = Vec::new();
    let mut removed = 0;
    for &(guid, ..) in &jumpers {
        mission.set_health(guid, 0.0);
    }
    let end = mission.now() + 2.0;
    while mission.now() < end {
        mission.tick(0.25);
        for c in mission.take_commands() {
            match c {
                Command::Spawn { what, .. } => soldiers.push(what),
                Command::Remove(_) => removed += 1,
                _ => {}
            }
        }
    }
    soldiers.dedup();
    println!("landed: {removed} jumpers removed, soldiers put in: {soldiers:?}");
}

/// The island fortress's part whose `DestroyMsg` its script waits for.
const FORTRESS_PART: u32 = 0xcf37_044a;

/// For `islandfortress`: the first fortress's node and object health; its
/// part `cf37044a` destroyed by `ObjectState.SendDamage` of 1; where its
/// model's state machine sends that part on `DestroyMsg` (with `<install
/// dir>` given: the model is read from it), told to the script's
/// `OnStateChange`; then the script's slices coming down over time, and
/// whether the whole fortress was destroyed.
fn fortress(mission: &mut Mission, guid: u32, at: [f32; 3], install: Option<&str>) -> Result<()> {
    mission.put_player([at[0] + 40.0, at[1], at[2]]);
    let status = |m: &Mission| {
        let mut w = m.world().borrow_mut();
        w.node_table(guid);
        let (health, most, alive) = w
            .objects
            .get(&guid)
            .map_or((0.0, 0.0, false), |o| (o.health, o.max_health, o.alive));
        let (left, nodes) = w.node_table(guid).map_or((0, 0), |t| {
            (
                t.entries().iter().filter(|e| e.health > 0).count(),
                t.entries().len(),
            )
        });
        format!(
            "object health {health:.1}/{most:.1}, alive {alive}, nodes with health {left}/{nodes}"
        )
    };
    // Every object of the scripts' world named for a fortress, as
    // `--part-destroy-check`'s find step sees them: alive, its node count
    // (none: no table), its health.
    {
        let mut w = mission.world().borrow_mut();
        let named: Vec<(u32, String, bool)> = w
            .objects
            .iter()
            .filter(|(_, o)| o.name.to_ascii_lowercase().contains("fortress"))
            .map(|(g, o)| (*g, o.name.clone(), o.alive))
            .collect();
        for (g, name, alive) in named {
            let nodes = w.node_table(g).map(|t| t.entries().len());
            let health = w.objects.get(&g).map_or(0.0, |o| o.health);
            println!(
                "named for a fortress: {g:#x} {name:?}, alive {alive}, nodes {nodes:?}, health {health}"
            );
        }
    }
    // The find step's choice: before cbb88d6e's successor, the first
    // object (in the map's order, which each run draws anew) named for a
    // fortress, kept only if it had node health; now the islandfortress
    // entity of the first layer that has one.
    {
        let mut w = mission.world().borrow_mut();
        let first = w
            .objects
            .iter()
            .find(|(_, o)| o.alive && o.name.to_ascii_lowercase().contains("fortress"))
            .map(|(g, _)| *g);
        let old = first.filter(|g| w.node_table(*g).is_some());
        println!("old find step: first named {first:x?}, picked {old:x?}");
        let new = mission
            .entity_with_script(m2_game::mission::ISLAND_FORTRESS)
            .map(|(_, g, _)| g)
            .filter(|g| w.objects.get(g).is_some_and(|o| o.alive))
            .filter(|g| w.node_table(*g).is_some());
        println!("new find step: picked {new:x?}");
    }
    // What `--part-destroy-check` falls back on while the fortress isn't
    // in the scripts' world: its layer entity, found by its script.
    println!(
        "fortress layer entity: {:?}",
        mission.entity_with_script(m2_game::mission::ISLAND_FORTRESS)
    );
    println!("fortress {guid:#x}: {}", status(mission));
    let template = mission
        .world()
        .borrow()
        .placed_as
        .get(&guid)
        .cloned()
        .unwrap_or_default();
    let state = match install {
        Some(root) => part_state(root, &template)?,
        None => None,
    };
    // `--part-destroy-check`'s state path on the CPU: every node's
    // DestroyMsg, in table order, through the part runner, applied a step
    // later as the game applies it.
    if let Some(root) = install {
        let nodes: Vec<u32> = mission
            .world()
            .borrow_mut()
            .node_table(guid)
            .map(|t| t.entries().iter().map(|e| e.node).collect())
            .unwrap_or_default();
        apply_on_cpu(root, &template, guid, &nodes)?;
    }
    mission
        .run(
            &format!(
                "ObjectState.SendDamage(Sys.StringToGuid('{guid:#x}'), \
                 Sys.StringToGuid('{FORTRESS_PART:#x}'), 1)"
            ),
            "fortress part",
        )
        .map_err(|e| e.to_string())?;
    let messages: Vec<String> = mission
        .take_commands()
        .into_iter()
        .filter_map(|c| match c {
            Command::NodeDamage { node, message, .. } => Some(format!("{node:#x}:{message:x?}")),
            _ => None,
        })
        .collect();
    println!(
        "part {FORTRESS_PART:#x} sent 1: messages {messages:?}; {}",
        status(mission)
    );
    match state {
        Some(s) => {
            println!("model: DestroyMsg sends part {FORTRESS_PART:#x} to state {s:#x}");
            mission.object_state_changed(guid, FORTRESS_PART, s);
        }
        None => println!("model: no DestroyMsg state found for part {FORTRESS_PART:#x}"),
    }
    let (mut kills, mut destroyed_at) = (0, None);
    let end = mission.now() + 120.0;
    while mission.now() < end {
        mission.tick(0.25);
        for c in mission.take_commands() {
            match c {
                Command::NodeDamage {
                    message: Some(_), ..
                } => kills += 1,
                Command::Kill(g) if g == guid && destroyed_at.is_none() => {
                    destroyed_at = Some(mission.now());
                }
                _ => {}
            }
        }
        mission.take_log();
    }
    println!(
        "after 120 s: {kills} node messages, {}; {}",
        status(mission),
        destroyed_at.map_or("not destroyed".into(), |t| format!(
            "destroyed (Kill at t={t:.1})"
        ))
    );
    // What the cascade left (nodes no part's breaking hides here, with no
    // game to hide them): each sent 1 until the fortress dies.
    let left: Vec<u32> = mission
        .world()
        .borrow_mut()
        .node_table(guid)
        .map(|t| {
            t.entries()
                .iter()
                .filter(|e| e.health > 0)
                .map(|e| e.node)
                .collect()
        })
        .unwrap_or_default();
    let mut sent = 0;
    for n in left {
        if !mission.world().borrow().objects[&guid].alive {
            break;
        }
        mission
            .run(
                &format!(
                    "ObjectState.SendDamage(Sys.StringToGuid('{guid:#x}'),                      Sys.StringToGuid('{n:#x}'), 1)"
                ),
                "fortress node",
            )
            .map_err(|e| e.to_string())?;
        sent += 1;
    }
    let killed = mission.take_commands().contains(&Command::Kill(guid));
    mission.tick(0.25);
    let deaths: Vec<String> = mission
        .take_log()
        .into_iter()
        .filter(|l| l.contains("OnDeath"))
        .collect();
    println!(
        "the rest sent 1, {sent} nodes: {}; Kill sent {killed}; OnDeath errors {deaths:?}",
        status(mission)
    );
    Ok(())
}

/// `mine`: for each kind of placed mine (the first of each name), she
/// stands on it (0.5 m off) for 3 s, then it is killed as a vehicle or a
/// blast would (`Mission::kill`) and 2 s pass. Prints what the scripts
/// spawn (`mine:` lines).
fn mines(
    mission: &mut Mission,
    on: &[(String, u32, [f32; 3])],
    run: &mut impl FnMut(&mut Mission, f64),
) {
    let mut seen: Vec<String> = Vec::new();
    for (_, g, at) in on {
        let Some(n) = mission
            .world()
            .borrow()
            .objects
            .get(g)
            .map(|o| o.name.clone())
        else {
            continue;
        };
        if seen.contains(&n) {
            continue;
        }
        seen.push(n.clone());
        mission.take_commands();
        mission.put_player([at[0] + 0.5, at[1], at[2]]);
        let spawned = |m: &mut Mission| -> Vec<String> {
            m.take_commands()
                .into_iter()
                .filter_map(|c| match c {
                    Command::Spawn { what, .. } => Some(what),
                    _ => None,
                })
                .collect()
        };
        let mut stepped = Vec::new();
        for _ in 0..12 {
            mission.tick(0.25);
            stepped.extend(spawned(mission));
        }
        let alive = mission.world().borrow().objects.get(g).map(|o| o.alive);
        println!("mine: {n} {g:#x}: stood on it: spawned {stepped:?}, alive {alive:?}");
        if alive == Some(true) {
            mission.put_player([at[0] + 50.0, at[1], at[2]]);
            run(mission, 0.5);
            mission.take_commands();
            mission.kill(*g);
            let mut killed = Vec::new();
            for _ in 0..8 {
                mission.tick(0.25);
                killed.extend(spawned(mission));
            }
            println!("mine: {n} {g:#x}: killed: spawned {killed:?}");
        }
    }
}

/// `proximitymine`: one planted at (100, 0, 100); she waits 10 m off for
/// 2 s, then comes 4 m off for 2 s. Prints what its script does
/// (`planted:` lines).
fn planted(mission: &mut Mission) {
    mission.put_player([110.0, 0.0, 100.0]);
    mission.take_commands();
    let g = mission.ammo_spawned("Proximity Mine (Planted)", [100.0, 0.0, 100.0]);
    for (phase, x) in [("10 m off", 110.0), ("4 m off", 104.0)] {
        mission.put_player([x, 0.0, 100.0]);
        for _ in 0..8 {
            mission.tick(0.25);
            for c in mission.take_commands() {
                match c {
                    Command::Remove(r) if r == g => println!("planted: {phase}: removed"),
                    Command::Ordnance {
                        what,
                        at,
                        launch,
                        fuse,
                        ..
                    } => {
                        println!("planted: {phase}: {what} at {at:?} {launch:?} {fuse:?}")
                    }
                    _ => {}
                }
            }
        }
        println!(
            "planted: {phase}: still there {}",
            mission.world().borrow().objects.contains_key(&g)
        );
    }
}

/// `autogunship`: she stands at (100, 0, 100) with a hostile vehicle
/// (`target`, default `M113 AA (VZ) (Driver)`) 60 m off; the gunship is
/// flown over her
/// as AllCon003 flies it (`Airstrike.Flyby` from 300 m north of her to
/// her, 100 m up, at 40 m/s, and on past her on the 360 flyby path, or
/// level with `level` as the fourth argument), and 30 s pass. Prints each
/// `Gunship Shell` it fires (`gunship:` lines: when, from, which way)
/// and the scripts' errors.
fn autogunship(mission: &mut Mission, target: Option<&str>, level: bool) -> Result<()> {
    let target = target.unwrap_or("M113 AA (VZ) (Driver)");
    mission.put_player([100.0, 0.0, 100.0]);
    let tank = mission.spawn(target, [160.0, 0.0, 100.0]);
    let labels: String = mission
        .lua()
        .load(
            "local t = ... local s = ''              for _, l in ipairs({'Vehicle', 'VZ', 'China', 'Guerilla'}) do                if Object.HasLabel(t, l) then s = s .. l .. ' ' end end              return s .. #Pg.FastCollectGroundVehicles(100, 0, 100, 200) .. ' near her'",
        )
        .call(tank.map(m2_game::events::guid_value))
        .unwrap_or_default();
    println!("gunship: target {target} {tank:?}: {labels}");
    mission.take_commands();
    mission.take_log();
    let start = mission.now();
    // AllCon003's call: from 50 m west and 300 m north of her to her, 100
    // m over her, at 40 m/s.
    mission.run(
        "local x, y, z = Object.GetPosition(Player.GetLocalCharacter())          __gunship = Airstrike.Flyby('Support Vehicle (Autogunship)',          x - 50, z + 300, x, z, y + 100, 40)",
        "gunship-check",
    )?;
    let gunship: Option<u32> = mission
        .lua()
        .load("return __gunship")
        .eval::<mlua::Value>()
        .ok()
        .and_then(|v| m2_game::events::as_guid(&v));
    let (from, to) = ([50.0_f32, 100.0, 400.0], [100.0_f32, 100.0, 100.0]);
    let len = ((to[0] - from[0]).powi(2) + (to[2] - from[2]).powi(2)).sqrt();
    let mut shells = 0;
    let mut gunship = gunship;
    while mission.now() < start + 30.0 {
        // Flown at 40 m/s: level to her, then on past her. `level`: level,
        // gone 1500 m past (the port before); else the 360's path (climbing
        // one in four, gone at twice its run-in past her).
        if let Some(g) = gunship {
            let s = 40.0 * (mission.now() - start) as f32;
            let (flat, up) = if s <= len || level {
                (s, 0.0)
            } else {
                let past = (s - len) / (1.0f32 + 0.0625).sqrt();
                (len + past, 0.25 * past)
            };
            let k = flat / len;
            let at = [
                from[0] + (to[0] - from[0]) * k,
                100.0 + up,
                from[2] + (to[2] - from[2]) * k,
            ];
            let fly_on = if level { 1500.0 } else { 2.0 * len };
            if flat - len >= fly_on {
                println!("gunship: t={:.2} gone at {at:.0?}", mission.now() - start);
                mission.flyby_gone(g);
                gunship = None;
            } else {
                mission.place(g, at, 0.0);
            }
        }
        mission.tick(0.25);
        for c in mission.take_commands() {
            if let Command::Ordnance {
                what, at, launch, ..
            } = &c
            {
                shells += 1;
                if shells <= 12 {
                    println!(
                        "gunship: t={:.2} {what} at {at:?} {launch:?}",
                        mission.now() - start
                    );
                }
            }
        }
        for l in mission.take_log() {
            if l.contains("rror") || l.contains("SALVO") || l.contains("target") {
                println!("gunship: log {}", l.chars().take(160).collect::<String>());
            }
        }
    }
    println!(
        "gunship: {shells} shells in 30 s ({})",
        if level { "level" } else { "360 path" }
    );
    Ok(())
}

/// Where template `template`'s model sends part `FORTRESS_PART` on
/// `DestroyMsg` from its intact state.
fn part_state(root: &str, template: &str) -> Result<Option<u32>> {
    use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
    use m2_assets::model::{DESTROY_MSG, PartStates};
    let install = m2_engine::Install::find(std::path::Path::new(root))?;
    let mut source = install.open_world()?;
    let index = source.archive().index();
    let db_hash = index
        .assets()
        .iter()
        .find(|a| index.type_hash(a) == TEMPLATE_DB_TYPE)
        .map(|a| a.name_hash)
        .ok_or("no template database")?;
    let data = source.asset(db_hash, TEMPLATE_DB_TYPE)?;
    let db = Layer::parse(&data)?;
    let names = db.names();
    let Some(id) = names
        .iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(template))
        .map(|(id, _)| *id)
    else {
        return Ok(None);
    };
    let Some(&model) = db.hashes("ModelName").get(&id) else {
        return Ok(None);
    };
    let data = source.model(model)?;
    let model = data.parse()?;
    let Some(states) = model.states.as_ref() else {
        return Ok(None);
    };
    let Some(m) = states.machines.iter().find(|m| {
        m.node
            .and_then(|n| model.nodes.get(usize::from(n)))
            .is_some_and(|n| n.name_hash == FORTRESS_PART)
    }) else {
        return Ok(None);
    };
    // A part whose InitState puts it nowhere stays there.
    let Some(s) = PartStates::intact_state(m).or_else(|| {
        m.states
            .iter()
            .position(|x| x.0 == m2_assets::model::STATE_INIT)
    }) else {
        return Ok(None);
    };
    Ok(m.acts.get(s).and_then(|a| {
        a.on.iter()
            .find(|(msg, _)| *msg == DESTROY_MSG)
            .map(|&(_, to)| to)
    }))
}

/// `C4` and `beacon`: thrown as she throws them (`C4 Projectile`; the
/// Beacon Designator's `ammo_designator_beacon`, whose light runs
/// `beacon`), left lying 3 s, then gone. Prints, per object the scripts
/// spoke to, what they asked for and when (`thrown:` lines), and the
/// scripts' errors.
fn thrown(mission: &mut Mission, name: &str) {
    let template = if name.eq_ignore_ascii_case("c4") {
        "C4 Projectile"
    } else {
        "ammo_designator_beacon"
    };
    mission.take_commands();
    let start = mission.now();
    let at = [100.0, 0.0, 100.0];
    // C4 leaves her hand as itself; the beacon as her designator, the
    // support manager's object (`m2-alpha`'s two paths).
    let g = if template == "C4 Projectile" {
        mission.ammo_spawned(template, at)
    } else {
        mission.designator_thrown(m2_game::mission::PLAYER, template, at)
    };
    let family: Vec<u32> = std::iter::once(g)
        .chain(mission.world().borrow().links.children(g))
        .collect();
    for c in &family {
        let o = mission
            .world()
            .borrow()
            .objects
            .get(c)
            .map(|o| o.name.clone());
        println!("thrown: {c:#x} {}", o.unwrap_or_default());
    }
    let mut lines = Vec::new();
    let note = |m: &mut Mission, lines: &mut Vec<String>| {
        let t = m.now() - start;
        for c in m.take_commands() {
            let line = match &c {
                Command::MaterialAnimation { guid, name, looped } if family.contains(guid) => {
                    format!("animation {name} looped {looped} on {guid:#x}")
                }
                Command::CueSound { at: Some(g), cue } if family.contains(g) => {
                    format!("cue {cue} on {g:#x}")
                }
                Command::StopSound { at: Some(g), cue } if family.contains(g) => {
                    format!("stop {cue} on {g:#x}")
                }
                Command::Ported(p) if format!("{p:?}").contains("StopMaterialAnimation") => {
                    format!("{p:?}")
                }
                _ => continue,
            };
            lines.push(format!("thrown: t={t:.2} {line}"));
        }
        for l in m.take_log() {
            lines.push(format!("thrown: log {l}"));
        }
    };
    note(mission, &mut lines);
    for _ in 0..12 {
        mission.tick(0.25);
        note(mission, &mut lines);
    }
    mission.ammo_gone(g);
    for _ in 0..4 {
        mission.tick(0.25);
        note(mission, &mut lines);
    }
    let left = family
        .iter()
        .filter(|c| mission.world().borrow().objects.contains_key(c))
        .count();
    lines.push(format!("thrown: objects left after it went: {left}"));
    for l in lines {
        println!("{l}");
    }
}

/// `AntiAir`: a crewed one (the layers' have no driver here, and only a
/// hostile driver's is blipped: its other colours are `false`) with a VZ
/// crew hostile to the PMC; she comes inside its `nAARange`; it locks on
/// her for two seconds (`HomingLockUpdate` every 0.25 s, the share rising
/// to 1); it fires a missile, which bursts after a second. Counts the
/// scripts' `Hud.Radar:AddObjective` / `RemoveObjective` calls by blip
/// (the game's own `MrxGuiInterface` takes them on to the HUD's widget,
/// which is not run here).
fn antiair(
    mission: &mut Mission,
    at: [f32; 3],
    run: &mut impl FnMut(&mut Mission, f64),
) -> Result<()> {
    let aa = mission
        .spawn("M113 AA (VZ) (Driver)", at)
        .ok_or("no M113 AA (VZ) (Driver)")?;
    let crew: Vec<u32> = mission
        .world()
        .borrow()
        .objects
        .iter()
        .filter(|(_, o)| o.vehicle == Some(aa))
        .map(|(g, _)| *g)
        .collect();
    for g in crew {
        if let Some(o) = mission.world().borrow_mut().objects.get_mut(&g) {
            o.faction = Some(m2_assets::name_hash("VZ"));
        }
    }
    mission.run(
        "Ai.SetRelation('VZ', 'PMC', -100)
        __radar = {}
        local function note(t, what)
            local k = tostring(t.sName)
            __radar[k] = (__radar[k] or '') .. what
        end
        local add, remove = Hud.Radar.AddObjective, Hud.Radar.RemoveObjective
        Hud.Radar.AddObjective = function(s, t)
            note(t, t.nR == 255 and t.nG == 255 and t.nB == 255 and 'F' or 'A')
            return add(s, t)
        end
        Hud.Radar.RemoveObjective = function(s, t) note(t, 'R') return remove(s, t) end",
        "antiair-check",
    )?;
    // The calls on a blip so far: A added in its colour, F in its flash
    // colour (white), R removed.
    let calls = |m: &Mission, g: u32| -> String {
        m.lua()
            .load("return __radar[tostring(...)] or ''")
            .call::<String>(m2_game::events::guid_value(g))
            .unwrap_or_default()
    };
    mission.put_player([at[0] + 30.0, at[1], at[2]]);
    run(mission, 3.0);
    println!(
        "antiair: radar calls on it beside it: {:?}",
        calls(mission, aa)
    );
    let post = |kind, ammo| HomingPost {
        kind,
        player: 1,
        owner: aa,
        vehicle: Some(aa),
        ammo,
    };
    let mut ok = mission.homing_post(post(HomingKind::Start, None));
    for step in 1..=8 {
        ok &= mission.homing_post(post(HomingKind::Update(step as f32 / 8.0), None));
        run(mission, 0.25);
    }
    println!(
        "antiair: lock posts ran {ok}; radar calls on it: {:?}",
        calls(mission, aa)
    );
    let round = mission.homing_round("AA Missile", [at[0], at[1] + 3.0, at[2]]);
    ok = mission.homing_post(post(HomingKind::Clear, None));
    ok &= mission.homing_post(post(HomingKind::Launched, Some(round)));
    run(mission, 1.0);
    println!(
        "antiair: launch posts ran {ok}; radar calls on the missile: {:?}",
        calls(mission, round)
    );
    mission.round_gone(round);
    run(mission, 0.5);
    println!("antiair: once it burst: {:?}", calls(mission, round));
    Ok(())
}

/// Template `template`'s model built on the CPU ([`m2_engine::model::CpuModel`]),
/// its part runner given each of `nodes` a `DestroyMsg` at step 0, and
/// its states applied as `--part-destroy-check`'s game applies them
/// ([`m2_engine::ModelParts::apply_states`], one step after a change),
/// over 15 s of 0.1 s steps. Prints the changes, the applications (and
/// how many steps after their change), and the nodes shown and hidden.
fn apply_on_cpu(root: &str, template: &str, guid: u32, nodes: &[u32]) -> Result<()> {
    use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
    use m2_assets::model::DESTROY_MSG;
    let install = m2_engine::Install::find(std::path::Path::new(root))?;
    let mut source = install.open_world()?;
    let index = source.archive().index();
    let db_hash = index
        .assets()
        .iter()
        .find(|a| index.type_hash(a) == TEMPLATE_DB_TYPE)
        .map(|a| a.name_hash)
        .ok_or("no template database")?;
    let data = source.asset(db_hash, TEMPLATE_DB_TYPE)?;
    let db = Layer::parse(&data)?;
    let Some(id) = db
        .names()
        .iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(template))
        .map(|(id, _)| *id)
    else {
        return Err("no such template".into());
    };
    let model = *db.hashes("ModelName").get(&id).ok_or("no model")?;
    let data = source.model(model)?;
    let parsed = data.parse()?;
    let cpu = m2_engine::model::CpuModel::build(model, &parsed, 0);
    let (Some(parts), Some(states)) = (cpu.parts.clone(), cpu.part_states.clone()) else {
        println!("cpu apply: model {model:08x} has no parts or no part states");
        return Ok(());
    };
    let (machines, names) = &*states;
    let name = |n: u16| names.get(usize::from(n)).copied().unwrap_or(0);
    let mut runner = m2_engine::part_runner::Runner::new(machines, name, guid);
    let mut delivered = 0;
    for &n in nodes {
        delivered += usize::from(runner.deliver_named(n, DESTROY_MSG));
    }
    let mut changes = runner.take_changes();
    let whole = changes
        .iter()
        .find(|c| c.machine == FORTRESS_PART)
        .map(|c| c.state);
    let mut due = (!changes.is_empty()).then_some(0u32);
    let (mut applied, mut on_time, mut late, mut shown, mut hidden) = (0, 0, 0, 0, 0);
    let mut before: Option<Vec<bool>> = None;
    let mut all = changes.len();
    for step in 1..=150u32 {
        if let Some(sent) = due.take() {
            let st = runner.states();
            let a = parts.apply_states(|k| st.get(k).copied().flatten(), before.as_deref());
            applied += 1;
            if step - sent == 1 {
                on_time += 1;
            } else {
                late += 1;
            }
            shown += a.shown.len();
            hidden += a.gone.len();
            before = Some(a.hidden);
        }
        runner.advance(0.1);
        changes = runner.take_changes();
        if !changes.is_empty() {
            all += changes.len();
            due = Some(step);
        }
    }
    println!(
        "cpu apply: {} of {} nodes are part machines; {all} changes; {FORTRESS_PART:08x} -> {whole:08x?}; applied {applied} times ({on_time} one step after, {late} otherwise); {shown} nodes shown, {hidden} hidden",
        delivered,
        nodes.len()
    );
    Ok(())
}
