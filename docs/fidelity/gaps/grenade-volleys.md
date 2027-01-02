# Several soldiers threw a grenade in one frame

Class: Behavioral discrepancy. Priority: P2. Found from the playtest bot's
night of 2026-12-28, where four soldiers threw at her in one frame in
ChiCon003 and the four blasts together took the last of her health.

## Original

All recovered code, read in the 360 program:

| Claim | Source |
|---|---|
| One pause for all soldiers, a single global | 0x83134260; its only readers and writers are the functions below |
| The grenade gate passes only while it is 0 or less | 0x822C6B78 |
| Whoever starts a throw sets it to 7 s times a random 0 to 1, whoever ends one to 5 s plus 10 s times a random 0 to 1 | 0x822C7208, 0x822C7348 |
| A soldier's queued state is entered in the same tick that queued it, so the pause is set before the next soldier's turn | 0x822C8530 |
| It is counted down once a frame, before the soldiers' turns | 0x822F7E28 |

So two soldiers cannot start a throw in one frame, unless the random draw is
exactly 0. Two throws can still follow each other closely when it is small.

## Ours

- **Before:** each soldier had a copy of the pause, and a new one was handed
  round only after everybody's turn. All whose own wait was out when the pause
  ended threw together. One who had just come in began with no pause at all,
  and a copy was counted down only while its soldier fought.
- **Now:** `People::grenade_pause` (`crates/m2-alpha/src/npc.rs`), one value,
  counted down once a frame, read and set in each soldier's turn.

Damage, throw speed, aim and each soldier's own wait are unchanged.

## Still different

- **Soldiers' bullets do not weaken with distance.** The original takes
  `DamageDropoff` a metre off every round past `DamageDropoffStart`, down to
  `DamageMinimum` (recovered code: `Projectile_HitTest` 0x82296940, see
  [weapons.md](../weapons.md)). Hers and vehicle guns' do so in the port; a
  soldier's hand gun does its flat `Damage` (`Combat::npc_round`; `HandGun`
  does not carry the drop). She is hurt too much from afar. Not fixed here.
  How much that is for each gun was not read.
- **A hand grenade's two blasts are one in the port, for everyone but her.**
  She has taken each for itself since
  [grenade-two-blasts.md](grenade-two-blasts.md); soldiers, passers-by and
  vehicles still take the two joined (`Blast::joined`,
  `crates/m2-engine/src/weapons.rs`).

## Checks

- `a_squad_throws_its_grenades_one_at_a_time` (`npc.rs`): four soldiers
  through the game's own `People::update`.
- Not compared with a run of the original, and not played.
- Play check: let four or more soldiers fight her from 10 to 40 m for a few
  minutes. Grenades come one after another, never several from different
  soldiers at the same instant.
