# Help map the game's code 🔍

This project rebuilds *Mercenaries 2: World in Flames* in Rust by working out
what the original game's code does and writing our own version of it. Most of
that research is done in the Xbox 360 build of the game, in Ghidra. About
**12,600 functions** in the game's own code (gameplay, engine and audio) need
to be understood one by one, and so far about **2,550 of them (20%)** have
been mapped. The rest of the program is Havok, Scaleform, Lua and other
libraries the port replaces, so it doesn't need mapping.

You can help by working out what a function or a whole system does and
writing it up. You don't need to write any Rust.

Current numbers: [coverage.md](coverage.md). Write-ups of mapped systems:
[docs/fidelity](fidelity/README.md).

## What you need

- **Your own copy of the game for Xbox 360.** The program file comes from
  your own disc. We can't share it, any part of it, or tell you where to get
  it.
- [Ghidra](https://github.com/NationalSecurityAgency/ghidra) with an Xbox 360
  XEX loader. The program is PowerPC, big-endian, loaded at base
  **0x82000000**. Addresses in our docs are those addresses.
- Optional: the PC version installed, to compare game data and to run this
  project.

## What to send

For each function you work out:

- its **address** (for example `0x8225AE18`),
- a **name** that says what it does (`Hib_UpdateFrame`),
- its **arguments and return value** if you know them,
- **what it does, in your own words**: the steps, the constants, the
  structures it reads and writes (offsets and sizes), and who calls it,
- **how sure you are**: read from the code, or inferred.

Write it up as a new section in the system's doc under `docs/fidelity/` (or
a new doc for a new system) and open a pull request. An issue with your notes
is fine too.

**Please never post decompiler output, disassembly listings, bytes from the
program, or game files**, in a pull request, an issue or anywhere else. Only
your own description, names, addresses and numbers. That keeps the project
clean and legal.

## Where help is most wanted

Ranked by how much of the game depends on them. "Entry points" are good
places to start reading; the linked doc has what is already known.

| System | Status | Entry points | Open questions |
|---|---|---|---|
| World streaming (terrain, sectors, the loading wait) | not mapped | frame update 0x8221E340; reader state 0x8227CD38; game state `WaitForStreaming` 0x7E289119 | how sectors are chosen and loaded; what the game waits for before play starts |
| Missions and scripts | partly mapped | Lua natives 0x82300000-0x8235FFFF (about 520 of 1,576 not mapped); mission flow 0x824B8208, 0x822782D8 | the natives nobody has looked at yet; how contracts start, fail and end |
| Hibernation (which objects are simulated) | mapped, not ported | `Hib_UpdateFrame` 0x8225AE18 ([hibernation.md](fidelity/hibernation.md)) | who reads `Q0/Q1/Q2Distance`; the component managers' wake and sleep methods |
| Soldier AI | partly mapped | soldier step 0x822B3130; planner 0x822EA9A8 | the behaviours the planner picks from; squads; reacting to the player |
| Runtime object types and their parameters | mostly not mapped | 0x823A0000-0x8240FFFF (about 2,400 functions) | which of these only read parameters from the game data, and which carry behaviour |
| Player modes, camera, cut-scenes | partly mapped | 0x82420000-0x824BFFFF; pad camera 0x8285A770 | camera modes per vehicle; movie playback |
| Flash HUD and menus | partly mapped | GUI natives 0x8231D448, 0x8231E000; HUD runtime 0x82380448 | how the HUD's numbers get to the Flash movies |
| Vehicles and helicopters | partly mapped | engine and gears 0x821A0528; helicopter pilot 0x822BCDC8 | gears and engine sound; helicopter flight model |
| Melee, ragdoll and get-up | partly mapped | melee 0x822D2348; crash toss 0x82428658 | how a downed person picks the get-up |
| Weapons and explosions | partly mapped | lock box test 0x822938C0; rigid push 0x8215CBC8 | damage falloff by weapon; destruction stages |
| Sound | barely mapped | music 0x823633E8; sound 0x82366AC0; Pal engine 0x82830000-0x8284FFFF | how sounds are picked and mixed |
| Renderer effects | partly mapped | atmosphere 0x821B5608; particles 0x821E3F38 | particle emitters; weather |

## Tips

- The game's own classes carry no type names and its asserts were stripped,
  so work from callers, data references and the game's parameter names: many
  components register their fields by name (search for a field name such as
  `HibernationControl` or `Distance`).
- The Lua natives are registered by name, so they are a good way in to any
  system the scripts use.
- Small functions with hundreds of callers (store look-ups, locks) are worth
  naming first; they make everything around them easier to read.
