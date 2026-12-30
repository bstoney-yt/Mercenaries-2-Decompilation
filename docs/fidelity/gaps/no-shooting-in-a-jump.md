# No shooting in a jump, a fall or a landing

Behavioral discrepancy, reported from play on 2026-12-29 (finding 80): in the
port the hero fires in a jump, and the shots leave a rifle that does not point
where they go. The original does not let the player fire there.

## The original

**The flag (recovered code).** Each action of the human state table keeps
whether its third word is `TRUE` at +0x1E of its record (the loader,
0x82423128). The on-foot input 0x824333E0 reads it every frame (0x824335A8)
and keeps it for the frame. It decides four things:

| What | Where | With the flag off |
|---|---|---|
| A gun that is firing | 0x824336BC, stop at 0x824336D0 (`Weapon_StopFire` 0x822832F8) | stopped, every frame |
| The gun's trigger, launchers too, with the gun's raise and the reload of an empty gun it asks for | 0x824350F0 | skipped |
| The thrown weapon's button, press and release: grenades, designators, the C4's detonator | 0x82435940 | skipped |
| What her weapons were doing as she enters such an action | 0x82280FF8, `Weapon_PutAway` 0x82282B48 | cleared |

The detonator in the water has a way of its own (0x824367E0, asked for in the
`Swim` stance only), so it is not held off there.

**The rows (recovered data, the 360's own table).** The third word is `FALSE`
in `Upright` `JumpTakeoffMoving`, `JumpTakeoffStationary`, `Jump`,
`JumpLandMoving`, `JumpLandStationary`, `FallImpactLight`, `FallImpactHeavy`
and `FallImpactDeath`, and in `InAir` `Jump` and `Fall`. It is also `FALSE` in
the three staggers and the bashes. It is `TRUE` in the idles, the firing,
reload, switch and grenade rows, and in `ExitSwim`.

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
(`Trigger::in_action`). That is the one place to change if firing in the air is
ever wanted as an option; there is no such option now.

- **Invented:** she counts as falling once she has been off the ground for
  0.25 s (the ledge's grace, 0x82DE88B0, which the original uses for steering
  only), in place of the unread speed.
- An emplaced gun, a seat and the water are other handlers and are not held.

## Left as it was

- **No landing after a fall without a jump.** The original lands it with
  `JumpLandStationary`; the port plays none under 5 m, so she may fire as she
  touches down there. In the original she waits for that clip too.
- **A grenade already in hand as she leaves the ground.** The original lets go
  of it as the action changes (0x8227E758). The port keeps it until the button
  comes up, in the air too. The flag does not cover that release.
- **Aim, weapon switch, reload and bash** are not in the blocks above. The
  original's own rules for them in the air were not compared here.
- **A stagger that moves her** (`StaggerLong`, driven) does not hold her fire
  in the port; the other staggers do.

## Checks

- Tests: `a_held_trigger_fires_nothing_in_a_jump_or_a_fall_and_again_after`,
  `a_trigger_let_go_in_the_air_fires_nothing_on_landing`,
  `no_grenade_and_no_detonator_in_a_jump`,
  `a_jump_a_fall_and_a_landing_hold_her_fire`.
- In the game: `--jump-fire-check`, rifle and launcher, a jump and a 4 m fall.
- Not compared with a recording of the original: no comparison scene jumps or
  fires.
