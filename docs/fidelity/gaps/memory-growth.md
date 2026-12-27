# The game's memory: over 5 GB, and what grows (playtest night 2026-12-27)

Functional problem, P2. **One leak fixed; what holds most of the memory is
still open. The next long run's `memory:` lines are to settle it.**

1. **Original** (recovered code, [streaming.md](../streaming.md)): a
   streamed resource has a count of its users per quality level. When the last
   one lets go (`ResMgr_Release` 0x82846D48), it is unloaded and freed; a
   level is let go by itself (`Res_DropLevelRef` 0x82847E50). Finished reads
   are taken in when the GPU heaps have room, so the whole lives in fixed
   heaps. Whether it keeps anything like item 3's split: Unknown.
2. **Ours**: models, textures and ground are freed by distance. Beside them
   the port holds things of its own (invented, with no counterpart found): a
   cache of decoded archive blocks in every archive reader, up to 256 MB
   each, every animation clip that fits the hero, decoded, and sounds kept
   once read.
3. **Fixed**: a prop's collision is split by its template's preset once a
   model and kept (`physics.rs`, `PresetShapes`). It was kept for good,
   with the model it was made from, though a model read again (at another
   quality level, or after being freed) is a new one that never finds the
   old split. Each re-read of such a model so left a triangle mesh and its
   source behind. Now a split goes once its model is held nowhere. What
   stands, and how it is met, is as before. This is housekeeping of the
   port's own, not a behaviour of the original.
4. **How much that was**: Unknown in bytes. The three rescued logs show 554,
   177 and 314 models freed with distance in some 13 to 23 minutes; changes
   of level are not logged. It is from 2026-11-10, so it is not new, and it
   cannot be most of 5 GB: a game about one minute old was among the three
   that held 5.0 to 5.6 GB.
5. **What the evidence says of the rest**
   - Most is held from the start or nearly (verified from the ages above;
     which figure was which game is not recorded).
   - The `gpu memory` lines' textures (0.9 to 2.0 GB) are not in the
     bot's memory: its graphics backend draws nothing and keeps no texture
     (read in its source). Its buffers are (some 0.2 GB with their pages).
   - By the code, five readers that last the whole game (the game's own and
     the island's loader, and three of props) may hold 256 MB each and the
     texture reader 64 MB: 1.3 GB. The HUD's and loading screen's readers
     have the same limit each. How full they get: Unknown.
   - Lua (12 to 26 MB), people, bodies and debris show no trend. Vehicles
     do: 11 to 139 in 23 minutes, nearly all asleep with their models
     off the GPU. What one keeps then: Unknown.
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
| `memory of <owner>` | what each owner holds, MB and how many. What two share is counted for the first only. `0.0 MB` beside a count is a count alone |
| `memory of archive readers at most ...` | the most their caches and indexes held at once since the last line, so readers that came and went show |
| `memory not counted as heap` | the GPU's textures and, on a real GPU, its buffers |
| `memory claimed by owners ...` | heap no owner claims, and the process less its heap |

- An owner that rises line by line is the growth.
- Heap no owner claims that is large or rises: something not listed yet
  (the world index, the scripts' data, the HUD's movies and pictures, models'
  parts kept by sleeping vehicles). The size classes narrow it down.
- A process far above its heap: the allocator keeps freed memory, or files
  and drivers. No owner's fault, and no cache size mends it by itself.
- Sound and Lua figures are up to 20 seconds old.
