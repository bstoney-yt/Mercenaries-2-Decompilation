# A character prompt showed between the boot movies and the title

Functional bug of the port, reported from play on Linux: for about half a
second after the Pandemic movie a pale disc with `< Chris >` and
"Left/Right to choose, Enter to start" under it, then the title.

1. **Original** (recovered data: the shell's scripts; the module names are
   theirs, read as listings):
   - When the last boot movie ends, `ShellBootstrap` removes and deletes its
     movie widget and goes on, through `StartPrecache` and `Start`, to
     `MrxGuiShellBootstrap.EnterShell`. That loads `MrxGuiShellLayout` and
     then asks for the `Shell` game state.
   - A backdrop is put in the shell's movie widget and played only when the
     menu movie says `startMovie` (`MrxGuiShell`,
     `_HandleMovieStartFlashCommand`).
   - None of these steps draws a character prompt.
   - `StartPrecache` puts up a precache screen (`LTI_precache`) unless told
     to bypass it. The port has none, before or after this change.
   - **Unknown:** how long the original's screen is empty there, whether it
     is black, and what a key pressed then does. No Xenia measurement or
     footage of it was found.
2. **Ours, before:** the menus load on a thread of their own once the boot
   movies are over. Until they were up, `flow.rs` drew the stand-in made for
   when they cannot start: our own text, over the first frames of
   `shell_mainmenu` (used as there is no movie named for the hero). The disc
   is that movie's picture (inferred: the port draws nothing else there, and
   the picture's size and place are the movie's). Its keys worked too: one
   Enter more than the boot movies needed started a new game past the menus.
   Nothing in this depends on the system: Linux and Windows run the same code.
3. **Correction:**

   | Behavior | Level |
   |---|---|
   | No prompt and no backdrop before the menus ask for one | Recovered data (the scripts above) |
   | Black while they load | **Inferred**: the scripts show nothing then but the precache screen |
   | Keys and taps do nothing while they load | **Invented** |
   | The stand-in (backdrop, prompt, its keys) only once the menus have failed, or broken later | **Invented**, as the stand-in itself |
   | The world's sounds and music stay hushed from the end of the boot movies | the port's own, unchanged |

   The backdrop also no longer stays up behind the title until the menus ask
   for their first movie.
4. **Tests** (`flow.rs`, no window, no game files):
   `nothing_shows_while_the_menus_load`,
   `the_stand_in_offers_the_characters_when_the_menus_fail`,
   `the_launcher_starts_while_the_menus_load`.
5. **Play check needed:** a normal start with the boot movies. Between the
   Pandemic movie and the title: black, no disc, no text. Then New Game, pick
   a character, and see that play starts as them. Once more, pressing Enter
   several times through the movies: the title must still come.
6. **Left:** the black lasts as long as the menus take to load, about as long
   as the prompt did. Loading them under the boot movies would shorten it.
