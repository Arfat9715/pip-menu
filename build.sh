#!/bin/sh
# Build PipMenu.exe (Windows x64, Rust) from Linux or Windows.
# Linux needs: rustup target add x86_64-pc-windows-gnu, and a mingw linker
# (llvm-mingw or mingw-w64) providing x86_64-w64-mingw32-gcc + windres.
set -e
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$HOME/workspace/tools/llvm-mingw-20240619-ucrt-ubuntu-20.04-x86_64/bin:$PATH"
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="${CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER:-x86_64-w64-mingw32-gcc}"
# llvm-mingw ships libunwind instead of libgcc_eh/libgcc which Rust's
# windows-gnu std asks for; .linker-libs provides the aliases (static).
if [ ! -f .linker-libs/libgcc_eh.a ]; then
  mkdir -p .linker-libs
  cp "$HOME/workspace/tools/llvm-mingw-20240619-ucrt-ubuntu-20.04-x86_64/x86_64-w64-mingw32/lib/libunwind.a" .linker-libs/libgcc_eh.a 2>/dev/null || true
  x86_64-w64-mingw32-ar rcs .linker-libs/libgcc.a 2>/dev/null || true
fi
export RUSTFLAGS="-C target-feature=+crt-static -L $PWD/.linker-libs ${RUSTFLAGS:-}"
cargo build --release --target x86_64-pc-windows-gnu
cp target/x86_64-pc-windows-gnu/release/PipMenu.exe ./PipMenu.exe
file PipMenu.exe || true
ls -lh PipMenu.exe
