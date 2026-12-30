# The launcher (`m2-launcher`)

A small native program that sits beside `m2-alpha.exe`, lists the save
slots and starts the game. Build it with
`cargo build --release -p m2-launcher` (add `--features windowed` for a
build that opens no console window) and put `m2-launcher.exe` in the same
folder as `m2-alpha.exe`.

Everything it shows from the game is read from the player's own install
at run time (the same `m2-assets` readers the game uses): the Scaleform
fonts (Gunplay for headings, Franklin Gothic Medium for body text) and the
banner pictures (the main menu's, a loading picture, contract briefings,
points of interest). Nothing from the game is committed or cached on disk.

## Layout

- **Sidebar:** who is playing, the game (Mercenaries 2), the pages still
  to come (Mods, Gallery) and Settings.
- **Header:** the game's name and the tabs: Play, Saves, Stats,
  Achievements, Options, and Patch Notes (to come).
- **Play:** the banner (steps on every 12 s; arrows and dots step it by
  hand) over the bar: the save picker on the left (Continue with the
  newest save, any other save, or a new game), Play in the middle, and
  who plays with what is happening on the right.
- **Saves:** New Game with the hero to start as, then every slot (the
  autosave and saves 1 to 20) with who, cash, fuel and when it was last
  written, and Play, Copy (into the first free slot) and Delete (asks
  once).
- **Stats:** two parts, kept apart. **All saves** (marked
  *launcher-tracked*): the total time the game ran, the sessions, the
  longest one and when it was last played, which the launcher counts
  itself in `m2-launcher-stats.toml` beside it (a session runs from Play
  to the game's exit; closing the launcher meanwhile only hides it, so
  the session is still counted). **Each save**: its time played, percent
  done, cash and fuel from the 360 record, and from the scripts' save data
  packed in it the contracts finished and each faction's standing with the
  PMC (Hostile, Neutral or Friendly, as the game's scripts grade it). A
  record stamped 0:00:00 (saved without the pause menu opening, which the
  360 never does) shows the scripts' own clock instead, marked `*`.
- **Achievements:** the game's single-player achievements (36), read at
  start from the scripts' own list in the install (`MrxAchievements`), for
  the save picked at the top. The 360 keeps earned achievements in the
  player's profile, not in saves, so a save can show only those whose
  condition it keeps: the five faction ones (standing at 100), the first
  contract's, the PMC hunting contracts' and the resource counters'. Each
  of those reads Earned or Not yet (in this save); the rest read Not
  tracked, with why. The names and gamerscore are the 360's, from public
  achievement lists matched to the ids by hand (the PC install has none);
  two ids that match no listed achievement keep their id's words. Each
  line of what earns it is the launcher's own wording.
- **Options:** the game window (size, windowed or fullscreen), skipping
  the EA and Pandemic movies, keeping the launcher open, and the install,
  program and save folders. Kept in `m2-launcher.toml` beside it.

The launcher's window can be as small as 960 x 600. Text is measured, and
only where it would not fit is it changed: lines wrap (folder paths after a
separator), the header's tabs close up and then shrink, the Play button is
narrower and sits beside the save picker, and rows grow. At 1280 wide and
under, What's New and Contracts show their lines whole; in a larger window
they are cut to one line, with the whole on hover.

## Linux

Built from source (`cargo build --release -p m2-launcher -p m2-alpha`);
nothing is published for it yet, though 1.0 is for Windows and Linux,
tested equally ([BETA_ROADMAP.md](BETA_ROADMAP.md), R4). The launcher has
been built and run on Pop OS, and the native Linux build of the game was
playtested on 2026-12-24 (`site/milestones.toml`). What differs
([`platform.rs`](../crates/m2-launcher/src/platform.rs)):

- The programs are `m2-alpha` and `m2-launcher`, beside each other.
- There are no updates: the releases hold Windows programs only. Options
  says so, and the build picker offers only the installed build.
- The launcher writes the game's output to `last-run.log` in the game's
  folder.
- While the game runs the launcher is minimised, not hidden (Wayland
  cannot hide a window).
- If the game stops with an error the launcher stays open and says so,
  instead of closing with it. Under Wayland it cannot restore itself: open
  it from the taskbar.

What is missing:

- The game folder is not found by itself (no registry, no Program Files)
  and there is no folder dialog: type its full path in Options, under
  **Game install** (`~` is not expanded). It is remembered in
  `m2-launcher.toml`.
- Names are case-sensitive: the folder needs `data/vz.wad` spelled so,
  and the other files as the game asks for them. Not checked against a
  real install copied to Linux.
- The game shows no error box when it cannot start: the launcher says it
  stopped, and `last-run.log` says why.
- Pasting a co-op invite from the clipboard does not work.
- Cut-scenes need `ffmpeg` on the `PATH` or beside the programs. The
  messages about it still say `ffmpeg.exe`.
- The launcher's Gallery has no sound, for music or cut-scenes (`cpal` is
  one of its dependencies on Windows only).

The game's own sound and controller support on Linux are changes of their
own, apart from the launcher's. A build made from source that does not have
them yet plays silently, or takes keyboard and mouse only.

## Updates

Each merge to `main` is published by `.github/workflows/release.yml` as a
pre-release `build-<date>-<sha7>`: `m2-alpha.exe`, `m2-launcher.exe`
(windowed), `manifest.toml` (the commit, and each file's size and
SHA-256) and `SHA256SUMS`. Nothing else: both programs read the game's
files from the install, and the workflow refuses an embedded icon or any
other file. Pre-releases leave the beta's `releases/latest` link alone,
and old ones stay up.

Both programs are 64-bit (`x86_64-pc-windows-msvc`), and the workflow
refuses to publish one that is not. Up to build-20261216-3fd136e they were
32-bit, which can address 4 GB at most, and that build ran out of it on the
loading screen.

A launcher built by that workflow knows its commit and the repository.
On open it asks the public GitHub API for the releases (one request, no
sign-in, a 10 s limit; offline it just says so) and shows **Update
available** in the header when the newest build is another commit.
Update (or **Update automatically when the launcher opens** in Options,
off by default) downloads the files into `update\staged\`, checks each
against the manifest, moves the current ones to `update\previous\` and the
new ones into place. The running launcher is renamed aside like the rest
(Windows lets a running program be renamed, not overwritten), and the new
one runs from **Restart**. **Roll back** swaps `update\previous\` back
(and again, to go forward). Only those two programs are ever moved: the
saves and settings beside them are not touched. A local `cargo build`
knows neither, so it never checks.

## Starting the game

Play runs `m2-alpha` in its own folder with `--size`, `--display`,
`--to-front-end` (when the movies are skipped), `--install` (only when
the launcher was told where the game is), and then:

- a save: `--load-slot <n>`; the game's front end comes up and does its
  own Load Game of that slot at once;
- a new game: `--hero <name> --new-game`; the front end does its own New
  Game as that hero at once.

Both are the whole game's launch (as `--alpha`), and quitting to the
front end later does not repeat them.

## Saves

The launcher reads the files `m2-alpha` writes (`m2-alpha-autosave.sav`,
`m2-alpha-save<n>.sav`, beside its settings file). Each is one 360 save
record (`m2-game/src/save_record.rs`): the time played, cash, fuel, last
contract, percent done, character and time stamp the 360's save list
shows, and the scripts' save data, and nothing else: like the 360, a save
holds no place, vehicles or dead (loading puts her back at the scripts'
start); the scripts' data keeps her weapons. The `.copy.sav` and
`.kept<k>.sav` files beside them, which guard saves shared with an older
build (`m2-alpha/src/save.rs`), are not listed, copied or deleted. A stale `.world.toml` left by earlier builds is
not copied and is deleted with its slot. Old `.toml` saves still list,
without play time, contract or percent.

## To come

Each fits as a sidebar page or a tab:

- **Mods:** a mod manager for `m2-modapi`.
- **Gallery:** the game's movies and music, from the install.

## What's New

The **WHAT'S NEW** tab (sidebar and header) lists the merged pull requests,
newest first, by the day they were merged: number, title and a one-line
summary. It reads `docs/changelog.toml`, built into the launcher, so it works
offline. That file is made from the pull requests' public titles and
descriptions by `tools/changelog/changelog.py` (`gh pr list`; attribution
lines, headings, check details, paths, links and the names given in
`CHANGELOG_PRIVATE` are left out). Regenerate it before a release:

```powershell
$env:CHANGELOG_PRIVATE = '<names to leave out>'; python -I tools\changelog\changelog.py
```

## Window size on a first run

With no settings file yet, the game's window size starts at the primary
monitor's size in pixels (even, at least 640x360) instead of a fixed
1920x1080; once the settings are saved the chosen size is kept
(invented: the game's own launcher had no such default).

## Picking the build to play

A chip at the top right of the Play tab's banner names the build Play
starts (`BUILD  <tag> - <date>`). Its list offers:

- the build installed beside the launcher (the default);
- the build kept for rolling back (`update\previous\`);
- every build kept under `builds\<tag>\` beside the launcher, newest first;
- the latest release, when it is none of these. Picking it downloads its
  `m2-alpha.exe` into `builds\<tag>\`, checked against the release's
  manifest (size and SHA-256). The launcher itself is not replaced.

The pick is pinned in the launcher's settings (`build = "<tag>"`). A kept
build runs from the launcher's folder, so it reads the same settings and
saves. If a pinned build's program is no longer there, Play starts the
installed build and the status line says so.

Builds are never deleted. Before an update replaces `update\previous\`, the
build there is copied into `builds\`; old builds pile up there until
someone deletes them by hand. Labels are the release tags and build dates:
our own text. Everything here is invented: the game had no such picker.

## Bug reports

Options, **BUG REPORT**:

- **Preview** lists what a report holds.
- **Make bug report** writes `bug-report-<time>.zip` to
  `%LOCALAPPDATA%\m2-alpha\Reports` (`M2_REPORTS` overrides) and opens
  that folder. The zip holds `build-info.txt` (version, commit, build date,
  OS, the GPU the game's log names), the end of the game's `last-run.log`
  (up to 2 MB) and the launcher's settings, each redacted: the home folder
  and any `\Users\<name>` or `/home/<name>` path part, the machine's name,
  IPv4 addresses and token-shaped values are replaced. Saves and game files
  are never taken.
- **Copy GitHub issue text** puts a short template on the clipboard: the
  build's details and prompts, no log and no paths.

Nothing is uploaded; the player attaches the zip if they want to.
Everything here is invented.

## Gallery: music

The **GALLERY** tab lists every piece of the game's score. It is read from
the player's own install when the tab first opens (on a thread), and
nothing is extracted, cached or committed.

- **The list** (from samples): the `music` cue table in `vz.wad` says
  which stream of `data\Audios\music.pws` each record plays; each stream
  is one row (140 on the install checked), with its length.
- **Names** (from samples): cue names are the install's script strings
  starting `mu_`, matched by hash (95 of the 140 named). Rows are grouped
  by side, with our own readable label (**invented**: `mu_fac_an_explore_01`
  reads "Allied Nations: explore 1") and the raw cue name beside it. A
  stream with no known name shows as "Track <n>" (invented).
- **Playing:** click a row to play, again to stop; leaving the tab stops
  it. It is decoded with `m2-assets`' own Xbox ADPCM decoder and played on
  the default output through `cpal` (Windows): no ffmpeg needed.
- **Locks:** saves keep no record of music heard, so every piece is shown
  unlocked and the page says so.

## Gallery: cut-scenes

The Gallery's **CUT-SCENES** switch lists every movie in the install's
`data\Movies` with its length from its Bink header (45 files on the
install checked), grouped as cut-scenes, front end and logos.

- **Labels** (**invented**): `01_AOA_J` reads "Cut-scene 1 (AOA), Jennifer"
  (the last letter is the hero: C, J or M); the front end's and the logos'
  movies have our own names. The file name shows beside each.
- **Playing:** click a row; the movie plays in the page through a local
  `ffmpeg` (`M2_FFMPEG`, beside the launcher, or the `PATH`, as `m2-alpha`
  finds it), its tracks mixed as `m2-alpha` mixes them. Click or Escape
  stops it; leaving the tab stops it. Without ffmpeg the page says so and
  music still plays.
- **Locks:** saves keep no record of cut-scenes seen, so all are shown
  unlocked and the page says so.

Nothing is extracted or written: frames and sound come through pipes.
