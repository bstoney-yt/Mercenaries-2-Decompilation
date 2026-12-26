# Carmona above the villa cage (functional bug, P3)

Refs #1760. Seen in play on 2026-12-24 after a satellite bomb near the cage.
This carries on gap P11 of [GAPS.md](../GAPS.md). A fault in the port that
puts him there is reproduced and corrected. That it is what happened in that
session is **Inferred**: there is no log of it, and the real cage's height
is not known. **Not yet play checked.**

1. **Original**:
   - A blast never knocks a living person down. It throws only a ragdoll
     that already runs: the dead, and those already down (recovered code,
     0x8215C560, 0x82422480, [damage.md](../damage.md)). A `Civ` whose
     casualty meter runs out is knocked down on the next update
     (0x822D9990, 0x822D9C10), so inside the blast's 1 s window.
   - Getting up, a person stands where the ragdoll lies (recovered code,
     0x824279F8).
   - One made or woken is put where they are placed, with no look for the
     ground (recovered code, 0x823FE2A0, 0x82176F38, 0x821831B0), and drops
     from there (0x8217C4A8). So nothing found moves a caged person onto
     the roof.
   - **Unknown**: whether the contract's script moves him or makes him
     invincible, his labels, and the cage's template and size. Those are in
     the game's files.
2. **Ours, before**: everyone placed is first put on the ground, looked for
   from 2 m over their feet (`Npc::update`, `crates/m2-alpha/src/npc.rs`),
   so that one placed into the ground is lifted onto it (Invented). In a
   cage whose roof's top is less than 2 m over his feet, that look meets
   the roof, and he is stood on it. It runs each time he is placed: when he
   comes into play, when the scripts move him, and when he wakes after she
   has been more than 151 m away (1.2 x 120 + 7). The first time the cage
   may not be loaded yet, and then he comes down inside it.
3. **Difference**: he stands on top of the cage.
4. **Likely cause**: that look, on a later placement and not the blast
   itself (Inferred).
5. **Evidence available**: made-up cages only.
   - The blast alone did not do it: 128 runs, a person of twelve bones in
     cages 1.2 to 3 m wide and 2 to 3 m high, thin walls or bars, a
     satellite bomb 1 to 12 m off at an assumed `MaxForce` of 500, living
     and dead, with the skeleton's ragdoll and with one built like the
     asset's. In every run he ended inside.
   - The cage coming loose did not do it either: 24 runs of a solid block of
     its size sent off by the bomb's push. It flew off or stayed, and he
     stood where he was.
   - Waking or being placed under a roof 0.8 to 1.95 m up put him on top
     every time; one 2.1 m up never did.
6. **Correction**: one with a floor by their feet and room to stand between
   it and what is over them is under a roof, and stays on that floor
   (`floor_under_roof`). The half metre taken as "by their feet" and the
   need for room are Invented. Anyone else placed into the ground is lifted
   as before. No blast, throw or knockdown is changed.
7. **Verification**:
   `a_caged_prisoner_stays_in_the_cage_after_a_bomb_beside_it` (before: he
   wakes at 1.98 m, on the 1.9 m cage; after: on its floor) and
   `someone_placed_under_a_roof_stays_under_it`.

   **Play check**: call a satellite bomb next to the villa cage and watch
   where Carmona lands. Then go over 160 m away, come back and look again.
   Keep the `held-watch:`, `people:`, `spawn-roof:` and `spawn-lift:` lines.
   `spawn-roof:` says he was kept under a roof; `spawn-lift:` says someone
   was lifted 0.5 m or more onto what was over them.
8. **Risk and what is left**:
   - A cage too low to stand up in (under his capsule, 1.8 m by default)
     still puts him on top; `spawn-lift:` shows it.
   - Getting up from a knockdown looks from 1 m over the body's lowest
     node, so a roof under about 1.05 m has the same fault (seen at 0.8 and
     1.0 m, not at 1.2). No cage he can stand in is that low, so it is left
     as it was, hers too (`combat.rs`).
   - `Object.SetInvincible` still does nothing for people
     ([hijack-invincibility-and-occupants.md](hijack-invincibility-and-occupants.md)).
