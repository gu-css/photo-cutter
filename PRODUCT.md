# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

People digitizing physical family or archival photo collections on a flatbed scanner (50–100+ multi-photo scans or multi-page PDFs per batch). They work on desktop in varying ambient light—sometimes bright daylight, sometimes dim rooms—and need to inspect edges for leftover white scanner slivers, verify photo orientation, fix occasional detection errors, and export clean full-resolution files with accurate metadata.

## Product Purpose

Photo Cutter is a 100% offline local desktop application (Rust + wry WebView) that automatically detects, deskews, orients, and extracts individual photographs from multi-photo flatbed scans and multi-page PDFs. Success means reviewing an entire batch quickly—spotting leftover white slivers or wrong crops at a glance—fixing only the handful of scans that need manual adjustment, and exporting full-resolution JPG, PNG, or TIFF photos preserving DPI, ICC profiles, optional filename prefixes, and EXIF original dates.

## Positioning

Unlike manual cropping tools or simple threshold splitters that clip white skies or leave thin white scanner borders, Photo Cutter combines SAM 2.1 segmentation, neural orientation detection, and Theil-Sen deskewing locally on-device—supporting both white scanner lids and dark/black cardboard backgrounds—paired with a hybrid workflow where the user inspects large extracted photo crops across the whole batch first and only opens a focused full-screen scan editor when a box needs manual surgery.

## Operating Context

- Desktop window (embedded local web app on `127.0.0.1`) used for long archival scanning sessions.
- Primary workflow is **hybrid**:
  1. **Batch Contact Sheet (default view after opening a folder):** view large cropped photo previews across the batch to immediately catch thin white scanner slivers, wrong rotations, or split/merged crops; approve scans, rotate ±90°, inspect before/after enhancement, or jump straight into focused editing for any scan that needs adjustment.
  2. **Focused Scan Editor (on-demand):** full-width unobstructed flatbed canvas (no cramped permanent three-column panels or persistent badge clutter) for manual box creation, splitting, merging, duplication, fine tilt (`±0.5°`, `±0.1°`, `0°`), and edge margin tweaking (`±2 px`), with clear edge inspection without squinting at tiny sidebar thumbnails.
- Lighting varies across sessions: users switch between light, balanced neutral, and dark working surfaces to judge colors and detect white slivers reliably under bright daylight or dim rooms.
- First-run / missing-models setup happens in-app with one click (`POST /api/models/fetch`, ~148 MB ONNX models) with zero terminal required.

## Capabilities and Constraints

- **Backend API (fixed local HTTP contract):** `/api/health`, `/api/models/status`, `/api/models/fetch`, `/api/project/pick-dir`, `/api/project/open`, `/api/project/open-output`, `/api/queue/start`, `/api/queue/stop`, `/api/scans`, `/api/scans/:id/preview`, `/api/scans/:id/boxes`, `/api/scans/:id/reset`, `/api/export`.
- **Security & Offline constraints:** 100% offline (no external CDNs or web fonts fetched at runtime; any custom font must be self-hosted or system-based), all mutating requests send `X-Photo-Cutter: 1`, debounced box saves flush before scan switches, Fabric.js (`static/vendor/fabric.min.js`) handles OBB manipulation.
- **Supported inputs:** JPG, PNG, TIFF, WebP, and multi-page PDFs (300 DPI cached via `pdftoppm`), light or dark scanner beds.
- **Export features:** JPG/PNG/TIFF, scope (`approved`, `all`, `selected`), optional `filename_prefix`, optional `exif_date` (`DateTimeOriginal`), border inset (`0–12 px`), sharpen, auto-levels, restore color, live client-side before/after comparison preview, error reporting, and one-click open output folder.
- **Language:** Portuguese (pt-BR).

## Brand Commitments

- Name: **Photo Cutter**.
- Plain, functional Portuguese interface labels without marketing fluff, decorative badges, or SaaS feature cards.

## Evidence on Hand

- Automated Rust test suite (`cargo test` and `cargo test -- --ignored` for local ONNX SAM 2.1 + orientation sessions).

## Product Principles

1. **The photograph is the only hero:** UI chrome recedes into neutral, non-distracting surfaces so photo colors and 1px white border slivers are unmistakable.
2. **Review crops first, edit scans by exception:** Default to a spacious batch contact sheet of extracted crops; open the full-screen flatbed canvas only when a scan actually needs manual correction.
3. **Progressive disclosure over persistent clutter:** Keep advanced geometry, queue controls, shortcuts, and export options out of the way until invoked or a crop is actively selected.
4. **Adapt to ambient light:** Provide first-class Light, Neutral, and Dark working surfaces so both daylight desk work and darkroom inspection stay comfortable and color-accurate.
5. **Fast keyboard-driven flow with instant feedback:** Every common triage and adjustment action works by keyboard or one click without modal interruption unless focus is genuinely required.
