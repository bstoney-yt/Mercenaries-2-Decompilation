# What a bombing strike costs the simulation (#1759)

Follows [city-frame-rate.md](city-frame-rate.md) and
[strike-first-use-stalls.md](strike-first-use-stalls.md). A strike was timed
step by step with no graphics card, in a made-up city. Three costly pieces of
work were found and made cheaper, with the same results. That these are the
player's stutters is **Inferred**: nobody has timed them on that laptop yet.

1. **Original**: a blast finds what it reaches by one box search of the
   physics world, the box its radius makes (0x82291B88), and wears each in
   turn (0x82291640); it doesn't go through every object on the island
   (recovered code, [damage.md](../damage.md)). Nothing found shows it
   spreading a blast over frames. How it keeps track of placed pickups, and
   what it logs, was not looked at.
2. **Ours, before**: each blast looked up every prop put up, three or more
   times a bomb (`Props::reached`, `Props::loose_near`). Each thing broken
   logged a line or more, every one of them in many small writes. Twice a
   second every prop was copied and asked whether it is a pickup, a crate or
   a gun (`Placed::sync`).
3. **Difference**: a long frame as bombs land in the city, longer the more
   go off together, and a small one twice a second all the time.
4. **Likely cause of the reported stutters**: partly these (**Inferred**).
5. **Evidence**: the timings below.
6. **Correction**: a prop too far off for the widest model loaded to reach is
   passed over by its place alone (`Props::maybe_within`); the lines listed
   under "Lines written once" are each put together first and written once
   (`spans::say!`); each template is asked after once a look, and only what
   counts is copied. Nothing was dropped or spread. How the port searches is
   its own (**Invented**); what a blast reaches is as before, one of the
   island's buildings that stands as a prop since a part of it was worn down
   ([structure-damage-rows.md](structure-damage-rows.md)) too.
7. **Verification**: `a_blast_looks_up_only_the_props_it_may_reach`,
   `a_blast_finds_an_island_building_that_stands_as_a_prop` (the same wear
   with every prop looked up),
   `a_look_over_the_props_asks_after_each_template_once` and
   `a_line_said_is_one_write` count the work. Every line listed under "Lines
   written once" has its writes counted by a test in `destruct.rs` or
   `props.rs`.
8. **Risk**: a model whose box came in without `Props::note_reach` could be
   passed over by a blast. `upload` is the one way in, in play; a model read
   again at another level (`GpuModel::swap`) keeps the box it came with.

## Lines written once

- `destruct.rs`: a part's damage; a part's change (it goes to a state, or
  goes off in one); a thing broken; one that catches alight; one that blows
  up; one that falls with another (a prop, or one of the island's objects);
  a falling part's sending; a building's collapse.
- `props.rs`: a thing breaking apart in a blast; the pieces the disposer
  has no place for; what it takes away for another; a part sent off, as a
  falling point or as an object of its own.

These are not all the lines a strike can log: see "Left".

## Counted (2026-12-31, and again 2027-01-01 on main at cb80c72b)

In the tests, with each change undone and then as it is now:

| Work | before | after |
|---|---|---|
| Props looked up by one search of a blast, 502 up and 2 in reach | 502 | 2 |
| The same, 301 up, an island building that stands as a prop in reach | 301 | 1 |
| Times a template is asked after in one look, 301 props of 4 templates | 301 | 4 |
| Writes for one line listed above | 4 to 41 | 1 |

## Measured (synthetic, 2026-12-29)

Release build on the development machine, the log going to a file, one run
each. A throwaway bench (not kept) ran `Game::step` at 60 steps a second:
4,000 props with models in a 600 m square, one in fifty a building of 42
pieces, one in four coming loose; then the same with 85,000 more placed
farther out, their models not loaded. 89,000 is the island's count in a
comment from playtest 7; today's was not checked. The bombs are made up (20 m
and a second blast of 50 m) and all go off in one step. The original's
carpet bomber drops lines of 5, and its cluster bombs up to 20 bomblets
(recovered scripts); whether those land in one step was not checked.

The step the bombs land in, milliseconds (a step with no strike: 0.05 with
4,000 props, 0.7 to 0.8 with 89,000, before and after):

| Props | Bombs | before | after | worn down | thrown loose | pickups looked over |
|---|---|---|---|---|---|---|
| 4,000 | 1 | 10.8 | 1.4 | 8.9 → 0.8 | 0.9 → 0.3 | 0.8 → 0.1 |
| 4,000 | 5 | 24.3 | 2.9 | 22.1 → 2.5 | 1.6 → 0.3 | 0.3 → 0.1 |
| 4,000 | 30 | 55.5 | 5.7 | 46.0 → 4.5 | 8.5 → 0.8 | 0.6 → 0.1 |
| 89,000 | 1 | 29.3 | 4.3 | 13.4 → 1.5 | 3.4 → 0.6 | 11.9 → 1.4 |
| 89,000 | 5 | 82.1 | 11.8 | 50.4 → 6.9 | 19.0 → 2.4 | 12.0 → 1.5 |
| 89,000 | 30 | 404.3 | 45.1 | 259.4 → 29.2 | 130.2 → 13.4 | 13.5 → 1.4 |

The worst step of the next second and a half, with 89,000 props: 14.6 to
18.3 before, 2.3 to 2.5 after. The props thrown are the same before and
after: 68, 139 and 217; 70, 140 and 217. Of the worn-down time left with
4,000 props once the search was cheaper, the log lines were about nine
tenths (31 of 35 ms with 30 bombs). The physics step after the blast took at
most 1.6 ms.

This was measured on 2026-12-29's main and not again on later ones. The
table's "after" had only the "broken at" line in one write. With all those
listed above but the parts sent off (and three more kinds, since put back as
they were), one more run gave 2.3, 2.8 and 5.4 ms with 4,000 props, and 4.6,
12.8 and 76.0 with 89,000. That is no gain that shows: this city has few
such lines (12 break-ups against 755 things broken, in all six cases). In
the 76.0 run a step with no strike
was slower as well (1.35 ms, not 0.8), so the machine was likely busy; a
single run is that rough.

The bench wrote straight to a file. The game's log goes through a pipe that
a thread empties to the file (`errlog.rs`), so its writes cost what a pipe's
do. The reviewer's small program (not kept) found a pipe no cheaper a write:
217 long lines took 25 to 44 ms in pieces, and 1.3 to 1.8 as single writes.

## Left

- Every blast still tests the place of every prop up, about 0.4 ms each time
  with 89,000. That is most of what 30 bombs in one step still cost. A grid
  would save it, but would change the order things are thrown in, and so
  which of them the disposer keeps.
- The winches, cargo and foliage step takes 0.6 to 0.7 ms every step with
  89,000 props. It is no spike.
- Other lines a strike can log still go out in pieces, and were not
  measured. Among them: a prop that hibernates, that the disposer drops as
  gone or that it refuses as it wakes (`props.rs`); what a vehicle or a
  person runs into (`destruct.rs`, `props.rs`); a crate broken open
  (`placed.rs`); the explosives', the vehicles' and her own harm
  (`combat.rs`); a collapse's end and the pickups thrown (`game.rs`).
- Not measured: the island's own placed objects, people, vehicles, the
  effects a strike starts, and all of the drawing.

## What a play log should show

On the player's laptop, with bombs landing in the city: the `hitch:` lines
with their `strike: harm`, `strike: thrown loose`, `strike: worn down` and
`game: pickups` spans, against `present: window wait` and the GPU times. If
the `strike:` spans are small in those lines, the stutter left is elsewhere.
The `pace:` lines give the usual frame either side.
