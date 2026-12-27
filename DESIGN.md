# PIP MENU — design specification

Approved by the user from interactive references: **F · Floating Islands**
(separate Liquid Glass islands, Smooth/PIP BAR style) combined with
**A · Pro Tiles** search box and quick tiles. The CPU/RAM/storage/battery
stats row was explicitly removed — PIP BAR already shows those, and the user
dislikes duplicates.

## Layout (top to bottom)

1. **Search + quick tiles island**
   - Search box "Search actions…" — typing filters the action list live;
     Esc clears the query, Esc again closes.
   - Quick tiles (icon **and text label**, never icon-only):
     Refresh · Paste · Screenshot · Terminal. Hover lifts the tile.
2. **Main island**
   - View ▸ (Large/Medium/Small icons, Show desktop icons ✓,
     Auto arrange icons ✓)
   - Sort by ▸ (Name, Size, Item type, Date modified)
   - Refresh (F5)
   - Paste (Ctrl+V, greyed out when the clipboard has nothing pasteable),
     Undo Delete (Ctrl+Z), Select all icons (Ctrl+A)
   - Open in Terminal ▸ (Windows Terminal, PowerShell, Command Prompt,
     Windows Terminal (Admin)) — all open at the Desktop folder
   - New ▸ (Folder, Shortcut, Text Document, Markdown Document,
     HTML Document, Bitmap image, Compressed (zipped) Folder)
   - Go To ▸ (Downloads, Documents, Pictures, Desktop, Home, This PC)
   - Clipboard history (Win+V), Recent files, Copy desktop path
3. **System island**
   - Next wallpaper, Personalize, Display settings,
     Empty Recycle Bin (shows item count, asks first, greyed when empty),
     System Tools ▸ (Task Manager, Device Manager, Services, Disk Cleanup,
     Registry Editor), Power ▸ (Lock, Sleep, Restart, Shut down — the last
     three ask for confirmation), PIP MENU settings
4. **My shortcuts island** — only when the user has added custom shortcuts
   in settings (app / folder / URL, up to 10).

Submenus open as their own small glass island beside the parent row and
flip to the other side near the screen edge. The whole menu clamps/flips at
screen edges; item order and structure never change with click position.

## Design rules (from user + Reddit research)

- **Instant open, stable layout**: every item is decided before first
  paint; nothing loads in or shifts under the cursor afterwards.
- **Everything in one menu** — no "Show more options" second click.
- **Text labels everywhere** — no icon-only rows.
- **No promoted/AI junk entries**, ever.
- **No duplicates of PIP BAR** (no stats row, no volume/brightness/weather).
- **GUI customization, not config files**: hide any built-in item and add
  custom shortcuts from the settings window (checkboxes + add/remove list).
- **Compact density option** for laptops (Compact is the default /
  Comfortable). Menu auto-scales to fit small screens; full feature set
  kept even if the menu is long (user will try it, then give feedback).
- **Keyboard access keys**: underlined letter per item, Alt+letter
  activates (plain letters type into search; with search off, plain letters
  are the access keys). Arrows + Enter + Esc + type-to-search also work.

## Glass & animation parameters

- Single `WS_EX_LAYERED` window, GDI+ premultiplied-alpha rendering.
- Backdrop: snapshot of the screen region under the menu, blurred
  (downscale ×1/7 → upscale bicubic), clipped to each island, white tint
  over it (opacity configurable, default 86%). Falls back to translucent
  white glass if capture/blur is off. On a light wallpaper this is visually
  indistinguishable from live acrylic, and it keeps the transparent gaps,
  20px anti-aliased corners and unified shadow that per-window acrylic
  cannot do. (Smooth/PIP BAR uses Windows.UI.Composition host-backdrop
  brushes for the same effect in a fullscreen overlay; for a small
  popup menu the snapshot approach is far simpler and just as fast.)
- Islands: corner radius 20px, gap 10px (8 compact), width 304px at 96 DPI.
- Fill: white gradient α≈0.82→0.88 (with blur: tint α≈0.66→0.72 over the
  blurred snapshot). Rim: white α190 1px + outer hairline black α26.
  Top inner highlight gradient.
- Shadow: SDF soft shadow (formula adapted from PIP BAR glass), reach
  30px, strength 0.55, y-offset +6px.
- Open animation: islands stagger in 55ms apart, scale 0.94→1.0 with
  ease-out-back (s=1.35) + fade, ~380ms total at Normal speed
  (Slow 520ms / Fast 260ms), anchored at the click corner.
  Close: 130ms fade + scale to 0.97.
- Hover: white pill (α175) slides between rows (lerp 0.38/frame),
  press insets the pill. Quick tiles lift 2.5px on hover.
- Type: Segoe UI Variable (Segoe UI fallback), 13.5px comfortable /
  12.5px compact, text #161C28, icons hand-drawn vector strokes in the
  accent colour (default blue #2563EB, 6 choices in settings).
- Density: Comfortable row 34px / Compact row 27px, tiles 56/46px,
  search 38/32px. Menu auto-scales down to fit small laptop screens.
- DPI: per-monitor aware; geometry, fonts and radius scale together.

## Behaviour summary

- Low-level mouse hook intercepts **right-button-up only**, and only after
  a synchronous cached cross-process `LVM_HITTEST` confirms the click is on
  **empty desktop**. Right-click on a desktop icon, in File Explorer, on
  the taskbar or in any app passes through untouched — the original
  Windows menus keep working. If the hit-test cannot be determined
  (Explorer busy), the click passes through: PIP MENU never breaks the
  desktop to show itself.
- Click outside / Esc / right-click elsewhere closes. Ctrl+Alt+M pauses.
  Shift+right-click always shows the original Windows menu.
- **Performance**: single self-contained Rust EXE (~0.55 MB), windows/
  fonts/shadows pre-created at startup, hook decides + posts only, no
  I/O on the click path, no idle timers. Target first frame < ~50 ms;
  log.txt records startup ms and right-click-to-frame ms for verification.
  View/Sort/Refresh act on the live desktop folder view via COM
  (IFolderView2), the same object Explorer's own menu uses.
- Tray icon: settings, enable/disable, start-with-Windows, exit.
- Settings persist to `%LOCALAPPDATA%\PIP MENU\config.ini`; log to
  `log.txt` in the same folder. Nothing else on the system is changed
  except the optional HKCU Run entry the user enables.

## v1.1 changes (after first real-Windows test)

- Dark Liquid Glass is the default theme (Light/Auto in settings): DWM
  blur-behind with an island-shaped region where available, plus a
  snapshot-blur backdrop with wallpaper-luminance-adaptive tint as the
  always-working layer. Never solid black.
- Filled icons: Microsoft Fluent UI System Icons *_filled (MIT), embedded
  as path data (src/icons.rs, mapping in tools/gen_icons.py), fixed 20px
  box in a fixed icon column, label at a fixed x.
- Mouse hook fail-safe: dedicated thread, atomics only, down/up pairs
  always consistent, injected events ignored, watchdog self-disable.
- Clicks computed from click coordinates; alpha-1 floor so layered
  islands are hit-testable everywhere.
- Spring animation from the click point with island cascade.
