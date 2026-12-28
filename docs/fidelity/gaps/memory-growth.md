# The game's memory: over 5 GB, and what grows (playtest night 2026-12-27)

> 2026-12-28: the clips are held packed and the loading threads share one
> cache of blocks since; [memory-held.md](memory-held.md) says what that
> saves. Below, what is said of both is as it was before.

Functional problem, P2. **One leak fixed; what holds most of the memory is
still open. The next long run's `memory:` lines are to settle it.**

1. **Original** (recovered code, [streaming.md](../streaming.md)): a
   streamed resource has a count of its users per quality level. When the last
   one lets go (`ResMgr_Release` 0x82846D48), it is unloaded and freed; a
   level is let go by itself (`Res_DropLevelRef` 0x82847E50). Finished reads
   are taken in when the GPU heaps have room. How large those heaps are, and
   what else lives in them: Unknown here. Whether it keeps anything like
   item 3's split: Unknown.
2. **Ours** differs from those notes ([streaming.md](../streaming.md), "The
   port today") in three ways that bear on memory:
   - much is still read at every quality level: the island's own models at
     any distance, people, weapons, deliveries, and a vehicle the first time
     (`AssetSource::model`), where the original holds the level asked for
     and the coarser ones. Props' models, and vehicles read again as they
     wake or change band, come at the level their band asks (`model_at`).
     This may be much of what is held (inferred, not measured);
   - a texture the island's loader wants is kept whole until it is freed;
     the original lets it go coarser as that holder goes. The exception:
     roads' and pavements' specular and normal maps go by their cell's
     quality level, one colour at the coarsest
     ([road-shading-levels.md](road-shading-levels.md)), unless something
     else wants them whole. On the bot this costs no memory of the game's
     (item 5), on a real GPU it costs the GPU's;
   - nothing asks whether there is room before a read is taken in (no
     GPU-heap check).

   What goes and what stays (read in the port's code; that the original
   frees what the port keeps is not checked, model by model):

   | Freed | When |
   |---|---|
   | detailed ground cells and scatter | out of range (`stream.rs` `World::update`) |
   | the island's own models | none of their objects in range (`free_unseen_models`) |
   | props' models | none shown in range, nor knocked loose or otherwise in play (`props.rs` `free_far_models`) |
   | a vehicle's buffers and hold on its materials | it sleeps (`scene.rs` `hibernate_vehicles`); its entry, parts and spec stay |
   | textures and materials | their last holder lets go (`MaterialCache::release`) |
   | roads' and pavements' finer specular and normal maps | their cell goes to a coarser level (`stream.rs` `CellLevel::update`); a coarser copy, or one colour, stays |

   | Never freed while the game is played | Where |
   |---|---|
   | models of wrecks' chunks and exhaust haze | `Scene::chunk_models` |
   | models of the scripts' markers | `Scene::marker_meshes` |
   | models of deliveries and air strikes, and what the helicopters fly by | `Flights::models`, `specs` |
   | hand weapons' models (all read at the start) | `Scene::arsenal` |
   | each kind of person met: model and clips | `People::kinds` |
   | entries of vehicles, also of those taken away (a slot may be used again) | `Scene::vehicles` |
   | the island's coarse ground tiles | `World::tiles` |
   | collision of the island's placed objects once their model was read, till they are destroyed or taken; and the pieces of those that come loose | `World::physics`, `World::loose` |
   | every animation clip that fits Jennifer, decoded; another hero's own set beside it, until the hero is changed | `Scene::people_rig`, `Player::model` |
   | sounds once read (item 6), but for the scripts' voice banks, let go when they ask, and music | `sound.rs` |

   A body that is replaced (another hero or outfit, another partner) is
   dropped without giving back its buffers and materials (`load_hero`,
   `load_puppet`): those stay too. Found by reading, not changed here.

   In the three rescued logs the count of chunk and haze models only rises,
   to 7 to 9, and that of deliveries and strikes, to 12 to 14; markers are
   not in those lines. Their textures stay with them. The archive readers' caches of
   decoded blocks, up to 256 MB each, go by size, not distance. These
   caches, the decoded clips and the sounds are the port's own (invented,
   no counterpart found).
3. **Fixed**: a prop's collision is split by its template's preset once a
   model and kept (`physics.rs`, `PresetShapes`). It was kept for good,
   with the model it was made from, though a model read again (at another
   quality level, or after being freed) is a new one that never finds the
   old split. Each re-read of such a model so left a triangle mesh and its
   source behind. Now a split goes once its model is held nowhere. What
   stands, and how it is met, is as before. This is housekeeping of the
   port's own, not a behaviour of the original.
4. **How much that was**: Unknown in bytes. The three rescued logs show 554,
   177 and 314 props' models freed with distance in some 13 to 23 minutes; changes
   of level are not logged. It is from 2026-11-10, so it is not new, and it
   cannot be most of 5 GB: a game about one minute old was among the three
   that held 5.0 to 5.6 GB.
5. **What the evidence says of the rest**
   - Most is held from the start or nearly (inferred from the ages above;
     which figure was which game is not recorded).
   - The `gpu memory` lines' textures (0.9 to 2.0 GB) are not in the
     bot's memory: its graphics backend draws nothing and keeps no texture
     (read in its source). Its buffers are (some 0.2 GB with their pages).
   - By the code, five readers that last the whole game (the game's own and
     the island's loader, and three of props) may hold 256 MB each and the
     texture reader 64 MB: 1.3 GB. The HUD's and loading screen's readers
     have the same limit each. How full they get: Unknown.
   - The clips are there from the start: 3903 of them (logged), 40 bytes a
     track and frame. What that comes to is Unknown: the logs don't say,
     and the archive at hand is the 360's, which the port can't read. It is
     a suspect (inferred) beside the readers.
   - Lua (12 to 26 MB), people, bodies and debris show no trend. Vehicles
     do: 11 to 139 in 23 minutes, nearly all asleep with their models
     off the GPU. What one keeps then: Unknown, and measured from now on
     (`memory of vehicles`).
6. **Sound (`--sound`)**: relayed: VzaCon001 peaked at 3.8 GB on ebb675b7
   (2026-12-24), before the bot ran with it.
   - Kept once read, never let go: 30.4 MB of gun cues (logged), 51 to 57
     further cues, engines, the regions' and interface's sounds. New cues
     come mostly in the first minutes and then stop: bounded.
   - Not growing, by the code: voices that end leave the mixer, at most two
     music tracks stay decoded, a cue is asked for once.
   - Passing, but large: each cue, engine and gun list is read by a thread
     with an archive reader of its own, each with the archive's index and up
     to 256 MB of blocks until it ends. What the system's allocator keeps
     of that afterwards is Unknown, and a suspect (inferred) for memory held
     without an owner.
   - So: open. The logs hold no process figures to compare.
7. **To settle it**
   - One contract, one commit, once with `--sound` and once without, alone
     on the machine; compare the `memory` lines at the same minute.
   - Read the lines (below) of any run of 20 minutes or more.

## The `memory` lines

A tool of the port's own (`m2-alpha` `mem_log.rs`), every minute in play and
in the bot's runs. It changes nothing that is seen or heard.

| Line | What it says |
|---|---|
| `memory: process ...; heap ...` | what the system counts, and the heap in use, by the size of its blocks |
| `memory of <owner>` | what each owner holds, MB and how many. What two share is counted for the first only. Sizes are of what the lists and tables take, near enough, not to the byte |
| `memory of archive readers at most ...` | the most their caches and indexes held at once since the last line, so readers that came and went show |
| `memory not counted as heap` | the GPU's textures and, on a real GPU, its buffers |
| `memory claimed by owners ...` | heap no owner claims, and the process less its heap |

- An owner that rises line by line is the growth.
- Heap no owner claims that is large or rises: something the lines don't
  measure (below). The size classes narrow it down.
- A process far above its heap: the allocator keeps freed memory, or files
  and drivers. No owner's fault, and no cache size mends it by itself.
- The figures of sound, the scripts and the HUD are up to 20 seconds old.
- "as read" and "world index" are measured once, as they were built: what the
  building thread left on the heap. They don't show later growth.
- "reads asked for" is a count alone: their bytes come under "read, not yet
  uploaded" once they are in.

Owners measured: archive readers, physics (loose pieces, ragdolls, vehicles'
and other bodies, contacts, shapes, splits), the island (models, ground,
scatter, world index, reads waiting), props, animation clips, vehicles (models
awake and asleep, specs, states), people's kinds and records, the hero's and
the co-op partner's model and clips, the models kept once read (hand weapons,
deliveries and air strikes, chunks and haze, markers), material tables,
particle effects, the fight (shots, decals, queues), the renderer's index
copies and pages, sound, the scripts (objects, queues, Lua, game data), the
HUD (pictures, Lua, its data as read).

**Not measured**, and so in "heap no owner claims":

- what a person's record points at (their AI, paths and pose), and the props'
  smaller tables;
- the hero's and the partner's records beside model and clips (moves, skeleton,
  tables of clips by name), and people's faces as blended (`Scene::faces`);
- the deliveries' and strikes' own lists (crates, pickups), the wrecks' chunks
  in flight, and the tables of effects by vehicle (`hazes`, `smokes`,
  `splashes`);
- the physics engine's own trees, islands and solver work space;
- what is waiting in the channels between threads (reads done and not yet
  taken, sounds decoded, the HUD's frames, the log's lines);
- the HUD's movies and Flash state after the start, the `egui` painter, and the
  graphics library's own records;
- the effect library, catalogue, cue tables and other tables read once.
