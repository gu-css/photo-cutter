---
name: Photo Cutter
description: Prova de Bancada Suíça — 100% offline archival flatbed photo proof bench with three ambient-light mat tones, 1px hairline grids, and sharp 0px rectilinear geometry.
colors:
  shell-bg: "#F4F3EF"
  shell-surface: "#ECEAE3"
  shell-hover: "#E5E2D9"
  shell-border: "#D8D5CD"
  shell-ink: "#1A1917"
  shell-ink-2: "#504D47"
  shell-muted: "#5C5952"
  mat-bg: "#303030"
  mat-surface: "#262626"
  mat-cell-selected: "#383838"
  mat-grid-line: "#444444"
  mat-ink: "#F4F3EF"
  mat-ink-2: "#C7C4BC"
  mat-muted: "#B8B5AD"
  print-backing: "#222222"
  mat-light-bg: "#E8E5DD"
  mat-light-surface: "#F4F3EF"
  mat-light-grid-line: "#CFCBC1"
  mat-light-print-backing: "#2C2C2C"
  shell-dark-bg: "#1C1C1B"
  shell-dark-surface: "#252523"
  shell-dark-border: "#30302E"
  mat-dark-bg: "#121212"
  mat-dark-print-backing: "#0A0A0A"
  accent: "#2563EB"
  accent-hover: "#1D4ED8"
  accent-ink: "#FFFFFF"
  accent-on-mat: "#60A5FA"
  approve-bg: "#1E6B43"
  approve-hover: "#175434"
  status-ok: "#9FD3A8"
  status-pending: "#F2C97D"
  status-queued: "#B8B5AD"
  danger: "#F28B76"
  danger-bg: "#261B18"
  danger-border: "#69362C"
  danger-shell: "#B83B24"
  warn-bg: "#2B2418"
  warn-border: "#6B532B"
  warn-ink: "#F2C97D"
  slider-track-color: "#C7C3B8"
  slider-fill-color: "#1A1917"
  slider-thumb-color: "#1A1917"
typography:
  display:
    fontFamily: "'IBM Plex Sans', 'Helvetica Neue', 'Liberation Sans', 'Noto Sans', system-ui, sans-serif"
    fontSize: "24px"
    fontWeight: 600
    lineHeight: 1.2
    letterSpacing: "-0.02em"
  title:
    fontFamily: "'IBM Plex Sans', 'Helvetica Neue', 'Liberation Sans', 'Noto Sans', system-ui, sans-serif"
    fontSize: "14px"
    fontWeight: 600
    lineHeight: 1.45
    letterSpacing: "0em"
  body:
    fontFamily: "'IBM Plex Sans', 'Helvetica Neue', 'Liberation Sans', 'Noto Sans', system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.45
    letterSpacing: "0em"
  control:
    fontFamily: "'IBM Plex Sans', 'Helvetica Neue', 'Liberation Sans', 'Noto Sans', system-ui, sans-serif"
    fontSize: "12px"
    fontWeight: 500
    lineHeight: 1.3
    letterSpacing: "0em"
  label:
    fontFamily: "'IBM Plex Mono', 'Liberation Mono', ui-monospace, monospace"
    fontSize: "11.5px"
    fontWeight: 400
    lineHeight: 1.3
    letterSpacing: "0em"
    fontFeature: "tnum"
rounded:
  none: "0px"
spacing:
  xs: "4px"
  sm: "6px"
  md: "10px"
  lg: "16px"
  xl: "32px"
  topbar: "44px"
  loupe: "260px"
  cell-min: "300px"
components:
  button-primary:
    backgroundColor: "{colors.accent}"
    textColor: "{colors.accent-ink}"
    typography: "{typography.control}"
    rounded: "{rounded.none}"
    padding: "0 12px"
    height: "28px"
  button-primary-hover:
    backgroundColor: "{colors.accent-hover}"
  button-approve:
    backgroundColor: "{colors.approve-bg}"
    textColor: "{colors.accent-ink}"
    typography: "{typography.control}"
    rounded: "{rounded.none}"
    padding: "0 12px"
    height: "28px"
  button-approve-hover:
    backgroundColor: "{colors.approve-hover}"
  button-secondary:
    backgroundColor: "{colors.shell-bg}"
    textColor: "{colors.shell-ink}"
    typography: "{typography.control}"
    rounded: "{rounded.none}"
    padding: "0 10px"
    height: "28px"
  button-danger-dock:
    backgroundColor: "transparent"
    textColor: "{colors.danger-shell}"
    typography: "{typography.control}"
    rounded: "{rounded.none}"
    padding: "0 9px"
    height: "28px"
  segmented-tab:
    backgroundColor: "{colors.shell-surface}"
    textColor: "{colors.shell-muted}"
    typography: "{typography.control}"
    rounded: "{rounded.none}"
    padding: "4px 10px"
    height: "28px"
  segmented-tab-active:
    backgroundColor: "{colors.shell-bg}"
    textColor: "{colors.shell-ink}"
  sheet-cell:
    backgroundColor: "{colors.mat-bg}"
    textColor: "{colors.mat-ink}"
    rounded: "{rounded.none}"
    padding: "14px 16px 10px"
  sheet-cell-selected:
    backgroundColor: "{colors.mat-cell-selected}"
  input-field:
    backgroundColor: "{colors.shell-surface}"
    textColor: "{colors.shell-ink}"
    typography: "{typography.control}"
    rounded: "{rounded.none}"
    padding: "0 10px"
    height: "30px"
---

# Design System: Photo Cutter

## Overview

**Creative North Star: "Prova de Bancada Suíça"**

Photo Cutter is a 100% offline desktop archival workbench for reviewing and correcting multi-photo flatbed scans and multi-page PDFs. The visual system treats the browser viewport as a calibrated proof bench: warm archival rag paper (`#F4F3EF`) holds the chrome shell, while the full-bleed working stage switches smoothly across three calibrated photographic mats (`Claro`, `Neutro`, and `Escuro`) so 1px white scanner slivers and subtle color casts are unmistakable in any ambient light.

All decoration is stripped away to keep the scanned photograph as the sole hero. Surfaces sit flush against 1px structural hairlines with zero drop shadows, zero border-radius (`0px`), and zero pill badges. Controls appear at compact precision scale (`26px`–`30px` heights, `44px` topbar and bottom dock) and reveal crop-level actions progressively on hover, focus, or selection.

**Key Characteristics:**
- **Calibrated dual-zone architecture:** Warm paper shell (`--shell-bg`) separated by a 1px hairline from the photographic proof mat (`--mat-bg`).
- **Three ambient mat tones (`data-tone`):** `Claro` (`light`), `Neutro` (`neutral`, ANSI-18% grey default), and `Escuro` (`dark`) switchable in one click without changing functional semantics.
- **Rectilinear 0px Swiss grid:** Zero `border-radius`, zero ambient shadows, and 1px hairline grid gutters (`gap: 1px` over `--mat-grid-line`).
- **Single-accent discipline:** Cobalt (`#2563EB` / `#60A5FA`) reserved exclusively for active selection, primary action, and keyboard focus; archival green (`#1E6B43`) reserved for scan approval; terracotta (`#B83B24` / `#F28B76`) isolated for destructive crop deletion.
- **100% offline typography:** Local system stacks (`IBM Plex Sans` / `Helvetica Neue` + `IBM Plex Mono` with `tabular-nums`) with zero external font or CDN requests.

## Colors

The palette pairs warm archival paper chrome with neutral calibrated proof mats and strictly rationed functional accents, defined natively as CSS custom properties in `static/styles.css`.

### Primary
- **Cobalt Calibration** (`--accent`, `#2563EB`): Primary action buttons (`Exportar`, `Baixar modelos IA`, `Abrir pasta`, active crop `Ajustar corte`), active dock tool (`Selecionar`), progress bar fill, range input `accent-color`, text selection highlight, and `:focus-visible` outlines. Hover shifts to `--accent-hover` (`#1D4ED8`) with `--accent-ink` (`#FFFFFF`) text.
- **Mat Cobalt Selection** (`--accent-on-mat`, `#60A5FA` on Neutro/Escuro; `#1D4ED8` on Claro): 2px solid outline around the active `.cell-print` frame on the proof mat so selection stays legible across dark and light mats.

### Secondary
- **Archival Approval Green** (`--approve-bg`, `#1E6B43`; hover `--approve-hover`, `#175434`): Dedicated exclusively to the focused editor topbar approval action (`Aprovar & Próxima ↵`).
- **Terracotta Danger & Amber Warning** (`--danger-shell`, `#B83B24`; `--danger`, `#F28B76` on dark mats; `--warn-ink`, `#F2C97D` / `#7A4406`): Isolated destructive actions (`Excluir` crop, export error list) and non-blocking editor detection warning chips (`.warn-pill`).

### Neutral & Three-Tone Surface System (`body[data-tone]`)

The shell and proof mat adapt independently across three ambient-light modes (`neutral` default on `:root`, `light` via `body[data-tone="light"]`, and `dark` via `body[data-tone="dark"]`):

| CSS Token | `Claro` (`data-tone="light"`) | `Neutro` (default `:root`) | `Escuro` (`data-tone="dark"`) | Role |
| :--- | :--- | :--- | :--- | :--- |
| `--shell-bg` | `#F4F3EF` (inherited) | `#F4F3EF` | `#1C1C1B` | Topbar, dock, loupe, dialogs, empty view |
| `--shell-surface` | `#ECEAE3` (inherited) | `#ECEAE3` | `#252523` | Inactive tabs, inputs, banners, loupe cards |
| `--shell-hover` | `#E5E2D9` (inherited) | `#E5E2D9` | `#2E2E2B` | Shell button/tab hover surface |
| `--shell-border` | `#D8D5CD` (inherited) | `#D8D5CD` | `#30302E` | 1px shell hairlines and dividers |
| `--shell-ink` | `#1A1917` (inherited) | `#1A1917` | `#F2F1EC` | Primary shell copy and active tone pill |
| `--shell-ink-2` | `#504D47` (inherited) | `#504D47` | `#B8B5AD` | Secondary shell labels and readouts |
| `--shell-muted` | `#5C5952` (inherited) | `#5C5952` | `#A6A39B` | Muted counts, placeholders, field hints |
| `--mat-bg` | `#E8E5DD` | `#303030` | `#121212` | Proof mat & Fabric.js canvas background |
| `--mat-surface` | `#F4F3EF` | `#262626` | `#1E1E1C` | Cell hover background & inline action buttons |
| `--mat-cell-selected` | `#DEDAD0` | `#383838` | `#1C1C1B` | Active selected contact-sheet cell surface |
| `--mat-grid-line` | `#CFCBC1` | `#444444` | `#2A2A28` | 1px contact-sheet gutter & scrollbars |
| `--mat-ink` | `#1A1917` | `#F4F3EF` | `#F2F1EC` | Filenames and action labels on mat |
| `--mat-ink-2` | `#4E4B45` | `#C7C4BC` | `#B8B5AD` | Hover border accent on `.cell-act` |
| `--mat-muted` | `#59564F` | `#B8B5AD` | `#A6A39B` | Crop dimensions & empty filter copy on mat |
| `--print-backing` | `#2C2C2C` | `#222222` | `#0A0A0A` | Backing frame behind `.crop-canvas` |
| `--print-pad` | `6px` | `0px` | `0px` | 6px dark proof mat inset in Claro mode |
| `--status-ok` | `#1B6535` | `#9FD3A8` | `#9FD3A8` | `✓ Aprovado` status text on mat |
| `--status-pending` | `#8A4B08` | `#F2C97D` | `#F2C97D` | `Pendente` status text on mat |
| `--status-queued` | `#59564F` | `#B8B5AD` | `#B8B5AD` | Queued / processing status text on mat |
| `--danger` | `#B83B24` | `#F28B76` | `#F28B76` | Destructive crop action text on mat |
| `--danger-bg` | `#FAF3F1` | `#261B18` | `#261B18` | Destructive crop action surface |
| `--danger-border` | `#DFB5AB` | `#69362C` | `#69362C` | Destructive crop action 1px border |
| `--warn-bg` | `#FBF4E4` | `#2B2418` | `#2B2418` | `.warn-pill` background |
| `--warn-border` | `#D9BF82` | `#6B532B` | `#6B532B` | `.warn-pill` 1px border |
| `--warn-ink` | `#7A4406` | `#F2C97D` | `#F2C97D` | `.warn-pill` text |
| `--slider-track-color` | `#C7C3B8` (inherited) | `#C7C3B8` | `#4A4945` | Native `.swiss-range` unfilled track |
| `--slider-fill-color` | `#1A1917` (inherited) | `#1A1917` | `#F2F1EC` | Native `.swiss-range` filled track |
| `--slider-thumb-color` | `#1A1917` (inherited) | `#1A1917` | `#F2F1EC` | Native `.swiss-range` square thumb |

### Named Rules
**The White-Sliver Backing Rule.** Every cropped print frame (`.cell-print`) sits on `--print-backing`, and in `Claro` mode (`data-tone="light"`) enforces `--print-pad: 6px` of `#2C2C2C` backing so 1px white scanner border slivers remain immediately visible against a light workbench.
**The Rationed Cobalt Rule.** `--accent` (`#2563EB`) is strictly confined to primary actions, active selection outlines, progress fills, and keyboard focus rings—never decorative fills or background washes.

## Typography

**Display & UI Font (`--font-ui`):** `'IBM Plex Sans', 'Helvetica Neue', 'Liberation Sans', 'Noto Sans', system-ui, sans-serif`
**Mono / Technical Font (`--font-mono`):** `'IBM Plex Mono', 'Liberation Mono', ui-monospace, monospace`

**Character:** Crisp Swiss grotesque pairing using zero external font requests (100% offline system/installed stacks) with tabular monospaced figures (`font-variant-numeric: tabular-nums`) on every dimension, angle, zoom percentage, scan counter, and keyboard shortcut badge.

### Hierarchy
- **Display** (`600`, `24px`, `line-height: 1.2`, `letter-spacing: -0.02em`, `text-wrap: balance`): Empty-state hero heading (`.empty-inner h1`).
- **Title** (`600`, `14px`, `line-height: 1.45`): Modal dialog headers (`.modal-header h2`).
- **Body** (`400`, `13px`, `line-height: 1.45`, `-webkit-font-smoothing: antialiased`): Root document body, empty-state description (`max-width: 56ch`), brand mark label (`600` weight, `-0.01em`), and popover heading (`600` weight).
- **Control** (`400`–`600`, `12px`, `line-height: 1.3`–`1.45`): Toolbar buttons, segmented tabs (`600` when active), modal inputs, cell filenames, toast notifications, and editor dock tools.
- **Label / Tabular Readout** (`400`–`600`, `11.5px`, `line-height: 1.3`): `.mono` tabular dimensions, folder/tab counters, inline `.cell-act` buttons, status indicators, keyboard `<kbd>` tags, `.warn-pill`, and `.compare-label` overlays (`600`).

### Named Rules
**The Tabular Numerals Rule.** Every numerical readout that updates live or aligns in grids (`.mono` on counts, dimensions `W×H`, tilt angles `±0.1°`, zoom `%`, EXIF date inputs, and `<kbd>` hints) must use `--font-mono` with `font-variant-numeric: tabular-nums`.

## Layout

Photo Cutter occupies `100vh` (`overflow: hidden` on `html, body` and `.shell`) as a three-mode single-window workstation toggled by `body[data-view="empty" | "sheet" | "editor"]`.

- **Persistent Topbar (`.topbar`):** Fixed `44px` height, `0 16px` horizontal padding, `12px` flex gap (`10px` inside control groups), anchored above a `2px` continuous pipeline/approval progress bar (`.progress-line`).
- **Optional Model Notice (`.model-banner`):** Full-width `6px 16px` strip between the progress bar and workspace when AI models are missing.
- **Contact Sheet Grid (`.view-sheet` / `.contact-sheet-grid`):** Full-bleed scrollable mat using CSS Grid `repeat(auto-fill, minmax(var(--cell-min, 300px), 1fr))` with `gap: 1px` exposing `--mat-grid-line`. The topbar `Escala` slider (`180`–`480`, step `10`, default `300`) updates `--cell-min` live; cells enforce `min-height: calc(var(--cell-min, 300px) * 0.92)` and images scale to `max-height: calc(var(--cell-min, 300px) * 0.72)`.
- **Focused Scan Editor (`.view-editor`):** Column flex container with `.editor-stage-wrap` (`flex: 1 1 auto`) housing the full-width Fabric.js canvas (`.canvas-container`), an optional `260px` right-hand crop inspection sidebar (`.editor-loupe-strip`), and a wrapping `min-height: 44px` bottom tool dock (`.editor-dock`, `padding: 6px 14px`, `gap: 10px`).
- **Responsive Breakpoints:**
  - `max-width: 960px`: Hides `.scale-ctl`, the brand text label (`.brand > span:not(.logo-mark)`), and `.tb-sep` dividers to preserve primary navigation.
  - `max-width: 720px`: Tightens `.topbar` padding to `0 8px` (`gap: 6px`), hides `.mat-switch`, `#btn-shortcuts`, `#btn-queue-action`, and `.tb-folder`, tightens `.seg button` padding (`5px 7px`), and stacks `.modal-grid-2` to `1fr`.

## Elevation & Depth

Photo Cutter is **strictly flat**—there are **zero drop shadows** (`box-shadow`) anywhere in the stylesheet. Depth, hierarchy, and focus are established purely through:
1. **Surface tonal separation:** Warm paper shell (`--shell-bg`) vs. recessed `--shell-surface` vs. deep photographic `--mat-bg`.
2. **1px structural hairlines:** `1px solid var(--shell-border)` on toolbars, docks, inputs, buttons, and cards; `1px` grid gutters (`--mat-grid-line`) on the contact sheet and shortcuts table.
3. **High-contrast focus & active rings:** `2px solid var(--accent)` (`outline-offset: 2px`) for `:focus-visible`, `2px solid var(--accent-on-mat)` (`outline-offset: 0`) for selected prints, `inset 0 -2px 0 var(--accent)` for the active segmented tab underline, and `border-left: 3px solid var(--accent)` on `.toast`.
4. **Native modal backdrop:** `rgba(16, 16, 15, 0.62)` on `::backdrop` for `<dialog>` modals and `#shortcuts-popover`.

### Named Rules
**The Zero-Shadow Rule.** Never add `box-shadow` elevation to cards, buttons, popovers, or dialogs (only the 2px inset bottom bar on `.seg-btn.active` is permitted as a border-equivalent tab indicator). Convey layering exclusively via tonal surface shifts and 1px hairline borders.

## Shapes

Every element in the system is **strictly rectilinear (`0px` border-radius)**—from buttons, segmented switches, and modal inputs to `.warn-pill`, `.toggle-chip`, `.toast`, and custom `.swiss-range` slider tracks and square thumbs (`13px` standard, `10px` in topbar `.scale-ctl`). Borders are uniformly `1px solid`, except the geometric `.logo-mark` (`12px × 12px` square with `1.5px` outer frame and `1.5px` cobalt inner corner crop mark) and `2px` selection/focus outlines.

## Components

Controls share compact desktop ergonomics (`26px`–`30px` height), crisp 1px borders, `0px` corners, and explicit `:focus-visible` (`2px solid var(--accent)`, `outline-offset: 2px`).

### Buttons
- **Shape:** Sharp rectilinear (`0px` radius).
- **Primary (`.btn-export`, `.btn-primary`, `.btn-primary-sm`, `.btn-primary-lg`):** `--accent` (`#2563EB`) fill & 1px border, `--accent-ink` (`#FFFFFF`) text, weight `500`. Standard height `28px` (`0 12px` padding); compact `26px` (`0 10px`); empty-state hero `36px` (`0 18px`, `13px` font).
- **Hover / Focus:** Transitions immediately to `--accent-hover` (`#1D4ED8`); disabled state drops to `opacity: 0.5`.
- **Approval CTA (`.btn-approve-top`):** `--approve-bg` (`#1E6B43`) fill & border, hover `--approve-hover` (`#175434`); when already approved (`.is-approved`), shifts to `--shell-surface` with `--shell-border` and `--shell-ink-2`.
- **Secondary / Ghost / Dock (`.tb-btn`, `.tb-icon-btn`, `.dock-btn`, `.dock-icon-btn`, `.btn-flat`, `.btn-flat-sm`):** `transparent` (or `--shell-bg` on `.btn-flat*`) with `1px solid var(--shell-border)`; hover shifts to `--shell-hover`. Active dock tools (`.dock-btn.active`) invert to `--accent` fill with `--accent-ink`.
- **Isolated Destructive (`.dock-btn-danger`, `.cell-act-danger`):** Separated by extra left margin (`12px` in dock, `8px` in cell actions) using `--danger-shell` (`#B83B24`) in the shell or `--danger` / `--danger-bg` / `--danger-border` on the proof mat.

### Segmented Switches & Toggle Chips
- **Segmented Filter (`.seg` / `.seg-btn`):** Joined `28px`-tall tabs (`4px 10px` padding, collapsed shared border via `border-left: 0`) on `--shell-surface` with `--shell-muted` text. Active tab switches to `--shell-bg`, `--shell-ink`, weight `600`, and `box-shadow: inset 0 -2px 0 var(--accent)`.
- **3-Tone Mat Switcher (`.mat-switch` / `.tone-btn`):** Identical joined `28px` geometry; active `.tone-btn.on` inverts to `--shell-ink` background and `--shell-bg` text (`font-weight: 600`).
- **Toggle Chips (`.toggle-chip`):** `26px`-tall enhancement toggles in the zoom compare dialog (`--shell-surface`, active state `--accent`).

### Contact Sheet Cell (`.sheet-cell`)
- **Corner Style:** `0px` rectilinear cell inside a `1px` `--mat-grid-line` grid.
- **Background:** `--mat-bg` at rest, `--mat-surface` on hover, `--mat-cell-selected` when selected.
- **Shadow Strategy:** None; active `.cell-print` receives `outline: 2px solid var(--accent-on-mat); outline-offset: 0`.
- **Internal Padding:** `14px 16px 10px` with `10px` vertical gap, `26px` metadata footer (`.cell-foot`), and progressive `.cell-actions` bar (`opacity: 0` at rest, `opacity: 1` on hover/focus-within/selected with `transition: opacity 120ms ease-out`).

### Inputs, Checkboxes & Range Sliders
- **Text & Date Inputs (`.modal-input`):** `30px` height, `0 10px` padding, `--shell-surface` fill, `1px solid var(--shell-border)`, `--shell-muted` placeholder, `caret-color: var(--accent)`.
- **Checkboxes (`.brand-check`):** `15px × 15px` native `<input type="checkbox">` using `accent-color: var(--accent)` with `@supports not (accent-color: #2563EB)` visually-hidden CSS fallback.
- **Range Sliders (`.swiss-range`):** Native `<input type="range">` styled via CSS `progress()` (`--attr-min`, `--attr-max`, `--control-value`) with `@supports not (opacity: progress(1, 0, 100))` fallback, `3px` track (`2px` in topbar), and `13px × 13px` square thumb (`10px × 10px` in topbar).

### Navigation, Popover & Dialogs
- **Topbar & Editor Dock:** Fixed `44px` topbar with `1px solid var(--shell-border)` bottom rule and `1px × 16px` vertical `.tb-sep` dividers; editor bottom dock uses `1px solid var(--shell-border)` top rule and `1px × 18px` `.dock-sep` dividers, disabling selection-specific geometry controls via `.dock-selection-group.is-disabled` (`opacity: 0.45`).
- **Popover & Modals (`#shortcuts-popover`, `<dialog class="modal-dialog">`):** Native `[popover="auto"]` (`width: min(680px, calc(100vw - 32px))`) and native `<dialog closedby="any">` (`560px` folder, `640px` export, `980px` before/after compare), `1px solid var(--shell-border)` frame, `12px 16px` header/footer rules, `16px` body padding, and `rgba(16, 16, 15, 0.62)` backdrop.

### Signature Component: Before/After Compare Stage (`.zoom-compare-stage`)
- Split-canvas inspection dialog pairing enhancement toggle chips (`Auto-contraste`, `Restaurar cor`), `±90°` rotation, a `ew-resize` canvas (`max-height: 62vh`) on `--mat-bg` with `Original` / `Melhorada` corner labels (`#1A1917` on `#3D3B37` border), and a synchronized native `.swiss-range` scrubber (`0–100%`).

## Do's and Don'ts

### Do:
- **Do** keep every corner at `0px` (`border-radius: 0`) across buttons, inputs, dialogs, warning chips, and slider thumbs.
- **Do** preserve the `6px` `#2C2C2C` print backing (`--print-pad: 6px; --print-backing: #2C2C2C`) around crops in `Claro` mode so white scanner slivers remain inspectable.
- **Do** use `--font-mono` with `font-variant-numeric: tabular-nums` (`.mono`) on all counts, dimensions, angles, zoom levels, and keyboard shortcut badges.
- **Do** respect `@media (prefers-reduced-motion: reduce)` (`0.01ms` transitions/animations) and native HTML primitives (`<dialog closedby="any">`, `[popover="auto"]`, `accent-color`).
- **Do** keep UI copy in plain, functional Portuguese (`pt-BR`) without marketing fluff.

### Don't:
- **Don't** add `box-shadow` drop shadows, gradients, glassmorphism, or pill badges (`border-radius: 9999px`) anywhere in the shell or mat.
- **Don't** load external Google Fonts, icon packs, or CDN scripts—everything must run 100% offline.
- **Don't** place `--accent` (`#2563EB`) on secondary toolbars, metadata tags, or multiple competing buttons in the same visual group.
- **Don't** crowd the contact sheet or focused scan editor with persistent multi-column toolbars or permanently visible per-card action strips—keep `.cell-actions` progressively disclosed on hover, focus, or selection.
