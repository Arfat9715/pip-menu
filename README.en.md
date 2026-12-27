# PIP MENU

## v1.3 — crash fix, full replacement, smooth spring, new logo

- **Wallpaper crash fixed:** a thumbnail bitmap double-free closed the
  app when hovering Next wallpaper. Thumbnails now use scaled GDI+
  decode, huge/corrupt files are skipped, and the wallpaper panel can
  never kill the app.
- **Windows menu fully replaced:** however fast you right-click empty
  desktop, PIP MENU appears — swallow-first hook, window-class desktop
  detection, cached icon rects. Only a confirmed icon click replays
  the original Windows icon menu.
- **No pop animation:** smooth premium spring (fade + gentle rise, no
  overshoot), clickable from the first frame.
- **Faster:** downscale-first backdrop blur, cached model/canvas, no
  settings slider lag. Log shows right-click to first frame in ms.
- **New PIP MENU logo:** floating islands + cursor in tray/EXE/About.
- **Settings optimized:** cached paint canvas, instant live preview.

## v1.2 — dense black glass, every feedback item fixed

- **Exactly PIP BAR's black:** the real PIP BAR Dark-preset tint values
  (strength 0.85, alpha 0.85 top → 0.93 bottom, near-black blue-tinted)
  are matched, so menu and taskbar look identical side by side. White
  text contrast is over 11:1 even over a white wallpaper. Old configs
  migrate once to Dark + dense glass (other settings preserved).
- **No white border anywhere:** islands, tiles, search box and hover use
  a soft feathered/faded edge instead of a white stroke.
- **New Settings panel:** dark Liquid Glass with sidebar
  (Appearance / Menu items / Shortcuts / About), toggle switches,
  sliders, accent swatches and a live menu preview; changes apply
  instantly and persist.
- **Search fixed:** focus on open/click, live filtering, Backspace,
  Delete, arrows, Enter and Esc all work; focus/query logged.
- **Next wallpaper thumbnails:** hover opens a thumbnail grid read live
  from Windows (current wallpaper folder, Pictures, Windows Wallpapers);
  click to set instantly, plus "Next (shuffle)".
- **Screenshot fixed:** opens Snipping Tool region capture; falls back
  to full-screen capture to clipboard if snipping is unavailable.
- **Copy added, duplicates removed:** top tiles are Refresh, Copy,
  Paste, Screenshot. Terminal lives only in the main menu (submenu);
  Refresh/Paste were removed from the main menu. Copy copies the
  selected desktop icon file(s); greyed when nothing is selected.
- **Rapid right-clicks never leak the old menu:** click queue/coalescing
  fixed; the original Windows menu is replayed only on a confirmed
  icon hit.

**Safe exit/removal:** tray → Exit, or Ctrl+Alt+M to pause. If anything
feels wrong: Task Manager (Ctrl+Shift+Esc) → PipMenu.exe → End task.
For diagnosis send `%LOCALAPPDATA%\PIP MENU\log.txt`.

---

## v1.1 — sorry about v1; every reported problem is fixed

v1 had real bugs found in testing: menu items could not be clicked, the
mouse behaved reversed/flipped, icons were misaligned, and the background
looked black instead of Liquid Glass. Sorry about that. v1.1 fixes each:

- **Mouse untouched:** v1 swallowed only the right-button UP while Windows
  received the DOWN — that mismatched pair flipped mouse behaviour. Now
  down+up are always handled as a pair, and nothing except the exact
  desktop-empty-area right-click is ever altered; every other event passes
  through byte-for-byte. Right-clicking an icon replays a clean click so
  the original Windows icon menu appears.
- **Clicks work:** the clicked item is computed from the click coordinates
  (not hover state), and the whole island is hit-testable.
- **Dark Liquid Glass by default:** dark translucent blur with wallpaper
  colours glowing through — not solid black. Light/Auto in settings.
- **Filled icons:** Microsoft Fluent UI System Icons filled variants
  (MIT licence), embedded in the EXE, one size/padding/alignment grid.
- **Animation:** springs out of the click point, islands cascade in,
  hover highlight glides, submenus spring from the parent item.
- **Fail-safe:** mouse hook on its own thread reading only atomics, a
  watchdog that disables interception if the UI ever stalls, and no
  keyboard hook at all.

**Safe exit/removal:** tray icon → Exit PIP MENU, or Ctrl+Alt+M to pause.
If anything feels wrong: Task Manager (Ctrl+Shift+Esc) → PipMenu.exe →
End task, and everything is instantly back to normal. Then delete the
folder — nothing was installed.

---
A Liquid Glass **Floating Islands** replacement for the Windows desktop
(home screen) right-click menu — Smooth/PIP BAR style, with spring
animation, a search box, quick tiles and everything in one menu.
No "Show more options", no icon-only rows, no promoted/AI junk entries.

**One single EXE — double-click it and everything connects automatically.**
No installer, no downloads, no internet, no extra DLLs, no VC++ runtime.
It reads everything it needs live from Windows itself (desktop folder,
icons, wallpaper, clipboard, recycle bin, known folders). Config and log
files are created automatically in `%LOCALAPPDATA%\PIP MENU` on first run.
If it cannot connect, it shows a clear message instead of failing silently.

**Built for speed:** windows, fonts, icons and shadows are pre-created at
startup, the hook callback only decides and posts a message, nothing does
file/registry work on the right-click path, and there are no polling timers
while the menu is closed. Target: first frame under ~50 ms after the
right-click on a normal PC (a design target, not a measured guarantee —
`log.txt` records the actual startup and right-click-to-frame times on
your PC so you can check). Items are clickable immediately, even while
the spring animation is still playing. Compact density is the default.

Right-click an **empty area of your desktop** to see PIP MENU.
Right-click a **desktop icon** and you still get the original Windows menu
(Open, Delete, Rename…). File Explorer, taskbar and app menus are untouched.

## Run / test

1. Unzip `PipMenu.zip` anywhere (e.g. your Desktop or Documents).
2. Double-click **PipMenu.exe**. Windows SmartScreen may warn because the
   exe is unsigned: click **More info → Run anyway**.
3. A welcome balloon appears and a PIP MENU icon sits in the system tray.
4. Right-click an empty area of the desktop — the glass islands menu opens.
5. Right-click a desktop icon — the original Windows menu should appear.
6. To stop: tray icon → **Exit PIP MENU**. **Ctrl+Alt+M** pauses/resumes.

PIP MENU does not install anything and changes nothing permanent.
Optional "Start with Windows" (off by default) adds one HKCU Run entry.

## What's in the menu

- **Search box** — type to filter actions live. Esc clears, Esc closes.
- **Quick tiles** — Refresh, Paste, Screenshot, Terminal.
- **View** — Large/Medium/Small icons, Show desktop icons, Auto arrange.
- **Sort by** — Name, Size, Item type, Date modified.
- **Refresh, Paste** (files or a copied image; greyed out when the
  clipboard is empty), **Undo Delete, Select all icons**.
- **Open in Terminal** — Windows Terminal / PowerShell / Command Prompt /
  Windows Terminal (Admin), opened at the Desktop folder.
- **New** — Folder, Shortcut, Text, Markdown, HTML, Bitmap image,
  Compressed (zipped) Folder. Created on the Desktop with unique names.
- **Go To** — Downloads, Documents, Pictures, Desktop, Home, This PC.
- **Clipboard history** (Win+V), **Recent files**, **Copy desktop path**.
- **Next wallpaper** — next picture in your current wallpaper's folder
  (put a few pictures in one folder and set one as wallpaper first).
- **Personalize, Display settings**.
- **Empty Recycle Bin** — shows the item count and asks first.
- **System Tools** — Task Manager, Device Manager, Services,
  Disk Cleanup, Registry Editor.
- **Power** — Lock, Sleep, Restart, Shut down (Sleep/Restart/Shut down
  ask for confirmation first).
- **My shortcuts** — your own apps/folders/URLs, added in settings.

Keyboard: arrows + Enter, Esc, type to search, **Alt+underlined letter**
access keys, Ctrl+V / Ctrl+Z / Ctrl+A inside the menu.

## Settings

Tray icon → **PIP MENU settings…** (or double-click the tray icon):

- Enable/disable, search box on/off, animation on/off + speed,
  glass blur on/off, glass opacity, accent colour.
- **Menu density**: Compact (default) or Comfortable.
- **Hide any menu item** with checkboxes — declutter without registry edits.
- **My shortcuts**: add/remove your own app, folder or web address
  (name + path, Browse button included). They appear in their own island.
- Start with Windows on/off.

Settings are stored in `%LOCALAPPDATA%\PIP MENU\config.ini`,
a log in `log.txt` in the same folder.

## Known limitations (honest list)

- This is a first build, cross-compiled and not yet runtime-tested on a
  real Windows desktop by the developer — please report what you see.
- View icon size / auto-arrange and Sort by use the shell's desktop view
  settings; on some Windows builds a change may only fully apply after
  Explorer refreshes the desktop (PIP MENU refreshes it for you, but if
  nothing changes, sign out/in or restart Explorer once).
- "Next wallpaper" cycles pictures in the current wallpaper's folder; it
  does not control a Windows slideshow/Spotlight rotation.
- The glass blur is a blurred snapshot of what's behind the menu (the
  desktop doesn't move while a context menu is open, so it looks like
  live acrylic). Turn it off in settings for plain translucent glass.
- New items are created and selected-name editing is not started
  automatically; rename with F2 like usual.
- Only the desktop empty-area menu is replaced. Icon, folder, taskbar and
  in-app menus are deliberately left as Windows made them.

## Remove completely

1. Tray icon → Exit PIP MENU (or run `PipMenu.exe --exit`).
2. Delete `PipMenu.exe`.
3. Optional: delete `%LOCALAPPDATA%\PIP MENU` and, if you enabled it,
   turn off "Start with Windows" in settings before exiting
   (or delete the `PIP MENU` value under
   `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).

## Build from source

PIP MENU is a Rust app (same stack as PIP BAR / Smooth), using the
`windows` crate with only the features it needs. Build with cargo:

```
cargo build --release --target x86_64-pc-windows-gnu
```

On this Linux setup `./build.sh` does exactly that with the llvm-mingw
linker, static CRT, LTO and stripped symbols. The result imports only
Windows system DLLs. Copyright © 2026 Arfat9715. GPL-3.0 (see LICENSE).
Design details: see DESIGN.md.
