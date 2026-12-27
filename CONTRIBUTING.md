# Contributing to PIP MENU

Thanks for helping make PIP MENU better! Bug reports, ideas, testing on
real Windows machines and code are all welcome.

## Reporting bugs

Use the **Bug report** issue template and include:

- Your Windows version (10/11, build if you know it)
- PIP MENU version (tray icon → About, or the release name)
- Exactly what you clicked and what happened instead
- The relevant lines of `%LOCALAPPDATA%\PIP MENU\log.txt`

## Suggesting features

Use the **Feature request** issue template. PIP MENU follows a few design
rules (see [DESIGN.md](DESIGN.md)): text labels everywhere, no duplicates
of PIP BAR, no promoted/AI entries, and the desktop must never break —
if anything is uncertain, the original Windows menu wins.

## Building from source

PIP MENU is Rust, using the `windows` crate:

```
cargo build --release --target x86_64-pc-windows-gnu
```

On Linux, `./build.sh` does this with the llvm-mingw linker. The result
is a single EXE importing only Windows system DLLs.

## Pull requests

1. Fork the repository and create a branch from `main`.
2. Keep changes focused — one fix or feature per pull request.
3. Match the existing code style; run `cargo build --release` before
   opening the PR and say in the PR description how you tested it
   (real Windows desktop, right-click empty area + icon, tray exit).
4. Fill in the pull request template.
5. By contributing, you agree your work is licensed under GPL-3.0,
   the same license as the project.

## Code of conduct

Be kind and constructive. Harassment or spam will be removed.
