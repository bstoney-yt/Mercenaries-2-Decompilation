# A reload does not show the magazine

Class: Behavioral discrepancy. Priority: P2. Found in the playtest of the
alpha, item 77: she goes through the motion of a reload, but the magazine
never leaves the gun, is never in her hand and never falls.

## Original

Code read in the 360 program; data read from the 360 disc's template database,
gun models and animation clips.

| Claim | Level | Source |
|---|---|---|
| Her clip's events move the magazine: the weapon handler hands them to one function | Recovered (code) | `WeaponUser_OnMessage` 0x82280930 → `Weapon_OnAnimEvent` 0x8227E8E0 |
| `weaponcreatemag` puts the gun's magazine, an object of its own (+0x4C), on her left hand's attach point (0xFA761573); `weapondestroymag` puts it back on the gun, unseen | Recovered (code) | 0x8227E8E0 |
| `weaponejectmag`, `weaponhidemag`, `weaponshowmag` post to the `magazineA` part of the gun's model; an eject does nothing while the magazine is out already (+0x32 bit 4) | Recovered (code) | 0x8227E8E0, queue 0x83232DB0 |
| That object is the one the gun links under the key `Magazine`; a gun with neither it nor a magazine hidden on firing (+0x57 is -1) ignores all five events | Recovered (code) | `WeaponProjectileBase_Activate` 0x823F8D90 |
| Leaving the reload early takes back the one in her hand, and shows the gun's only if its clip holds exactly its size | Recovered (code) | `WeaponUser_OnState` 0x82280FF8 |
| The assault rifles, carbines, light machine guns and one single-shot rifle link `Magazine (Assault Rifle)`; the RPGs a rocket; pistols, shotguns, the SMG, the other sniper rifles and the grenade launcher none | Recovered (data) | `PhysicalLink` records |
| Thrown out, the part makes an object of `WeaponMagDebrisTemplate` that shows one node of the gun's model, and then shows nothing itself; 22 gun models have the same machine | Recovered (data and code) | the models' part states, `CreateObject` 0x82230030 |
| It is removed after 8 s | Recovered (data and code) | its `TriggerOnTimer` and `TimerResponse`, 0x8227ED30 |
| A debris piece under 0.25 m gets no body. It falls at 9 m/s², does not turn, meets nothing and goes through the ground | Recovered (code) | 0x823FD540, 0x8218B8D0 |
| The falling magazines are under that: 0.09 to 0.23 m | Inferred | their nodes' boxes in the models. The engine measures the object's bounds as it runs (0x82154E40), which was not done here |
| A piece starts at its parent's speed | Recovered (code) | 0x8220A9A8. What the held gun's body moves at was not read |

When, in seconds into the clip (recovered data, the clips' own events):

| Clip | Out | In her hand | Off her hand | In the gun |
|---|---|---|---|---|
| Rifle, standing (49288f7f) | 0.00 | 0.23 | 0.50 | 0.51 |
| Rifle, running (1ea9604d) | 0.00 | 0.23 | 0.63 | 0.63 |
| Rocket launcher (02af2a4e) | never | about 0.2 to 0.36 over that class's clips | 1.10 | 1.10 |

Thirteen clips throw a magazine out; eighteen put one in the hand. The
pistols' have none of these events.

## Ours

- **Before:** `weaponshowmag` only ended the reload. The gun kept its
  magazine throughout.
- **Now:** the clip's events move it at their own times
  (`crates/m2-alpha/src/magazine.rs`), for the guns whose data links one
  (`crates/m2-engine/src/magazine.rs`). The scene draws the gun without it,
  the new one on her left hand's attach point, and the falling part of the
  gun's model where that has got to. That holds for guns loaded by their
  model's hash and for the heroes' own (carbine, AK-47, bullpup), which are
  loaded by name.
- **Inferred:** the falling one starts at her own velocity.
- **The port's own (invented):** after a reload broken off, a full clip is
  looked for at every step, where the original looks once, as the reload is
  left. The port's change of clip runs on its own timer and can still fill the
  gun a moment later; a full gun cannot be reloaded, so it would stay without
  its magazine.
- **A blast's stagger** ([blast-stagger-unseen.md](blast-stagger-unseen.md))
  cuts a reload short, so it counts as one broken off: the new magazine is
  gone from her hand, and the gun has none until its clip is full. That is
  the original's rule for leaving a reload (0x82280FF8). That a blast leads
  out of the reload is from the human state table. It was not watched there.

A pistol, a shotgun or the SMG still shows nothing: the original's data gives
them nothing to show.

## Still different

- Soldiers do not reload in the port, and her partner in co-op shows no
  magazine.
- "Out" is kept for each gun template, not for each gun. A gun dropped with
  its magazine out lies there with it.
- A gun slung with its magazine out shows it again only once it is taken up
  with a full clip.
- An RPG just fired still shows a rocket in it, also while she loads the next.
  The scene's test for it reads the clip's size, not the rounds in it, and did
  so before this change. The original hides the round of a gun flagged so as it
  fires (+0x50 bit 0x2000, read at 0x82283A10); which guns are was not read.
  Not changed here.
- A jump in the middle of a reload. The original's two `Upright` reloads lead
  to the jump (recovered data,
  [no-shooting-in-a-jump.md](no-shooting-in-a-jump.md)), so there it should
  break the reload off, with the magazine as the rule above leaves it:
  inferred, not traced further or watched. In the port the reload goes on in
  the air, and its magazine with it, as the reload did before this change.
- What sound a falling magazine makes was not looked for further: it meets
  nothing.

## Checks

- `a_reloads_events_move_the_magazine_of_the_gun_she_holds` (`combat.rs`):
  the events through the fight's own step, for a gun with a magazine and one
  without, and a reload broken off with a part and with a full clip.
- `a_blasts_stagger_breaks_a_reload_off_with_the_magazine_out`
  (`combat.rs`): the same step, with a blast in the middle of a reload.
- `a_reloads_magazine_is_drawn_out_of_the_gun_in_her_hand_and_falling`
  (`scene.rs`): what the scene draws, and where, for a gun loaded by hash and
  for each hero's rifle loaded by name.
- `magazine.rs` in both crates: the order of the events, a reload broken off,
  the fall and its 8 s, the link's name and the part that falls.
- `--magazine-check`: in the game with its data, standing and moving, each
  change against the clip's own event times, read from what is drawn of the
  gun's model. It covers only the hero's rifle.
- Not compared with a run of the original.
- Play check: reload a rifle, a light machine gun, an RPG and a pistol,
  standing and walking. The rifle's and the machine gun's magazine drops at
  once, a new one is in her left hand from about a quarter of a second and
  goes into the gun at about half a second. The RPG shows a rocket in her hand
  and drops nothing. The pistol shows nothing.
