# Mounted guns had no gun and no reticle

Evidence levels are those of [the README](../README.md).

Seen in play on main 81ad223c, PmcCon031 at the villa: the mounted heavy
machine gun showed its shields, tripod and cradle but no receiver and barrel,
the one in use and the empty one beside it; the recoilless rifle and the
grenade launcher likewise. None showed a reticle, and the carbine had none
after leaving them. Three separate causes.

## 1. The gun itself

| | What | Level and source |
|---|---|---|
| Original | An emplaced gun's own model is only its mount. The weapon it links has a model of its own: `Mounted Heavy MG (VZ)` bb034506, `Mounted Recoiless Rifle` ce2aefc3, `Mounted Grenade Launcher` 190de84c, all on tripod df3b2fd1 at hardpoint 59db5579, with no offset | Recovered data: the 360 disc's template database (`PhysicalLink`, `ModelName`) |
| Original | A spawned template's links are spawned with it as objects, whoever is at the gun, and placed on the parent's posed bones | Recovered code: 0x82408C30, 0x823E9000, 0x8225D6E8 |
| Original | The ZU-23's and the M101A1's linked weapons name no model: the barrel is in the gun's own | Recovered data |
| Ours, before | Props drew their own model alone. Only vehicles drew linked weapons | `Props::draw`, `Scene::draw` |
| Ours, now | Each shown prop's linked weapons are drawn at their hardpoints, turned with the turret and moved with the body | `Props::linked_weapons` |

Invented: a gun that is wrecked or broken apart shows no weapon, and the
weapon is seen as far off as its mount is. Vehicles have the same first rule
([GAPS.md](../GAPS.md), "Mounted weapons' models").

## 2. The mounted gun's reticle

Each has a look of its own, by its `WeaponUI` (recovered data):

| Weapon | Reticle texture | Crosshair child |
|---|---|---|
| Heavy machine gun | d12e450f (name unknown) | off |
| Recoilless rifle | 567d2c36 (`reticle_tank`) | off |
| Grenade launcher | 33ad52c4 (`reticle_grenade`) | on |

| | What | Level and source |
|---|---|---|
| Original | Taking a mounted gun puts it where the HUD looks up the drawn weapon, so its icon, reticle and rounds are told; letting go takes it out, and the carried weapon is told again | Recovered code: 0x8242E380, 0x8228EAE8, 0x8234F338, 0x8234F458, 0x8242E268 |
| Original | In a seat the reticle's place is where a 500 m ray along that weapon lands, and its spread that weapon's cone times 1.8 | Recovered code: 0x8234E060 |
| Ours, before | Only a vehicle's seat gave the HUD its weapon; at a mounted gun it was still told of the carried one | `HudState::of` |
| Ours, now | As the original, for every emplaced gun with a `WeaponUI` | `HudState::at_gun`, `Combat::manned_aim_point`, `Combat::reticle_spread` |

Port engineering: the ray starts at the muzzle the port fires from and runs
along the look held within the gun's turn, not along the turned barrel. Bullets
and straight rounds leave along that line. A round that falls (`Flight::Lobbed`)
does not: the port arcs it to the point her camera looks at, so that gun's
rounds and its reticle can part where the camera looks past the gun's turn, or
from another height at something near. Whether the grenade launcher's rounds
fall was not looked up. The gun box counts all rounds left, because the port
does not split a mounted gun's clips.

## 3. No reticle in the whole contract

PmcCon031's script turns `Player.SetAimMode` off at its start and on only at
its end. The port hid the reticle for that, with no source.
That the flag leaves the reticle alone in the original is **Inferred**: it rests
on not having found a reader in the HUD, not on having read that there is none.

| | What | Level and source |
|---|---|---|
| Original | `SetAimMode` stores a flag of the player's, on by default | Recovered code: 0x8233FEE0, 0x82437DF8 |
| Original | The only readers found are in the on-foot input, where the flag gates a movement message as the aim button goes down or up. No HUD code was found to read it | Recovered code: 0x82436030, 0x82436308. A search of the listing: a read through another pointer could be missed |
| Original | With no weapon in hand the reticle's type is `None`, and the HUD's script hides it. `Human.DisableWeapons`, which the HQ calls beside `SetAimMode`, leaves none | Recovered code: 0x8234F458, 0x823252E0, 0x8228E250 |
| Ours, now | `SetAimMode` leaves the reticle (Inferred); weapons put away by the scripts hide it | `crosshair_point`, `crates/m2-alpha/src/game.rs` |

## Still open

- The movement message that `SetAimMode` gates (0x83238F90) is not ported, nor
  is its effect known.
- The player's own (PC) template data was not read: the values above are the
  360 disc's.
- What the original does with a mounted gun's weapon when the mount is wrecked.
- Four emplaced guns stand in the static layers of the 360 disc, against some
  600 in the state layers. The port draws static layers apart from `Props` and
  she cannot man those guns; they still show no weapon.
- **The Raven (UP's jeep, templates `EXT ...`) seen with an empty roof mount
  at the UP gate** still has none, and its cause is not found. This change is
  for the wager's mounts alone (cause 1: guns placed as props). Vehicles already
  draw their linked weapons, and that code does not ask for a gunner. The play
  agrees: parked VZ gun trucks that never had gunners all showed their guns, so
  a gunner is not what decides it. What the 360 data says of the Raven: every
  one found placed in a layer links a weapon with a model, at a hardpoint its
  own model has. `EXT (Unarmed)` and
  `EXT (Unarmed) (Driver)` have the same model with an empty link there, so
  they show an empty mount in the original too; no layer or script was found to
  name them. The log's `island vehicle` or `mission vehicle` line for the one
  at the gate would say which template it is.

## Tests

- `props.rs`: `an_emplaced_gun_carries_its_weapons_model`
- `scene.rs`: `an_emplaced_guns_weapon_is_drawn_on_its_mount`
- `gamehud.rs`: `a_mounted_gun_shows_its_own_reticle_and_hers_returns`,
  `the_reticle_gets_the_360s_seven_values`
- `game.rs`: `the_crosshair_follows_the_gun_she_mans_and_her_hands`
- `mission.rs`: `the_aim_mode_leaves_her_reticle_and_empty_hands_take_it`
- `--mounted-gun-check` with the player's own data, for the wager's three guns by
  name: the gun's model is among the draws at its mount, the game's own HUD
  draws its reticle picture, placed on the gun's line, while she mans it, and
  the carbine's once she is off, with `SetAimMode` off throughout. It records
  draws and looks at no picture, and nobody walks up to the gun: she is put at
  it. Its verdict is tested on made-up guns by `the_mounted_gun_check_is_met`
  (`gamehud.rs`); not yet run on the real files.
