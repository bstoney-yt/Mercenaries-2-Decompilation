# The open support menu, and the laser, held her until a button

Functional bug, found looking for the stuck idle of 2026-12-24
([stuck-idle-after-throw.md](stuck-idle-after-throw.md), issue 1739). The
mapped notes are
[player-slot.md](../player-slot.md#who-gets-the-pad-and-the-support-menu),
[camera.md](../camera.md) (the pad's bits) and
[support-strikes.md](../support-strikes.md#the-laser-designator-round-64).

**Not proven to be what was reported.** Both states below stand her in an
idle that no walking ends: the code shows it, and tests that fail on the old
code. The report itself was not reproduced, and the game was not run.

## The support menu

- **Original (recovered code):** the open menu's layer (vtable 0x820ECAA0,
  mask 0x101FFE from 0x82374E98) hands the scripts every fresh press in its
  mask by its number (0x82444B50): 1 to 12 and 20. A stick's half is a press
  once its byte is over 0x80 of 255, for the one frame it comes on
  (`PadInput_Update` 0x8225D188).
- **Original (recovered data):** the menu module's input handler. The event
  goes to the widget that has the control focus, the menu while it is open:

  | Press | What the menu does |
  |---|---|
  | d-pad up, down | moves the line |
  | d-pad left, right | nothing |
  | A, right trigger (fire) | uses the item chosen |
  | X, Y, B, the left stick either way | **shuts** |

  It also shuts when its last item is taken back, and on the engine's `Exit`.
  It has no time limit. A press while it still opens takes effect once open.
  So on the 360 walking off always ends it.
- **Ours, before:** the menu ended by the use key or jump (a pick), a weapon
  switch, or her no longer being free on foot. The left stick moved its line,
  fire did nothing, and an emptied menu stayed open with nothing to show. So
  she stood: walking and firing taken, the second idle after 3 s (0x82809D60)
  and the HUD's boxes faded by their scripts.
- **Ours, now:** as the table, and an emptied menu shuts.

### How it fits the report

The play's log has two presses of the support keys, then about 5 s with no
walk, aim or shot, ended by an item called in and a shot in the same moment.
The menu was open for that time, and that build drew no list for it (PR 1717
added one). A player who pressed the stick would have found her stuck.

What does not fit: fire did not shut the menu in that build. A pick did (use
or jump), and fire held shoots on the next step. That "pressing fire" was
both pressed together is a guess. The log also cannot say whether the stick
was pushed.

### Still different

- **Y uses the item.** On the 360 Y shuts the menu. Here Y and the keyboard's
  use key are one action, which is the port's second confirm.
- **The weapon switch shuts it** (Invented). The 360's leaves the menu open.
- An item that cannot be used (fuel, cash, denied) leaves the 360's menu
  open; the port's shuts and then says why.
- The port has no opening animation, so a press counts at once.
- Half way over is taken on the port's own stick scale, after its dead zone
  (Inferred); a walk key is a full push.

## The laser designator

- **Original (recovered code):** a gun mode. Her gun's update runs it
  (0x8227F958, 0x823911F0). None of the known callers that add an input layer
  (`PlayerSlot_AddLayer` 0x824384D8) is the laser's: they are the slot's own
  set-up, hijacks, the overlay, the PDA and satellite modes, cinematic mode,
  attaching to a character, and one of the on-foot handler's (0x8243AC38) made
  with an empty mask. Three more, reached only through tables (0x82443AC8,
  0x82443DE0, 0x82444270), and the temporary layer (0x824452E8) were not
  followed.
- **Original (recovered data):** the laser's own script does not touch her
  controls.
- **Inferred** from the two: she walks with it as with any gun.
- **Ours, before:** she could look and aim but not walk until fire had been
  held 1 s and let go, or a support key or weapon switch put it away.
- **Ours, now:** she walks, sprints and jumps with it. The throw, the bash and
  the reload are still withheld; what the 360 does with them there is
  **Unknown**.
- None was handed out in the reported play, so this is not its cause.

## Every other way she could be left waiting

Read in the port. Each has another end than its event, but for the two the
scripts own (weapons put away, controls off), as on the 360.

| State | What ends it besides its event |
|---|---|
| Grab, hold | the throw button up; a cut grab clears both (PR 1762). All input is let go when the window loses focus |
| Throw, no `releasegrenade` | its clip's end |
| Stow and take-up, no event | each clip's length |
| Reload, bash, pick up, subdue, detonate | their clip's length |
| Weapons put away | the scripts' `EnableWeapons` only, as on the 360 (0x823252E0) |
| Smoke handed out | holds nothing: she walks, fires and switches meanwhile |
| Satellite coming up | 0.5 s |
| Controls off, dialog box | the scripts only |

Not compared again: what a throw cut short after `Thrown_SpawnInHand`
(0x8227F1C8) leaves her on the 360 (Unknown).

## Logging

`hands-check: HELD, asked to walk for 2 s and standing still: ...` is said once
each time she is asked to walk for 2 s on foot and does not move. It names who
has the controls, the throw, the clips, a driven clip, whether she is grounded,
the weapons and the idle. Walked into a wall it says so too, with the controls
hers. A diagnostic of the port's.

## Verification

Synthetic data only. These fail on the old code:
`she_walks_out_of_an_open_support_menu`,
`only_a_fresh_push_past_half_way_shuts_the_menu`,
`fire_uses_the_support_menus_item`,
`a_menu_left_with_no_items_shuts` and
`she_walks_with_the_laser_designator_in_her_hands`. New with the log line:
`standing_still_though_asked_to_walk_names_what_holds_her_once`.

**Play check needed**, pad and keys:

1. Throw support smoke several times, then ordinary grenades; after each, walk
   and switch weapons at once.
2. Open the support menu standing still, then walk: it shuts and she goes.
   Open it again and press fire: the item is called in.
3. Move the line with the support keys (the stick no longer does).
4. With a laser designator in hand, walk about, then hold fire on a target.

If she sticks, keep every `hands-check:` line, above all the `HELD` one, and
the `throw:`, `throw-check:`, `event:` and `anim:` lines before it.
