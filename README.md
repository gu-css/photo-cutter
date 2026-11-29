# Photo Cutter

Offline native Rust desktop flatbed scan splitter built with `tao`, `wry`, `axum`, and `ort`. Uses **SAM 2.1 Hiera-Tiny**, `orientation_model_v2.onnx`, and Theil-Sen deskewing locally on CPU to split multi-photo scans and multi-page PDFs into clean full-resolution crops preserving DPI, ICC profiles, and optional EXIF dates.

## Highlights

- **Hybrid Workflow (Prova de Bancada Suíça):**
  - **Mesa de Contato (Contact Sheet):** inspects all extracted photo crops across the folder on an archival neutral mat (`Claro` / `Neutro` / `Escuro`) with a live scale slider, quick inline rotate/approve/compare actions, and instant 1-click reopen of recent folders.
  - **Editor Focado:** full-height scan canvas with a left tool sidebar (`Selecionar`, `Nova caixa`, `Duplicar`, `Unir`, `Dividir V/H`, `Grade 3×3`, `Recortes`, fine tilt `±0.5° / ±0.1° / 0°`, margin inset `±2 px`).
  - **Comparar Antes / Depois:** interactive zoomable (`100%–600%`) split preview for `Auto-contraste` and `Restaurar cor`.
- **Input & Detection:** JPG, PNG, TIFF, WebP, and multi-page `.pdf` (300 DPI via `pdftoppm`), white or dark/black scanner beds (e.g. black cardboard for white-bordered prints), contour solidity filtering, and thin white-sliver trimming.
- **Batch Export:** JPG, PNG, and TIFF with DPI & ICC profile preservation, optional filename prefix, pure-Rust EXIF `DateTimeOriginal` injection (JPG/PNG), border inset, sharpen, auto-levels, faded color restoration, and one-click open output folder.
- **Zero-Terminal Setup:** one-click in-app ONNX model download (~148 MB, SHA-256 verified) or via CLI `photo-cutter fetch-models`.

## Requirements

- **Prebuilt Releases:** Self-contained for Linux (`.AppImage`), Windows (`.zip` with `onnxruntime.dll`), and macOS arm64 (`.tar.gz` with `libonnxruntime.dylib`). Optional `pdftoppm` (`poppler-utils`) is used when importing `.pdf` files.
- **Building from Source:** Rust stable toolchain + [ONNX Runtime 1.31+](https://github.com/microsoft/onnxruntime/releases) shared library (`libonnxruntime.so` / `onnxruntime.dll` / `libonnxruntime.dylib`). On Debian/Ubuntu Linux:

```bash
sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev poppler-utils
```

## Build & Package

```bash
cargo build --release
cargo test
# Run local ONNX SAM 2.1 + orientation tests (requires libonnxruntime + downloaded models):
cargo test -- --ignored
```

Package a portable Linux AppImage:

```bash
./scripts/build_appimage.sh
# Optional: bundle ONNX weights inside the AppImage
BUNDLE_MODELS=1 ./scripts/build_appimage.sh
```

Automated builds for Linux (`.AppImage`), Windows (`.zip`), and macOS (`arm64` `.tar.gz`) are configured in [.github/workflows/release.yml](.github/workflows/release.yml).

## Offline ONNX Models

The five ONNX files (`vision_encoder_int8.onnx`, `vision_encoder_int8.onnx_data`, `prompt_encoder_mask_decoder.onnx`, `prompt_encoder_mask_decoder.onnx_data`, `orientation_model_v2.onnx`) can be downloaded directly from the in-app banner or once via CLI:

```bash
photo-cutter fetch-models
# Or target a custom directory:
photo-cutter fetch-models --model-dir /path/to/models
```

Model search order: `--model-dir` → `PHOTO_CUTTER_MODEL_DIR` → `<exe_dir>/models/` → `<exe_dir>/../share/photo-cutter/models/` → `./models/` → `~/.cache/photo-cutter/models/`.

## CLI Usage

```bash
photo-cutter [dir]
photo-cutter --dir /path/to/scans --output /path/to/scans_output --auto-start
photo-cutter --dir /path/to/scans --headless-export
```

Key flags: `--dir`, `--output`, `--state-dir`, `--model-dir`, `--port`, `--server` / `--no-browser`, `--auto-start`, `--headless-export`, `--help`.

## Keyboard Shortcuts

| Context | Shortcut | Action |
| :--- | :--- | :--- |
| **Mesa de Contato** | `← → ↑ ↓` | Navigate crops |
| **Mesa de Contato** | `Enter` | Approve scan & advance to next pending |
| **Mesa de Contato** | `Double-Click` / `F` | Open scan in Focused Editor |
| **Mesa de Contato** | `Q` / `E` | Rotate crop `−90°` / `+90°` |
| **Mesa de Contato** | `C` / `Space` | Open Before/After Compare modal |
| **Mesa de Contato** | `Del` / `Ctrl+Z` | Delete crop / Undo |
| **Editor Focado** | `V` / `H` / `Space` | Select / Pan mode |
| **Editor Focado** | `A` / `Shift + Drag` | Add centered box / draw new box |
| **Editor Focado** | `D` / `M` | Duplicate box / Merge selected boxes |
| **Editor Focado** | `S` / `Shift + S` | Split box Vertically (left/right) / Horizontally (top/bottom) |
| **Editor Focado** | `[` `]` (`Shift + [` `]`) | Fine tilt `±0.5°` (`±0.1°`) |
| **Editor Focado** | `G` / `P` / `R` | Toggle 3×3 grid / Crops strip / Re-detect AI |
| **Editor Focado** | `Ctrl+Z` / `Ctrl+Shift+Z` | Undo / Redo |
| **Editor & Comparar** | `+` / `-` / `0` / `Wheel` | Zoom in / out / fit |

## Third-Party Components & Credits

- **Fabric.js 5.3.0** (`static/vendor/fabric.min.js`) — MIT License.
- **IBM Plex Sans & IBM Plex Mono** (`static/fonts/`) — SIL Open Font License 1.1.
- **SAM 2.1 Hiera-Tiny ONNX** (downloaded on demand via Hugging Face `onnx-community/sam2.1-hiera-tiny-ONNX`) — Apache-2.0 License.
- **Deep Image Orientation Detection v2** (`duartebarbosadev/deep-image-orientation-detection`) — downloaded on demand.
- Workflow & model selection inspired by [`madnex/scansplitter`](https://github.com/Madnex/ScanSplitter).

## License

Licensed under **GNU GPL v3.0 or later** (`GPL-3.0-or-later`). See [LICENSE](LICENSE).
