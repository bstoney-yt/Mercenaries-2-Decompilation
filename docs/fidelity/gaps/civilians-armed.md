# Civilians and executives held an AK47

Seen 2026-12-24 (city play test): ordinary civilians stood holding an AK
style rifle. Found from the log and the code against the mapped notes
([kit.md](../kit.md), "Who carries what";
[weapon-mounts-and-inventory.md](../weapon-mounts-and-inventory.md);
[ai-world-state.md](../ai-world-state.md)). Changed 2026-12-25; not yet
played.

Class: Functional bug. Priority: P1.

## Original

- **Data:** a person's weapons are the `EquipmentLink`s of their template.
  The log of that play test, which prints what the port read from the
  install, shows none for the civilians, the mechanic, two `OC Executive`
  templates and `OC Boss (phone)`, and a gun for the soldiers. The
  `VZ Deathsquad (Mook) w/ RPG` carries an
  RPG and grenades but no gun (the log's `drop:` line for him).
- **Traced** (mapped earlier, not read again for this change): a person's
  weapons are a list (store 0x83656B58). `RuntimeInventory_Create`
  0x823F9FE8 attaches each when the person is made. `Weapon_Equip`
  0x8228DCF8 puts one in the hand and `Weapon_Stow` 0x8228DBC0 hangs it on
  a stow mount. With nothing held, the animation query 0x828011C0 gives
  the unarmed class.
- **Traced** (same): an AI's choice of weapon (0x822EF4C0) goes over the
  weapons collected from that list (`Mind_CollectWeapons` 0x822EE488).
- **Inferred:** so with an empty list nothing is drawn and nothing fires.
  No default weapon is recorded in the notes.

## Where the port differed

| Port before | Now |
|---|---|
| `Arsenal::npc_gun` gave the AK47 to anyone without a gun, or whose gun's model was not loaded; the scene drew it for everyone who fights or has a faction | `Arsenal::in_persons_hand`: the template's own gun, else its launcher, else nothing |
| Whoever a spawner's list sent out took the faction of the list's **first** entry. A civilian from a list starting with a soldier counted as that army's, so was drawn armed | The faction of the template picked |
| Someone with no gun fired the "Assault Rifle": 9 a round, 450 a minute | Their gun is worth 0 and is never taken up |
| Someone with no gun who fights, or goes for a foe, held the rifle poses | Their own gaits, hands empty. They don't crouch, lie down or take cover in a fight: those clips are the rifle's |
| Someone with no gun threw grenades: `AiProfile::grenades` is true where no `Ai` record was read, and one sent by a list has the spawner's record, not their own | With no gun or launcher, no grenades |
| A soldier in the catalogue's model, sent by a list or the scripts, relied on the AK47 | He has his own template's gun, or its launcher if it hands no gun |

That a faction from the first entry is what armed the civilians in the play
test is Inferred: the log does not print the lists' order or the faction.
Without a faction the port drew them no gun.

## Invented, kept

- `STAND_IN` in `npc.rs`: the "Assault Rifle"'s `WeaponHint`, now only for
  the distances an unarmed person (or one whose gun has no hint) keeps in
  a fight. It is never drawn and fires nothing. What the 360 has an
  unarmed person do against a target is not traced; the port has them stay
  upright, come on when they lose sight of her, and strike within reach.
- `HER_ON_FOOT` uses the same hint to rate her as a target.

## Still different

- A soldier with both a gun and a launcher is always drawn with the gun,
  though his rockets leave the launcher's muzzle.
- Someone sent by a list, with a gun and a launcher, gets only the gun.
- Story characters who don't fight are drawn with no weapon, even where
  the data hands them one (`Carmona`: a rifle). The scripts' own standing
  people (the HQ's) have none either.
- No weapon is drawn slung or holstered on a person.
- A soldier with only a launcher is posed by the unarmed rows.
- An empty-handed person's blow plays the same clip as a soldier's, a
  one-handed overhead smash picked for the rifle's butt.
- A template handed grenades and nothing else would throw none. Whether the
  data has one is not checked.

## Verification

Tests in `npc.rs`, synthetic data only:
`a_civilian_from_a_list_with_soldiers_is_empty_handed`,
`a_soldier_from_a_list_with_civilians_holds_his_own_gun`,
`only_the_weapon_the_data_hands_them_is_drawn`,
`someone_empty_handed_never_fires`,
`someone_empty_handed_throws_nothing_and_stays_standing`,
`a_picked_soldier_in_the_catalogues_model_keeps_his_weapon`.

Play check: walk and drive through the city. Civilians, `OC Executive`s and
the `OC Boss` have empty hands; VZ, UP and guerrilla soldiers hold their own
guns; the RPG mook holds an RPG. The log's `people:` lines end in `none:
empty-handed`, `none, launcher ...` or the gun. A soldier with empty hands
whose line names a gun means that gun's model did not load.
