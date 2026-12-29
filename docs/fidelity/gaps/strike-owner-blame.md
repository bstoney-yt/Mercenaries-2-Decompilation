# Who a script's strike is blamed on

Added 2026-12-28. In AllCon002 the Allies turned on her for the Chinese
artillery's shells. That contract names China as the owner of every shell
(from samples: the Xbox 360 script `vz_118ab904`).

## The original (Traced)

- `Ordnance_Spawn` (0x82391B88) puts the owner in the launch record; an
  owner in a seat is replaced by the vehicle it controls (0x83657FA8). It
  then marks the owner for **15 s** as class 5 of the `Suspect` component
  (store 0x83658534, `CompTable_Init_Suspect` 0x823CAC80, set by 0x822F1A60).
- The shell keeps its owner (`Projectile_Launch` 0x82298208, store
  0x83656720) and gives it to the explosion it leaves (0x82289F40,
  0x82282DA0). The blast (0x82291640) reads that owner only to filter whom
  a player's blast may hit. The attacker of its hits is the explosion, and
  their type is 1.
- **Who did it** is then picked from the suspects by 0x822F1FB0, through
  `Interest_PickBest` 0x822F2898: the sum of a suspect's class weights (at
  most 1.5), times 0.2 for one with no place in the world or else a score
  by distance, times how hostile it is to the one hurt (enemy 1.1, neutral
  0.6, friend 0.1). The best over 0.001 is it, else nobody.
- For a blast, by default, a rocket or a throw weighs 1, a strike's owner
  0.6 (0x82B7D82C), a charge 0.4 (0x820C7734), driving 0.1 (0x820BB468)
  and bullets nothing. Some damage keys change these.
- A pick is kept for what its victim sets off (0x8364F2E0, written only by
  0x822F5AF0), but not after a blast's hit (type 1), a melee hit (type 3)
  or a hit of two of the damage keys. So a drum set off by a strike's blast
  keeps no culprit: who its own blast is blamed on is picked anew.
- The pick goes to the death events and the killer in the object events
  (0x822889F8, 0x82289F40, 0x822F2F90), collisions (0x822F2AE0) and civilian
  casualties (0x822D9990). An infraction by someone the witness has no
  percept of, as a faction is, records nothing (0x822DEFC0).
- A strike's blast does not take off a vehicle's disguise; the gunshots
  of a player that are perceived do (0x822DF388).

So firing a rifle nearby does not make China's shells hers.

## Ours

`m2-alpha` `strikes.rs` `Strikes::hers`: ordnance whose script names an
owner other than her or the vehicle she is in is not hers. The people,
gunners, vehicles and buildings its blast hurts and the civilian casualties
it makes are not blamed on her, and a contract's target it brings down is
not credited to her. Her own strikes are hers as before.

What a removed prop had still to show is dropped
([effects-on-removed-objects.md](effects-on-removed-objects.md)); the fires of
the rest keep whose strike lit them (the port's own bookkeeping).

## Inferred

- The named owner is always the one picked. China has no place in the
  world as far as the code read shows, so its score is low. On the 360 she
  could be picked instead if she had fired a rocket, thrown something or
  laid a charge in the seconds before the shell hit. We do not blame her
  then.
- **What another's strike leads to** is not hers either: the explosives it
  sets off, the wrecks it leaves, a building of the island it brings down
  on someone, and a thing its push throws into someone. So are the fires
  its blast lights, and those a prop it hurt lights while the prop burns,
  while its parts change or fall, and as it blows up. We tie each to the
  strike. The 360 keeps no such tie; it picks who did each hit anew, and
  China can still be picked while it is a suspect. For things thrown ours
  lasts those 15 s (0x822F1A60); for the rest, as long as it burns or falls.
- **A placed mine** another's strike sets off: the explosion the mine's
  script spawns where it lay, 0.25 or 0.75 s later (from samples: the
  Xbox 360 script `vz_cf210c94`), is not hers either (`mines.rs`). We know
  it by its place, for the same 15 s. The script itself names no owner.
- **Whose a hurt prop is** (`destruct.rs` `struck_by_others`): the last
  hurt has the word, as with the island's explosives. A prop's burning
  ticks, what its falling parts do to its other parts and what falls with it
  (`DestructionLink`) keep it. If she hurts a prop that China's shell set
  alight, what it does from then on is hers. A hit that does no damage
  changes nothing, for props, explosives and vehicles alike.
- The owner is looked at when the shell goes off, against the vehicle she
  is in at that moment. The 360 marks the owner as the shell is made.

## Not ported

- The suspect scoring itself, for strikes and for every other hit.
- A strike with **no** owner stays hers, as before. On the 360 it marks
  nobody (some scripts' shells and the cone's bomblets).
- A fire or an explosion a script starts itself in answer to what a strike
  did is blamed on her, as before, but for the placed mines above: such as
  a bunker buster's stages (the Xbox 360 script `vz_12ebb8d0`), or a
  script's fire on a damaged building. Only the port's own effects carry the strike's cause.
- What an army's own rounds set off, light, bring down or throw is blamed
  as before.
- Soldiers in earshot go on alert at any blast, whoever's it is, as before.
- Her remark on a kill comes of any blast that kills a soldier on foot,
  whoever's it is, as before. A gunner on an emplaced gun is the exception:
  she remarks on him only if the kill is hers, so not when another's strike
  kills him (`wear_rider`; new with this change, invented). What the 360
  does here was not looked up.

**Play check:** in AllCon002, stand with the Allied gunners while the
Chinese shells fall, without shooting any Allied soldier. They should stay
friendly, and no "she provoked" line for the Allies should show in the log.
Then call an artillery strike of your own on Allied soldiers: they should
turn on you.
