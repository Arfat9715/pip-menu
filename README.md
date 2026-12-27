# PIP MENU — Liquid Glass Desktop Right-Click Menu for Windows

<p align="center"><img src="docs/images/pipmenu-demo.svg" width="100%" alt="PIP MENU demo: right-click the Windows desktop and Liquid Glass floating islands open, with search, quick tiles, pinned apps and system actions"/></p>

<p align="center"><a href="https://github.com/Arfat9715/pip-menu/releases/latest"><img src="https://img.shields.io/badge/Download-PIP_MENU-111111?style=for-the-badge" alt="Download PIP MENU" height="36" align="middle" valign="middle"/></a> <a href="README.bn.md"><img src="https://img.shields.io/badge/Read_in-Bangla-111111?style=for-the-badge" alt="Read in Bangla" height="36" align="middle" valign="middle"/></a></p>

**PIP MENU is a free, open-source Liquid Glass replacement for the Windows desktop right-click menu, written in Rust.** Right-click an empty area of your desktop and floating glass islands open instead of the plain Windows context menu — with live search, quick tiles, pinned favourite apps, wallpaper tools, system actions and power controls, all in one menu. No "Show more options" second click, no icon-only rows, no promoted or AI junk entries.

> Looking for a Windows desktop context menu replacement, a glass right-click menu, a floating islands menu, or a Windows 11 customization tool in the style of PIP BAR? PIP MENU is a single lightweight EXE — no installer, no extra DLLs, no internet needed.

Right-click a **desktop icon** and you still get the original Windows menu (Open, Delete, Rename…). File Explorer, taskbar and in-app menus are left completely untouched.

## Download

**[<img src="https://github.githubassets.com/images/icons/emoji/unicode/2b07.png" alt="" width="20" height="20" align="middle" valign="middle"> Download the latest release](https://github.com/Arfat9715/pip-menu/releases/latest)** — grab `PipMenu.zip`, unzip it anywhere, and double-click **PipMenu.exe**.

Windows SmartScreen may warn because the exe is unsigned: click **More info → Run anyway**. A welcome balloon appears, a PIP MENU icon sits in the system tray, and right-clicking empty desktop opens the glass menu. Nothing is installed and nothing permanent is changed.

## Features

- **Floating Liquid Glass islands** — dark translucent glass with real backdrop blur; your wallpaper glows through, white text stays readable. Light/Auto themes in settings.
- **Live search** — type to filter every action instantly. Esc clears, Esc closes.
- **Quick tiles** — Refresh, Copy, Paste and Screenshot at the top, icon **and** label.
- **Pin favourite apps** — a vertical PINNED column beside the menu, up to 10 apps, one click to launch.
- **Everything in one menu** — View, Sort by, Undo Delete, Select all icons, Open in Terminal (Windows Terminal / PowerShell / Command Prompt / Admin), New (Folder, Shortcut, Text, Markdown, HTML, Bitmap, Zip), Go To, Clipboard history, Recent files, Copy desktop path.
- **Wallpaper tools** — Next wallpaper with a live thumbnail grid; click a thumbnail to set it instantly.
- **System island** — Personalize, Display settings, Empty Recycle Bin (with confirmation), System Tools (Task Manager, Device Manager, Services, Disk Cleanup, Registry Editor) and Power (Lock, Sleep, Restart, Shut down — with confirmation).
- **My shortcuts** — add your own apps, folders and web addresses; they appear in their own island.
- **Smooth spring animation** — islands fade and rise from the click point, clickable from the first frame. Hover highlight glides between rows.
- **Fast** — windows, fonts and icons are pre-created at startup; nothing does file or registry work on the right-click path. The log records your actual right-click-to-first-frame time.
- **Keyboard friendly** — arrows + Enter, type to search, Alt+underlined-letter access keys, Ctrl+V / Ctrl+Z / Ctrl+A inside the menu.
- **Fail-safe** — only the exact empty-desktop right-click is intercepted; everything else passes through untouched. **Ctrl+Alt+M** pauses/resumes, tray icon → Exit removes it instantly.

## Settings

Tray icon → **PIP MENU settings…** (or double-click the tray icon). Changes apply instantly with a live preview:

- Appearance: Dark/Light/Auto theme, glass blur on/off, **blur strength slider**, glass opacity, shadows on/off, accent colour, animation on/off + speed
- Menu density: Compact (default) or Comfortable
- Hide any menu item with checkboxes — declutter without registry edits
- Pinned apps and My shortcuts: add/remove with a Browse button
- Start with Windows on/off (off by default; adds one HKCU Run entry)

Settings live in `%LOCALAPPDATA%\PIP MENU\config.ini`, with a log in `log.txt` in the same folder.

## Screenshots

<p align="center">
  <img src="previews/menu-colour-wallpaper.png" width="32%" alt="PIP MENU over a colourful wallpaper"/>
  <img src="previews/menu-dark-wallpaper.png" width="32%" alt="PIP MENU over a dark wallpaper"/>
  <img src="previews/settings-panel.png" width="32%" alt="PIP MENU settings panel"/>
</p>

## Remove completely

1. Tray icon → **Exit PIP MENU** (or run `PipMenu.exe --exit`).
2. Delete `PipMenu.exe`.
3. Optional: delete `%LOCALAPPDATA%\PIP MENU`, and turn off "Start with Windows" in settings before exiting.

If anything ever feels wrong: Task Manager (Ctrl+Shift+Esc) → PipMenu.exe → End task, and everything is instantly back to normal.

## Known limitations

- Only the desktop empty-area menu is replaced. Icon, folder, taskbar and in-app menus are deliberately left as Windows made them. Shift+right-click always shows the original Windows menu.
- "Next wallpaper" cycles pictures in the current wallpaper's folder; it does not control a Windows slideshow/Spotlight rotation.
- The glass blur is a blurred snapshot of what's behind the menu (the desktop doesn't move while a context menu is open, so it looks like live acrylic). Turn it off in settings for plain translucent glass.
- On some Windows builds, View/Sort changes may only fully apply after Explorer refreshes the desktop.

## Build from source

PIP MENU is a Rust app using the `windows` crate with only the features it needs. The result is a single self-contained EXE importing only Windows system DLLs.

```
cargo build --release --target x86_64-pc-windows-gnu
```

On Linux, `./build.sh` does exactly that with the llvm-mingw linker, static CRT, LTO and stripped symbols. Design details: see [DESIGN.md](DESIGN.md). A C++ reference implementation lives in [`reference-cpp/`](reference-cpp/).

## FAQ

### What is PIP MENU?
PIP MENU is a free, open-source Liquid Glass desktop right-click menu replacement for Windows, written in Rust. It replaces the empty-desktop context menu with floating glass islands: search, quick tiles, pinned apps, wallpaper and system actions.

### Does PIP MENU replace every Windows menu?
No — only right-clicking an empty area of the desktop. Desktop icons, File Explorer, the taskbar and apps keep their original Windows menus.

### Is PIP MENU free and open source?
Yes. PIP MENU is free and open source under the GPL-3.0 license. Icons are Microsoft Fluent UI System Icons (MIT, see `assets/fluent/LICENSE-fluent.txt`).

### How do I turn PIP MENU off?
Press Ctrl+Alt+M to pause it, or use the tray icon → Exit PIP MENU. Deleting the single EXE removes it completely.

---

**PIP MENU** by [Mohammad Arafat (@Arfat9715)](https://github.com/Arfat9715) · Copyright © 2026 Arfat9715 · [GPL-3.0](LICENSE)

**Keywords:** Windows right-click menu replacement, desktop context menu, Liquid Glass menu, floating islands menu, glassmorphism Windows, Windows 11 customization, Windows desktop customization, context menu alternative, Rust Windows app, PIP BAR companion.
