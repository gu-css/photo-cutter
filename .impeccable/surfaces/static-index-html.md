---
version: 1
slug: "static-index-html"
primary_target: "static/index.html"
related_targets: ["static/styles.css","static/app.js"]
---

# Surface Brief — Photo Cutter Studio

- **Mode:** Operate
- **Target:** `static/index.html`, `static/styles.css`, `static/app.js`
- **Audience & Job:** People digitizing batches of 50–100+ multi-photo flatbed scans and multi-page PDFs who want to inspect extracted crops at large scale on a neutral mat, spot 1px white scanner slivers or wrong rotations in seconds, approve clean scans in bulk, open an unobstructed full-screen scan editor only for exceptions, and export full-resolution JPG/PNG/TIFF with DPI, ICC, filename prefix, and EXIF original date.
- **Constraints:** 100% offline local webview (zero external CDN requests), pt-BR copy, fixed local Axum API with `X-Photo-Cutter: 1` CSRF header, Fabric.js OBB editing, light/neutral/dark surface switcher (`Claro`, `Neutro`, `Escuro`).

## Direction contract

- **THESIS:** Archival Swiss proof bench where the default workspace is a full-bleed Contact Sheet of extracted photo crops scaled smoothly by a live density slider, rejecting the cramped permanent 3-column scanner-sheet editor and pill-heavy dark-mode SaaS template.
- **OWN-WORLD:** Warm archival rag paper shell (`#F4F3EF`, `#D8D5CD` 1px hairlines, ink `#181818` / `#52504B`) paired with a 3-way photographic proof mat (`Claro` `#ECEAE4` with `#2E2E2E` proof backing so white slivers always show, `Neutro` ANSI-18% `#303030`, `Escuro` matte `#171717`), single cobalt selection hairline (`#2563EB` / `#60A5FA`), isolated terracotta destructive action (`#C84B31`), IBM Plex Sans / Helvetica Neue + IBM Plex Mono tabular figures, zero shadows, zero pills, zero marketing cards.
- **STORY:** User opens a folder (or downloads AI models in one click from a quiet top notice), immediately sees all extracted photo crops across the batch on a neutral proof mat, scales them live to verify edges and orientation, approves clean scans or rotates crops inline, double-clicks any exception into an unobstructed full-screen scan editor with contextual geometry tools and toggleable 3×3 alignment grid (`G`), previews before/after restoration with a native range slider, and exports with prefix + EXIF date + one-click open output folder.
- **FIRST VIEWPORT:** Single 44px topbar (`Photo Cutter`, folder button with scan count, segmented filter `Todos / Pendentes / Aprovadas`, 3-tone mat switcher `Claro · Neutro · Escuro`, continuous `Escala` slider, `?` shortcuts popover, `Exportar`), a 2px continuous pipeline progress line right beneath it, and the full-height Contact Sheet grid (`4+` adaptive columns controlled by `Escala`) where the active crop wears a crisp 2px cobalt outline and a quiet inline action bar (`Girar`, `Comparar`, `Ajustar corte`, `Aprovar`, isolated `Excluir`).
- **FORM:** Prova de Bancada Suíça (candidate 6 of 7 grounded directions; `seed:afb796ddde3d73f8`). Raised with real toggleable alignment grid (`G`), concise tabular readouts, and single continuous pipeline progress line. Chosen sketch: `.impeccable/mocks/decision/assigned.html`.
- **FINISH:** unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance.
