# Fidelity program: physics, animation, character movement and UI

Standing engineering direction (owner, 2026-10-26): reproduce the original
game's physics, animation, character movement and UI behavior as faithfully
as the evidence allows. This work comes **after** the current beta priorities
(CI restore and the 32-bit test fix, the no-skip story test, timing
instrumentation and the 1080p benchmark).

The menus and most character animations already work and are not to be
rewritten. Treat them as working implementations that need targeted
corrections. Fix shared root causes before per-item patches. Accept a
per-item exception only when the original data or code proves it.

## Files

| File | What it holds |
|---|---|
| [ROADMAP.md](ROADMAP.md) | Subsystem inventory (what exists, what is known, evidence, gaps, validation, complexity, dependencies) and the recommended order |
| [GAPS.md](GAPS.md) | The fidelity-gap tracker: one record per gap, prioritized |
| [physics-frame.md](physics-frame.md) | The 360's physics frame: 1-3 substeps of dt/n, actions before them, deferred impulses |
| [combat-mover.md](combat-mover.md) | The 360's combat mover: `HumanCombat`'s move block, its 18 states, transitions and constants |
| [hibernation.md](hibernation.md) | The 360's hibernation: the cell grid, the wake test and its 7 m margin, the quality band, the budgeted wake queue, attached objects |
| [streaming.md](streaming.md) | The 360's resource manager: levels, who asks for which level (objects' quality band by distance), read queues, read order and caps, and what the loading screen waits for |
| [lod.md](lod.md) | Level of detail: which model LOD each view draws and the crossfade, `GenericLOD` stand-in objects, terrain fade and the low-resolution terrain, and damage kept through hibernation |
| [spawners.md](spawners.md) | Spawners: the four kinds of live spawner and their caps, when one sends someone (re-check wait, start delay, cycle, skips, damage states, radius types, leash), the list pick modes, doors and the building callback |
| [runtime-managers.md](runtime-managers.md) | Runtime component managers: what each component builds when its object wakes and takes down when it sleeps or is destroyed, the resource wait, and the manager method table |
| [pedestrian-movement.md](pedestrian-movement.md) | Passers-by on the move: sidewalk routes, the path follower, stepping round people, cars and props |
| [script-events.md](script-events.md) | The 360's `Event` library: the 44 event kinds, their channels, and the order events fire in each frame |
| [script-event-kinds.md](script-event-kinds.md) | Each `Event.<Kind>` outside the GUI ones: what it reads, when it fires and what it passes (proximity, boundaries, seats, winch and tow, hibernation, readiness, grounded, visible, physics events, game state, player, context actions, airstrikes, animation and state events, minigames, buttons, movies, script posts, weapons) |
| [script-host.md](script-host.md) | The 360's script host: the globals the scripts see, modules, imports and asset requests, GC pacing, and how the save text is written |
| [script-modules.md](script-modules.md) | Script modules and the Lua binding helpers: module chunks and dependencies, the load states through `Init` and `Deinit`, queued calls, callbacks with their data, and the argument and table helpers natives use |
| [debris.md](debris.md) | Debris: which `DebrisEffect` records fire on impacts, object events and deaths, where pieces start and how they are launched, the spawn queue, the disposal pools, hiding and fades |
| [interaction-tables.md](interaction-tables.md) | The six two-key interaction tables (damage, particles, sounds, decals), how a hit finds its part's keys, and the main loop's frame timing |
| [save-slots.md](save-slots.md) | The save manager's 50 slots, requests and timed steps, autosave checks, the save list's time text, console settings, and the rider's exit slide |
| [grapple.md](grapple.md) | The grappling hook's queue, line-of-sight test, rope and release; footstep, wake and plant effects of moving people; the people's physics jobs |
| [physics-glue.md](physics-glue.md) | The game's layer over Havok: the physics actor, part keys, shapes, contact reporting, hit collectors, motors and the error reporter |
| [animation-system.md](animation-system.md) | Which animated objects update each frame and the time budget, poses and the ragdoll's bone masks, sway joints, and the driving pad mapping |
| [player-slot.md](player-slot.md) | The boat, tank and use pad handlers, the player's mode layers, the crosshair's target and aim point, binocular and satellite events, the co-op tether |
| [animation-components.md](animation-components.md) | The FaceFX component, the look-at twist, bone movers, and the human state table lookups |
| [road-routes.md](road-routes.md) | The road-graph route search (GPS route), the new-vehicle fade-in, the camera probes and spawn timers, dynamic roads and the road registry |
| [turrets-and-lights.md](turrets-and-lights.md) | How a turret picks the clear way round, vehicle brake and reversing lamps, the Xbox save dialog, hibernation's record pool |
| [boot-and-frame.md](boot-and-frame.md) | System wiring at boot, level start, the millisecond clock and frame tasks |
| [chatter-manager.md](chatter-manager.md) | Which barks are heard and when, chatter target words, frame pacing, vehicle takeover |
| [ai-state-tree.md](ai-state-tree.md) | The AI state tree and its selectors, interest scoring, the stimulus pool |
| [melee-and-state-machine-plumbing.md](melee-and-state-machine-plumbing.md) | Melee events, model state machine resources and their script machine, queue plumbing |
| [ui-renderer-and-event-readers.md](ui-renderer-and-event-readers.md) | The Flash UI draw layer, kill volumes, event queues with several readers |
| [pursuit-units-and-sm-instances.md](pursuit-units-and-sm-instances.md) | Pursuit units' leash, hunt order and spawn points; state machine instances; the heat grid |
| [combat-mover-states-and-sight-queue.md](combat-mover-states-and-sight-queue.md) | The combat mover's state table, obstacle detours, the sight queue, the goal list |
| [spawn-list-streaming.md](spawn-list-streaming.md) | Spawn lists, their 4-template rotation, the debris pools' slot list, atmosphere regions |
| [weapon-system-and-event-queues.md](weapon-system-and-event-queues.md) | The weapon system's queues, shot owners, buffered contacts, more event queues |
| [ai-behaviour-flags-and-actions.md](ai-behaviour-flags-and-actions.md) | The `AiBehavior` bits, AI action posts, remarks from stimuli, danger sectors |
| [ai-world-state.md](ai-world-state.md) | The planner's current state bits, plan nodes, aim points, weapon rating |
| [road-follower-and-mind-setup.md](road-follower-and-mind-setup.md) | The road follower, the driver's player check, block memory, eye heights, the mind's constructor |
| [weapon-mounts-and-inventory.md](weapon-mounts-and-inventory.md) | Stow, equip, drop and pickup of a carried weapon, weapon mounts, magazine clip events |
| [mind-path-trail.md](mind-path-trail.md) | A mind's path trail: nodes, corners, Hermite pieces, closest point; strongest percepts |
| [round-pool-and-seekers.md](round-pool-and-seekers.md) | The round pool's trim, homing seekers' targets, weapons put in the hand or thrown away |
| [gravity-scale-and-seat-helpers.md](gravity-scale-and-seat-helpers.md) | Thrown items' extra fall, impact queue post, exit slide ticks, seat and claim helpers |
| [heli-idle-and-rider-exit.md](heli-idle-and-rider-exit.md) | The `HeliIdle` task, leaving a seat, snapping to ground or falling |
| [debris-pool-weight-and-sets.md](debris-pool-weight-and-sets.md) | The debris pools' slot weight and clear, slot overrides, small sets |
| [scripted-mind-setup-and-hearing.md](scripted-mind-setup-and-hearing.md) | A person's mind: behaviour switches from the template, the loudest sound, passengers leaving |
| [last-822-turret-aim-and-turns.md](last-822-turret-aim-and-turns.md) | AI turret aim, the 45° facing dead zone, combat end, junction turn choices |
| [component-table-inserts.md](component-table-inserts.md) | Component tables' typed inserts and erases, keyed table destructors, the `Rope` table |
| [component-keyed-tables.md](component-keyed-tables.md) | Keyed component tables: add, replace and remove listeners, removing links, builders |
| [component-store-internals.md](component-store-internals.md) | Component stores inside: hash index, paged records, iterators, registry lists, object model table setters |
| [component-schema-and-managers.md](component-schema-and-managers.md) | Field reads by name, enums, string pools, component start-up, runtime-manager destructors, strap-on and tentacle bone controllers |
| [front-end-gui-and-shell.md](front-end-gui-and-shell.md) | Flash movie events, the GUI Lua side, shell prompts, minimap and GPS line, partner tags, HUD text widgets, the alarm message, homing target markers |
| [lua-goals-event-queues-and-object-filters.md](lua-goals-event-queues-and-object-filters.md) | `Ai.Goal` readers by name and kind, script event manager queue readers, object filter syntax, panic points |
| [physics-glue-queries-and-event-queues.md](physics-glue-queries-and-event-queues.md) | Deferred rays and shape casts (one frame late, 512/128 a frame), engine event queue readers, `PgHavokManager` life cycle, vector and box helpers |
| [dlc-packages-and-online-queue.md](dlc-packages-and-online-queue.md) | DLC `package.cfg` keys and package mounting, the online event queue, network id lookup |
| [physics-actors-parts-and-resource-handlers.md](physics-actors-parts-and-resource-handlers.md) | Physics actor part helpers, point chains, a falling point, contact filters, Havok memory hooks, resource-type handlers |
| [camera-classes-and-movie-player.md](camera-classes-and-movie-player.md) | Camera class helpers, boundary effect, road-following path, camera event queue, XMV movie player |
| [ride-requests-and-net-replication.md](ride-requests-and-net-replication.md) | Packed ride requests and seat takeovers, ride aim, network bit packing and replicator channels |
| [renderer-models-post-effects-and-fx.md](renderer-models-post-effects-and-fx.md) | Renderer lifetime and render-thread callbacks, light pool, post-pass shader parameters, LOD fade, model loading, effect systems |
| [renderer-water-trees-terrain-and-ui.md](renderer-water-trees-terrain-and-ui.md) | The sea's 20 waves and height test, half floats, effects, decals, trees, terrain, scrub, lights, ribbons, roads and the UI renderer |
| [engine-memory-shaders-and-file-cache.md](engine-memory-shaders-and-file-cache.md) | The allocator and device heaps, the shader library and shared constants, the primitive draw list, the DVD cache |
| [animation-tables-and-bone-tracks.md](animation-tables-and-bone-tracks.md) | Sequence, animation and transition table loaders; the per-component bone-controller tracks (rotor, wind, fake wheel, physics actor); the building-collapse piece |
| [contact-dispatch-and-soft-contacts.md](contact-dispatch-and-soft-contacts.md) | The physics library's contact-listener loops, soft contacts for bodies that report contacts, the car listener, and a lead on the trailers' ease-back (a process-wide easing static) |
| [locomotion-node-gait-pick.md](locomotion-node-gait-pick.md) | The locomotion node's gait picker and its inputs: raw level speed from the physics proxy, standing at 0.1 m/s, heading smoothing, forward/backward hysteresis |
| [locomotion.md](locomotion.md) | The 360's on-foot movement: the `_HumanPhysics` fields, the Havok character (slope limit, capsules), the people's frame, stances, and which actions their clips move |
| [hud.md](hud.md) | How the 360 drives the HUD: the 16 `Gui*` events the engine fires to the scripts, which values each carries, how often, and what our port still misses |
| [hud-markers.md](hud-markers.md) | World markers, blips, the waypoint, the minimap's engine side and the PDA camera: records, settings, each frame's build and drawing, the GUI natives still missing, and the port checklist |
| [vehicle-weapons.md](vehicle-weapons.md) | Turret yaw capped at `MaxYawSpeed`, pitch on a critically damped spring (ω 8), defaults 20°/s; vehicle guns reload at once on the next pull; shells keep their speed and bend under g × `GravityScale` (default 0) in 0.08 s sub-steps |
| [soldier-fire-control.md](soldier-fire-control.md) | One fire control for soldiers and gunners: the wandering miss (`Accuracy`, `Honorable`, target facing; not the shooter's movement), the lead of a moving target, a person's reach 1.1 × `FireRange`, bursts and pauses by distance with the pause doubled out of view |
| [population-density.md](population-density.md) | How many passers-by and vehicles are kept round the player (zone counts, 2 outside), where passers-by come out (62-70 m, 8 m) and go (50 m/100 m), none during a pursuit; what a pursuit sends by her state, one a type every 5 s |
| [contract-flow-and-hvt-capture.md](contract-flow-and-hvt-capture.md) | How a contract starts, pays (fee + bonus), fails and retries (all script); an HVT kill pays half its cash, a capture all of it; the engine's subdue and carry from the prompt's text, no struggle minigame; loading the prisoner by the player's `StowHvt` prompt at a free seat |
| [player-hijack-and-melee.md](player-hijack-and-melee.md) | The hijack as its scripts play it: sections, press tests of 0.5-1 s, a 35 s tug of war against a driver tapping every 1-1.2 s, failure into a ragdoll; tank, helicopter, APC and Solano rule sets; the minigame's tap value and wrong-button failures; player melee has no combos, one bash a press refused only mid-bash |
| [player-weapons-aim-assist.md](player-weapons-aim-assist.md) | The player's guns: rounds fly (no hitscan), per-metre damage drop, headshots ×1000; the aim assist as a sticky camera yaw pull with three strength sets picked by the gun's record (5 m to 25 m, 0.25 s fade-in, 0.5 s fade-out); lock-on is the homing lock |
| [animation-graph-nodes.md](animation-graph-nodes.md) | Every function in the animation graph block: node classes, animation table rows and their row cache, samplers, the locomotion node's weight easing (0.3, 0.2, 0.7) |
| [pal-sound-engine.md](pal-sound-engine.md) | The Pal sound engine underneath the game's audio: categories and fades (0..1, refused outside), pools, instances, the five voice states, XAudio, the sound database (hash over 1,024 entries), cue variations, rolloff, reverb |
| [resource-reads-math-and-ini.md](resource-reads-math-and-ini.md) | The resource manager's internals (type map, block allocator, archive, read requests), the engine math library, streams and the ini reader |
| [engine-stragglers-and-helpers.md](engine-stragglers-and-helpers.md) | The last unnamed gameplay and engine functions, and pattern-named helpers (deleting destructors, unwind funclets) |
| [weapons.md](weapons.md) | The 360's guns: the fire cycle and its carried cooldown, reloads, rounds that fly (no hitscan), the drop over range, headshots, hits into cars |
| [stimuli.md](stimuli.md) | The 360's AI stimuli: what each person, vehicle and event offers to be seen and heard, the refresh tiers, the event radii and the noise classes |
| [ai-minds.md](ai-minds.md) | The 360's AI minds: the manager's time budget, one mind's update, percepts and attitude, the ten percept handlers, and the goal list (priorities, decay, the 5 percent margin, the idle goal) |
| [ai-planner.md](ai-planner.md) | The 360's AI planner: all 57 tasks with weights and callbacks, how a plan is built and run, abort tests and plan end, and how tasks drive the mover, cover and close combat |
| [contracts.md](contracts.md) | The engine's side of contracts: what contract start and end do, the mission-state poll, and mission-gated chatter |
| [ai-driving.md](ai-driving.md) | AI driving: what the port already has, the road task, lane choice and changes, and the seven reactions to a car close ahead |
| [ai-vehicle-following.md](ai-vehicle-following.md) | AI vehicle driving, the rest: the whole picture against the port, the path follower's reach, point search, stuck time and forward ray, the `Follow` role, convoys and escorts |
| [animation-graph.md](animation-graph.md) | The 360's animation graph: the per-person driver (key, rebuild, `Complete`), node kinds, blends and bone partitions, and the seat-idle and drive-by sub-graphs |
| [animation-events.md](animation-events.md) | Clip events (the event queue, its seven readers, all 30 event names and what each does), per-bone blending and the five bone partitions, the action-over-locomotion layers, who hears `Complete`, and the port checklist |
| [factions.md](factions.md) | Factions: standing lives in the scripts; the pursuit's level and timer adjustments, custom pursuit and restrictions; faction skirmishes; the strike plane spawn and exit point |
| [economy.md](economy.md) | Faction mood and the economy: relations, cash and fuel, bribes, the shop, rewards, supply drops, and the faction-zone trespass detector the port lacks |
| [audio.md](audio.md) | Audio's gameplay side: the sound frame, how an event becomes a cue (the `Sounds` table's scoring), contact and vehicle events, radios, and the Pal steps that change what is heard |
| [audio-system.md](audio-system.md) | Audio, part 2: the bank manager, the music player's decks and crossfades at markers, the frame's hand-off to Pal, one-shot pools, the cue limit and variations |
| [damage.md](damage.md) | Damage: fire areas and what burns, invincible flags, a ridden vehicle's damage stages and chatter, and the damage components (`BuildingDestruction` is never read) |
| [kit.md](kit.md) | The player's kit: inventory records and slots, reload rules, grenades and C4 into the hand, the throw's speed curve, weapon offers and vehicle pickups |
| [usables.md](usables.md) | Mounted guns (limits, couplings), paired doors, usable components; no overheating; outposts run by scripts |
| [civilians.md](civilians.md) | Passers-by: brains, sidewalks and chats, panic causes, flee, cower, fake dead; no vault; melee and swimming already ported |
| [flight.md](flight.md) | Helicopters and boats checked (no damage spin), strike planes' flight: curve, bank, drops, lead-in, leaving at the map edge |
| [support-strikes.md](support-strikes.md) | Support and air strikes: designators (smoke, laser), ordnance launch and fuses, cone and carpet patterns, the flyby path, helicopter delivery and pickup, costs, and the port checklist |
| [progression.md](progression.md) | Unlocks, shop, PDA (script-side), the engine's achievement grants and leaderboard |
| [vfx.md](vfx.md) | Particle effect pool and budgets, decals, camera shake; screen effects |
| [particles.md](particles.md) | Particle effects in depth: template and component fields, keyed settings, how many particles and where, following objects, hardpoints and bones, when an effect ends, and the port checklist |
| [death.md](death.md) | Health and regen, downed versus dead, co-op revive, retry and the load reset |
| [lua-natives.md](lua-natives.md) | Every native the 360 registers, what the port answers, and the gaps ranked by script calls |
| [lua-native-calls.md](lua-native-calls.md) | Each native's handler and the engine functions it calls past the binding layer ([full table](lua-native-calls.tsv)); the binding helpers; the used gaps with their callees |
| [atmosphere.md](atmosphere.md) | What `Graphics.Atmosphere` does: each script key, how changes blend and restore, and the port checklist |
| [components.md](components.md) | The object component tables: the record store, the registry (loader, schema version, slow reader), how the layer reader fills them, and all 215 components with their loaders, tables and methods |
| [riders.md](riders.md) | Who rides in or on what: the seat and rider links, seat types, entrance scoring and seat claims, the hijack start, the blocked-entrance test, the rider's states and their enter, exit, seat-switch and hijack-abort handlers |
| [roads.md](roads.md) | Roads and junctions: the runtime junction, its traffic controllers (stop sign, lights, yield queue, turn arms), the route graph, the road cursor, lane counters, destroyed roads |
| [game-flow.md](game-flow.md) | Game flow and start-up: the 18 game-flow states and their handlers, the New Game chain, pause checks, the ini and wad start-up, and the 37 per-kind resource registries |
| [vehicle-physics.md](vehicle-physics.md) | Physics actors (13 classes and their kinds), the shared actor interface, Havok actions and listeners, the `_CarPhysicsV2` record layout, fixed handling for AI-driven cars, upside-down and car-hit events, no damage-to-handling path |
| [reporters.md](reporters.md) | The 360's witness reports: infraction tallies, who reports the PMC and when, the `Report` callbacks |

The audit behind both files was made from the code on `main` at `de7ea9d`
and the project's notes. It was done without the PC: nothing here was
checked against footage, the game's data or the 360 program in this round.
Every gap says which of those checks it still needs.

## Evidence levels

Every recovered behavior carries one of these labels. They extend the
module-doc provenance tags in the project instructions (From the 360 code,
From samples, From footage, Invented).

| Level | Meaning | Module-doc tag |
|---|---|---|
| **Recovered** | Read directly from the original. Always say which kind: **recovered data** (a structure and its values, decoded from the game's files) or **recovered code** (a consumer traced in the 360 program: what the runtime does with the data) | From samples / From the 360 code |
| **Verified** | Our Rust behavior matches a reference derived from recovered code (an emulator of the traced 360 function) on stated test cases, within a stated tolerance | From the 360 code, plus the test that pins it |
| **Inferred** | Follows from several pieces of evidence, but nobody has read it directly | Inferred |
| **Approximated** | The evidence is incomplete, so values were fitted to footage or measurements | Inferred (fitted) |
| **Invented** | The original behavior is unknown, so we chose values that work | Invented |

When the original behavior itself has not been established, the gap
record says **Unknown** and names the research needed. Unknown describes
the original. The five levels describe what we know about it.

### What each step does and does not establish

Recovery happens in separate steps. Each step proves only its own claim:

1. **Data recovered.** We can parse a table, read its rows and name its
   columns. This shows the structure and values exist. It does not show
   how the runtime uses them. Example: decoding the transition table's
   rows is recovered data.
2. **Consumer traced.** We have found the 360 function that reads the data
   and recovered what it computes: selection rules, equations, order,
   defaults, how special values like -1 are handled. Only this step shows
   how the original engine uses the data. Example: knowing how the engine
   picks and applies a transition means tracing the code that reads the
   transition table.
3. **Reimplemented.** Our Rust code does what the traced consumer does.
   This step is still unverified.
4. **Verified.** A separate check compares our Rust against a reference
   built from step 2, for example an emulator of the traced function, and
   reports the error.

Some evidence can look stronger than it is:

- **Field names found by hash match.** The database keys fields by hash.
  A name that hashes to a key (`MaxForce`, `GearOptRPM`) is a strong
  match, but its meaning is still inferred until a consumer is traced.
- **Agreement between two decoders.** If our decoder agrees with an
  independent decoder, both read the data the same way. That is not
  verification against the original runtime.
- **Footage.** Footage is behavioral or visual evidence of what the player
  saw. It can support Inferred or Approximated, and it can check a visible
  result. It is never proof of the original's internal implementation.
- **Working in play.** "It looks right" or "the contract completes" shows
  the behavior is plausible. It does not show the behavior is recovered.

Matching an emulator of the 360 code earns "Verified". It does not prove
hardware equivalence (VMX128 rounding, denormals, operation order on the
real CPU), and the record should say which reference and tolerance were
used.

## Gap record

Each gap in [GAPS.md](GAPS.md) has an id (`A` animation, `M` character
movement, `P` physics, `U` UI, `T` terrain), a class, a priority and these eight fields:

1. **Original**: what the original game does, with its evidence level
   (or Unknown), naming which step above each claim has reached.
2. **Ours**: what the Rust implementation does now (file and line).
3. **Difference**: what a player sees.
4. **Likely cause**: the underlying cause, shared or local.
5. **Evidence available**: data, 360 code, footage, measurements.
6. **Proposed correction**.
7. **Verification**: the measurement before and after, and the regression
   test that pins it.
8. **Risk**: what else could break, and how to guard it.

**Classes:** Functional bug · Visual discrepancy · Timing discrepancy ·
Animation/movement discrepancy · Behavioral discrepancy · Unknown pending
investigation.

**Priority** is visible impact times how often players meet it:

- **P1**: seen constantly (every step, every drive, every menu screen).
- **P2**: seen often (every fight, every vehicle type, every mission).
- **P3**: seen occasionally or only when looking for it.

Do not polish P3 gaps while P1 gaps in the same system are open.

## Rules for fixing a gap

- One measurable outcome per round: measure, change, measure again, report
  both numbers.
- Research before a change: find the original behavior in the 360 program
  or the data first. A footage fit is "Approximated" and says so in code.
- Shared code (the `Animator`, the character controller, the vehicle model,
  the Flash renderer) changes only with a regression check across the whole
  roster it serves: every hero and soldier rig, every vehicle class, every
  menu movie, every supported aspect ratio.
- Keep working behavior. Where a new rule disagrees with a pick that was
  matched to footage, log the disagreement and resolve it with evidence
  rather than silently replacing the pick.
- Clean-room rules are unchanged: never commit game assets, executable
  bytes, decompiler databases or raw decompiler output; record addresses,
  names, constants and equations as permitted symbol metadata
  (`symbols/*.toml`) and in module docs.

## Updating the tracker

Add a gap when a playtest, footage comparison or code read finds one. Close
it with the PR that fixes it, the before/after numbers and the test name.
Keep closed gaps in a short "Closed" table at the end of GAPS.md so the
evidence stays findable.
