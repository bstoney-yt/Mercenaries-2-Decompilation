# The first Quit on Windows closed the game (reported 2026-12-29)

Functional bug, on the path of issue 1730. **Fixed in the code; not yet
played with the game's files.**

1. **Original**: Quit leaves play through the game-flow state `Unloading`
   (0x7D0B162C: Enter 0x822101F8, Update 0x82210480), recovered code
   ([game-flow.md](../game-flow.md)). How much stack the original uses there
   was not looked at: the fault is the port's own.
2. **Ours**: `App::start_again` (`main.rs`) ends play and starts it again
   from inside the window's event.
3. **Difference**: the process ended with a stack overflow as the new
   world's scene was begun, after about an hour and a half of play.
4. **Cause** (measured): large values on the stack. Not recursion, not one
   restart inside another (`start_again` returns to the window's loop each
   time), and not the length of play. All of play (`Running`, about 95 KB,
   60 KB of it `Game`) was passed and returned by value, and each function
   on the way held room for several copies. Windows gives the main thread
   1,048,576 bytes. Frames of the x64 release build at `9086e9b0`, from the
   program's own unwind tables, in bytes:

   | Function | Before | After |
   |---|---|---|
   | `main` (with `run`) | 291,352 | 6,952 |
   | `window_event` (with `start_again`) | 284,312 | 1,008 |
   | `App::start` (after: with `start_game`) | 269,752 | 448 |
   | `build_scene` | 139,544 | 312 |
   | `Scene::open_world`, `World::open`, `WorldIndex::build` | 79,304 | 79,304 |
   | Sum | 1,064,264 | 88,024 |

   The program's first start comes from `resumed` (96,536) instead of
   `window_event`, about 188,000 less, which is why it went through.
   The deepest of our own on the way is now the making of an empty game
   (`new_game` and `Game::new`, 156,240), given back before the island is
   opened. The sums leave out the window system's own frames and those of
   functions too small to matter here.
   Without game files, where no world is opened, the first Quit overflowed
   all the same, ten frames after the start. Measured as it runs, the first
   start made its scene 835 KB down the stack of 1,024; now a restart makes
   it 165 KB down (a debug build: 1,871 at the first start and 2,262 at a
   restart before, 279 at a restart now).
5. **What starts the world again**: the pause menu's Quit and the scripts
   leaving play (`Again::FrontEnd`), and loading a save with the scripts'
   data in play (`Again::Save`: the pause menu, the quick load). All of them
   go through `start_again`, so all had the fault. New Game, Continue and
   Load Game in the front end start play in the world already there (a save
   goes through `start_again` only if the scripts already run), and a
   contract's Retry loads its save, kept in memory, inside the running
   game: neither goes this way.
6. **Fix**: `Running`, `Game`, the scene it is made of and the renderer are
   on the heap, and a start is made in parts, so that what one part takes of
   the stack is given back before the next. The stack's size is unchanged.
7. **Tests** (invented): `--restart-check-empty` starts the empty world again
   as a quit, a load (of a save it writes) and a quit do, with 1 MB in a
   release build, and fails when a restart makes its world more than 256 KB
   down the stack (384 in a debug build, which has 8 MB so that it gets that
   far). `tests/quit_ends.rs` runs it where there is a window. It has no
   menus to reach. `--restart-check` plays the whole game with 1 MB: New
   Game, a save, Quit, that save from the main menu, the same loaded in play,
   Quit, the main menu. It needs the game's files and **has not been run**.
8. **The hang of [quit-hang.md](quit-hang.md)** looks like another one
   (inferred): it was on Linux, whose main thread has 8 MB by default, and
   that process stayed alive, where an overflow ends it. That it stuck in the
   unloading, before the start that overflowed here, is itself inferred
   there. What causes it is still not known.
