# Helping finish the port

The Beta is rebuilt from what the original game's Xbox 360 program does.
Mapping that program is finished: every gameplay, engine and audio function
the single-player game uses has a name (11,229 of 12,581, 89%; 12,137 of all
38,832 functions). What is left unnamed is co-op and online code the port
skips. The work now is porting what was mapped, so the most useful help is
evidence that replaces a guess: the original's rule for a value that is still
invented, or a measurement from footage that checks the port.

You don't need to write Rust to help. A good finding is an address or a
measurement, what it shows, and how you know.

## Ground rules

These are not negotiable. A submission that breaks one is closed and removed.

- **Never post decompiler or disassembler output.** No pasted pseudo-C, no
  listings, no screenshots of either. Describe the behavior in your own words.
- **Never post game files, extracted assets or executable bytes**, whether
  encrypted, decrypted or patched. Don't link to them either.
- **Use only your own legally obtained copy** of the game. Don't ask others for
  files, and don't share yours.
- **Never copy code, shaders or assets from other projects.**
- Install paths are written as `<install dir>`. Leave personal details out of
  logs.

Before you commit, run `cargo xtask check-files`. It reads every file git
tracks or has staged, both the staged copy and the one on disk, and fails
with the file's name and the reason when it finds:

- a game file's name: `.wad`, `.block`, `.pws`, `.bik`, `.gfx`, `.iso`,
  `.xex`, `.exe`, `.dll`, `.pdb`, `.idb`, `.i64` or `.gzf`;
- a binary that starts like a game archive or asset (`FFCS`, `SCFF`, `sges`,
  `segs`, `UCFX`, `XFCU`), a Bink or Scaleform movie, an Xbox 360 executable
  or content package, a Windows program or a disc image, whatever its name;
- any binary over **256 KiB** (262,144 bytes). A file is binary when it holds
  a NUL byte or is not UTF-8; text has no limit.

New files are only checked once you `git add` them. A pass does not prove a
file is yours to share: small extracted pieces with no signature, such as a
single texture or a compiled script, get through. The ground rules above
still apply. Nothing runs the check for you; it is not a Git hook or a CI
step.

What you may send: addresses, names you propose, signatures, structure offsets
and sizes, constants, call relationships, and a plain description of what the
code does, with the evidence for it.

## What a finding looks like

Open a [function finding](https://github.com/bstoney-yt/Mercenaries-2-Decompilation/issues/new?template=function-finding.yml)
issue. Include:

| Field | Example |
|---|---|
| Address | `0x82152E20` (Xbox 360 retail build, image base 0x82000000) |
| Proposed name | `PhysicsWorld::Step` |
| Signature | `void (PhysicsWorld *this, float dt)` |
| Behavior | Takes `n = trunc(dt × 59.999996 + 0.99)` substeps, clamped to 1..3, each of `dt / n`. Runs the actions before them. |
| Evidence | Where the constant is loaded and what it is compared against, the callers that show what it is for (for example, called once a frame from the game loop at 0x8xxxxxxx), and Xenia memory reads if you made any |
| Confidence | Verified, traced or guessed (see below) |
| System | One of the rows in the table below |

The confidence levels match the project's provenance tags:

- **Verified:** checked against the running game, such as an emulator memory
  read or a measurement matching footage.
- **Traced:** read from the code: the value's load, its transform and where it
  is used were followed.
- **Guessed:** a likely reading from names, strings or call shape. This is
  still useful, so say that it's a guess.

Accepted findings go into the code's module docs and the `symbols/*.toml`
tables (format in [symbols/README.md](../symbols/README.md)) with credit in
the pull request.

## Where help is most useful

1. **A value on the "Still invented" list** in
   [fidelity/GAPS.md](fidelity/GAPS.md#still-invented-2026-12-01). Each one is
   a guess in the port today; tracing the original's rule replaces it.
2. **Footage measurements** of the original: speeds, distances, timings and
   what happens in a given situation, compared with the same thing in the
   Beta. Describe what you measured; don't upload footage of the game.
3. **The open items** in the systems table below, which follow the ranked
   port queue in [fidelity/GAPS.md](fidelity/GAPS.md).

Naming more functions is now the least useful kind of help, because the
single-player code is all named.

The program has 38,832 functions. About 26,000 of them are libraries the port
replaces rather than translates: Havok (replaced by Rapier), Scaleform,
the Lua VM, the D3D runtime, EA's online SDK and Bink. **The 12,581
functions in the gameplay, engine and audio ranges are what matter.** Full
counts and method: [coverage.md](coverage.md).

| Range | Contents | Functions | Mapped |
|---|---|---|---|
| 0x82150000-0x821AFFFF | Physics glue, Havok integration, vehicle dynamics | 1,096 | 1,095 |
| 0x821B0000-0x821FFFFF | Renderer: post, sky, water, terrain, trees, effects | 743 | 743 |
| 0x82200000-0x822FFFFF | Game systems: actions, weapons, riders, hijack, AI behaviors and planner | 2,815 | 2,815 |
| 0x82300000-0x8235FFFF | Lua natives | 1,576 | 1,576 |
| 0x82360000-0x8239FFFF | Front end, profiles, PDA text | 637 | 637 |
| 0x823A0000-0x8240FFFF | Runtime object and component types and their parameters | 2,508 | 2,508 |
| 0x82420000-0x824BFFFF | Player modes, PMC, camera, movies; co-op replication (0x82448000-0x824B7FFF, left on purpose) | 1,760 | 680 |
| 0x82800000-0x8280FFFF | Animation graph (aim nodes, IK) | 342 | 342 |
| 0x82830000-0x8284FFFF | Pal sound engine, resource manager; network bitstream from 0x8284A5C8 (left on purpose) | 699 | 520 |

Counts measured 2026-12-05. Every function in these ranges that is not
co-op or online code now has a name; what is left is the co-op
replication layer, the network bitstream and EA's online SDK, which the
single-player port does not need.

The ranges were named from the strings, class names and Lua natives their
functions use. Their edges are rounded to 64 KB, so they're approximate.

## Systems and what's still open

**Ported** means the 360's algorithm is in Rust. **Partial** means it runs,
but some parts are invented or still unknown. **Missing** means there's no
360-based code yet. Known entry points are the places to start reading.

| System | Status | Known entry points | Most wanted |
|---|---|---|---|
| Physics frame and substeps | ported | step 0x82152E20; deferred impulses 0x82644F18; activate 0x8261EEB0 | The frame order of game logic, physics and animation |
| Vehicle drive (cars, tanks) | partial; physics actors and car handling mapped ([fidelity/vehicle-physics.md](fidelity/vehicle-physics.md)) | engine and gears 0x821A0528, push 0x8219C518, steer 0x821A020C, tyres 0x8219C118, tank 0x821A49E8; actor classes 0x820C8118; AI handling 0x8218A6F0 | Contact listeners 0x8263B1D8 and 0x82641738; an empty car's brakes; the car's +0xC4 and wheel steps (vector code); event 0x39D42118's name |
| Helicopters, deliveries, winch | partial | deliver 0x822AFA18; pilot 0x822BCDC8; winch 0x82195C30, release 0x82195FF8 | How cargo hangs from the winch |
| Hijack | ported | 0x82332370, 0x82332750 | |
| On-foot movement | mapped, partly ported ([fidelity/locomotion.md](fidelity/locomotion.md)) | setup 0x82176F38; step 0x8217A2D0; people's frame 0x8217B628; stance 0x82178110; clip-driven moves 0x82179F40 | What fills the push vector (+0x604, +0x7E4); who reads `MaxFallSpeed` and `JumpGraceSeconds` |
| Grappling hook | mapped, partly ported ([fidelity/grapple.md](fidelity/grapple.md)); the port's aim and pull are invented | messages 0x82171CE0; start 0x821721D8; rope 0x82174408; release 0x82172948; movement effects 0x8217D0A8; plant push 0x82177E00 | The reel speed and hand placement (VMX code at 0x82172D10, 0x821734D0); hashes 0x892CF579 and 0x7A313866 |
| Physics glue (Havok layer) | mapped ([fidelity/physics-glue.md](fidelity/physics-glue.md)); Rapier replaces it in the port | actor add 0x8216DC00; part lookup 0x8216ED50; contact reporting 0x8216D108; error reporter 0x82169210 | The VMX functions (velocities, motor step); what body kind 0x13 is |
| Animation system and driving pad | mapped ([fidelity/animation-system.md](fidelity/animation-system.md)); the port has no distance order, budget or sway joints | frame 0x8242C328; collect 0x8242AFF8; evaluate and apply jobs 0x8242C970, 0x8242CCC8; sway joint 0x82424BB8; driving pad 0x8242FCC0, stick remap 0x8242DED8 | The config values (0xBF7F49A0) and distance tables; which models sway |
| Player slot, vehicle pads, aim target | mapped ([fidelity/player-slot.md](fidelity/player-slot.md)); the port's tank and boat steering and its target pick differ | boat pad 0x824301A0; tank pad 0x82430CD8; mode layers 0x824385F8; aim target 0x8243B890; aim point 0x8243C090; co-op tether 0x8243C620 | Which mode classes 0x820EC928 and 0x820EC978 are; the satellite map's limits |
| FaceFX, look-at, bone movers | mapped ([fidelity/animation-components.md](fidelity/animation-components.md)); FaceFX is in the port, the look-at and bone movers are not | FaceFX component 0x8241C470, 0x8241C798; look-at 0x8241E9E8; bone mover 0x8241BB20 | The look-at's yaw limit; which objects use bone movers |
| Road routes, new-vehicle fade, dynamic roads | mapped ([fidelity/road-routes.md](fidelity/road-routes.md)); the port has the spawn rings but not the road-graph routes, the fade-in or dynamic roads | route search 0x82260A68; fade 0x82261F28; probes 0x82265C58; dynamic roads 0x82268078 | What the faded second value is; the four population tunables |
| Turrets, vehicle lamps, save dialog | mapped ([fidelity/turrets-and-lights.md](fidelity/turrets-and-lights.md)); the port turns turrets straight and lights reversing lamps from rolling back | turret turn 0x82275198, sweep 0x82274E10; lamps 0x82277020; save dialog 0x82270210 | Lamp kind 5's switch; material 0x2003 |
| Boot, system wiring, frame tick | mapped ([fidelity/boot-and-frame.md](fidelity/boot-and-frame.md)); plumbing the port does its own way | wiring 0x82215FD8; level start 0x82216860; clock 0x82217B10 | The pads' two ready flags |
| Chatter manager, frame pacing | mapped ([fidelity/chatter-manager.md](fidelity/chatter-manager.md)); the port has no chatter manager | flush 0x82253FC0; range 0x82253888; target words 0x82254450; pacing 0x82258780 | The unnamed target words; the shipped pacing preset |
| AI state tree, interest | mapped ([fidelity/ai-state-tree.md](fidelity/ai-state-tree.md)); the port's brains are Rust state machines | update 0x822FC490; selectors 0x822FC168, 0x822FCE78, 0x822FD310; interest 0x822F2898 | Which detail level each period is for; who calls the interest pick |
| Melee events, model state machines | mapped ([fidelity/melee-and-state-machine-plumbing.md](fidelity/melee-and-state-machine-plumbing.md)); the port's animation states are fixed in Rust | loader 0x8222CC90; script run 0x8222ED78; melee subscribe 0x8222A140 | The script operations and their hashes; the melee agent event |
| Flash UI renderer, event queue readers | mapped ([fidelity/ui-renderer-and-event-readers.md](fidelity/ui-renderer-and-event-readers.md)); the port draws its UI with its own renderer | blend 0x82200948; masks 0x82201738; kill volume 0x82205468; queue read 0x822065B8 | The 15 blend modes' states; what queue 0x8322DA60 carries |
| Pursuit units, state machine instances | mapped ([fidelity/pursuit-units-and-sm-instances.md](fidelity/pursuit-units-and-sm-instances.md)); the port sends pursuit helicopters but has no leash or hunt order | leash 0x82236588; tick 0x82236F80; spawn points 0x82238CA8, 0x82238D98 | Five unnamed hashes; what feeds the heat grid |
| Combat mover states, sight queue | mapped ([fidelity/combat-mover-states-and-sight-queue.md](fidelity/combat-mover-states-and-sight-queue.md)); the port has the states but no sight queue or obstacle detour | state table 0x82B77F1C; detour 0x822C2908; sight queue 0x822CBEC0; goals 0x822CF6A0 | State 13; the three sight request kinds |
| Spawn list streaming | mapped ([fidelity/spawn-list-streaming.md](fidelity/spawn-list-streaming.md)); the port picks over the whole list with no rotation | rotation 0x8224AF20; start 0x8224AD00; pick 0x8224ADD8; release 0x82249EE0 | Which lists stream in shipped play; the object key's contents |
| Weapon system, event queues | mapped ([fidelity/weapon-system-and-event-queues.md](fidelity/weapon-system-and-event-queues.md)); the port has no queues or owner spread | subscribe 0x822820D0; owner 0x822861C0; deferred contacts 0x82287C70 | Six queues' contents; the reload test 0x8227F600 |
| AI behaviour flags, actions | mapped ([fidelity/ai-behaviour-flags-and-actions.md](fidelity/ai-behaviour-flags-and-actions.md)); the port reads 10 of the 15 switches and has no danger sectors | flags 0x822D7800; remarks 0x822D2B20; sectors 0x822D6B60 | Bits 0x1 and 0x40; remark 0x939E5ED5 |
| AI world state | mapped ([fidelity/ai-world-state.md](fidelity/ai-world-state.md)); the port has the bits but never builds the current state | world state 0x822E97F0; forced chain 0x822EB0E0; aim point 0x822ECB80 | Bits 2, 3, 14, 24, 45-47; system 0x831334B0 |
| Road follower, mind set-up | mapped ([fidelity/road-follower-and-mind-setup.md](fidelity/road-follower-and-mind-setup.md)); the port lacks the player-in-way check and the crouched eye | player check 0x822B8AA8; arm scan 0x822B9828; mind ctor 0x822BD478 | Table 0x82B77EF4; the ctor's defaults |
| Weapon mounts, inventory moves | mapped ([fidelity/weapon-mounts-and-inventory.md](fidelity/weapon-mounts-and-inventory.md)); the port posts no `Pickup` weapon event and keeps no stow mounts | stow 0x8228DBC0; equip 0x8228DCF8; attach 0x8228D998 | Weapon list flags 0x10, 0x20, 0x40; table 0x83652CB4 |
| A mind's path trail | mapped ([fidelity/mind-path-trail.md](fidelity/mind-path-trail.md)); the port has no trail, corner nodes or closest-point search | append 0x822E4BF8; tangents 0x822E6248; closest point 0x822E5878 | The tension value k; the move parameter defaults |
| Round pool, homing seekers | mapped ([fidelity/round-pool-and-seekers.md](fidelity/round-pool-and-seekers.md)); the port has no round pool trim or seeker switch timer | trim 0x822979A8; seekers 0x82294878; in hand 0x82291020 | The seeker record's fields; the zones at 0x83632240 |
| Gravity scale force, seat helpers | mapped ([fidelity/gravity-scale-and-seat-helpers.md](fidelity/gravity-scale-and-seat-helpers.md)); the port throws grenades at 9.81, not 18.8 | force 0x82299110; seat 0x8229CD70; claim 0x8229EB00 | Table 0x83656CD0 |
| Helicopter idle, leaving a seat | mapped ([fidelity/heli-idle-and-rider-exit.md](fidelity/heli-idle-and-rider-exit.md)); the port has no `HeliIdle` cycle | idle task 0x822AEDB8; exit 0x822A1A28; ground or fall 0x822A23F8 | Inputs 0xE6FA6B1B, 0x11C78A3C; event 0x9E33AD21 |
| Debris pool weight, small sets | mapped ([fidelity/debris-pool-weight-and-sets.md](fidelity/debris-pool-weight-and-sets.md)); the port uses fixed lifetimes | weight 0x82247080; clear 0x82247FE0 | The weight's inputs per caller |
| Scripted mind set-up, hearing | mapped ([fidelity/scripted-mind-setup-and-hearing.md](fidelity/scripted-mind-setup-and-hearing.md)); the port has no loudest-sound pick | template switches 0x822D97B8; apply 0x822DD6A0; loudest sound 0x822DAB78 | Switch 0x1's name |
| Turret aim, junction turns | mapped ([fidelity/last-822-turret-aim-and-turns.md](fidelity/last-822-turret-aim-and-turns.md)); the port turns AI turrets at once | turret aim 0x822B7A10; facing 0x822B2728; turns 0x822B7DB8 | Anim event 0xAB3B572B |
| Component table inserts, erases | mapped ([fidelity/component-table-inserts.md](fidelity/component-table-inserts.md)); the port keeps no per-table change count | inserts 0x823D39B0-; erases (25); keyed destructors 0x823D0138- | The 26 keyed tables known only by their global |
| Keyed component tables | mapped ([fidelity/component-keyed-tables.md](fidelity/component-keyed-tables.md)); the port has no link-change listeners | store calls +0x58/+0x5C/+0x60; remove-all 0x823B0138; remove-link 0x823B0070 | Who adds listeners (+0x74) |
| Component store internals | mapped ([fidelity/component-store-internals.md](fidelity/component-store-internals.md)) | index 0x823D9608; keyed growth 0x823D9C58; template look-up 0x823DA720; registry 0x823DBCA0-0x823DBF40 | Named-table flags 0x10/0x20/0x40 |
| Component schemas, managers | mapped ([fidelity/component-schema-and-managers.md](fidelity/component-schema-and-managers.md)) | field getters 0x823E7F50-0x823E8610; string pool 0x823E8700; strap-on 0x8240C288 | 15 manager tables by address; strap-on solve |
| Front end, shell, minimap | mapped ([fidelity/front-end-gui-and-shell.md](fidelity/front-end-gui-and-shell.md)) | movie events 0x823729F0; shell 0x82378CC8; GPS line 0x82388798; partner tag 0x823772A0 | free-space unit; GPS map offset |
| Lua goals, event queues, object filters | mapped ([fidelity/lua-goals-event-queues-and-object-filters.md](fidelity/lua-goals-event-queues-and-object-filters.md)) | goal readers 0x8230DDA8-0x8230F610; filter parser 0x8235A378 | three goal hashes; squad layout |
| Deferred physics queries, event queue readers | mapped ([fidelity/physics-glue-queries-and-event-queues.md](fidelity/physics-glue-queries-and-event-queues.md)) | submit 0x8215A1C0; frame step 0x82159220; frame end 0x82159DB8 | what six queues carry; attachments and tethers |
| DLC packages, online event queue | mapped ([fidelity/dlc-packages-and-online-queue.md](fidelity/dlc-packages-and-online-queue.md)) | package.cfg reader 0x8244A608; loader 0x8244A338 | one `package.cfg` key; `.doh` files |
| Physics actor parts, point chains, resource handlers | mapped ([fidelity/physics-actors-parts-and-resource-handlers.md](fidelity/physics-actors-parts-and-resource-handlers.md)) | chain step 0x82161D70; falling point 0x8218B8D0; chatter table 0x821AD250 | chain owners; seven resource types |
| Camera class helpers, road path, movie player | mapped ([fidelity/camera-classes-and-movie-player.md](fidelity/camera-classes-and-movie-player.md)) | boundary effect 0x824BE8A0; road path 0x824B9EF8; movie player 0x824B6688 | boundary radius; road path use |
| Ride requests, ride aim, network replicator | mapped ([fidelity/ride-requests-and-net-replication.md](fidelity/ride-requests-and-net-replication.md)) | ride request 0x82470730; ride aim 0x8246BF88; replicator 0x824729C8 | ride aim weapon hashes |
| Renderer: models, post effects, effect systems | mapped ([fidelity/renderer-models-post-effects-and-fx.md](fidelity/renderer-models-post-effects-and-fx.md)) | renderer 0x821B6358; frame setup 0x821B9A10; LOD fade 0x821C0960; model load 0x821C14D0 |
| Renderer: water, effects, decals, trees, terrain, lights, UI | mapped ([fidelity/renderer-water-trees-terrain-and-ui.md](fidelity/renderer-water-trees-terrain-and-ui.md)) | sea waves 0x821D1B48; sea height 0x821D1498; half floats 0x821F6A00; trees 0x821F1EC8 |
| Engine core: memory, shaders, draw lists, file cache | mapped ([fidelity/engine-memory-shaders-and-file-cache.md](fidelity/engine-memory-shaders-and-file-cache.md)) | alloc 0x82574E88; free 0x82574FA8; shaders 0x8256FA68; draw sort 0x8256B410 |
| Camera | partial | pad camera 0x8285A770, 0x8285A060; on-foot class 0x820F0290 | The on-foot camera's distances and heights |
| Melee | partial | 0x822D2348, 0x8222A828 | How hard a hit shoves people |
| Ragdoll and get-up | partial | crash toss 0x82428658; limp camera class 0x820EC978 | The get-up from lying to standing |
| Weapons and homing | mapped, partly ported ([fidelity/weapons.md](fidelity/weapons.md)) | fire 0x82284678; shot loop 0x82283A10; gun update 0x8227F958; round spawn 0x82297C00, launch 0x82298208, hit test 0x82296940, hit 0x8228BFA8; lock box test 0x822938C0, 0x82294318 | What ends a round's flight; who reads `Accel` and `MinVelocity`; the friendly-fire rule in 0x82287CF8 |
| Inventory, thrown items, pickups | mapped, partly ported ([fidelity/kit.md](fidelity/kit.md)) | thrown into hand 0x8227F1C8; throw speed 0x82432A78; reload rule 0x82284FA0; weapon offer 0x8228FC30; vehicle pickups 0x82290430 | The hand-swap event names; the unlimited-thrown table 0x83657F28 |
| Mounted guns, doors, outposts | mapped ([fidelity/usables.md](fidelity/usables.md)); outposts are script-run | turret set-up 0x82273428; door pairs 0x824180A0; AI turret chain 0x822EE8E8 | The door coupling's delay order; goal kind 0x11 |
| Civilians (passers-by, panic) | mapped ([fidelity/civilians.md](fidelity/civilians.md)); walking and avoidance mapped ([fidelity/pedestrian-movement.md](fidelity/pedestrian-movement.md)) | brain 0x823041C8; panic causes 0x82305550; fast cars 0x82304E68; flee 0x82301428 | Where `PopulationDensity`'s counts are read |
| Spawners (buildings, seats, paths) | mapped ([fidelity/spawners.md](fidelity/spawners.md)); records, start test and group switches ported | frame step 0x82243BB0; record set-up 0x82242048; updates 0x82240918, 0x82240FC8, 0x822418A8, 0x822413A0; spawn 0x82243CA0; list picks 0x82249740, 0x822499B0 | Which distance each radius type measures; pick modes 7 and 8; message 0x065BD62D |
| Helicopters, boats, strike planes | mapped ([fidelity/flight.md](fidelity/flight.md)); handling already ported | plane step 0x823927D8; curve 0x82393FC0; straight and drops 0x82394890 | What the plane's run-in state 3 looks for |
| Progression, achievements | mapped ([fidelity/progression.md](fidelity/progression.md)); unlocks and shop are script | kill grants 0x82448490; cash grants 0x8239E570; online queue 0x822136D0 | The weapon tags of the kill achievements |
| Particles, decals, camera shake | mapped ([fidelity/vfx.md](fidelity/vfx.md), emitters and attachment in [fidelity/particles.md](fidelity/particles.md)); damage view is the HUD movie's | effects frame 0x821DB500; emit counts 0x821DBE70; emit 0x821D7E50; hardpoint effects 0x8222FA68; decals 0x821E59A8; shake 0x824BE280, 0x824B8FA8 | Decal caps and lifetime; tyre marks; who reads `EffectVelocityControl` |
| Death and recovery | mapped ([fidelity/death.md](fidelity/death.md)); regen, sickbay and retry are script | load reset 0x8230C740; player slots 0x82439D88 | What 0x821F0558 resets |
| Explosions and destruction | partial; fire and damage stages mapped ([fidelity/damage.md](fidelity/damage.md)); debris mapped ([fidelity/debris.md](fidelity/debris.md)) | rigid push 0x8215CBC8; part damage 0x82399040; fire area 0x8220D160; vehicle stages 0x82252150; debris update 0x822089B0; `BuildingDestruction` unread | The impulse on a vehicle wrecked by a blast; the damage chatter event names; the impact word debris records match |
| Soldier AI | partial | soldier step 0x822B3130; planner and tasks ([fidelity/ai-planner.md](fidelity/ai-planner.md)) 0x822D90D8, 0x822EA808, 0x822D94D8; stimuli ([fidelity/stimuli.md](fidelity/stimuli.md)) 0x822F38D8, 0x822F2F90, 0x822F4178; minds and goals ([fidelity/ai-minds.md](fidelity/ai-minds.md)) 0x822F8270, 0x822D9C10, 0x822DDF50, 0x822D0258 | The combat mover (being ported), grenade throws; which calls 0x822DAA18, 0x822C95D8 and 0x822D8890 make; what sets a person's line-of-fire flag 0x8000000; what sets the vehicle state bits (4, 6 to 12, 44, 58); which goals carry a forced task chain |
| Pursuits and faction standing | clock ported; adjustments and skirmishes mapped ([fidelity/factions.md](fidelity/factions.md)) | 0x822371F8, 0x82239AD0, 0x82238020; level and timer 0x82238320, 0x822381F8; custom 0x8223A4F8; skirmishes 0x8223CAE8, 0x8223CBB8 | Where the send reads the restrictions; the custom pursuit's second index (the shipped scripts never call the skirmish natives) |
| Traffic and civilians | ported; lanes and reactions mapped ([fidelity/ai-driving.md](fidelity/ai-driving.md)); junctions and routes mapped ([fidelity/roads.md](fidelity/roads.md)); path follower, `Follow` role and convoys mapped ([fidelity/ai-vehicle-following.md](fidelity/ai-vehicle-following.md)) | 0x822639A0, 0x82266090; road task 0x822ABD60; lanes 0x822AA748; reactions 0x822AB820; junction controllers 0x823FFF88 / 0x82234778; junction build 0x8223D608; route graph 0x8225E9A0; next road 0x822FF590; path follower 0x822E2770; `Ai.Role` 0x82310C08; follow think 0x822D12A8 | What sets the reaction gate (mind+0x70E bit 2); who writes the mind's +0x320 speed gate; who reads the follower's ray hit |
| Riders and seats | mapped ([fidelity/riders.md](fidelity/riders.md)); script side ported | entrance pick 0x8229D388; seat claim 0x8229C058; hijack start 0x822A3098; blocked entrance 0x8229ADE8; rider states 0x8229BB20; enter 0x822A0958, exit 0x822A2648, seat switch 0x822A7198, hijack abort 0x822A3758 | The names of states 5 to 15; what listeners of rider events 1 to 11 do |
| Object component tables | mapped ([fidelity/components.md](fidelity/components.md)); `m2-assets` reads the layers | registry 0x823DBFF0; layer reader 0x823E6AB8; store insert 0x823D9E10; loaders 0x823A0328-0x823A5710 | The 518 uncited readers of the tables (rider and seat links first); what reads the `CHDR` words; what each link's extra word holds |
| Hibernation | mapped, not ported ([fidelity/hibernation.md](fidelity/hibernation.md)); component managers' wake and sleep methods mapped ([fidelity/runtime-managers.md](fidelity/runtime-managers.md)) | frame update 0x8225AE18; wake 0x8225A6F0; cell grid 0x82279920; grid job 0x8285B030 | What the viewer flag 0x83632230 tests; manager slot +0x14 and the 24 manager methods outside defined functions |
| World streaming | mapped ([fidelity/streaming.md](fidelity/streaming.md)); level of detail mapped ([fidelity/lod.md](fidelity/lod.md)) | resource manager pump 0x82847740; request 0x828477C0; request handle 0x82847968; object model levels 0x8226D6B0; quality band 0x8285B030; loading wait 0x8220FEC8; model LOD 0x821C7D68 / 0x821C2048; `GenericLOD` 0x821DF2C8; terrain object 0x82402200; low-res map 0x821F3050 | What 0x821EC308 (one model at Q0) and 0x8224A0C8 (first asset at Q1) belong to; how terrain gets its fine blocks; what writes the view LOD scale |
| Game flow and start-up | mapped ([fidelity/game-flow.md](fidelity/game-flow.md)); the port has its own flow | flow update 0x82216BA0; request 0x822134F0; state list 0x82216750; wad steps 0x82215898; first.ini 0x82218070; resource registries 0x820D1B98..0x820D20A8 | Names of states 0x9B7AD367, 0x53056C27, 0x6D19FA15, 0x38929BF7 (hashes not yet matched) and who requests them |
| Script events (`Event.Create`) | mapped, partly ported ([fidelity/script-events.md](fidelity/script-events.md), each kind in [fidelity/script-event-kinds.md](fidelity/script-event-kinds.md)) | manager update 0x8234A7D0; create 0x8234A610; kind table 0x82B76898; proximity test 0x823538A0; boundary test 0x823546E0; seat test 0x82351C90; minigame test 0x82356730 | What the 16 message buses are and the messages they carry; the 4th and 6th words of state-transition messages; the visibility test's per-view routine |
| Script host (modules, imports, save text) | mapped, partly ported ([fidelity/script-host.md](fidelity/script-host.md), modules and helpers in [fidelity/script-modules.md](fidelity/script-modules.md)) | open libraries 0x8230B3B0; imports 0x8230A838; save text 0x8230BF60; module step 0x82306420; chunks 0x82306778; protected call 0x82309378 | Which standard libraries are opened; the `INFO` byte and short; which natives queue their calls; where the GC counter counts down |
| Saves and profile settings | record ported; slots, steps and exit slide mapped ([fidelity/save-slots.md](fidelity/save-slots.md)) | save steps 0x8239D398; request 0x8239BBD8; autosave 0x8239ACB0; time text 0x8239E8D0; exit slide 0x8239F010 | Which exits slide (0x822A1A28's callers); the exit search past 0x8239FC00 |
| Missions and Lua natives | partial ([fidelity/contracts.md](fidelity/contracts.md)); every native audited ([fidelity/lua-natives.md](fidelity/lua-natives.md)); each handler's engine callees ([fidelity/lua-native-calls.md](fidelity/lua-native-calls.md)) | natives 0x82300000-0x8235FFFF (the mission logic itself is in the scripts); mission states 0x82252A20, 0x82252BB8; chatter 0x821AC400, 0x82253B70 | The 50 called natives the port lacks or stubs, callees listed (`Graphics.Atmosphere` first); the chatter table's asset type and keys; state hash 0x7B855F9D |
| HVT capture and contract flow | mapped ([fidelity/contract-flow-and-hvt-capture.md](fidelity/contract-flow-and-hvt-capture.md)); contract flow is script and ported; subdue, carry and stow not yet | taken prompts 0x8222A5A8; subdue 0x8225BE88, 0x8225C070; carry 0x8225C248, drop 0x8225C890; stow prompt 0x82432F68, free seat 0x822A6A90 |
| Player hijack and melee | mapped ([fidelity/player-hijack-and-melee.md](fidelity/player-hijack-and-melee.md)); hijack scripts ported; minigame values and bash repeat not yet | minigame test 0x82356730; bash press 0x824333E0; bash start 0x8222A828 |
| Player weapons and aim assist | mapped ([fidelity/player-weapons-aim-assist.md](fidelity/player-weapons-aim-assist.md)); lock-on ported; projectile rounds, drop, headshots and aim assist not yet | record 0x823F0EE0; set pick 0x824C3E98; sets 0x824C6150; strength 0x824C5098; yaw pull 0x824BAB40; headshot 0x8228BB90 |
| Witness reports (`Report`) | mapped, not ported ([fidelity/reporters.md](fidelity/reporters.md)) | reporter update 0x822F7158; end 0x822F6E18; tally 0x822D1DB8 | Which perception stimuli count as which infraction event (0x822DF388); the victim value store 0x83653DC4 |
| Economy, shops, support, strikes | ported; faction mood and economy mapped ([fidelity/economy.md](fidelity/economy.md)); designators, ordnance fuses, payload patterns, flyby and helicopter delivery mapped ([fidelity/support-strikes.md](fidelity/support-strikes.md)) | run by the scripts through the natives; relations 0x822F0440, 0x822F0600; faction-zone trespass (callback ported, `trespass.rs`) in `Player_RideSnapshot` 0x822F7B30; plane spawn 0x82392940, exit point 0x82391F48 ([fidelity/factions.md](fidelity/factions.md)); fuses 0x82391678; heli delivery 0x822AFA18 | `Heli_FlyTo`'s slowing curve; `FindExitPoint` past its part test (bad instruction data at 0x82392268); who reads the percept trespass bit (0x400000 at +0xE8) |
| UI, HUD, PDA (Flash) | events mapped, partly ported ([fidelity/hud.md](fidelity/hud.md)); world markers, blips, waypoint and minimap engine side mapped ([fidelity/hud-markers.md](fidelity/hud-markers.md)) | GUI natives 0x8231D448, 0x8231E000; HUD runtime 0x82380448; marker build 0x823751B8; blips 0x82375DB0; waypoint 0x82440018; `Gui*` event factories 0x8234CD68-0x82350B80, kind vtables 0x820D974C | What the reticle's standing value 0x82457AE8 is; the ammo factor (+0x26); which binoculars button sets the waypoint; gradients, filters and blend modes in the Flash renderer |
| Animation | partial; driver and graph mapped ([fidelity/animation-graph.md](fidelity/animation-graph.md)); clip events, per-bone blending, partitions and `Complete` listeners mapped ([fidelity/animation-events.md](fidelity/animation-events.md)); every node, row and sampler function named ([fidelity/animation-graph-nodes.md](fidelity/animation-graph-nodes.md)) | driver 0x82420A00; graph nodes 0x827FA2A8-0x828119B8; event queue 0x83209A20 (post 0x824102A0, read 0x8222BAC0); blend 0x827F9C28 | What node kinds 6, 9, 0xC and 0x12 compute; the special handles' names; how the locomotion track's graph is built; three partition names; what sound event 0x4DFAB0F8 does with gain and reach |
| Music and sound | partial; gameplay side mapped ([fidelity/audio.md](fidelity/audio.md)); banks, music crossfades and the hand-off to Pal mapped ([fidelity/audio-system.md](fidelity/audio-system.md)); the whole Pal engine named ([fidelity/pal-sound-engine.md](fidelity/pal-sound-engine.md)) | music 0x823633E8; crossfade 0x8282F230; banks 0x82364828; sound frame 0x8235CD20; event lookup 0x8236CD40; contacts 0x82360BA0; radios 0x82362E30; wave stealing 0x82837D90 | The contact and vehicle event names; the wave pool's size; the `MusicMarkers` and `MusicTransitions` byte layout; whether Pal applies Doppler (no Doppler step found in the engine) |
| Engine math, streams, ini files, resource internals | mapped ([fidelity/resource-reads-math-and-ini.md](fidelity/resource-reads-math-and-ini.md)); the port uses `glam` and its own loader | quaternion slerp 0x82854778; transform product 0x82854DD0; ini reader 0x82857DB0; read pump 0x8284A200 | Nothing open |
| Renderer effects | ported (see [coverage.md](coverage.md)); scripted atmosphere in [fidelity/atmosphere.md](fidelity/atmosphere.md) | atmosphere 0x821B5608, script changes 0x8224D1B8; particles 0x821E3F38 | What draws with `uiAmbientColor` (record +0x300); the region shape test 0x821AEE90 |
| Co-op and online | missing (parked) | EA SDK range 0x824D0000-0x8255FFFF | |

The open questions for each system are written up in
[fidelity/GAPS.md](fidelity/GAPS.md). The values that are still invented are
listed in that file's "Still invented" section. Each one is a good target,
because a finding replaces a guess.

## Tips for reading the program

- The game's own classes carry no type names and its asserts were stripped,
  so work from callers, data references and parameter names: many components
  register their fields by name (search for a field name such as
  `HibernationControl` or `Distance`).
- The Lua natives are registered by name, so they are a good way in to any
  system the scripts use.
- Small functions with hundreds of callers (store look-ups, locks) are worth
  naming first; they make everything around them easier to read.
- A finished system is written up in `docs/fidelity/`, for example
  [hibernation.md](fidelity/hibernation.md): one section per stage, an
  evidence label on each, and a list of what is still open.

## Other ways to help

- **Footage.** Side-by-side measurements of the original (speeds, distances,
  timings) settle many questions. Describe what you measured. Don't upload
  footage of the game.
- **Playtesting.** The pinned
  [known bugs list](https://github.com/bstoney-yt/Mercenaries-2-Decompilation/issues/698)
  says what is waiting for a playtest.
- **Code.** Rust pull requests follow [conventions.md](conventions.md) and the
  Contributing section of the [README](../README.md#contributing).
