# H in photo mode also opened the shop

Functional bug of the port, reported from automated rides. A real keyboard
does it too: the sender was not the reason.

- **Original:** nothing to compare. Photo mode is the port's own addition, off
  by default (Invented, `crates/m2-alpha/src/photo.rs`). So is a key that opens
  the shop anywhere: in the original a faction's contact opens it from their
  menu (`MrxShop.Open`; recovered data, the scripts, as
  `crates/m2-game/src/shop.rs` notes). The store screen itself is the
  scripts' own.
- **Cause:** H is bound to both `Shop` and `PhotoHud` (`input.rs`). The tick
  took `Shop` before it came to photo mode, and did not ask whether that was
  on. One press therefore showed the HUD and put the store screen on it. That
  is the scripts' support shop (`MrxGuiSupportShop`), so most likely the
  support menu of the report (Inferred: its pictures were not seen). The menu
  she calls support in from (1, 2 and the arrows) is read after photo mode has
  returned, so no key opens it there.
- **Why not the sender:** the port reads the key's position, down or up, and
  whether it is a repeat. winit 0.30.13 fills in a scan code of 0 from the
  virtual key, so a sent H and a pressed H arrive alike. A repeat is no press,
  and keys without the window's focus are not read at all.
- **Correction (Invented):** in photo mode the shop's key is dropped, on
  whatever key it is bound (`shop_key` in `main.rs`). The same goes for an H
  gathered by one tick with the F10 that starts it.
- **Test:** `h_in_photo_mode_shows_the_hud_and_opens_no_shop`.
- **Play check needed:** with `--photo-mode`, once the scripts run: F10, H (the
  HUD, no store screen), H again (gone), F10, H (the shop opens as before).
