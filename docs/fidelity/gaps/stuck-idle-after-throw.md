# Stuck in an idle after a throw, until fire was pressed

Functional bug, P1. Reported from play on 2026-12-24 (OilCon002): the hero
stood in an idle, rifle hanging down, the weapon and grenade boxes gone,
"until fire was pressed"; perhaps after a smoke throw.

**Later (2026-12-27):** the original's menu script has been read. Walking
shuts its menu and fire uses the item; ours did neither, and the laser
designator also held her. Both are corrected, and what this page says below
of them is superseded, in [support-menu-holds-her.md](support-menu-holds-her.md).

**The cause is Unknown, and nothing here is claimed to fix it.** Looking for
it turned up other faults, which are fixed below, and the port now logs what
is needed to find it. The mapped notes are
[player-slot.md](../player-slot.md#who-gets-the-pad-and-the-support-menu),
[camera.md](../camera.md) (the pad's bits),
[support-strikes.md](../support-strikes.md#designators),
[weapons.md](../weapons.md) and
[support-menu-list.md](support-menu-list.md).

## What the log shows

Ten smoke throws, all let go.

- After eight of them the walk came before any shot or aim, and after the
  third the next throw did. So a throw by itself did not take the controls.
- After the second, the first thing to move the hero was a shot:
  1. The throw lets go. 3 s later the hero settles into the second idle.
  2. About 5 s of the game before the shot (by the helicopter's own seconds),
     two presses of the support keys.
  3. No walk, aim or shot of the hero's in all that time.
  4. An item is called in and refused, in the same moment as the first shot.
- An item can only be called in from the open menu. After those two presses
  no more came, so **the menu was open all that time** (follows from the
  code). That build drew no list for it (support-menu-list.md).
- The two halves of the report are the original's own on their own: the
  second idle comes after 3 s standing (recovered code, 0x82809D60,
  `m2_engine::stand_idle`), and the HUD's scripts take the ammo boxes down 3 s
  after their last change (recovered data; hud.md: the scripts own every fade).
- `throw: lets go of nothing held` and `throw-check: FAIL` came with all ten,
  the nine good ones too: the smoke had no model in the hand. PR 1717 mended
  that. They are not the cause.

### An open menu does not explain it

It fits the 5 s after the second throw, but not the report:

- **Fire does not shut the menu in the port**, before this change or after:
  `Phase::Menu` (`crates/m2-alpha/src/support.rs`) ends by a pick, a weapon
  switch, or the hero no longer being free on foot, and never reads fire. In the log it was the
  pick that shut it; the shot came with it.
- With the menu open the hero still cannot walk or fire, still settles into
  the second idle, and the ammo boxes still fade. The change below alters none
  of that.

## An open menu took everything (behavioral discrepancy)

A difference from the 360 found on the way, not the reported fault.

- **Original:** the menu claims pad bits 1 to 12 and 20 (mask 0x101FFE,
  0x82374E98) and the on-foot layer gets the rest (0x824386F0) (recovered
  code). By the pad's order (0x8285A0E8, camera.md) those are the d-pad, Y, A,
  X, B, the left stick and the **right trigger**. The right stick, the left
  trigger (aim), the left bumper (throw), the right bumper (weapon switch) and
  the sticks' presses stay the hero's.
- **Ours, before:** `call_support` (`crates/m2-alpha/src/game.rs`) dropped
  every control while the menu was open: no look, no aim. The weapon switch
  that shuts the menu was dropped too, so it took a second press.
- **Ours, now:** `support::left_by_menu` leaves the look, the aim, the throw
  and the switch. The walk and fire stay the menu's, as on the 360.
- In cinematic mode (a menu open as a scene starts stays open) she gets
  nothing: that layer (priority 0x12, mask 0x7FFFFE) lies between the menu's
  (0x15) and the on-foot one (0x0E) (recovered code, player-slot.md).
- PR 1717 made the open menu visible.
- What the scripts' menu does with fire and B: settled, see
  [support-menu-holds-her.md](support-menu-holds-her.md).

## Throws cut short (functional bugs, not seen in the log)

Found by reading every way out of a throw (`crates/m2-alpha/src/combat.rs`):

| Way out | Before | Now |
|---|---|---|
| Into the water or a vehicle, knocked down, a new body, a clip that ends without `releasegrenade`, during a smoke's throw | The smoke's flag stayed set: the call's smoke was lost and the next **grenade** went out as a marker | The smoke is still to be thrown (**Invented**) |
| Knocked down with a grenade held ready | The hold clip could loop on | The grab ends |
| `Human.DisableWeapons` mid-throw (0x823252E0 clears the thrown choice, recovered code) | The grab and the smoke's flag stayed | Both cleared, the clips stopped |
| A load | The smoke and an open menu outlived the scripts that asked for them | Both cleared (**Inferred**: a designator is an object spawned for the hero, 0x82290898) |
| Standing 3 s with a grenade held ready | Settled into the second idle under it | Stays in the idle (**Inferred**, as for the throw) |
| A refused call | Controls came back at once | The same, now tested |

What the 360 does with a throw cut short was read later:
[support-menu-holds-her.md](support-menu-holds-her.md#how-the-original-ends-a-throw).

## Still different

- The laser designator no longer keeps the hero from walking
  ([support-menu-holds-her.md](support-menu-holds-her.md)). None was handed
  out in this log.
- After a denied mark the scripts give the smoke back and the port does not
  make it throwable again (support-menu-list.md).

## Logging

`hands-check:` (`crates/m2-alpha/src/hands.rs`), a diagnostic of the port's:
one line each time what holds the hero's controls, the throw, the smoke or the
weapons' being away changes, with the pose and how long the last state held.
It also names the clips under way on the hero (grab, throw, bash, detonate,
switch, reload, pick up, subdue), read from the player and not from the
fight, so a clip left running shows with `throw none`.

If it happens again, the last such line names what held the hero. One that
reads `controls hers, throw none, clips none` rules all of these out.

## Verification

Synthetic data only:
`an_open_support_menu_leaves_her_what_the_360s_does`,
`a_scene_under_an_open_support_menu_leaves_her_nothing`,
`a_call_made_or_refused_gives_her_controls_back_at_once`,
`a_load_leaves_no_call_or_smoke_behind`,
`a_smoke_throw_cut_short_leaves_the_smoke_hers_and_nothing_under_way`,
`a_smoke_thrown_is_not_given_back`,
`weapons_put_away_mid_throw_leave_no_throw_behind`,
`a_grabs_first_event_is_met_on_its_first_step`,
`what_holds_her_is_told_as_it_changes_and_for_how_long` and
`a_clip_left_running_is_named_though_the_fight_has_no_throw`.

**Play check needed:** throw support smoke and grenades several times, walking
and switching weapons at once each time. Call an item while the helicopter is
out (refused) and do the same. Open the menu and look about, aim, and switch
weapons once: it shuts and the weapon changes. Jump into deep water while
holding the smoke, climb out and throw it. Have the menu open as a cutscene
starts: she neither looks about, aims nor throws in it. If the hero sticks,
keep the log's last `hands-check:` lines.
