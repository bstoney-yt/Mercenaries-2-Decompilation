# Can the untested story targets be destroyed?

Checked 2026-12-29. No bot run had reached or hit these targets: the bunker of
JetCon001, the Maracaibo bridge and the depot of ChiCon002, the plane wreck of
AllCon001, the third and fourth anti-air tanks of AllCon003.

**All of them can be destroyed.** On the way two faults showed in how the port
hurts vehicles. Both are fixed ([below](#two-faults-fixed)).

## Method

A temporary test, not committed because it reads game data, ran the port's own
model parser, collision shapes, part wear and damage code on the 360's records.
There was no window, no mission and no flight to the target. **Neither game was
played**, so how sure a row is rests on code and data, not on a look at it.

- Building shots strike the middle of a triangle of each collision shape.
- The tank was shot at from 8 directions, 2 heights and 2 aim points (32 cases).
- A strike is its template's blast set off at or beside the target. Whether an
  aircraft gets there was not tested.
- "Tank shell" is 100 `RocketLarge` with 200 `Explosion` over 5 m, "RPG" 100
  `Rocket`, "handheld" 50 `Rocket`. The original adds a bonus for a player's
  rounds (0x82296940), which these counts leave out.

## Targets

Fewest hits that destroyed it in the test. "Bomb" is the satellite bomb with its
final strike 2 s on.

| Target | Health, row | Shells or rockets | C4 | Air strikes | How sure |
|---|---|---|---|---|---|
| JetCon001 bunker (0x000f8b48) | 100, `bunker` | **No**: 0 of any | **No** | Bunker buster 1. **No** other tried: bomb, artillery, carpet, fuel air, daisy cutter | High: the row is 1 for `BunkerBuster`, 0 for all else |
| ChiCon002 bridge, 3 segments (0x0008b073, 0x00091fcc, 0x0008ab9b; one template) | 500, `Building` | Shell 13, RPG 30, handheld 59 | 4 | Bomb 1, artillery 4, carpet 2, fuel air 2, bunker buster 1 | High for damage |
| Depot: 7 small warehouses (template 0x80006ef2) | 150, three slices of 50 | Shell 4, RPG 9, handheld 18 | 1 | 1 of any | High for damage |
| Depot: 4 small warehouses (0x80006ef3) | 100, two slices of 50 | Shell 3, RPG 6, handheld 12 | 1 | 1 of any | High for damage |
| Depot: hangar (0x000f8044) | 300, slices of 100 | Shell 8, RPG 18, handheld 35 | 2 | 1 of any | High for damage |
| Depot: crane (0x000f80bb) | 300, `Building` | Shell 8, RPG 18, handheld 36 | 2 | Bomb 1, bunker buster 1, others 2 | High for damage |
| Depot: 2 oil wells (0x0010a85b, 0x0010a85c) | 50, `Building` | Shell 2, RPG 3, handheld 6 | 1 | 1 of any | High for damage |
| AllCon001 plane, 3 parts (0x000afd14 to 0x000afd16) | 100, `Building` | Shell 3, RPG 6, handheld 12 | 1 | 1 of any | High for damage |
| AllCon003 third and fourth AA tank (0x000f9aa3, 0x000f9ab3) | 100, `MediumArmor` | Shell 3, RPG 3, handheld 4 | 1 | Bomb, artillery, fuel air, bunker buster 1; carpet 1, 15 m off 2 | High for damage, **after** the fixes |

- **Bunker.** This is the original's design: its script hands her bunker
  busters and cancels the contract if they are spent and it still stands
  (recovered script). By the table the tactical nuke, with the same key, would
  do it too; it was not run.
- **AA tanks.** All four share one template. Only their places differ, and the
  third stands tilted. No script read makes one unkillable.
- **The one that lived 30 s** in the bot night: the bot's 30 s count only time
  in range (`CANNON_GIVE_UP`), not shots or a clear line. The turret fault below
  fits it, but the log does not say what was hit, so this is **inferred**.

## Two faults, fixed

| Behaviour | Original | Level, source | Port before | Now |
|---|---|---|---|---|
| A round that strikes a turret or gun with a body of its own | Hurts the vehicle: the hit goes to the object the struck body is a part of, and a turret's body is a part of its vehicle's | Recovered code: 0x82296940 (the body's +0x40 and +0x54), 0x82273F90 with 0x82182708 | The hit named no vehicle, so its direct damage was lost; a turret in the way also hid its own hull from a blast | `Physics::cast_ray_vehicle` knows all of a vehicle's bodies |
| What a strike's blast does to vehicles, people and her | The damage table's cell for the blast's own `DamageKey` | Recovered code: 0x82291440 takes the key, 0x82291640 with 0x823987D0 applies it | Every strike was an `Explosion`, every linked frag a `BulletLarge` (buildings already had the right key) | `Combat::blast` and `harm_at` take each template's own key |

On the real AA tank, before and after:

- Tank shells at the turret: 7 to 31, and in some directions no damage in 60.
  Now 3. In 2 of the 32 cases it is 17.
- Bomb or artillery within 15 m: 17 blasts, now 1. Carpet 9 to 33, now 1 or 2.
  Fuel air 9 to 12, now 1.

### What else the turret fix changes

Everything that asks `cast_ray_vehicle` which vehicle a ray met now gets the
vehicle for its turret and gun too, for every vehicle whose turret has a body of
its own. Before, it got "no vehicle". The projectile code covers only the first
row, so each other caller was looked up by itself.

| Port, now | Original | Level |
|---|---|---|
| All rounds, not only her shells: soldiers' and gunners' rounds at a turret hurt the vehicle, hers included, and may go on into its riders | One hit test for every round in flight (0x82298E50 to 0x82296940). A round goes on into the vehicle it hit (0x8228BFA8, 0x8228BD70) | Recovered code |
| A vehicle's own turret no longer shields it from a blast | A blast's ray is clear when it meets nothing or the target's object (0x82292778) | Recovered code |
| A homing lock holds with the line on the turret (hers, soldiers', gunners') | The lock's line skips the target's whole object, so its turret never breaks it (0x822938C0, 0x821642E8, 0x82295638) | Recovered code for that. **Inferred** for her launcher, whose lock by the crosshair's ray is the port's own |
| A soldier's sight of a vehicle is not stopped by that vehicle's turret | A ray that skips an object skips all its bodies (0x821642E8). That the sight line skips its subject is the port's earlier reading of 0x822E8DF8, not confirmed here | **Inferred** |
| The turret of the vehicle she boards does not block its entrance | The two lines compare the object they met with the entrance's vehicle (0x8229ADE8) | Recovered code |
| The grapple may catch a turret of its helicopter | It compares the object met with the target (0x82171CE0) | Recovered code |
| Getting out onto a turret counts as standing on the vehicle, so she is moved to a clear point | The spot is tested with her body, not by a ray that names the vehicle (0x8229A8D8). The ray is the port's own stand-in | **Inferred** |
| The hijack's feet height and `--homing-check` lines see the turret | None: log lines only | Port's own |

**Own rounds.** A ray that skips a vehicle now skips its turret and gun, not
only its hull. The shot's flight (`cast_ray_past`) already did; now the look at
what it hit agrees, or a tank could hurt itself. The original's ray is told an
object to skip (0x822973D0) and passes every body of it (0x821642E8). That this
object is the vehicle, for a gun on one, was not traced: **inferred**.

### What else the strike fix changes

- **Harm to her.** By the `Hero` row an `ExplosionLarge` does 0.5 where an `Explosion` does 0.2, so her
own bombs hurt her 2.5 times as much as before.
- **Stagger.** Area damage staggers her and other people only for an
  `Explosion` or an `ExplosionLarge` (recovered code, the picker 0x824220B0;
  `stagger.rs`). Every strike's first blast used to count as an `Explosion`.
  Now a bunker buster's second stage (`BunkerBuster`) and the fuel air bomb
  (`Airstrike`) hurt but do not stagger. The satellite bomb, the artillery and
  the carpet bomb (`ExplosionLarge`) still do. A linked frag was a
  `BulletLarge`, which never staggers; it now does if its own key is one of the
  two.

A strike's blast whose template has no key read keeps the old one
(**inferred**; the original finds the table's first column). A key the table has
no column for counts 1 on vehicles and people here, where the original takes the
first column (0x823987D0). The strike blasts named in this note all have a
column; the keys of other strikes' frags were not listed.

## Open

- Nothing was played. Reaching the targets, the aircraft's way in and the
  missions' own counting were not tested.
- The 17 shells of two directions were not looked into.
- Which object the original's round skips for a vehicle's gun, and whether the
  sight line skips its subject, were not traced (both marked above).

## Play check

1. AllCon003: shoot the third and fourth AA tank with a tank, one in the hull
   and one in the turret. Bomb another a few metres off.
2. ChiCon002: one bridge segment with a tank, one with C4; one warehouse with a
   strike.
3. AllCon001: each plane part once, with C4 or a rocket.
4. JetCon001: the bunker with the bunker buster the contract gives her. C4 and
   rockets should do nothing to it. Stand near enough to be hurt: she should not
   stagger, but near a satellite bomb she should.
5. In a tank with a turret: fire along and across the hull (it must not hurt
   itself), and be shot in the turret by soldiers (it should take damage).
6. On foot by a tank: aim a homing launcher at its turret (it should lock),
   get in from the side the turret overhangs, and get out onto open ground.
