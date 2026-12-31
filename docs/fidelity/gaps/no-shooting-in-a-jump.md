# No shooting in a jump, a fall or a landing

Behavioral discrepancy, reported from play on 2026-12-29 (finding 80): in the
port the hero fires in a jump, and the shots leave a rifle that does not point
where they go. The original does not let the player fire there.

## The original

**The flag (recovered code).** Each action of the human state table keeps
whether its third word is `TRUE` at +0x1E of its record (the loader,
0x82423128). The on-foot input 0x824333E0 reads it every frame (0x824335A8)
and keeps it for the frame. It decides these things:

| What | Where | With the flag off |
|---|---|---|
| A gun that is firing | 0x824336BC, stop at 0x824336D0 (`Weapon_StopFire` 0x822832F8) | stopped, every frame |
| The gun's trigger, launchers too, with the gun's raise and the reload of an empty gun it asks for | 0x824350F0 | skipped |
| The thrown weapon's button, press and release: grenades, designators, the C4's detonator | 0x82435940 | skipped |
| The weapon switch: the swap to the other weapon | 0x824356DC, over the call of 0x8228E4E8 at 0x82435848 | skipped |
| The weapon switch: putting away, then taking out | 0x82435CCC, over the call of 0x8228E860 at 0x82435E00 | skipped, but not in the `Swim` stance |
| What her weapons were doing as she enters such an action | 0x82280FF8, `Weapon_PutAway` 0x82282B48 | cleared |

**What she has in hand as the action begins (recovered code).**
`WeaponUser_OnState` (0x82280FF8) calls `Weapon_PutAway` for every action
whose flag is off. For a thrown weapon that clears the bits that make it ready
to throw (+0x2C, 0x80 and 0x40), queues the item in her hand for removal
(0x822567D0) and clears the weapon in use (+0x20). Letting go of the button
then throws nothing (0x822832F8 asks for bit 0x40), and a clip's late
`releasegrenade` or `fireweapon` finds no weapon to fire (0x82280930), a
detonator neither. The count went down as the grenade appeared in her hand
(0x8227F1C8) and nothing in this path gives it back: that grenade is spent. The
other way out, `WeaponUser_ReleaseThrow` (0x8227E758), drops the item only for
someone whose health is gone (0x83656548 +4, 0.01 or less), so it is no throw
of a player who jumps.

The detonator in the water has a way of its own (0x824367E0, asked for in the
`Swim` stance only), so it is not held off there.

**The rows (recovered data, the 360's own table).** The third word is `FALSE`
in `Upright` `JumpTakeoffMoving`, `JumpTakeoffStationary`, `Jump`,
`JumpLandMoving`, `JumpLandStationary`, `FallImpactLight`, `FallImpactHeavy`
and `FallImpactDeath`, and in `InAir` `Jump` and `Fall`. It is also `FALSE` in
the three staggers and the bashes. It is `TRUE` in the idles, the firing,
reload, switch and grenade rows of `Upright` and `Crouched`, and in
`ExitSwim`. The grenade rows of `Scuba` are `FALSE`.

**The jump button with a grenade in hand.** A new press posts `JumpMoving` or
`JumpStationary` (0x82434EC0 to 0x82434EF8, recovered code), and only the state
table turns either into a take-off. In the 360's own table (recovered data, read
a second time for this) `GrabGrenade`, `HoldGrenade`, `ThrowGrenadeIdle` and
`ThrowGrenadeRun` have no row for either message, `Upright` or `Crouched`.
`Upright` `Idle`, the two reloads and the two jump landings have both; no action
of `Crouched` has either. So the button does nothing from the grab until the
throw's clip is over, and costs no grenade: **inferred** from the two together,
not seen in the original. `Upright`'s grenade actions do have `JumpInAir` (to
`Jump`) and `Falling` (to `InAir` `Fall`), which the physics posts: a fall still
takes the grenade.

**After the landing.** The gun's block goes by the pad's held mask (+0x20), not
its pressed one (+0x1C), and asks for the fire again each frame. So a trigger
held through a jump starts an automatic gun again on the ground: recovered
code, no longer only inferred. That a semi-automatic gun fires once more too is
**inferred** (the stop clears its count of shots, +0x52). The thrown weapon's
start goes by the pressed mask, so a press in the air is lost.

**When a fall begins.** Off the ground without a jump, 0x8217C4A8 has her in
the falling state once her speed downwards passes a constant (0x820F9624), and
0x8217C9F0 posts `Falling`, which leads to `InAir` `Fall`. The constant's value
is **Unknown**: the program on the disc is encrypted and the text library does
not give it.

## The port

`Player::lets_fire` (`player.rs`) says whether the action she is in lets her
fire. `Combat::step` (`combat.rs`) asks it once and takes the fire, the throw
and the detonator out of the step's input where it does not
(`Trigger::in_action`). With the same answer it ends a grab, a throw or a
detonation under way (`Combat::cut_in_hand`): the grenade is gone from her
hand, spent if it had appeared there. `Player::lets_fire` is the one place to
change if firing in the air is ever wanted as an option; there is no such
option now.

While a grenade or a smoke is grabbed, held or thrown the jump button does
nothing and is not kept for later (`Player::takes_off`): **inferred**, as above.
So only a fall can still cost her a grenade in hand.

The long stagger a blast gives (`StaggerLong`, whose flag is `FALSE` too) holds
all her weapons by a way of its own, `Player::staggers_long`
([blast-stagger-unseen.md](blast-stagger-unseen.md)). `Falling` leads from it to
`InAir` `Fall` (recovered data), so the flag stays off over an edge: her time
off the ground runs on through the stagger, and she may not fire as it ends in
the air. That she counts as falling after 0.25 s is **invented** (below). She
steers there as in the air too, no longer as just off a ledge: **inferred**, since
she has been off the ground that long.

- **Invented:** she counts as falling once she has been off the ground for
  0.25 s (the ledge's grace, 0x82DE88B0, which the original uses for steering
  only), in place of the unread speed.
- **Invented, from before:** a smoke cut short so is still hers to throw, so the
  support call can still be marked. In the original it would be spent.
- An emplaced gun, a seat and the water are other handlers and are not held.

## Left as it was

- **No landing after a fall without a jump.** The original lands it with
  `JumpLandStationary`; the port plays none under 5 m, so she may fire as she
  touches down there. In the original she waits for that clip too.
- **The weapon switch.** The original holds it off with the same flag (table
  above). The port still switches in a jump or a fall: a known difference.
- **The reload.** An empty gun's own reload is inside the gun's block, so the
  original does not start it in the air; the port does: a known difference. The
  reload button is handled earlier (0x82434F94 to 0x82434FEC), with no read of
  the flag there, and the port allows it too. What the original's reload then
  does in the air was not traced.
- **The detonator and the aim.** `TriggerDetonator` of `Upright` has no row for
  the jump button either, and no action of `Crouched` (aimed in) has one. The
  port still jumps there; a jump ends the detonation, and no charge goes off.
- **Firing, a weapon change and a pickup.** `FireWeapon`, the `Equip` and `Stow`
  actions and `PickupWeapon` of `Upright` have no row for the jump button either
  (recovered data). When the original is in each of them was not traced, so
  nothing is changed: the port's jump does not ask about them.
- **Aim and bash** in the air were not traced.

## Checks

- Tests: `a_held_trigger_fires_nothing_in_a_jump_or_a_fall_and_again_after`,
  `a_trigger_let_go_in_the_air_fires_nothing_on_landing`,
  `no_grenade_and_no_detonator_in_a_jump`,
  `a_clips_fire_event_in_a_jump_fires_nothing`,
  `a_stagger_over_an_edge_ends_in_a_fall_that_holds_her_fire`,
  `a_grenade_in_hand_is_lost_unthrown_in_a_fall`,
  `a_grab_cut_by_a_fall_before_its_grenade_appears_costs_none`,
  `a_throw_or_a_detonation_under_way_ends_off_her_feet`,
  `a_jump_a_fall_and_a_landing_hold_her_fire`,
  `no_jump_with_a_grenade_in_hand`,
  `a_jump_pressed_with_a_grenade_in_hand_costs_none_and_it_is_thrown`.
- In the game: `--jump-fire-check`, rifle and launcher, a jump and a 4 m fall. It
  waits for each thing it needs to see, the weapon in her hands among them, and
  for the island by real time. It has
  not been seen to pass yet: a run on 2026-12-30 at 84.5 % load printed FAIL with
  the fix in place, and why is **Unknown** (only that line was kept). Its FAIL
  line now says what was wrong. No grenade is in it.
- Not compared with a recording of the original: no comparison scene jumps or
  fires.
