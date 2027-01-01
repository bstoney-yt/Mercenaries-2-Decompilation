# The playtest bot's wait clocks

The bot hops ahead when it makes no headway. In the run of all contracts of
2026-12-28 (build `bf71552c`, one run per contract) 86 of its 222 waits,
1612 s in 19 contracts, came from the clocks that decide this, and often it
was not stuck at all. All of this is the bot's: nothing here is behaviour of
the original game, and every time and distance is invented.

Two clocks run on foot (`crates/m2-alpha/src/autoplay.rs`):

- `headway()`: no metre nearer for 25 s, or 8 s within 40 m of the goal.
- `walk()`: 20 s of walking (`WANDER`) without coming 3 m nearer. It is there
  for walking round and round, which the first clock takes for headway.

| Cause in that run | Waits | Seconds | Now |
|---|---|---|---|
| B2: the 20 s clock measured the straight line, so a way that first leads away was cut off | 17 | 345 | Coming nearer along her way counts too, over the ground and by road (`left_by_way`). The least left never rises, so a new, longer way is no headway |
| B3: that clock ran on through a Retry, and through a hop by the other | 10 | 200 | It starts anew at each (`hop`, `contract_changed`), and counts only time spent walking |
| B4: going round an outpost's flag at 6 m counted as not getting there | 46 | 914 | Not counted once she has got there, while within 9 m (`CIRCLE_OUT`). Farther out it counts again |
| B7: a new place to stand began with the old clock | 13 | 153 | `headway()` starts anew, if she had got to the old place. Places that keep changing under her are no headway |

What it still doesn't do:

- Within 9 m of a place she has got to, nothing hops her, even if something
  holds her there. Before, that was after 20 s from 5 m out.
- A way that doesn't get there, as planned, earns nothing: then only the
  straight line counts, as before.
- Where the way by road ends and the ground's way begins, a ground's way
  longer than the least she had left counts only once it is shorter.

The seconds are what the waits took, not what the change saves: that needs
nights with it.
