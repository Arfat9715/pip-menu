# Security Policy

## Supported versions

| Version | Supported |
| --- | --- |
| 1.3.x | ✅ |
| < 1.3 | ❌ |

Only the latest release receives security fixes. Please update to the
[newest release](https://github.com/Arfat9715/pip-menu/releases/latest)
before reporting a problem.

## Reporting a vulnerability

Please **do not open a public issue** for a security problem.

Instead, report it privately through GitHub:
**Security tab → Report a vulnerability** (private vulnerability reporting),
or open a draft security advisory on this repository. Include:

- What the problem is and where it happens (menu, settings, tray, hook)
- Steps to reproduce it, with your Windows version
- The relevant part of `%LOCALAPPDATA%\PIP MENU\log.txt` if you have it
  (remove anything personal first)

You will get a reply as soon as the maintainer has looked at it. Please
give a reasonable time to fix the issue before disclosing it publicly.

## What PIP MENU does on your system

- Single self-contained EXE, no installer, no internet access, no telemetry
- Only intercepts the right-click on an **empty area of the desktop**;
  every other click passes through untouched
- Settings and log live in `%LOCALAPPDATA%\PIP MENU\`
- The only optional system change is the "Start with Windows" HKCU Run
  entry, off by default and removable in settings
- Tray → Exit (or `PipMenu.exe --exit`) removes it from memory instantly;
  deleting the EXE removes it completely
