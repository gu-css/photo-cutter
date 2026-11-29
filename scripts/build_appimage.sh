#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

echo "==> [1/4] Building photo-cutter (release)..."
cargo build --release

APPDIR="$ROOT_DIR/target/AppDir"
DIST_DIR="$ROOT_DIR/dist"
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/lib" "$APPDIR/usr/share/icons/hicolor/scalable/apps" "$DIST_DIR"

echo "==> [2/4] Staging AppDir..."
cp "$ROOT_DIR/target/release/photo-cutter" "$APPDIR/usr/bin/photo-cutter"
chmod +x "$APPDIR/usr/bin/photo-cutter"

# Bundle libonnxruntime.so alongside the binary if found in ORT_LIB_DIR or on the host
ORT_LIB=""
if [[ -n "${ORT_LIB_DIR:-}" ]]; then
    for candidate in \
        "$ORT_LIB_DIR/libonnxruntime.so" \
        "$ORT_LIB_DIR/libonnxruntime.so."*; do
        if [[ -f "$candidate" ]]; then
            ORT_LIB="$candidate"
            break
        fi
    done
fi
if [[ -z "$ORT_LIB" ]]; then
    for candidate in \
        "${ORT_DYLIB_PATH:-}" \
        "$HOME/.cache/photo-cutter/lib/libonnxruntime.so" \
        "$HOME/.local/share/pipx/venvs/scansplitter/lib/python3.13/site-packages/onnxruntime/capi/libonnxruntime.so.1.32.0" \
        "$HOME/.local/share/pipx/venvs/scansplitter/lib/python3.12/site-packages/onnxruntime/capi/libonnxruntime.so"*; do
        if [[ -n "$candidate" && -f "$candidate" ]]; then
            ORT_LIB="$candidate"
            break
        fi
    done
fi

if [[ -n "$ORT_LIB" ]]; then
    echo "    Bundling ONNX Runtime: $ORT_LIB"
    cp -L "$ORT_LIB" "$APPDIR/usr/lib/libonnxruntime.so"
    ORT_DIR="$(dirname "$ORT_LIB")"
    if [[ -f "$ORT_DIR/libonnxruntime_providers_shared.so" ]]; then
        cp -L "$ORT_DIR/libonnxruntime_providers_shared.so" "$APPDIR/usr/lib/"
    fi
elif [[ "${REQUIRE_ORT:-0}" == "1" ]]; then
    echo "ERROR: REQUIRE_ORT=1 is set, but libonnxruntime.so* was not found (checked ORT_LIB_DIR=${ORT_LIB_DIR:-<unset>}, ORT_DYLIB_PATH=${ORT_DYLIB_PATH:-<unset>}, and host fallback paths)." >&2
    exit 1
fi

# Optionally bundle local ONNX models if BUNDLE_MODELS=1
if [[ "${BUNDLE_MODELS:-0}" == "1" ]]; then
    mkdir -p "$APPDIR/usr/bin/models"
    for m_dir in \
        "$HOME/.cache/photo-cutter/models" \
        "$HOME/.local/share/pipx/venvs/scansplitter/lib/python3.13/site-packages/scansplitter/model_cache"; do
        if [[ -f "$m_dir/vision_encoder_int8.onnx" ]]; then
            echo "    Bundling ONNX models from $m_dir..."
            cp "$m_dir"/*.onnx "$APPDIR/usr/bin/models/"
            if compgen -G "$m_dir/*.onnx_data" >/dev/null; then
                cp "$m_dir"/*.onnx_data "$APPDIR/usr/bin/models/"
            fi
            break
        fi
    done
fi

cat > "$APPDIR/photo-cutter.desktop" << 'EOF'
[Desktop Entry]
Type=Application
Name=Photo Cutter
Comment=High-performance flatbed scan splitter with SAM 2.1 & Darkroom Studio UI
Exec=photo-cutter
Icon=photo-cutter
Categories=Graphics;Photography;
Terminal=false
EOF

cat > "$APPDIR/photo-cutter.svg" << 'EOF'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="64" height="64">
  <rect width="64" height="64" rx="14" fill="#09090b"/>
  <rect x="10" y="10" width="44" height="44" rx="6" fill="none" stroke="#3b82f6" stroke-width="3"/>
  <line x1="32" y1="10" x2="32" y2="54" stroke="#f4f4f5" stroke-width="2" stroke-dasharray="4 3"/>
  <line x1="10" y1="32" x2="54" y2="32" stroke="#f4f4f5" stroke-width="2" stroke-dasharray="4 3"/>
  <circle cx="32" cy="32" r="4" fill="#10b981"/>
</svg>
EOF
cp "$APPDIR/photo-cutter.svg" "$APPDIR/usr/share/icons/hicolor/scalable/apps/photo-cutter.svg"

PY_BIN="python3"
if [[ -x "$ROOT_DIR/.venv/bin/python" ]]; then
    PY_BIN="$ROOT_DIR/.venv/bin/python"
fi
"$PY_BIN" - "$APPDIR/photo-cutter.png" << 'PYEOF'
import sys
from PIL import Image, ImageDraw

img = Image.new("RGBA", (256, 256), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
d.rounded_rectangle((0, 0, 255, 255), radius=56, fill="#09090b")
d.rounded_rectangle((40, 40, 215, 215), radius=24, outline="#3b82f6", width=12)
for p in range(44, 212, 28):
    d.line((128, p, 128, min(212, p + 16)), fill="#f4f4f5", width=8)
    d.line((p, 128, min(212, p + 16), 128), fill="#f4f4f5", width=8)
d.ellipse((112, 112, 144, 144), fill="#10b981")
img.save(sys.argv[1], "PNG")
PYEOF
cp "$APPDIR/photo-cutter.png" "$APPDIR/.DirIcon"

cat > "$APPDIR/AppRun" << 'EOF'
#!/usr/bin/env bash
HERE="$(dirname "$(readlink -f "${0}")")"
export LD_LIBRARY_PATH="${HERE}/usr/lib:${LD_LIBRARY_PATH:-}"
export WEBKIT_DISABLE_DMABUF_RENDERER="${WEBKIT_DISABLE_DMABUF_RENDERER:-1}"
if [[ -f "${HERE}/usr/lib/libonnxruntime.so" && -z "${ORT_DYLIB_PATH:-}" ]]; then
    export ORT_DYLIB_PATH="${HERE}/usr/lib/libonnxruntime.so"
fi
exec "${HERE}/usr/bin/photo-cutter" "$@"
EOF
chmod +x "$APPDIR/AppRun"

echo "==> [3/4] Fetching or locating appimagetool..."
APPIMAGETOOL=""
if command -v appimagetool >/dev/null 2>&1; then
    APPIMAGETOOL="$(command -v appimagetool)"
elif [[ -x "$ROOT_DIR/target/appimagetool-x86_64.AppImage" ]]; then
    APPIMAGETOOL="$ROOT_DIR/target/appimagetool-x86_64.AppImage"
else
    echo "    Downloading official appimagetool-x86_64.AppImage..."
    curl -fsSL -o "$ROOT_DIR/target/appimagetool-x86_64.AppImage" \
        "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage"
    chmod +x "$ROOT_DIR/target/appimagetool-x86_64.AppImage"
    APPIMAGETOOL="$ROOT_DIR/target/appimagetool-x86_64.AppImage"
fi

OUTPUT_APPIMAGE="$DIST_DIR/Photo_Cutter-x86_64.AppImage"
TMP_APPIMAGE="${OUTPUT_APPIMAGE}.tmp.$$"
echo "==> [4/4] Packaging $OUTPUT_APPIMAGE..."
ARCH=x86_64 "$APPIMAGETOOL" --appimage-extract-and-run --no-appstream "$APPDIR" "$TMP_APPIMAGE"
chmod +x "$TMP_APPIMAGE"
mv -f "$TMP_APPIMAGE" "$OUTPUT_APPIMAGE"

echo "==> Done! AppImage ready at: $OUTPUT_APPIMAGE"
ls -lh "$OUTPUT_APPIMAGE"
