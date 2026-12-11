# 360 function coverage

How much of the Xbox 360 program the port has mapped, measured on
2026-12-01 against `main` at `6ad882ba`. Counts and addresses only.

**What "covered" means here.** A function counts as covered when an
address inside it is cited somewhere we keep: Rust code or comments under
`crates/`, `docs/`, `symbols/`, other repo files, a pull request body, or a
name a person gave it in the main Ghidra project. Covered is not the same
as ported: a cited function may only be mentioned. The systems table below
is the judgement of what is actually ported.

## Measured

| What | Count |
|---|---|
| Functions in the program (Ghidra, `.text` + `BINK`) | 38,832 |
| Code bytes in those functions | 8.47 MB |
| Functions with a name a person gave them in Ghidra | 957 (almost all are Lua natives, `lua_*`) |
| Distinct 0x82/0x83 addresses cited in the repo and PR bodies | 2,967 (592 of them data, not code) |
| Functions cited in Rust code and comments | 1,737 |
| Functions cited in PR bodies | 2,034 |
| Functions cited in `docs/` | 104 |
| **Functions covered, all sources together** | **2,742 (7.1%)** |
| Covered, repo and PR bodies only (no Ghidra names) | 2,203 |
| Merged PRs, 2026-11-17 to 2026-12-01 | 156 |
| Functions newly cited by those PRs | 379 (209 of them gameplay) |

### Since the baseline

| Date | Change | Functions newly cited | Covered after |
|---|---|---|---|
| 2026-12-01 | Hibernation mapped ([hibernation.md](fidelity/hibernation.md)); 43 functions named in Ghidra | 37 (all gameplay) | 2,779 (7.2%); gameplay 2,122 (23%) |
| 2026-12-01 | Streaming's resource manager mapped ([streaming.md](fidelity/streaming.md)); 31 functions named | 26 | 2,805 (7.2%) |
| 2026-12-01 | Streaming: read priority and quality levels ([streaming.md](fidelity/streaming.md)); 13 functions named | 13 | 2,818 (7.3%) |
| 2026-12-01 | Script events mapped ([script-events.md](fidelity/script-events.md)); 61 functions named | 55 | 2,873 (7.4%) |
| 2026-12-01 | Script host mapped ([script-host.md](fidelity/script-host.md)); 18 functions named | 15 | 2,888 (7.4%) |
| 2026-12-01 | Streaming: who asks for which level, and the objects' quality band ([streaming.md](fidelity/streaming.md), [hibernation.md](fidelity/hibernation.md)); 21 functions named | 24 | 2,912 (7.5%) |
| 2026-12-01 | Witness reports mapped ([reporters.md](fidelity/reporters.md)); 15 functions named | 17 | 2,929 (7.5%) |
| 2026-12-01 | Witness reports: the `report` goal, the infraction kinds, `GetInfractions` order ([reporters.md](fidelity/reporters.md)); 2 functions named | 2 | 2,931 (7.5%) |
| 2026-12-01 | On-foot locomotion mapped ([locomotion.md](fidelity/locomotion.md)): the Havok character's setup, the people's frame, stances, clip-driven actions; 27 functions named | 14 | 2,945 (7.6%) |
| 2026-12-01 | HUD events mapped ([hud.md](fidelity/hud.md)): the 16 `Gui*` event kinds the engine fires to the scripts, when each fires and with what values; 37 functions named | 56 | 3,001 (7.7%) |
| 2026-12-01 | Weapons mapped ([weapons.md](fidelity/weapons.md)): the fire cycle, the rounds' spawn, flight and hit test, the drop over range, headshots, hits into cars; 38 functions named | 26 | 3,027 (7.8%) |
| 2026-12-01 | AI stimuli mapped ([stimuli.md](fidelity/stimuli.md)): what the world offers to be seen and heard, refresh tiers, event stimuli, noise classes; 22 functions named | 22 | 3,049 (7.9%) |
| 2026-12-01 | AI minds mapped ([ai-minds.md](fidelity/ai-minds.md)): the manager's time budget, one mind's update, percepts and attitude bands, the ten percept handlers, the goal list (post, rank, decay, idle), the AI's calls to each other, lines of fire; 49 functions named | 29 | 3,078 (7.9%) |
| 2026-12-01 | AI planner mapped ([ai-planner.md](fidelity/ai-planner.md)): the 57-task table with weights and callbacks (on foot, car, tank, turret, heli, boat), plan building and the forced chain, the step runtime (status 2/3/4), abort tests and plan end, how tasks drive the mover, cover and close combat; 126 functions named | 71 | 3,149 (8.1%) |
| 2026-12-01 | Contracts mapped ([contracts.md](fidelity/contracts.md)): contract start and end natives (session name only), the mission-state poll (lock check, 3 s re-read, 64 slots), mission-gated chatter (table, gates, weighted pick, play); 11 functions named | 11 | 3,160 (8.1%) |
| 2026-12-01 | AI driving gaps mapped ([ai-driving.md](fidelity/ai-driving.md)): the `CarDriveRoads` task around the traffic driver, lane choice and lane changes, the seven reactions to a car close ahead, the AI control queue; 13 functions named | 13 | 3,173 (8.2%) |
| 2026-12-01 | Animation graph mapped ([animation-graph.md](fidelity/animation-graph.md)): the per-person animation driver (table key, rebuild rule, `Complete` message), the graph's node kinds, blends, tracks and bone partitions, the seat-idle and drive-by sub-graphs; 22 functions named | 15 | 3,188 (8.2%) |
| 2026-12-02 | Factions mapped ([factions.md](fidelity/factions.md)): standing is script code (only natives write relations); the pursuit's level and timer adjustments, custom pursuit and restrictions; faction skirmishes (hostile pairs within 100 m, 5 m formation grid, `moveto` orders); `SpawnPlaneNew` and `FindExitPoint`; 33 functions named | 33 | 3,221 (8.3%) |
| 2026-12-02 | Audio gameplay side mapped ([audio.md](fidelity/audio.md)): the sound frame, the `Sounds` table lookup and its scoring, contact and vehicle events, radios, and the Pal steps that change what is heard (start delay, level, stealing from the quietest); 25 functions named | 21 | 3,242 (8.3%) |
| 2026-12-02 | Damage block mapped ([damage.md](fidelity/damage.md)): fire areas (`Ignitor`, what burns, damage by distance and the `Fire` key), invincible flags, a ridden vehicle's damage stages and their chatter, vehicle class by tag; `BuildingDestruction` found loaded but never read; 29 functions named | 29 | 3,271 (8.4%) |
| 2026-12-02 | Player's kit mapped ([kit.md](fidelity/kit.md)): who carries what (inventory records and slots), reload rules, thrown items drawn into the hand (one from the reserve, C4 registered), the throw's eased speed curve, weapon offers and vehicle repair pickups; 34 functions named | 34 | 3,305 (8.5%) |
| 2026-12-02 | Usable objects mapped ([usables.md](fidelity/usables.md)): turret set-up (limits only under 360 degrees, couplings), the AI's turret chain, paired doors, usable components; no overheating found; outposts are script-run; 14 functions named | 14 | 3,319 (8.5%) |
| 2026-12-02 | Civilians mapped ([civilians.md](fidelity/civilians.md)): pedestrian brains (512, view levels), sidewalk walking and chats, what makes them panic (impacts, shots, damage, fast cars, collapses), flee, cower, run, fake dead; no vault found; melee and swimming already ported; 71 functions named | 71 | 3,390 (8.7%) |
| 2026-12-02 | Flight mapped ([flight.md](fidelity/flight.md)): helicopter and boat handling checked against the port (no damage spin; boats' highest-water grid), the strike plane's controller (Hermite curve at constant speed, bank, straight drops, lead-in kept in the map, flown off the map edge); 13 functions named | 13 | 3,403 (8.8%) |
| 2026-12-02 | Progression mapped ([progression.md](fidelity/progression.md)): unlocks, shop and PDA confirmed script-side; the engine's own achievement grants (cash on save, kill tags, Eat the Heat, Hail and Kill, Shoot to Thrill, co-op) and the online queue; 12 functions named | 12 | 3,415 (8.8%) |
| 2026-12-02 | Visual effects mapped ([vfx.md](fidelity/vfx.md)): the effect pool and its budgets, component effects, decal projection and kinds, explosion ground marks, and the camera shake system (kicks, timed shakes, springs, limits); 40 functions named | 40 | 3,455 (8.9%) |
| 2026-12-02 | Player death and recovery mapped ([death.md](fidelity/death.md)): no engine regen (scripts), no engine downed state or checkpoints, co-op revive events and placement, and the world reset a load or retry runs; 13 functions named | 13 | 3,468 (8.9%) |
| 2026-12-02 | Lua natives audited ([lua-natives.md](fidelity/lua-natives.md)): the 1,020 natives in 30 libraries from the registration table, each marked against the port (721 written, 59 empty on the 360 too, 15 through aliases, 225 not answered) and ranked by script call sites; 41 called gaps, 222 of their 259 sites in `Graphics.Atmosphere`; all 957 addresses were already cited | 0 | 3,468 (8.9%) |
| 2026-12-02 | Scripted atmosphere mapped ([atmosphere.md](fidelity/atmosphere.md)): every `Graphics.Atmosphere` native, the 23 keys the shipped scripts use matched to record fields, `Begin`/`End` snapshots, the priority gate, the per-frame ease and restore, the 256-texel gradient ramps, and how the player's region picks the light (the region last entered, which ends a script's light); 21 functions named | 21 | 3,489 (9.0%) |
| 2026-12-02 | Front-end and radar natives from the audit ([lua-natives.md](fidelity/lua-natives.md#front-end-and-radar)): the radar animations are already served through `Hud.Radar`; the shell's sign-in hook, screen projection, shell code, single-player start, achievement check and costume count mapped | 3 | 3,492 (9.0%) |
| 2026-12-02 | Object component tables mapped ([components.md](fidelity/components.md)): the record store, the registry's loader, version and slow-reader maps, the layer reader's fast and slow paths, and all 215 components with loader, slow reader and table; 722 functions named | 552 | 4,044 (10.4%) |
| 2026-12-02 | Component table methods mapped ([components.md](fidelity/components.md)): the 20-slot table interface (get with template fallback, set, remove, record size, type info), the component mask, loaders confirmed as plain copies, and the readers of the most-used tables; 1,195 functions named (559 newly made) | 636 | 4,680 (12.1%) |
| 2026-12-02 | Riders and seats mapped ([riders.md](fidelity/riders.md)): the link tables and their helpers, seat types, the AI's entrance scoring and seat claims, the hijack start, the blocked-entrance test, the rider's state dispatch and its enter, exit, seat-switch and hijack-abort handlers, and 77 readers of `RiderLink` and `SeatLink`; 104 functions named | 84 | 4,764 (12.3%) |
| 2026-12-02 | Roads and junctions mapped ([roads.md](fidelity/roads.md)): the runtime junction record, the junction user (lights, queue, turn arms), the 30 s light cycle (`RtFlowCycleTimer`), junctions near the player, the route graph, the road cursor, lane counters, destroyed roads; 45 functions named | 45 | 4,809 (12.4%) |
| 2026-12-02 | `ModelName` readers mapped in outline ([components.md](fidelity/components.md#modelname-readers-traced-in-outline-2026-12-02)): model resource life, model queries, the models carried by spawners, debris and projectiles, and the gameplay readers (scrub, laser designator, in-game ads, timed spawner); 28 functions named | 28 | 4,837 (12.5%) |
| 2026-12-02 | Game flow, start-up loading and resource registries mapped ([game-flow.md](fidelity/game-flow.md)): the 18 game-flow states (14 named by hash) with their handlers and the New Game chain, the request queue and pause checks, `first.ini`/`multiplayer.ini` and the wad open order, and the 37 per-kind resource registries (kind hashes, slot table, Find/FindOrCreate/Remove/Create); junction controllers corrected in [roads.md](fidelity/roads.md); 375 functions named | 304 | 5,143 (13.2%) |
| 2026-12-02 | Vehicle physics actors mapped ([vehicle-physics.md](fidelity/vehicle-physics.md)): the 13 physics-actor classes and their kinds, the shared actor interface, the Havok actions and contact listeners, the `_CarPhysicsV2` record layout, the AI-driver handling swap (fixed handling for cars a player is not driving), upside-down and car-hit events, no damage-to-handling path, water splash queue; the quiet-tick state answered in [game-flow.md](fidelity/game-flow.md) (only `Sys.FlushAssets` asks for it); 117 functions named | 108 | 5,274 (13.6%) |
| 2026-12-02 | Lua native call map ([lua-native-calls.md](fidelity/lua-native-calls.md), [table](fidelity/lua-native-calls.tsv)): every native's handler with the engine functions it reaches past the binding layer, the 382 handlers that only touch binding helpers, the 39 binding helpers named, and the 50 natives the shipped scripts call that the port lacks or stubs, with their callees; 39 functions named | 286 | 5,648 (14.5%) |
| 2026-12-02 | Faction mood and economy mapped ([economy.md](fidelity/economy.md)): relations, cash and fuel, reporting, disguise and the faction-zone trespass detector on the engine side; attitude bands, bribes, the shop, rewards, collateral damage and supply drops in the 18 script modules (121 natives, all answered by the port); the trespass detector is the one engine gap; 21 functions named | 5 | 5,653 (14.6%) |
| 2026-12-02 | Audio, part 2 ([audio-system.md](fidelity/audio-system.md)): the bank manager (65 slots, wanted and resident lists, the 20 s timeout, wave pools), the registry loaders for banks, markers and transitions, the music player's two decks and how a cue crossfades into the next at a marker (the port's gap), the frame's hand-off to Pal (listeners with velocity, categories), the one-shot pools, the three-per-object cue limit and the variation pick; the sound layer 0x8235C000-0x8236DFFF goes from 90 to 181 of 224 functions cited; 127 functions named | 128 | 5,781 (14.9%) |
| 2026-12-02 | Particle effects in depth ([particles.md](fidelity/particles.md)): template and `RedEffectComponent` fields, keyed settings, the per-frame emission counts (rate × strength + `ParticlesPerMeter` × speed, the 2,000 and 15,000 caps), the eight placement kinds with mesh-surface emission, spawn points, cone directions and inherited velocity, following objects, hardpoints and bones through the link table, rotor wash, and when an effect ends; most functions were already cited by the port's code; 37 functions named | 11 | 5,792 (14.9%) |
| 2026-12-02 | HUD world markers ([hud-markers.md](fidelity/hud-markers.md)): the marker records behind blips, icons, discs and tripwires, pulse, the HUD's two views of settings (normal and binoculars), the camera kinds of the binoculars and the PDA map, each frame's build (group blip limit, partner tags, waypoint distance, faction markers, entrances, pickups), the drawing rules (fade, edge pinning, pulse ring, brackets, tags), the waypoint set from the binoculars' aim with its `SetTargetMarker` event and co-op sync, the minimap's engine side and the GUI natives still missing; 32 functions named | 27 | 5,819 (15.0%) |
| 2026-12-02 | Support and air strikes ([support-strikes.md](fidelity/support-strikes.md)): designators (equip, refill, the laser's mark and `OnDesignate`), ordnance launch and the five fuse kinds, the cone and carpet-line payloads (the port's `ConeSpawn` reads speed and count swapped), the flyby's path, and the helicopter delivery and pickup tasks that replace `flights.rs`'s invented flight; plus the music crossfade correction in audio-system.md (0.5 s, `MusicTransitions` lengths unused); most functions were already cited by the port's code; 16 functions named | 4 | 5,823 (15.0%) |
| 2026-12-02 | Animation events and layering ([animation-events.md](fidelity/animation-events.md)): the clip-event step and queue, its seven readers and all 30 event names in the install with their handlers (sounds by set, VO, camera cuts, weapon, melee, doors, Lua `AnimationEvent`), the per-bone blend and its additive pass, the five bone partitions and how a row lays the action over the locomotion, the `Looping` column and the listeners for `Complete`; plus the HUD blip correction (only the vertical is held; blips beside or behind the camera are not drawn); 23 functions named | 13 | 5,836 (15.0%) |
| 2026-12-02 | AI vehicle following ([ai-vehicle-following.md](fidelity/ai-vehicle-following.md)): the whole AI driving picture with where each part lives in the port, the path follower's reach (it grows with speed and the car's width), its point search and off-path shrink, the stuck time that fails `MindPathMove`, its forward ray, the `Ai.Role` parser and the `Follow` role (distances, priority curve, getting out, riding in the leader's vehicle, callbacks), and how the scripts build convoys and escorts; most functions were already cited by the port's code; 8 functions named | 3 | 5,839 (15.0%) |
| 2026-12-02 | Level of detail ([lod.md](fidelity/lod.md)): the model `INFO` block as loaded (LOD count, LOD distance, crossfade scale, four tier masks), the per-view LOD choice (`floor(log2(depth ÷ (D × s))) + 1`, clamped to the streamed tier) and crossfade, `GenericLOD` stand-in objects by camera band, terrain patches and their `TerrainFade` distances, the low-resolution terrain hidden while its full patch exists, and why damage survives hibernation (`RuntimeHealth` is not a hibernation manager); 19 functions named | 18 | 5,857 (15.1%) |
| 2026-12-02 | Spawners ([spawners.md](fidelity/spawners.md)): the engine behind `PopulationSimpleSpawner` records: the 256-record pool and its four kinds (free-standing, rise-in hardpoint, seat, path group) with their caps, start and stop as owners stream, the 0.1-3.1 s random re-check, start delay and start template, cycle, skip limits, `ChanceToDeactivate`, damage states, radius types (inside and outside), the leash the port reads as a reach, the eleven list pick modes (decks, by health), doors and the `OccupiedBuildingSpawnCallback` call; 50 functions named | 53 | 5,910 (15.2%) |
| 2026-12-02 | Runtime component managers ([runtime-managers.md](fidelity/runtime-managers.md)): the 99 managers `RtManagers_RegisterAll` makes, their nine-slot method table (on create, is ready, activate, deactivate), how wake, sleep and destroy call them, the resource requests and the waiting set, and what each manager does (physics bodies by kind, animation sets, AI, regions, weapons, lights, sound, scripts' `OnActivate`/`OnDeactivate`, terrain); 117 functions named | 108 | 6,018 (15.5%) |
| 2026-12-02 | Passers-by on the move ([pedestrian-movement.md](fidelity/pedestrian-movement.md)): the sidewalk route builder (63 points, 5 m apart, a random offset across the walkway), the path follower (3 m look-ahead, head look, 0.7 turn slow-down), stepping round neighbours (7 m search every 1-2 s, the 4 s / 1 m push, bump remarks) and when it moves to the next point; 11 functions named and 12 older state steps cited | 29 | 6,047 (15.6%) |
| 2026-12-02 | Script event kinds ([script-event-kinds.md](fidelity/script-event-kinds.md)): what each of the 28 non-GUI `Event.<Kind>` kinds reads, tests and passes (proximity enter and leave, boundary crossings, seats with transfers, button and minigame input, movie states, deaths, physics events), the object-filter and pad helpers they share; 120 functions named | 104 | 6,151 (15.8%) |
| 2026-12-02 | Script modules and Lua helpers ([script-modules.md](fidelity/script-modules.md)): the script module resource (`INFO`/`INVD`/`BINN`/`DEPS` chunks, six load states gated on dependencies, `Init` and `Deinit`), queued script calls, the callback format (function plus an args table unpacked first), the allocator that sets the GC counter, and the argument and table helpers every native uses; 91 functions named | 86 | 6,237 (16.1%) |
| 2026-12-02 | Debris ([debris.md](fidelity/debris.md)): the debris manager, which `DebrisEffect` `Type` fires on impacts, object events and deaths, where pieces start (box surface facing the viewer; a 140 degree cone round a hit), the chunk-time window, the launch impulse, the 40-entry spawn queue, the five disposal pools, the hidden list and fades; 41 functions named | 35 | 6,272 (16.2%) |
| 2026-12-02 | Interaction tables and the main loop ([interaction-tables.md](fidelity/interaction-tables.md)): the six two-key tables (damage, particles, sounds, an unknown fourth, two decal tables) and their index-0 fallback, the per-node `ModifierKey`/`ParticleKey` walk, the default `DamageKey`, `Game_Main` and a frame timed by the previous frame; 44 functions named | 36 | 6,308 (16.2%) |
| 2026-12-02 | Save slots, profile settings and the exit slide ([save-slots.md](fidelity/save-slots.md)): the 50-slot save manager, its requests and timed steps, the autosave checks and slot pick, the save list's time text, the 315 s title-settings throttle, the exit slide and exit-search memory; 42 functions named | 24 | 6,332 (16.3%) |
| 2026-12-02 | Grappling hook, movement effects and the people's physics jobs ([grapple.md](fidelity/grapple.md)): the grapple queue, line-of-sight test, rope length and release; footstep effects from the particle table, the swim wake, plants bent by people; the job passes and small event queues; 100 functions named | 96 | 6,428 (16.6%) |
| 2026-12-02 | Physics glue ([physics-glue.md](fidelity/physics-glue.md)): the physics actor (world add and remove, wake and suspend, part keys, attachments), shape helpers, which bodies report contacts, hit collectors, motors and Havok's error reporter; 110 functions named | 110 | 6,538 (16.8%) |
| 2026-12-02 | Animation system, poses, sway joints and the driving pad ([animation-system.md](fidelity/animation-system.md)): which animated objects update each frame (nearest first, 1,024 collected, 191 prepared) and the 1 ms / 5 ms budget, skeletons, poses and the ragdoll's bone masks, sway-joint springs, and how the triggers and sticks become a vehicle's inputs; 91 functions named | 91 | 6,629 (17.1%) |
| 2026-12-02 | The player slot ([player-slot.md](fidelity/player-slot.md)): the boat, tank and use pad handlers, the slot's mode layers, the crosshair's target pick and aim point, binocular and satellite events, the controller-input event, the co-op tether, and the start of the network block; 98 functions named | 98 | 6,727 (17.3%) |
| 2026-12-02 | Animation components ([animation-components.md](fidelity/animation-components.md)): the FaceFX component, the look-at twist, six-channel bone movers, the animation driver's teardown and message handlers, and the human state table lookups; 64 functions named | 64 | 6,791 (17.5%) |
| 2026-12-02 | Road routes and population internals ([road-routes.md](fidelity/road-routes.md)): the road-graph route search, the new-vehicle fade-in, the camera probes ahead, dynamic roads built from hardpoints, road registration and the Xbox save dialog's steps; 106 functions named | 106 | 6,897 (17.8%) |
| 2026-12-02 | Turrets, vehicle lamps and the save dialog ([turrets-and-lights.md](fidelity/turrets-and-lights.md)): the clear-way turret turn and its aimed test, brake and reversing lamps from the driver's inputs, the Xbox save dialog and storage calls, hibernation's record pool and position check; 124 functions cited | 124 | 7,021 (18.1%) |
| 2026-12-02 | Boot and the frame tick ([boot-and-frame.md](fidelity/boot-and-frame.md)): system wiring at boot, level start, the millisecond clock, frame tasks, queue limits and the game flow manager's set-up; 105 functions cited | 105 | 7,126 (18.4%) |
| 2026-12-02 | The chatter manager ([chatter-manager.md](fidelity/chatter-manager.md)): bark range, one bark at a time by priority, line waits, target words, frame pacing presets, vehicle takeover and exit spots, removal past ±2,048 m; 117 functions cited | 117 | 7,243 (18.7%) |
| 2026-12-02 | The AI state tree ([ai-state-tree.md](fidelity/ai-state-tree.md)): think and choose clocks by detail level, the four ways a state picks its children, interest scoring with the hostility factor, the stimulus pool limits and head height, the AI manager's start, watchers and percept fading; 92 functions cited | 92 | 7,335 (18.9%) |
| 2026-12-02 | Melee events and model state machines ([melee-and-state-machine-plumbing.md](fidelity/melee-and-state-machine-plumbing.md)): the melee system's queues, the state machine resource chunks and its script stack machine, the chatter cooldown id table, event queue and array plumbing; 70 functions cited | 70 | 7,405 (19.1%) |
| 2026-12-02 | The Flash UI renderer and event queue readers ([ui-renderer-and-event-readers.md](fidelity/ui-renderer-and-event-readers.md)): blend modes, stencil masks, the UI buffer cache, placeholder and solid textures, the kill volume, and queues with 32 or 8 readers; 74 functions cited | 74 | 7,479 (19.3%) |
| 2026-12-02 | Pursuit units and state machine instances ([pursuit-units-and-sm-instances.md](fidelity/pursuit-units-and-sm-instances.md)): the pursuit's name tables, the 200 m / 400 m leash, clearing unseen pursuers, the hunt order at -100, fanned spawn points, state machine switches and object operations, the death queue's 1,024 limit, the heat grid; 75 functions cited | 75 | 7,554 (19.5%) |
| 2026-12-02 | Combat mover states and the sight queue ([combat-mover-states-and-sight-queue.md](fidelity/combat-mover-states-and-sight-queue.md)): the combat mover's state table, obstacle detours, the take-cover callout, the 255-request sight queue, the 4-goal list; 75 functions cited | 75 | 7,629 (19.6%) |
| 2026-12-02 | Spawn list streaming ([spawn-list-streaming.md](fidelity/spawn-list-streaming.md)): spawn lists keep 4 templates loaded and rotate them every 10, 15 and 30 s, picks only among loaded ones, 128 counted templates, the debris pools' 80-slot list, atmosphere regions added later; 45 functions cited | 45 | 7,674 (19.8%) |
| 2026-12-02 | Weapon system and event queues ([weapon-system-and-event-queues.md](fidelity/weapon-system-and-event-queues.md)): the 14 queues the weapon system reads, the gun loop, shot owners and their spread to linked objects, buffered contacts (512), seven more event queues' read, remove and compact; 44 functions cited | 44 | 7,718 (19.9%) |
| 2026-12-02 | AI behaviour flags and actions ([ai-behaviour-flags-and-actions.md](fidelity/ai-behaviour-flags-and-actions.md)): the 15 `AiBehavior` bits (13 named), the mind's action posts and their network messages, remarks from stimuli, 8 danger sectors, 10 mind timers; 37 functions cited | 37 | 7,755 (20.0%) |
| 2026-12-02 | AI world state ([ai-world-state.md](fidelity/ai-world-state.md)): the code that sets the planner's current state bits, the forced run-stop-board chain, plan nodes and the task registry, aim points on a target's parts, weapon rating; 36 functions cited | 36 | 7,791 (20.1%) |
| 2026-12-02 | Road follower and mind set-up ([road-follower-and-mind-setup.md](fidelity/road-follower-and-mind-setup.md)): the road driver's player-in-the-way check, the junction arm scan, lane state and steering window, a 16-entry block memory, eye heights, the mind's constructor; 35 functions cited | 35 | 7,826 (20.2%) |
| 2026-12-02 | Weapon mounts and inventory moves ([weapon-mounts-and-inventory.md](fidelity/weapon-mounts-and-inventory.md)): stow, equip, drop and pickup of a carried weapon, the mount it hangs on, the magazine clip events, contact reads by reader bit; also AiBehavior bit 0x40 named `NoHorn`; 28 functions cited | 28 | 7,854 (20.2%) |
| 2026-12-02 | A mind's path trail ([mind-path-trail.md](fidelity/mind-path-trail.md)): trail nodes 0.55 m apart, corner nodes, Hermite tangents scaled by 2(1 − k), the closest-point search, the 16 strongest percepts and a crowding factor, a three-ray probe; 28 functions newly cited | 28 | 7,882 (20.3%) |
| 2026-12-02 | Round pool trim and homing seekers ([round-pool-and-seekers.md](fidelity/round-pool-and-seekers.md)): over 50 rounds, one older than 200 ticks is removed per tick; seeker threshold lists and the target switch timer; weapons put in the hand or thrown away; 26 functions cited | 26 | 7,908 (20.4%) |
| 2026-12-02 | Gravity scale forces and seat helpers ([gravity-scale-and-seat-helpers.md](fidelity/gravity-scale-and-seat-helpers.md)): thrown items fall at the world pull plus 9.8 × (GravityScale − 1), the impact queue post, exit slide ticks, whether a seat can be taken, a 1.1× claim margin; 24 functions newly cited | 24 | 7,932 (20.4%) |
| 2026-12-02 | The helicopter idle task and leaving a seat ([heli-idle-and-rider-exit.md](fidelity/heli-idle-and-rider-exit.md)): `HeliIdle` move, circle and hover with random inputs every 0.5 s; exit search and slide; snap to ground from 0.1 m, fall from 3 m; 30 functions newly cited | 30 | 7,962 (20.5%) |
| 2026-12-02 | Debris pool weight and small sets ([debris-pool-weight-and-sets.md](fidelity/debris-pool-weight-and-sets.md)): a slot's weight 0.5 × (1 − age/5) + 0.5 × importance, the pool clear, eight-slot overrides; 22 functions newly cited | 22 | 7,984 (20.6%) |
| 2026-12-02 | A person's mind: set-up and hearing ([scripted-mind-setup-and-hearing.md](fidelity/scripted-mind-setup-and-hearing.md)): `AiLimits` field order into the behaviour word, what `VIP` and switch 0x1 do, the loudest sound by 2, 5 and 10 m bands, passengers leave on a hostile boarder; 22 functions newly cited | 22 | 8,006 (20.6%) |
| 2026-12-02 | The last of 0x8220-0x822F ([last-822-turret-aim-and-turns.md](fidelity/last-822-turret-aim-and-turns.md)): AI turret aim from the eye +1.3 m with an error check, the 45° facing dead zone, combat end, junction turn choices; every function of the range but zlib is now cited; 6 functions newly cited | 6 | 8,012 (20.6%) |
| 2026-12-02 | Component table inserts and erases ([component-table-inserts.md](fidelity/component-table-inserts.md)): 149 typed inserts that count a change only when the store grows, 25 typed erases (mostly run-time tables), 40 keyed table destructors, the `Rope` table identified; 215 functions newly cited | 215 | 8,227 (21.2%) |
| 2026-12-02 | Keyed component tables ([component-keyed-tables.md](fidelity/component-keyed-tables.md)): the add, replace and remove listener calls, removing all of an object's records or one link, the other 62 keyed destructors, 66 named-table builders; 442 functions newly cited | 442 | 8,669 (22.3%) |
| 2026-12-02 | Keyed component tables, 0x823A ([component-keyed-tables.md](fidelity/component-keyed-tables.md)): 156 more keyed-table methods, `SceneObject` loading and insert, the timed-callback list, 19 table getters; 183 functions newly cited | 183 | 8,852 (22.8%) |
| 2026-12-02 | Component store internals ([component-store-internals.md](fidelity/component-store-internals.md)): the open-addressed index (4/3 buckets, no tombstones), paged records, template look-up, the 32-iterator pool, registry lists and mask-index order, the object model table setters, the last typed inserts; 61 functions newly cited | 61 | 8,913 (23.0%) |
| 2026-12-02 | Component schemas and manager destructors ([component-schema-and-managers.md](fidelity/component-schema-and-managers.md)): field reads by name with defaults and bit fields, enums, string pools, component start-up, 70 runtime-manager destructors, strap-on and tentacle bone controllers; 145 functions newly cited | 145 | 9,058 (23.3%) |
| 2026-12-02 | The front end ([front-end-gui-and-shell.md](fidelity/front-end-gui-and-shell.md)): Flash movie events and the GUI's Lua side, the shell's save and profile prompts, the minimap movie and GPS line (256 points, 30 m), partner tags past 50 m, HUD text widgets, the alarm message, homing target markers, the 20-step trajectory test; 253 functions newly cited | 253 | 9,311 (24.0%) |
| 2026-12-03 | Goals from Lua tables, event queues and object filters ([lua-goals-event-queues-and-object-filters.md](fidelity/lua-goals-event-queues-and-object-filters.md)): 13 `Ai.Goal` readers by name and kind, the script event manager's queue readers, the object filter expression syntax, panic points within 30 m; 99 functions newly cited | 99 | 9,410 (24.2%) |
| 2026-12-03 | Physics glue: deferred queries and event queues ([physics-glue-queries-and-event-queues.md](fidelity/physics-glue-queries-and-event-queues.md)): rays and shape casts answered one frame late (512 rays and 128 shape casts a frame), the reader functions of nine engine event queues, `PgHavokManager` life cycle, the node pool; 196 functions newly cited | 196 | 9,606 (24.7%) |
| 2026-12-03 | DLC packages and the online event queue ([dlc-packages-and-online-queue.md](fidelity/dlc-packages-and-online-queue.md)): `package.cfg` keys (`datafile`, `description`, `valid`, `day`/`month`/`year`), mounting and checking each package, the online queue drained every frame; the other 294 functions of 0x8244A860-0x8245FFFF are co-op networking, left for later; 32 functions newly cited | 32 | 9,638 (24.8%) |
| 2026-12-03 | Physics actors' parts, point chains and resource handlers ([physics-actors-parts-and-resource-handlers.md](fidelity/physics-actors-parts-and-resource-handlers.md)): a falling point (-9.0 dt), point chains (1-5 substeps at 30 per second), actor part helpers, contact filters, Havok memory hooks, resource-type handlers (chatter table, id table); 247 functions newly cited | 247 | 9,885 (25.5%) |
| 2026-12-03 | Camera class helpers, road path and movie player ([camera-classes-and-movie-player.md](fidelity/camera-classes-and-movie-player.md)): the boundary effect amount, a road-following path with 200 m look-ahead, the camera event queue and double-buffered camera state, the XMV movie player; 110 functions newly cited | 110 | 9,995 (25.7%) |
| 2026-12-03 | Ride requests, ride aim and the network replicator ([ride-requests-and-net-replication.md](fidelity/ride-requests-and-net-replication.md)): packed ride requests and seat takeovers (cancel the occupant's hijack, then Lua `EnterBestAvailableSeat`), ride aim clamps, bit packing, the replicator's message channels; 85 functions newly cited | 85 | 10,080 (26.0%) |
| 2026-12-03 | Renderer: models, post effects and effect systems ([renderer-models-post-effects-and-fx.md](fidelity/renderer-models-post-effects-and-fx.md)): render-thread callbacks and render-list phases, the 256-slot light pool, post-pass shader parameter names, LOD fade (hard switch unless flagged), model loading and renderables, spatial-grid cell boxes; 260 functions newly cited | 260 | 10,340 (26.6%) |
| 2026-12-03 | Renderer: water, effects, decals, trees, terrain, lights and UI drawing ([renderer-water-trees-terrain-and-ui.md](fidelity/renderer-water-trees-terrain-and-ui.md)): the sea's 20 fixed waves (g = 9.18) and its height test, half-float conversion, the shader inventory for water, trees, terrain, scrub, ribbons, roads and the UI; 352 functions newly cited | 352 | 10,692 (27.5%) |
| 2026-12-03 | Engine core: memory, shaders, draw lists and the file cache ([engine-memory-shaders-and-file-cache.md](fidelity/engine-memory-shaders-and-file-cache.md)): the `Mem_Alloc`/`Mem_Free` pair and device heaps, the shader library and shared shader constants, the sorted primitive draw list, the DVD cache; 292 functions newly cited (94 EA SDK functions skipped) | 292 | 10,984 (28.3%) |
| 2026-12-03 | Animation tables and bone-controller tracks ([animation-tables-and-bone-tracks.md](fidelity/animation-tables-and-bone-tracks.md)): the `SequenceTable`, `AnimationTable` and `TransitionTable` loaders, the per-component tracks (rotor, wind, look-at, local rotation/translation, rotation copy, fake wheel, physics actor, car and boat physics) and the building-collapse piece (block 0x8241 is not FaceFX); 52 functions newly cited | 52 | 11,036 (28.4%) |
| 2026-12-03 | Sea waves to shader ([renderer-water-trees-terrain-and-ui.md](fidelity/renderer-water-trees-terrain-and-ui.md)): all 20 waves go to the water vertex shader's `Waves` constant (30 vec4: five groups of four waves, six rows each, phase precomputed on the CPU); wave 15's amplitude traced as 0.0204; the `PgWaterVP` static object; 1 function newly cited | 1 | 11,037 (28.4%) |
| 2026-12-03 | Contact dispatch and soft contacts ([contact-dispatch-and-soft-contacts.md](fidelity/contact-dispatch-and-soft-contacts.md)): 0x8263B1D8 and 0x82641738 are the physics library's listener loops; contacts of bodies that report contacts are made soft (0.003, 10.0); the car listener only acts on physics-actor props; a lead for the trailers' ease-back (process-wide easing static 0x8387C0F8); 7 functions newly cited | 7 | 11,044 (28.4%) |
| 2026-12-03 | Foliage-push sources ([animation-tables-and-bone-tracks.md](fidelity/animation-tables-and-bone-tracks.md)): the wind track's point list is the wind record's 10-slot pool, filled by moving people (5 m), helicopters (40 m) and blast pushes; two misnamed functions renamed; no new functions | 0 | 11,044 (28.4%) |
| 2026-12-03 | Locomotion gait pick ([locomotion-node-gait-pick.md](fidelity/locomotion-node-gait-pick.md)): the picker 0x82807F70 takes the raw level speed of the physics proxy (no smoothing, no hysteresis); standing is speed² ≤ 0.01 (0.1 m/s); heading turns at 720°/s; forward/backward hysteresis; 4 functions newly cited | 4 | 11,048 (28.5%) |
| 2026-12-03 | Laser designator ([support-strikes.md](fidelity/support-strikes.md#the-laser-designator-round-64)): a gun mode; the lock is 1.0 s of laser time, after which the designator's callback gets a homing-target object that follows the beam until release; the old `LaserDesignator_Attach` is the `Sticky` component's impact code; no new functions | 0 | 11,048 (28.5%) |
| 2026-12-03 | Helicopter winch ([support-strikes.md](fidelity/support-strikes.md#the-winch-round-65)): the pickup task hovers with the cable out and lets the magnet hook; deploying is refused when a ray 1.0 m under the bone hits; hooking needs 7+ links and the nearest hardpoint; no lift force, the link chain carries the cargo; release sets body property 0x2006 = 120 on some cargo; 12 winch functions named, 3 Havok property helpers | 3 | 11,051 (28.5%) |
| 2026-12-03 | HUD prompts and pop-ups ([hud.md](fidelity/hud.md#prompts-the-weapon-panel-and-objective-pop-ups-round-66)): the engine never times or fades a HUD item, the scripts do; the script-made context prompt is the nearest record in reach (sphere, or model bounds grown by a negative reach); the Grapple fallback is network-only; objective and show-message natives only send inside a network session (flag set by 0x82469508) | 0 | 11,051 (28.5%) |
| 2026-12-03 | Winch release property ([support-strikes.md](fidelity/support-strikes.md)): Havok property 0x2006 multiplies a contact's collision event (effects and crash damage) once, then is removed; a dropped car's landing counts 120 x | 1 | 11,052 (28.5%) |
| 2026-12-03 | Car-on-car hit reader ([vehicle-physics.md](fidelity/vehicle-physics.md)): the struck car's vtable +0xEC handler 0x82189F38 flags a front or back hit and restarts a timer that holds a push factor at 0 and swaps axle gains | 0 | 11,052 (28.5%) |
| 2026-12-03 | PIT manoeuvre ([vehicle-physics.md](fidelity/vehicle-physics.md)): the car-hit timer is 1.0 s (set by 0x8219B5A0, counted down by 0x8219EBF0); the swapped gains are `PitNearWheelFrictionMulit`/`PitFarWheelFrictionMulit` (default 0), blended back over (1 - t)^3 | 0 | 11,052 (28.5%) |
| 2026-12-03 | On-foot pickups ([kit.md](fidelity/kit.md)): reach is 3D distance under max(Radius, 1 m), at most 16 a frame (0x82440CB8, misnamed before); the first weapon in store order is offered; with two of a slot the one in use is dropped and the new one keeps the ground one's rounds | 0 | 11,052 (28.5%) |
| 2026-12-03 | Vehicle smoke, fire and burn-out ([damage.md](fidelity/damage.md)): the engine sends `DamageMsg` to the `TickDamage` node when burning starts (0x822889F8) and the model states start the fire; burn-out is ceil(h / Damage) x TickLength | 0 | 11,052 (28.5%) |
| 2026-12-03 | Faction mood over time ([economy.md](fidelity/economy.md)): nothing decays a relation; reports dock the weighted infractions with no cap (the -60 floor only limits a net gain); a bribe costs 20% of cash and sets 66.5 | 0 | 11,052 (28.5%) |
| 2026-12-03 | What blows a vehicle disguise ([economy.md](fidelity/economy.md)): every caller of `VehDisguise_Drop` 0x824457F8: getting out, an AI rider, the horn button, a hit of 1.0+ on the vehicle (0x82445938), a shot from it (0x822FA410), a heard player gunshot; no on-foot disguise | 0 | 11,052 (28.5%) |
| 2026-12-03 | Fuel and money ([economy.md](fidelity/economy.md)): support takes min(cost, fuel); airstrike fuel 140-300; walked-over `Type` 5/6 pickups call `AddCashQty`/`AddFuelQty` (0x8228F5E8); munitions crates give 50/500/5,000 fuel or 100,000 cash | 0 | 11,052 (28.5%) |
| 2026-12-03 | Horn confirmed ([economy.md](fidelity/economy.md)): the disguise-blowing sound event 0xFC703E23 is `name_hash("honk")` | 0 | 11,052 (28.5%) |
| 2026-12-03 | Outpost alerts ([usables.md](fidelity/usables.md)): senses -> alarm tower within 50 m -> `Occupied` buildings within 100 m spawn; a damaged occupied building wakes on its own; random ones by rarity; pursuit only from reports | 0 | 11,052 (28.5%) |
| 2026-12-03 | Player health ([death.md](fidelity/death.md)): the hero script heals 3% of the missing health a tick after 7.5 s (4 s in survival), ticks max(2.5/amount, 0.3) s apart; survival below 10 with 3 s invincible; riders take no damage without bit 0x40000; difficulty is never read (0x8239CD40 only) | 0 | 11,052 (28.5%) |
| 2026-12-03 | Vehicle weapons ([vehicle-weapons.md](fidelity/vehicle-weapons.md)): turret yaw capped at `MaxYawSpeed` (0x82274530), pitch a critically damped spring with ω 8 (0x822749E8), defaults 20°/s; vehicle guns reload at once on the next pull (0x82285548); shells bend under g × `GravityScale` at constant speed, 0.08 s sub-steps (0x82295DF0) | 0 | 11,052 (28.5%) |
| 2026-12-03 | Helicopter and boat check ([flight.md](fidelity/flight.md)): the port matches both models; gaps: physics water height sums the first five waves (0x821D15A0), each boat float samples its own grid, a helicopter over a quarter in the water loses its rotor (0x821A2010); 12 step functions named | 0 | 11,052 (28.5%) |
| 2026-12-03 | Soldier fire control and rotor senders ([soldier-fire-control.md](fidelity/soldier-fire-control.md), [flight.md](fidelity/flight.md)): one fire control for soldiers and gunners (0x822C95D8); miss from `Accuracy`, `Honorable` and target facing, none from the shooter's movement; lead of a target seen within 0.1 s; a person's reach 1.1 × `FireRange`; burst and pause by distance, pause × 2 out of view (0x822F0098); rotor state 2 is never set; lift 5.0 comes only from an idle AI helicopter told `MaintainRotorSpeed` (0x822AF0E0); 18 functions named | 0 | 11,052 (28.5%) |
| 2026-12-03 | Population density and pursuit sends ([population-density.md](fidelity/population-density.md)): zone counts per viewer by priority, 2 and 2 outside (0x82233B88); passers-by from the far (62-70 m, 0.1 s) and near (8 m, 0.5 s) timers, kept within 50 m and taken past 100 m (0x82263318); none during a pursuit and no traffic doubling (0x82266090); pursuit sends by her state, one a type every 5 s (0x822371F8); 15 functions named | 0 | 11,052 (28.5%) |
| 2026-12-03 | Contract flow and HVT capture ([contract-flow-and-hvt-capture.md](fidelity/contract-flow-and-hvt-capture.md)): the contract's start, fee and bonuses, fail and retry are script; a kill pays half the bounty (script halving); the engine starts a subdue or carry from the taken prompt's text hash (0x8222A5A8), a paired `Subdue` from `KnockedDown` `Idle` (0x8225BE88) ending with the attacker's clip (0x8225C070), a carry with `PickUp` on both (0x8225C248); the player's `StowHvt` prompt at a free seat (0x82432F68, 0x822A6A90); 15 functions named, 3 earlier names corrected | 0 | 11,052 (28.5%) |
| 2026-12-03 | Player hijack and melee ([player-hijack-and-melee.md](fidelity/player-hijack-and-melee.md)): 26 hijack scripts on `MrxActionHijack`, four rule sets; press tests 0.5-1 s, a 35 s tug of war scored 1 − the seconds since the last tap against a driver every 1-1.2 s; wrong buttons fail (0x82356730); the bash press posts one bash a press (0x824333E0), refused only during a bash action (0x8222A828), no combos; disguise-drop direction corrected in economy.md | 0 | 11,052 (28.5%) |
| 2026-12-03 | Player weapons and aim assist ([player-weapons-aim-assist.md](fidelity/player-weapons-aim-assist.md)): no hitscan, per-metre drop and ×1000 headshots summed up from weapons.md; the `HumanCameraModifier` record (0x823F0EE0) picks one of three aim-assist sets (0x824C3E98, 0x824C6150), blended in (0x824C5520, 0x824C4038) and scaled by stick (0x824C5200, 0x824C5098); the pull is a sticky camera yaw pull, 5 m to 25 m, 0.25 s in and 0.5 s out (0x824BAB40); lock-on is the homing lock | 0 | 11,052 (28.5%) |
| 2026-12-05 | Mapping finished for the single-player code: the animation graph block ([animation-graph-nodes.md](fidelity/animation-graph-nodes.md)), the Pal sound engine ([pal-sound-engine.md](fidelity/pal-sound-engine.md)), the resource manager internals, math library, streams and ini reader ([resource-reads-math-and-ini.md](fidelity/resource-reads-math-and-ini.md)) and the last gameplay and engine stragglers ([engine-stragglers-and-helpers.md](fidelity/engine-stragglers-and-helpers.md)); 925 functions named in Ghidra. Counted with Ghidra names from here on: gameplay, engine and audio 11,229 of 12,581 (89.3%). The 1,352 left are co-op replication (0x82448000-0x824B7FFF), the network bitstream (0x8284A5C8-0x82853638) and EA online code (0x82560000-0x82565FFF), left on purpose | 925 | 12,137 (31.3%) |

Contributors can help: [CONTRIBUTING-RE.md](CONTRIBUTING-RE.md).

Havok RTTI survives (324 type descriptors, all `hk*`); the game's own
classes have none, so the split below is by address range.

## Split by area (estimated)

The linker placed each library in one run of addresses. Each range was
named from the source-file paths, class names and message text its
functions reference, and from the Lua native names. Boundaries are rounded
to 64 KB, so a few hundred functions near the edges may sit in the wrong
row. Covered counts re-measured 2026-12-05 (repo, PR bodies and Ghidra
names, 12,137 functions).

| Group | Functions | Covered | Share |
|---|---|---|---|
| Gameplay (game systems, Lua natives, front end, object types, player modes) | 9,296 | 8,216 | 88% |
| Engine (physics glue, vehicle dynamics, renderer, animation graph) | 2,586 | 2,493 | 96% |
| Audio (Pal sound engine) | 699 | 520 | 74% |
| System (XAPI, D3D runtime, C runtime, shader compiler) | 2,212 | 147 | 7% |
| Havok (physics, animation, MOPP, reflection) | 15,244 | 476 | 3% |
| Other middleware (Scaleform GFx, Lua VM, EA online SDK, DirtySDK, ad SDK, FaceFX, zlib, Bink) | 8,795 | 285 | 3% |

| Range | Group | Functions | Covered | Contents |
|---|---|---|---|---|
| 0x82150000-0x821AFFFF | engine | 1,095 | 1,095 | Physics glue, Havok integration, vehicle dynamics |
| 0x821B0000-0x821FFFFF | engine | 743 | 743 | Renderer: post, sky, water, terrain, trees, effects |
| 0x82200000-0x822FFFFF | gameplay | 2,815 | 2,815 | Game systems: actions, weapons, riders, hijack, AI behaviours and planner, save screens |
| 0x82300000-0x8235FFFF | gameplay | 1,576 | 1,576 | Lua natives and the script event manager |
| 0x82360000-0x8239FFFF | gameplay | 637 | 637 | Front end, profiles, leaderboards, PDA text |
| 0x823A0000-0x8240FFFF | gameplay | 2,508 | 2,508 | Runtime object and component types and their parameters |
| 0x82410000-0x8241FFFF | middleware | 134 | 134 | FaceFX glue, animation tables, bone-controller tracks |
| 0x82420000-0x824BFFFF | gameplay | 1,760 | 680 | Player modes, networked gameplay, PMC, camera, movies |
| 0x824C0000-0x824CFFFF | havok | 167 | 91 | Havok versioning |
| 0x824D0000-0x8255FFFF | middleware | 2,438 | 3 | EA online SDK |
| 0x82560000-0x8257FFFF | engine | 405 | 313 | Renderer: mesh shaders, device heaps |
| 0x82580000-0x825BFFFF | system | 712 | 9 | XAPI, D3D runtime, PIX, image loaders |
| 0x825C0000-0x826AFFFF | havok | 2,882 | 88 | Havok animation, physics, serialization |
| 0x826B0000-0x826CFFFF | middleware | 541 | 3 | EA DirtySDK networking |
| 0x826D0000-0x826FFFFF | middleware | 961 | 1 | In-game ad SDK, md5 |
| 0x82700000-0x827BFFFF | middleware | 2,935 | 14 | Scaleform GFx |
| 0x827C0000-0x827FFFFF | middleware | 976 | 47 | Lua 5.1.2 |
| 0x82800000-0x8280FFFF | engine | 342 | 342 | Animation graph (aim nodes, IK) |
| 0x82810000-0x8282FFFF | middleware | 692 | 84 | zlib, FaceFX runtime; from about 0x8282E000 the Pal engine's music player and front end (see [audio-system.md](fidelity/audio-system.md)) |
| 0x82830000-0x8284FFFF | audio | 699 | 520 | Pal sound engine (from about 0x82845900: the resource manager, see [streaming.md](fidelity/streaming.md)) |
| 0x82850000-0x8285FFFF | system | 378 | 134 | Locale and session glue |
| 0x82860000-0x8289FFFF | system | 1,122 | 2 | C runtime, D3D shader compiler |
| 0x828A0000-0x82A3DDFF | havok | 12,195 | 297 | Havok animation, collision, MOPP, class tables (about 10,400 small functions, one per Havok class) |
| 0x82A3DE00-0x82A4FFFF | middleware | 118 | 1 | Bink |

About 26,000 functions (Havok, middleware, system) are libraries the port
replaces rather than translates: Rapier for Havok, wgpu for D3D, our own
Flash renderer for Scaleform, `mlua` for the Lua VM. The part that has to be
understood function by function is the 12,581 functions in the gameplay,
engine and audio rows.

## Gameplay systems

Ratings follow [FEATURES.md](FEATURES.md) and
[GAPS.md](fidelity/GAPS.md). **Ported**: the 360's algorithm is in Rust.
**Partial**: runs, with parts invented or open. **Missing**: no 360-based
code. Each rating starts with one of those three words (the progress
site reads it and refuses to build otherwise).

"Port queue" lists what stands between a system and ported: ranks in the
[ranked port queue](fidelity/GAPS.md#ranked-port-queue-2026-12-05-after-mapping-finished)
and pull requests (`#123`). The progress site recounts on every merge to
main: once every rank listed is done and every PR merged, a partial or
missing system shows as ported, and once some are, a missing one shows as
partial. The site never lowers a rating written here, and a system with
an empty cell keeps the rating written here. Keep the cell complete: a
known gap with no rank or PR belongs in the rating text, not here, and
the system then needs a hand edit to reach ported.

| System | Rating | Main 360 entry points | Port queue |
|---|---|---|---|
| Physics frame and substeps | ported | step 0x82152E20; deferred impulses 0x82644F18; activate 0x8261EEB0 |  |
| Vehicle drive (cars, tanks) | ported: engine and gears, the push and its fade by the level speed (+0x174), steering, tyres, springs (the 360's push), wheels from `_CarWheel`, tanks, PIT, the mass changer against loose bodies, soft contacts in leaves; inferred: the mass changer as a linear correction after the solve, and the Tank Bike's 0.94 from the code (no bike on the 360's island) | engine and gears 0x821A0528, push 0x8219C518, level speed 0x8219ED6C, steer 0x821A020C, tyres 0x8219C118, tank 0x821A49E8, car contact 0x8219B038 |  |
| Helicopters, deliveries, winch | partial | deliver 0x822AFA18; pilot 0x822BCDC8; winch 0x82195C30, release 0x82195FF8 | 26, 27, #819 |
| Hijack | ported | 0x82332370, 0x82332750 | 21 |
| On-foot movement | partial | on-foot setup 0x82176F38, 0x8217A2D0; people's frame 0x8217B628; clip-driven moves 0x82179F40 ([locomotion.md](fidelity/locomotion.md)) | 8, 9, 15, 36, 38 |
| Camera | ported: on-foot rig, auto-look and aim assist, clearance for every camera (on foot and vehicles), car (follow, R3 reset, in-car view), helicopter, tank (line-up), turret (limits about the turret node), ragdoll, binoculars and scope (zoom record, depth of field, shot kick), shake ([camera.md](fidelity/camera.md)) | pad camera 0x8285A770, 0x8285A060; on foot 0x824C5520; clearance 0x824BDE40; car 0x824C0AA0; tank 0x824C86E0; turret 0x824C9198; binoculars 0x824BF3E0 | #1310 |
| Melee | ported: the bash (repeat as the 360's, high or low, 2 m target, box query), the shove's way to the body (0x82181858, 0x8216DD38) and mass, soldiers' bash on their clip events, subdue, carry pickup and drop driven by their clips, `StowHvt`, the minigame's tap timing; inferred: which body wrapper a standing person's list holds | 0x822D2348, 0x8222A828 | 10, 20 |
| Ragdoll and get-up | ported: the asset ragdoll and its joints, the builder's 20 kg spine body, dampings and speed limits, the blast and crash launches, the Havok joint motors, the limp timers, the time down, and the get-up (0.3 s into lying, up as the `Getup` clip ends, where the body lay, facing along it) for her and the people; not ported: Havok's constraint-tree inertia pass and a motion-type change (no rapier counterpart), two still tests of the limp update (untraced) | builder 0x8218F980; limp update 0x82190470; stand 0x8225CAE0; time down 0x82423848; crash toss 0x82428658 |  |
| Weapons, homing | partial | lock box test 0x822938C0, 0x82294318; 0x8234F458; fire cycle, rounds and hits in [weapons.md](fidelity/weapons.md) (0x82284678, 0x82283A10, 0x82297C00, 0x82296940, 0x8228BFA8) | 1, 2, 3, 11, 16, 17, 18 |
| Explosions and destruction | ported: falloff, `MinDamage` and the search box's corners (0x82291640, 0x82291B88); `Detail`'s rays at people, vehicles and the island's explosives, clear on nothing or the target (0x82292778); a seated rider found only in a `bIsRiderVulnerable` seat; each blast's own `DamageKey` column on people, vehicles and the world; the push by `MaxForce` and a wreck's death launch (0x8215C560, 0x8215D978); parts sent off by their states; falling pieces crushing the limp (0x8228B5F0). Left: damage lands in the same step as the rays, where the 360 waits one; a frag's push and a blast with no template use an invented 300; how a blast startles civilians (the hearing pass, 0x822FA410) is Soldier AI's | rigid push 0x8215CBC8; part damage 0x82399040; blast 0x82291B88, 0x82291640, 0x82292778; crush 0x8228B5F0 | P2, #explosions |
| Soldier AI | partial | soldier step 0x822B3130; planner 0x822EA9A8 (ported, not yet called); combat mover in progress; minds, percepts and goals in [ai-minds.md](fidelity/ai-minds.md) (0x822F8270, 0x822D9C10, 0x822DDF50, 0x822D0258, 0x822CFCB0) | 4, 5, 6, 7 |
| Pursuits and faction standing | partial: clock ported; standing runs through the game's own scripts; level and timer adjustments ported (#1204); skirmishes mapped, dormant in shipped play ([factions.md](fidelity/factions.md)) | 0x822371F8, 0x82239AD0, 0x82238020; skirmishes 0x8223CAE8 | 12, 14 |
| Traffic and civilians | ported | 0x822639A0, 0x82266090 | 13 |
| Hibernation | ported: wake radius (1.2 x `Distance`, 100 m without a record, placed records first, 7 m margin, flat), the pending wake queue with its budget and watchdog, attached objects following their parent, the components' ready checks (a vehicle waits for its model to be read), `GetHibernationDistance` -1 without a record (#1225, #1226, #1229, #1160, claude/hibernation-ported); per-viewer radii only for co-op (parked) ([hibernation.md](fidelity/hibernation.md)) | frame update 0x8225AE18; wake 0x8225A6F0; can wake 0x8225A368; managers 0x82405920; hibernate 0x82259B78; cell grid 0x82279920 | 29 |
| World streaming | ported: read priority from the archive and the read caps (#935), every request at Q3, the object models' quality band with the 7 m hold, a level per model read at the finest any prop asks, parts at their owner's level, `Object.AddQualityRef` holding a model's level, the loading wait; invented: the caps' values, the tie between equal priorities (nearest first; the 360's archive order behind `M2_STREAM_ORDER=archive`, since the port asks for cells by its own radius), which cells are wanted (within the detail radius); not traced: what asks for terrain's finer tiers, 0x821EC308 and 0x8224A0C8 | resource manager pump 0x82847740, start reads 0x82846768; loading wait 0x8220FEC8; object model levels 0x8226D6B0, quality band 0x8285B030; quality ref 0x82333050 |  |
| Missions and Lua natives | partial | natives 0x82300000-0x8235FFFF (all 1,576 cited, goal readers and filters in [lua-goals-event-queues-and-object-filters.md](fidelity/lua-goals-event-queues-and-object-filters.md); each native's engine callees in [lua-native-calls.md](fidelity/lua-native-calls.md); events in [script-events.md](fidelity/script-events.md), host in [script-host.md](fidelity/script-host.md), witness reports in [reporters.md](fidelity/reporters.md), every native against the port in [lua-natives.md](fidelity/lua-natives.md)); the mission logic itself is in the scripts | 22, 34 |
| Economy, shops, support, strikes | ported | run by the scripts through the natives above | 19 |
| UI, HUD, PDA (Flash) | partial | GUI natives 0x8231D448, 0x8231E000; HUD runtime 0x82380448; HUD events in [hud.md](fidelity/hud.md) (factories 0x8234CD68-0x82350B80, kind vtables 0x820D974C) | 37 |
| Saves and profile | ported; slots and steps mapped ([fidelity/save-slots.md](fidelity/save-slots.md)) | 0x8239B2F8, 0x8226F7A0, 0x8239D398 |  |
| Music and sound triggers | ported: the music state machine, groups and regions, the two-deck crossfade at markers, radios' random songs, one-shot pools, the cue limit and variation modes, the distance fade, the source fade-in, barks through the chatter manager, her remarks from her own chatter table; inferred: which event her remarks post (from her table's keys), and a wreck's remark stays the alpha's own list | music 0x823633E8, decks 0x8282F230; sound 0x82366AC0, 0x823667A0; source 0x8283CAB0; chatter 0x82253B70 |  |
| Renderer effects (sky, particles) | partial | atmosphere 0x821B5608; particles 0x821E3F38 |  |
| Co-op and online | missing (parked) | EA SDK range 0x824D0000-0x8255FFFF |  |

## Pace

| Week starting | Merged PRs | Functions newly cited in PR bodies | Gameplay |
|---|---|---|---|
| 2026-10-26 | 68 | 85 | 41 |
| 2026-11-02 | 151 | 438 | 297 |
| 2026-11-09 | 278 | 1,050 | 831 |
| 2026-11-16 | 52 | 160 | 95 |
| 2026-11-23 | 78 | 152 | 76 |
| 2026-11-30 (two days) | 26 | 67 | 38 |

## Estimate (not measured)

From the pace table: the last two weeks added about 190 newly cited
functions a week; the six weeks since 2026-10-26 averaged about 370.

- **Every gameplay, engine and audio function cited**: done for the
  single-player code on 2026-12-05 (measured, not estimated). The 1,352
  left are co-op and online code the port does not need yet.
- **Every function in the program cited** (about 36,100 left): 2 to 4
  years. Not a useful target, because most of it is Havok and middleware
  the port replaces.
- **Every single-player system above rated ported** (13 partial, 1
  missing): a judgement, not a count. 3 to 6 months at three threads.

What moves it: the thread limit (three at once); the Xenia check queue
(many open PRs wait on in-game measurement); the size of the open
systems (combat mover, locomotion, vehicle engine and gears, Flash
renderer); and how much of the 2,508 runtime-type functions at
0x823A0000-0x8240FFFF turns out to be parameter tables that the asset
parsers already cover, which would shrink the count a lot.

## How to repeat this

The function list comes from a read-only headless Ghidra run on a copy of
the 360 project, using a script that writes each function's entry, size,
name source, call edges and string references to local files (not
committed). A Python pass maps every 0x82/0x83 address from
`git grep origin/main` and from the PR bodies to the function containing
it, then counts by the ranges above.
From 2026-12-05 the count also includes names a person gave in the main
Ghidra project (auto names `FUN_`, `Function_`, `thunk_`, `LAB_`,
`switchD` and `caseD` do not count), dumped with a read-only headless run.
