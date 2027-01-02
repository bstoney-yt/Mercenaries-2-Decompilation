# A grenade's two blasts, each by its own kind

Class: Behavioral discrepancy. Priority: P2. A grenade staggered her
wherever it reached her, hurt her too little, and staggered her behind full
cover. Levels as in [the index](../README.md).

## Original

| What | Source |
|---|---|
| The hand grenade's explosion 0x8000A5F0 is an `Explosion`: 5 m, damage 160, at least 50, 0.20 of it hers. It links its fragments' 0x8000A5F1, a `Bullet`: 12 m, 200, at least 40, 0.25 hers | Recovered data, 360 disc |
| The two go off separately, each a blast of its own | **Inferred**: a car wreck's two together match the losses measured in Xenia (`a_wrecks_two_blasts_through_the_game_hurt_her_as_xenia_measured`, `combat.rs`) |
| A blast finds whoever's box meets the box of plus or minus its radius, so its corners reach past the radius; there it does its least | Recovered code: 0x82291B88, 0x82153988, 0x82291640 |
| Two rays at a person, half the damage for each clear one. With none clear no hit is sent: no damage and no stagger | Recovered code: 0x82292778 |
| The distance, and the way the hit comes, are those of the average of the clear rays, each from its start to the point aimed at | Recovered code: 0x82292778, 0x82291640 (a person's case) |
| Area damage staggers a living player only as `Explosion` or `ExplosionLarge`, whatever the damage or distance | Recovered code: 0x824203F0, 0x824220B0 |

Measured on the 360 version, the player on foot at 100 health, each distance
once, bearings not recorded: 19.2 m nothing; 16.2 and 10.7 m 10 lost; 9.1 m
12; 9.0 m 13, none of them with a reaction; 8.7 m 24 and a stagger.

## Ours

- **Before:** the two joined into one `Explosion`, 200 over 12 m at 0.20.
  Cover saved her the damage, not the stagger. The distance went to a metre
  over her feet.
- **Now:** `Blast` keeps the two beside the joined one (`Blast::parts`,
  `crates/m2-engine/src/weapons.rs`). She takes each for itself
  (`Combat::blasts_on_her`, `crates/m2-alpha/src/combat.rs`). Her hit goes by
  the average clear ray, and there is none without one
  (`blast_cover::reached`), for air strikes and wrecks too.
- This is so for every round whose explosion has an `Explosive` of its own
  and links one more, rockets among them: 31 of the 360's 90 explosion
  templates link one (recovered data).

| Distance | Original lost | Before | Now |
|---|---|---|---|
| 16.2 m, diagonal | 10 | 8.0, stagger | 10.0 |
| 10.7 m | 10 | 8.0, stagger | 10.0 |
| 9.1 m | 12 | 9.5, stagger | 11.9 |
| 9.0 m | 13 | 9.8, stagger | 12.3 |
| 8.7 m | 24, stagger | 10.8, stagger | 13.5, **no stagger** |
| 3 m | not measured | 29.5, stagger | 49, stagger |

Ours are computed, not played, with the 360's values.

## Still different

- **The stagger at 8.7 m.** 24 lost and a stagger need both blasts, but by
  the rule as read the 5 m one ends about 5.4 m off along a world axis and
  7.6 m on a diagonal. Why it reached 8.7 m is **Unknown**. So ours misses
  staggers from there out to wherever the original stops. Its box is not
  widened: any margin would be Invented. To settle it, record the grenade's
  and the player's x and z.
- **Soldiers, passers-by, vehicles and explosives** still take the joined
  blast. Soldiers also still stagger from a blast that cover stops whole
  (`Npc::hurt_by_blast`).
- **A blast that casts no rays** (`Detail` 2) is still measured to a metre
  over her feet: **Invented**, the original's point was not read.
- Both blasts hurt her before either staggers her, so one that kills leaves
  no stagger. The original's order within the step was not read.
- The PC data's numbers were not compared with the 360's.

## Checks

- `combat.rs`: `a_grenades_fragments_hurt_her_past_its_own_blast_and_never_stagger`,
  `a_grenades_fragments_find_her_in_the_corner_of_their_box`,
  `a_wall_across_every_ray_keeps_her_from_the_stagger_too`,
  `known_gap_a_grenades_own_blast_misses_her_at_8_7_m` (these four fail with
  the code before), `the_clamp_holds_both_of_a_grenades_blasts`,
  `others_take_a_grenades_joined_blast_as_before`.
- `soldiers_shots_wear_her_down` had our old point, a metre up, as its
  distance; it has the average ray now.
- `weapons.rs`: `a_linked_blast_is_kept_apart_from_its_own`.
  `blast_cover.rs`: `a_hit_goes_by_the_average_of_the_clear_rays`.
- `--grenade-check` with the player's own data: 10 m off a small loss and no
  stagger, 3 m off a large loss and a stagger, behind a wall neither.
- **Play check:** the same three by hand, with a thrown grenade.
