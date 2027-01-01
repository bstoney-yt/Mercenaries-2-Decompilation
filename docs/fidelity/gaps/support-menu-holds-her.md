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

### Fire held on after the pick

- **Original (recovered code):** only the fresh press goes to the menu. The
  on-foot handler starts a gun on the trigger's *held* word, under the mask
  the layers above leave it (0x824352F8 to 0x824354D0). On the frame of a
  fresh press it does not even start one (0x824354C4). The masks are made
  anew each frame from the layers still there (0x824386F0, 0x8243A398), and
  no latch on a button held since before was found. `Weapon_CanUse`
  (0x822836A8) and `Weapon_StartFire` (0x82283070) ask for none.
- **So** a trigger that uses an item and stays down then fires her gun, or
  works a laser put in her hands, there too (**Inferred** from the code, not
  seen in play). How many frames lie between the script shutting the menu and
  its layer going was not measured; nor was how long the scripts take to hand
  the designator over.
- **Ours:** the same, from the tick after the press. A semi-automatic gun
  fires once.

### Held through a dialog box

- **Original (recovered code):** a press is a bit that was up the frame
  before, in the pad's own words (0x8225D188), whichever layer has the pad.
- **Ours, before:** while a dialog box or the scripts' lock had the controls,
  the stick and fire were taken as let go. Still held as they came back, they
  counted as pressed: the menu shut, or used its item.
- **Ours, now:** they count as held until let go
  (`Support::controls_withheld`); the same while the place streams in, in a
  scene, and getting in or out. A press in the very tick the controls come
  back is missed (**Invented**: the port cannot see the pad under a box).
- **Left:** a box also makes the port forget the keys that are down. A walk
  key the system repeats after it counts as pressed anew.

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

## How the original ends a throw

Recovered code, read for this. The names are the states' and events' own,
confirmed by hashing.

- **The throw goes by two ways.** The clip's `releasegrenade` fires the item
  (0x82280930). If that never comes, the state does it:
  `WeaponUser_OnState` (0x82280FF8), on her leaving `ThrowGrenadeIdle`,
  `ThrowGrenadeRun` or `GrabGrenade` for a state that is none of the grab's,
  the hold's or the throw's, lets the item go (0x8227E758), but only from
  someone whose health is gone (0x83656548 +4, 0.01 or less; first read here
  as a cook timer).
- **The weapon comes back with it.** The same state change stops the item's
  fire (0x822832F8) and clears the "weapon in use" word (+0x20), which is
  what keeps a gun from starting (0x82283070). It waits for no event. The
  rifle stays the primary (+0x00) all through; the throw's code does not
  stow it.
- **The rifle's model** is shown or hidden at each state change, by a flag of
  the state (0x82280EF0, 0x822906E0). Which states have the flag is data that
  was not read.
- **A hold** (`HoldGrenade`) has no such way out in that function: it ends by
  the button coming up (0x822832F8), or by a state that allows no weapons,
  which removes the item (0x82282B48).
- **Ours differs:** a dying thrower's grenade is not let go, and a smoke cut
  short is given back (Invented). Neither holds her. Left as it is: not shown
  to be the report's cause.

## How the original brings the HUD's boxes back

- **Recovered code:** two events, tested against her inventory and fired on
  any change, wait for no clip: `GuiAmmoUpdate` (0x8234D030) and
  `GuiWeaponEquippedUpdate` (0x8234F338). The engine has no HUD timer
  ([hud.md](../hud.md)).
- **Recovered data:** the ammo boxes' script puts a box up when its count
  changes, when the gun changes, or when reload or the weapon switch asks for
  both. It takes it down after a set time, 3 s, but leaves it up while the
  clip is empty or under a third.
- **So** no throw hides the boxes and nothing has to restore them after one:
  gone 3 s after the last change is their normal rest, and the next shot
  brings the gun's back. That fits "gone until fire was pressed".
- **Ours:** the same script runs unchanged, and both events are sent on change
  (`crates/m2-alpha/src/gamehud.rs`). When a grenade is grabbed its count is
  taken as it appears in her hand, as there (0x8227F1C8).
- **Not compared:** what the explosive's box shows while she has a smoke
  handed out.

## Every other way she could be left waiting

"Ends by" is what ends the state besides its own event.

| State | Original | Ours ends by |
|---|---|---|
| Grab, hold | above (recovered code) | the throw button up; a cut grab clears both (PR 1762). All input is let go when the window loses focus |
| Throw, no `releasegrenade` | leaving the state, above (recovered code) | its clip's end |
| Stow, take-up | a flag set on entering `StowRight...`, `StowLeft...`, `EquipRight...`, `EquipLeft...` keeps her from firing and reloading, and goes on leaving them, event or not (0x82280FF8, 0x82283070, 0x82285548; recovered code). Which gun she has if the event never came: **not compared** | each clip's length |
| Reload | leaving `ReloadIdle` or `ReloadRun` clears the gun's busy bit and, with the trigger up, the weapon in use (0x82280FF8, recovered code) | its clip's length |
| Detonate | leaving `TriggerDetonator` stops the detonator and clears the weapon in use (0x82280FF8, recovered code) | its clip's length |
| Bash | lands on its clip's event (0x8222B1A0); what ends it without one: **not compared** | its clip's length |
| Pick up | taken on `PickupWeapon` (0x82280930); without it: **not compared** | its clip's length |
| Subdue | a paired action ([contract-flow-and-hvt-capture.md](../contract-flow-and-hvt-capture.md)); its end if cut short: **not compared** | its clip's length |
| Weapons put away | the scripts' `EnableWeapons` clears the flag (0x823252E0, recovered code); no other way out was looked for | the same |
| Smoke handed out | an object put in her hands (0x82290898, recovered code); whether it holds her: **not compared** | holds nothing: she walks, fires and switches meanwhile |
| Satellite coming up | **not compared**; the port's 0.5 s is from videos | 0.5 s |
| Controls off, dialog box | **not compared** | the scripts only |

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
`she_walks_with_the_laser_designator_in_her_hands`.
`what_was_held_through_a_dialog_is_no_press_of_the_menus` fails without its
change. New with the log line:
`standing_still_though_asked_to_walk_names_what_holds_her_once`.

**Play check needed**, pad and keys:

1. Throw support smoke several times, then ordinary grenades; after each, walk
   and switch weapons at once.
2. Open the support menu standing still, then walk: it shuts and she goes.
   Open it again and press fire: the item is called in. With the trigger kept
   down her gun then fires, as on the 360 by its code; let go at once, it
   does not.
3. Move the line with the support keys (the stick no longer does).
4. With a laser designator in hand, walk about, then hold fire on a target.

If she sticks, keep every `hands-check:` line, above all the `HELD` one, and
the `throw:`, `throw-check:`, `event:` and `anim:` lines before it.
