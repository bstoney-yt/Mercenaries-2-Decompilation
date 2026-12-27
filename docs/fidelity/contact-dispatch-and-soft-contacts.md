# Contact dispatch, soft contacts and the car contact listener

This page is a deep read requested by the vehicle work. That work had
left 0x8263B1D8 and 0x82641738 unread as possible sources of contact
impulses, damage or sounds, and as a possible cause of the Fuel and Box
Trailers' short ease-back ([GAPS.md](GAPS.md#p9)).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the
names now given to these functions in the project's Ghidra database
(2026-12-03, tag `contacts-2026-12-03`).

## Summary

- Traced: **the two addresses are only dispatch loops** in the physics
  library. They do nothing on contact themselves:
  - `WorldContactListeners_FireAdded` 0x8263B1D8 calls every listener in
    the world's list (+0x174, count at +0x178), newest first.
  - `EntityContactListeners_FireAdded` 0x82641738 does the same for one
    body's list (+0x1F0, 16-bit count at +0x1F4).

  Each loop passes the contact event to the listener's first virtual
  function, then removes emptied slots (`WorldContactListeners_Compact`,
  `EntityContactListeners_Compact`). Both are timed under the profiler
  tag `TtcpAddCb`.
- Traced: **who calls them.** Each new contact point fires the world's
  listeners, then those of body A and body B
  (`HkContactMgr_FirePointAdded` 0x826207D0,
  `HkContactMgr_FireToiPointAdded` 0x82645CD0 and
  `HkContactMgr_AddContactPoint` 0x82695DC0). If a listener marks the
  point rejected, the contact manager removes it again. None of the
  game's listeners below rejects a point.
- Traced: **the game's listeners** are the only places with game
  behaviour:
  1. The body listener (`ContactListener_OnPair` 0x8216CD48). It is
     added only to bodies that report contacts (kind 0x13 or flag bit 10;
     see [physics-glue.md](physics-glue.md)). When either body of the
     pair reports contacts, it makes the point **soft**:
     `Contact_SetSoftContact` 0x8262F030 stores a contact-point property
     of type 0x17 with the values **0.003** and **10.0** (constants
     0x820D9EE4 and 0x820BAEEC), under profiler tag `TtSetSoftContact`.
     Inferred: the first value is a force scale and the second a
     maximum separating acceleration. The tag says "soft contact", but
     the solver's use of the property is library code and is not read.
  2. The car listener (`CarContact_PointAdded` 0x8219B038, vtable
     0x820C9408). It acts only when the other body is a physics actor
     (property 0x2001) that is not a building (kind 6) or an occluder box
     (kind 7). Terrain has no such property, so **a car's wheels and body
     on the ground never reach this code**.
     - When the other actor is a car (kind 2) whose vtable +0x30 check is
       false, and the
       closing speed is over 1e-4 while this car moves faster than
       sqrt(30.8642) ≈ 5.56 m/s (20 km/h), it posts physics event
       0x39D42118 (as already recorded in
       [vehicle-physics.md](vehicle-physics.md)).
     - Otherwise it adds a contact-point property of type 0x18 with the
       values 1.0 and **2.0** (0x820C77A4), ordered by which body is the
       car (`CarContact_SetFrictionScale`, name kept from the vehicle
       round). Type 0x18 is the **mass changer** (see below): this car's
       side gets 1.0 and the prop's side 2.0.
  3. The tank listener (`TankContact_PointAdded` 0x821A3F00) picks the
     other body and then runs vector code that Ghidra cannot decode.
- Traced: **no impulse, damage or sound** is applied in any of these
  paths. Damage and sounds from hits come from the game's own event
  queues, not from these contact callbacks.

## The trailers' ease-back (GAPS P9)

The contact listeners do not touch a trailer standing on the dock's
ground, so they do not explain the 0.11-0.13 m shortfall. The same read
of the wheel code turned up a better lead:

- Traced: the per-wheel coefficient code 0x8219FB08 blends each new
  coefficient with the previous one using one **process-wide static**
  (0x8387C0F8, guarded by 0x8387C0FC):
  - It is set on the first call after the game starts. It becomes
    **0.9** (0x820D3254) when that first wheel is not braking
    (sim +0x30 ≤ 0), otherwise 0.5.
  - The blend is: new = (1 - s) x target + s x previous.
  - It drops to 0 for good the first time any wheel's along-coefficient
    target falls below the previous one.
- Inferred: until that first fall, every wheel in the game eases its
  slowing from its previous value (starting at 0) by 0.9 per call. That
  is a much weaker slowing for the first steps.
  - **Sequence matters.** If the dock trailers are among the first wheels
    stepped after a load (as in the Xenia capture of a fresh boot),
    their kick frames run with weak, rising slowing, and they would slide
    farther. That is the direction of the port's shortfall. The port
    treats the static as already 0 (`m2-engine/src/tuning.rs`, `Tyres`).
- Open: whether the static was still 0.9 at the trailers' add frame in
  Xenia sub1. Measuring it needs Xenia to read 0x8387C0F8 on those
  frames (or the port to run once with the static armed).

## The contact-point modifier family (2026-12-05)

The setters that share `ContactProps_Find` carry the physics library's
profiler tags. Those tags name the property types (From the 360 code):

| Type | Setter | Tag | Values (+0x20, +0x24) | Game callers |
|---|---|---|---|---|
| 0x17 | `Contact_SetSoftContact` 0x8262F030 | `TtSetSoftContact` | 0.003, 10.0 | body listener |
| 0x18 | `Contact_SetMassChanger` 0x8262EEB0 (also 0x821620F0, and inlined in `CarContact_SetFrictionScale` 0x8219B1F8) | `TtSetMassChang` | factor for body A, factor for body B | fake props (`FakeMass`, `m2-engine` `durability.rs`), the car listener |
| 0x19 | `Contact_SetSurfaceViscosity` 0x8262F400 | `TtSetSurfVisc` | none | none found |
| 0x1B | `Contact_DisableConstraint` 0x8262F530 | `TtDsblConstr` | none | none found |

- Traced: modifiers sit in a linked list ahead of the contact atom. A
  type at or above 0x17 is a modifier, and the walk stops at the first
  type below it (`ContactProps_Find`; `ContactProps_Remove`
  0x8262E600).
- Traced: when a modifier is added to a live constraint, its solver
  needs are ORed into the constraint's flag byte (+0x12)
  (`ContactProp_SolverNeeds` 0x82647C10 and `ContactProps_SolverNeeds`
  0x82647C78). The needs by type are:
  - 0x17 and 0x19 set bit 2.
  - 0x18 and 0x1A add 0x50 bytes to the solver's per-constraint size.
  - 0x1B takes back the size of the contact behind it (0x82647B78).
- Traced: the island step `Island_ConstraintCallbacks` 0x8264BBE8
  (tags `LtIntegrate` and `StConstraintCallbacks`) reads the flag
  byte. Bit 1 runs 0x8262B588 and bit 4 runs the constraint's vtable
  +0x28. No reader of bit 2 (the soft contact's flag) is found outside
  the solver.
- Traced: the car listener's mass changer puts 1.0 (0x820BAEE8) on this
  car's side and 2.0 (0x820C77A4) on the prop's side. Inferred, by the
  same reading as `FakeMass`, where a side's factor scales that body's
  inverse mass: the car feels a physics-actor prop at half its mass.
  Traced (2026-12-11): the listener 0x8219B038 puts it on every contact
  with another object's body unless that body's +0xD8 is 6 or 7
  (inferred: Havok's thin-box and character motions) or its owner
  (property 0x2001) is a car (vtable +0xE0 = 2, the PIT path).
  Ported as a correction after Rapier's solve (`physics.rs`
  `change_masses_at_cars`, `mass_changed`): linear normal impulse
  only, invented; friction and spin stay as Rapier solved them. An
  80 kg crate hit at 6 m/s: 5.43 m/s top without, 5.61 with.
  Goods on a truck's bed were missed by it, and have their own
  (`lighten_goods`):
  [gaps/loaded-truck-handling.md](gaps/loaded-truck-handling.md).
- Still unread: how the solver turns 0.003 and 10.0 into a soft
  response. The solver's constraint build is vector code. I searched
  0x82600000-0x82700000 for compares with 0x17: the 22 hits are either
  the list walkers above or unrelated state machines.

## Soft contacts: how far the solver read got (2026-12-09)

- **The property.** `Contact_SetSoftContact` (0x8262F030) adds a
  0x30-byte contact-point property: type 0x17 at +0, size 0x30 at +8,
  the first value (0.003) at +0x20 and the second (10.0) at +0x24. It
  reuses one already there. A point's property list ends at the first
  entry whose type is under 0x17 (`ContactProps_Find`, 0x8262E710).
- **Its consumers.** Two methods of one class (vtable slots at
  0x82051660 and 0x82051664; no direct callers) walk a contact's
  property list and dispatch by type:
  - 0x8262B268: 0x17 to 0x82647AA8, 0x18 to 0x82647900, 0x1A to
    0x82647AE8.
  - 0x8262B330, which also passes a float (f1, inferred the step's
    time): 0x17 to 0x826479A8, 0x18 to 0x826479A0, 0x1A to 0x82647B30.
  - The 0x1A handlers add or subtract a vector kept at the property's
    +0x20.
- **The soft rule itself** is in 0x82647AA8 and 0x826479A8. Both are
  VMX128 vector code that Ghidra leaves undecoded, so the listing has
  gaps between the instructions it does show.
  - What is readable of 0x826479A8: it loads only the first value
    (+0x20, 0.003), splats it, and runs four `vsubfp` / `vmaddfp` steps
    over rows 0x10 apart, against a constant table at 0x82E65350.
  - The second value (10.0, +0x24) is not read there. It is presumably
    read in 0x82647AA8, whose readable part is only the loads of that
    same table.
  - So the rule is not established. Reading on needs the VMX128 words
    of 0x82647AA8 and 0x826479A8 decoded by hand.
- Nothing ported. The port keeps Rapier's hard contacts.

### Hand-decoded (2026-12-09)

The gaps are VMX128 load and store forms (`lvx128` `0x1xxxx0C3`,
`stvx128` `0x1xxxx1C3`, `vmulfp128` `0x14xxxx90`) and AltiVec `lvlx`
(`0x7Cxxxx0E`, extended op 519). Read word by word, they give:

- **0x82647AA8 (first pass, before the solve).** It copies four
  16-byte rows into the static table at 0x82E65350: `[r6]`, `[r6+0x10]`,
  `[r8]` and `[r8+0x10]`.
- **0x826479A8 (second pass, after it).** The walker hands over the same
  two pointers, now in r7 and r9. With `k` the property's first value
  (0.003, splatted by `lvlx` and `vspltw`) and `1` the vector at
  0x8200B640 (1, 1, 1, 1), each of the four rows becomes
  `k x row + (1 - k) x saved row`. That is `saved + k (row - saved)`.
- **So the rule:** a soft contact keeps only 0.3% of the change the
  solver made to those rows. The rest of what it did is undone.
  - **Inferred:** the rows are the two bodies' linear and angular
    velocities (two 16-byte vectors at each body's pointer). Property
    0x1A's handlers add or subtract a vector to the first of them, as a
    surface velocity would.
  - The second value (10.0, +0x24) is read by neither pass. Where it is
    used, if anywhere, is not found.
- **Who it applies to.** Contacts where either body reports contacts:
  kind 0x13, or flag bit 10 anywhere up its tree
  ([physics-glue.md](physics-glue.md)). Which game objects those are
  (what kind 0x13 is) is not mapped to the port's bodies.
- **Not ported**, for two reasons:
  - The bodies it applies to are not identified.
  - Rapier has no step between solving a contact and committing the
    bodies' velocities where this blend could go. It would need a
    per-pair post-solve correction.

## Which bodies are soft, and a person's proxy (2026-12-09)

- **Which bodies.** `Body_ReportsContacts` (0x8216D108) and 0x8216D1F8
  test the low 5 bits of the body's collision filter info (+0x2C):
  **layer 19**. Through the bit-10 shape kinds, they also test each
  child shape's own filter info for layer 19. Layer 19 is where a
  building's or prop's leaves go (`collision_layers` `BUILDING` /
  `PROP`, seventh layer, taken by shapes with flag bit 3). The
  world's filter has it meet layers 0, 8, 9, 11 (vehicles), 21 (a
  person's proxy) and 22. Vehicles in leaves are ported (#1155).
- **Who installs the soft contact.** Only 0x8216D2D0 does. It runs as a
  rigid body is set up, and for a body that reports contacts it adds
  the entity contact listener 0x8216CD48 (vtable 0x820C7D44), which
  makes each contact point soft (0x8262F030). The listener is called
  from the contact manager's point-added events (0x82641738,
  0x8263B1D8), so only contact points between bodies the solver
  works on are soft.
- **A person's proxy has none.** The proxy is a phantom: its moves are
  shape casts with its own surface solve, and it makes no contact
  constraint for the soft property to be attached to. Neither caller
  of the layer-19 test (0x8216CD48, 0x82176830) is on the proxy's
  path. So on the 360 the proxy's casts meet leaves as they meet any
  surface the filter lets through, and the alpha's person stopping
  at a hedge as at a wall stays. Inferred: that the proxy's surface
  solve reads no per-layer softness (no other reader of layer 19 was
  found).
- **Leaves' impacts (0x82176830, which records entries of 0x30 in its
  own list at +0x10/+0x14 through 0x826191F0).** 2026-12-11: its
  vtable (0x820C8040; 0x82176830 at +0x28) also holds 0x82175CF8,
  whose callee 0x8217E9D8 runs the character proxy's step (tags
  `StUpdateManifold`, `StSlexMove`). Inferred: 0x82176830 is the
  proxy's contact-added callback, not a world listener, which would
  undo "neither caller is on the proxy's path" above. Its last step
  (0x826191F0) takes any contact whose other object is of type 1 (with
  +0x224 set) or has property 0x2005 (a layer-22 box), not only leaves.
  **Its reader (2026-12-12):** the list is the proxy's own point
  collector. The proxy step 0x8217E9D8 empties two collectors (its
  owner's +0x3E8 and +0x3EC: count +0x14 to 0, early-out +4 to 1.0),
  fills them with the step's world query 0x8217E3B0 (from the owner's
  +0x90), then, when the first holds points, sorts them (0x826192D8,
  a quicksort 0x82619320 over the 0x30-byte entries) and adds them to
  the proxy's manifold (0x8268DFA8), before its manifold update (vtable
  +0xC, `StUpdateManifold`). 0x826191F0 is that collector's grow-and-
  append (the array at +0x10, count +0x14, capacity +0x18); its other
  reference is a vtable slot (0x820C7F9C), no second reader. So the
  list is the surfaces the proxy stands and slides on, and 0x82176830
  is the filter on what joins it: nothing on a trigger (no property
  0x2001), nothing on a body flagged +0x131, and, for a movable body
  whose mass test (0x82178FB0) passes, at most 33 pushes a step
  (+0x1A4 over 0x20) handed to the character (0x82179060, 0x8217DD68,
  0x82178AD8) instead of joining the list. The alpha's character
  controller collects its own contacts the same way (every surface the
  filter lets through stops it), so nothing is left to read back.
  Not ported: the 33-a-step cap on pushed bodies (the alpha's person
  pushes no bodies through its proxy). Earlier reading: For a contact whose other body is on layer 19, it adds
  the contact's vector to a running sum (+0x1D4). It records an
  impact event only when the speed into the contact is over 3 m/s
  (0x820C7A20), with the excess over 3 as its strength. Not ported:
  what reads the events is not traced.

## Port checklist

1. Nothing to port for the two dispatch loops.
2. Bodies that report contacts: make their contact points soft (0.003,
   10.0). The rule is decoded (above), and the bodies are leaves (layer
   19). Ported for vehicles (#1155). A person's proxy has none
   (above). Layer 22 (2026-12-11): its one maker found is 0x82154D60,
   called by 0x82404728 with 0x16: a box round an object's place
   (its size from a tunable), tagged with property 0x2005 and listed
   at 0x83656B0C. Inferred: a phantom, which makes no contact
   constraint, so no soft contact; nothing to port. Layer 0 is a
   shape with flag bit 4 on any body (0x8216C308). From samples
   (`bodylayers` over all 6,126 templates' models): no shape has flag
   bit 4 (the flags found are 0, 3, 5, 7, 8, 0x23, 0x25, 0x27, 0x28 and
   0x60), so no template body is on layer 0 and there is nothing to
   port for it. Terrain and other world statics were not counted. The 2026-12-05 pass named the property family.
2a. Car against a loose body: mass changer 1.0 (car) / 2.0 (body),
   inferred as the body felt at half its mass. Ported (above), as a
   linear correction after the solve.
3. Trailer ease-back: the armed static is ported (`physics.rs`
   `ease_axles`: 0.9, 0.5 if the first wheel brakes, 0 for good after the
   first falling coefficient). Still to do: run the parked-settle check
   (`--parked-settle-check`, `--spawn 1265,392`) and compare with Xenia
   sub1.

## Measurement

Coverage: 7 functions newly cited (10 named; 0x8263B1D8, 0x82641738 and
0x826207D0 were already cited): 11,037 to 11,044 of 38,832 functions
(28.44%). No port behaviour was changed.

2026-12-05: 7 more functions newly named (0x8262EEB0, 0x8262F400,
0x8262F530, 0x8262E600, 0x82647C10, 0x82647C78, 0x8264BBE8); no port
behaviour was changed.

## Every function (address and name)

0x8216D2D0 `Body_AddSoftContactListener`, 0x82176830 `CollisionEvents_OnPointAdded` (inferred), 0x826191F0 `CollisionEvents_Push`, 0x8262E710 `ContactProps_Find`, 0x8262E778 `ContactProps_Add`, 0x8262F030 `Contact_SetSoftContact`, 0x826207D0 `HkContactMgr_FirePointAdded`, 0x8263A818 `WorldContactListeners_Compact`, 0x8263B1D8 `WorldContactListeners_FireAdded`, 0x82641180 `EntityContactListeners_Compact`, 0x82641738 `EntityContactListeners_FireAdded`, 0x82645CD0 `HkContactMgr_FireToiPointAdded`, 0x82695DC0 `HkContactMgr_AddContactPoint`. The 2026-12-05 pass named the property family.
