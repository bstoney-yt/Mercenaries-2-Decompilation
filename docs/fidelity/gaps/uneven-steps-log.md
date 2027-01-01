# Uneven game steps in turns: the log line (issue 1732)

**Not a fix.** The `pace:` line, logged every 30 s in a window, now says how
many pictures had 0, 1, and 2 or more game steps, and the display's refresh
rate. The stepping is unchanged.

1. **Original**: one update for each picture, by the last picture's measured
   time (clock value 0x8313446C, recovered code,
   [interaction-tables.md](../interaction-tables.md)). It has no fixed steps
   to count; the line is **ours**.
2. **Ours**: fixed steps of 1/60 s, as many as are due when a picture is drawn
   (`Running::frame`, `crates/m2-alpha/src/main.rs`).
3. **Suspected**: on a 60 Hz display small timing noise can make pictures
   alternate between 0 and 2 steps, so the world moves in jerks. Only
   simulated; the log is to show whether it happens in play.

## Reading the line

`pictures with 0 steps 12, 1 step 1776, 2 or more 12, display 60 Hz`

- **60 Hz**: nearly all should have 1 step. Many with 0 and about as many with
  2 or more, in a stretch that jittered, support the suspicion. Jitter in a
  stretch with nearly all 1 step rules it out for that stretch.
- **120 Hz**: about half have 0 steps and half 1. **144 Hz**: about 84 of 144
  have 0 and 60 have 1. That is normal and proves nothing. 2 or more there
  means a picture came late.
- At a frame rate under 60 (`fps` on the same line), 2 or more is normal.
- **`display refresh rate not known`**: the system did not say (never does on
  Android). Windows says whole hertz, so 59.94 Hz may read 59 or 60.
- The rate is that of the monitor the window is on when the line is logged.
- Steps in a menu count too, though the world waits there. Pictures in photo
  mode with the HUD hidden, and of the front end, are in no count.

## Play check

Vsync on. Drive a jeep, a tank and a helicopter through long turns, a minute
each, and note the time when it jitters. Restart and repeat two or three
times, because the start matters. Send the logs.
