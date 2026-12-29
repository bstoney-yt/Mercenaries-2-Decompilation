# OilCon002's truck hunt: what each minimap marker does

Asked after play on 2026-12-28: blue and yellow triangles "going nuts", then
gone. Are the yellow ones on the trucks meant to blink, and are the listening
posts' spots meant to be solid yellow? Compared with the 360's scripts and
code. **The show is the original's.** Two details of it were not, and are
fixed. Not yet played.

Class: Timing discrepancy. Priority: P2 (the second fix reaches every
objective).

Times are from the start of the search, `StartHack` (vz_e11703e1 1225).
Script lines are recovered data, addresses recovered code. "Main" is c02867c6.

| Marker | Original | Main | Source |
|---|---|---|---|
| A post's spot, **while it is to be delivered to** | yellow (255, 200, 0), icon `objective_deliverable`, steady | the same scripts; not looked at in play | vz_e11703e1 330 to 347; vz_517a1910 974 to 1012; vz_72c1306f 883; vz_a8395434 1154 |
| The three posts, **during the search**, 0 to 40 s | cyan (0, 255, 255), icon `HUD_objective_unknown`, on the rim when far, all three pulsing together from half size 2 to 10 at 25 a second | the same, but a round took 0.8 s for 0.67 to 0.73 s, and it shrank to 0.5 for 1.3 to 1.8 | vz_e11703e1 1207 to 1214; vz_7f4bf50e 310, 311; 0x82321168, 0x82386840 |
| **All four trucks at once**, 12 to 22 s | orange-yellow (255, 200, 0), the same icon, half size 8, on the rim when far, fading between 0.1 and 0.5 at 4 a second: about 4 rounds a second | the same, but about 3 rounds a second and only two brightnesses | vz_e11703e1 1234, 1256, 1264, 1303 to 1309; 0x823213F0, 0x823869F0 |
| **One truck at random**, 22 to 40 s | a new pick each second (the same one can come again), up for 0.9 s, half size 9, fading between 0.2 and 0.8 at 3 a second: 2.5 rounds a second | the same, but 2 rounds a second | vz_e11703e1 1267 to 1271, 1335 to 1367 |
| **The hostage's truck**, from 40 s | the posts' and the trucks' blips go; one yellow (255, 200, 0) `objective_action`, half size 10.7. Once the "objective added" message calls back it pulses for 5 s, from 2 to 12 at 20 a second (a round a second), then is steady | steady from the start, **no pulse** | vz_e11703e1 416, 498, 499, 516; vz_5fea921a 175; vz_517a1910 254, 281, 986, 1153 to 1163 |

So several yellow markers do show at once, for 10 s; the trucks' are meant to
blink; and the blue ones are meant to pulse. The posts are solid yellow only
before, while they are still to be placed.

The rounds a second are worked out from the rules at 30 and 60 frames a
second, not measured in the original. That the icon is a triangle with a
question mark is **inferred** from the port's picture of the texture the
script names; the 360's copy of it was not looked at.

## What differed

1. **The blips' animations moved with the scripts, ten times a second.**
   The original steps them every frame (recovered code): the frame's update
   0x8221E340 runs the GUI's 0x8236E248, that every widget's 0x82380868, and
   the minimap's 0x82387F30 each blip's animators 0x82387130. Now
   `MissionLink::tick` (`m2-alpha` `mission.rs`) steps them each time it runs,
   60 times a second.
2. **An animation asked for on a blip the HUD's interface put up was
   dropped.** The natives find a blip by its name, whoever put it up
   (0x82388B58). Now `minimap_calls.rs` does. A blip put up again under its
   name keeps its animation (0x82388580); the interface's now do too
   (`hud.rs`).

The second reaches every objective: its blip pulses for 5 s as its message
shows. It also reaches a job's blips as it is tracked (2 s, vz_517a1910
1167 to 1173), a target shown later (753), an HQ's after a briefing
(vz_3787604b 977) and a parked vehicle's (vz_fabc4a02 205, 1.5 s). All are
the same scripts' calls; only OilCon002's were followed through.

## Not settled

- **Which clock.** 0x82380868 gives a widget the game's or the real frame
  time by a flag of the widget; the minimap's flag was not traced. The two
  differ only while the game is paused or slowed.
- **The sonar** on the interface's blips (vz_b2cec5f5 1178) still does nothing,
  nor does `Minimap:DeleteObjective` on them:
  [oilcon002-armoured-trucks.md](oilcon002-armoured-trucks.md#left-as-it-is).
- **When the pulse starts.** Read from the scripts; no run of the port with
  the game's scripts was made since the change.

## Compared with a running original

The service's scene `trucks-oilcon002`, on main 9270f329 (2026-12-28): three
posts marked in both, for 40.3 s in the original and 39.9 s in ours, and one
truck marked after. It does not measure colours, sizes, the blinking or the
pulse.

## Play check

In OilCon002, place the three posts. While one is still to be placed, its spot
is a steady yellow marker. Then watch the minimap: three cyan question marks
pulse; after 12 s four yellow ones fade quickly for 10 s; then one jumps from
truck to truck; after 40 s one yellow exclamation mark stays, and it should
pulse for 5 s when the hijack objective's message shows, then stand still. In
any other contract a new objective's marker should do the same.

## Tests

- `a_blips_fade_moves_each_frame_between_the_scripts_steps` (`m2-alpha`
  `mission.rs`)
- `an_objectives_blip_pulses_for_its_time`,
  `the_widget_takes_off_no_blip_of_the_interface` (`m2-game`
  `minimap_calls.rs`)
