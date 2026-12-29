# PmcCon004: Solano's Mi35 was hijacked blind

Functional bug · P1 · changed, **not yet play checked**. The last story
contract ends on a hijack that the contract's own scripts play
(`crates/m2-alpha/src/ridehijack.rs`).

## What the original does (recovered data: the scripts)

- `hijack_mi35_solano` (script 0xCB69D7B7) lists five button tests, each a
  `press` with 2.5 s: B, left stick left, A, left stick right, X.
- `MrxActionHijack` (0xC5A4A42A) plays them as it plays every vehicle's. It
  starts the test and at once calls `MrxGuiHudActionHijack.ShowButton` with
  the button, its seconds and its motion speed. `HideButton` follows a
  success, `ShowFail` a wrong button or a timeout.
- The HUD's module (0x88A9D41E) shows the button in the widget
  `Action Hijack`; both other calls hide it.
- The engine's test: 0x82356730
  ([player-hijack-and-melee.md](../player-hijack-and-melee.md)).

## Ours, before

1. The scripts' calls to the HUD's module were kept only in the ordinary
   hijacks' own script host. This hijack runs in the mission's, so nothing
   came up.
2. The ordinary hijacks' tick ran first and dropped every press of Y, A, X
   and B while none of theirs was under way. So the presses for three of the
   five buttons never reached the script from a player. The bot answers past
   that input. From our code; not seen in a play test.

## Ours, now

- The mission's scripts keep the same calls from the start of such a hijack,
  and the HUD makes them in its own state, as an ordinary hijack's.
- The pad goes to the mission's hijack first (`ridehijack::tick_hijacks`).
- The key's name under the picture, with the Key Names setting, as in the
  other hijacks. **Invented** (GAPS.md, U2).

## Still different or unknown

- No clip of this hijack is drawn and it has no camera
  ([hijack-camera.md](hijack-camera.md)). Without a clip's length an action
  lasts an invented 2 s, so a button comes up where the script asks for it,
  not proven to be at the original's second.
- Not compared with a running original: no scene shows a hijack.

## Verification

`a_scripts_hijack_shows_its_buttons_and_hears_her_keys` (`mission.rs`), on a
made-up script and a made-up HUD module.

**Play check:** PmcCon004 to its end, by hand, once with the keyboard and once
with a pad: each of the five buttons comes up, goes when pressed, and the
contract completes. Then once with a wrong button: the fail shows and no
button stays up.
