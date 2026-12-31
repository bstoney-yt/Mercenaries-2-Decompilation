# `[cash]` in the reward line, no prompt at an oil tank, an intercom turned wrong

Playtest items 23, 56 and 21. Compared 2026-12-31 with the 360's scripts and
code; not compared with the running game and not yet played.

Scripts are named by archive and name hash, with the source lines their
compiled code carries.

1. **Original**:

   | What it does | Evidence |
   |---|---|
   | The reward line is made with the words `[cash]` and `[fuel]` in front of the amounts | Recovered data: vz_52513895 2743, 2749 |
   | The text code reads a bracketed word by its name hash and puts one character for it. Fifteen words give U+F100 to U+F10E, in this order: `vehboat`, `vehmheavy`, `vehheli`, `supply`, `vehmlight`, `indent`, `cash`, `contract`, `airstrike`, `vehcivilian`, `fuel`, `fuelsilo`, `check0`, `check1`, `shop` | Recovered code: 0x8238D2B8, 0x8238EA80, 0x8238B390. The fifteen hashes were worked out again and match |
   | `[neut]` is a colour: 0.6 for red, green and blue, and an alpha of 0.6 or the widget's own, whichever is less | Recovered code: 0x8238D2B8, 0x8238C358, 0x8238DE68, constant 0x82B7D82C |
   | A munition (an oil tank among them) is offered with a reach of -3, and with `[neut]` before its text while it cannot be tagged | Recovered data: vz_f71e9491 288, 291, 668. No other script gives a reach below 0, and none gives 0 |
   | The reach is kept as given; 2 stands only for a missing one | Recovered code: 0x823381E8, constant 0x820C77A4 |
   | A reach of 0 or more is a distance from the object's place, in all three axes or, when 0x824675F0 answers yes, flat (x and z). One below 0 is the object's model's box grown by that much on every side, with her place taken into the object's space as the object stands at that moment. No model, no offer | Recovered code: 0x82207538 |
   | The prompt's script is given the action's text as it was written | Recovered code: 0x82207538 |
   | An outpost's intercom is spawned and then put on the hardpoint `Hp_starter` of its set | Recovered data: vz_b2c35a66 957-970, vz_a8395434 698-756 |
   | `Object.SetTransformToObject` and `Object.SetYaw` write the object's transform, whatever kind of object it is | Recovered code: 0x8232F510, 0x8232F8B0, 0x823F8178 |

2. **Ours, before**: none of those words was known, so `[cash]` was shown as
   written. A reach of 0 or less was replaced by 2 m from the object's origin.
   The scripts' turn reached people only; a prop took the new place and kept
   the way it was made.
3. **Difference**: the words; the munitions' reach, which on a tank longer
   than 4 m left 2 m from its middle, inside it; every prop the scripts turn.
4. **Correction**: `font_icon`, `NEUTRAL` and `TextSpan::rgba`
   (`gui_runtime.rs`); the reach as given (`api.rs`), its box in
   `nearest_context` and `object_box`, and the text as written for the game's
   HUD (`m2-alpha` `mission.rs`); `Props::turn` (`props.rs`), which turns the
   model and its collision. A prop or island object pushed off its spot has its
   box where its body has got to (`Props::bounds_now`, `World::object_place`).
5. **Verification**: `symbol_words_are_the_fonts_symbols`,
   `a_neutral_text_is_grey_and_no_more_than_so_opaque`,
   `context_actions_are_offered_until_removed`,
   `an_action_with_a_reach_below_zero_is_offered_about_its_objects_box`,
   `a_props_box_is_found_for_its_action`,
   `a_moved_props_action_is_offered_where_it_has_got_to`,
   `a_moved_objects_place_is_its_bodys` (`m2-engine`),
   `an_island_object_put_up_as_a_prop_has_its_box`,
   `a_munitions_prompt_goes_to_the_hud_as_written`,
   `a_turn_by_the_scripts_reaches_a_prop` and
   `a_prop_the_scripts_turn_is_turned_with_its_collision`; each fails with its
   change undone. With the game's data, `--scripted-prop-check` spawns an
   intercom, turns it and looks for its action beside it. It has not been run.

## Not settled

- **The island's own objects** are not turned by the scripts' turn, only props,
  people and what the port shows as a prop under the scripts' own id.
- **The pictures.** That the PC's fonts have the same symbols at U+F100 to
  U+F10E was not looked at.
- **Tilt.** The scripts' turn carries a heading only. A hardpoint that leans
  would lose its lean.
- **A turn left out**: a prop on a load bed, or one broken, knocked loose or
  sinking, keeps its rotation. That is the port's own choice.
- **An action whose object has no box in the port** (a person, or a model not
  loaded) and a reach below 0 is offered within 2 m of its place. The original
  offers nothing until the model is there; the port cannot always tell the two
  apart. A stand-in.
- **Reaches of 0 or more** are still measured flat, with 2.5 m up or down
  allowed, whatever the original measures there: what 0x824675F0 is asked
  about was not traced, so when it measures flat is not known. Unchanged.
- **The bot** walks to within 2 m of the place of an action whose reach is
  below 0, as before.
