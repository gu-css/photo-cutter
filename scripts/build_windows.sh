#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

echo "==> Building portable Windows x86_64 binary (photo-cutter.exe)..."
echo "    Note: On Linux, install mingw-w64 (sudo apt install mingw-w64 / sudo pacman -S mingw-w64-gcc)"
echo "          or build natively on Windows with 'cargo build --release'."

cargo build --release --target x86_64-pc-windows-gnu

DIST_WIN="$ROOT_DIR/dist/windows-x86_64"
mkdir -p "$DIST_WIN"
cp "$ROOT_DIR/target/x86_64-pc-windows-gnu/release/photo-cutter.exe" "$DIST_WIN/photo-cutter.exe"

echo "==> Done! Portable Windows executable: $DIST_WIN/photo-cutter.exe"
echo "    Place onnxruntime.dll (from Microsoft.ML.OnnxRuntime Win-x64 release) and models/ next to photo-cutter.exe for 100% offline USB portability."
