/* Photo Cutter — Prova de Bancada Suíça (Contact Sheet + Focused Scan Editor) */
(() => {
  "use strict";

  const STATUS_PT_BR = {
    queued: "Na fila", reading: "Lendo imagem", segmenting: "Detectando recortes",
    orienting: "Calculando orientação", ready: "Pronto para revisão", edited: "Editado", approved: "Aprovado", error: "Erro",
  };
  const WARNING_PT_BR = {
    LOW_EDGE_CONTRAST: "Borda com baixo contraste", BORDER_CONTACT: "Encosta na borda do scan",
    OVERLAP: "Sobreposição detectada", ZERO_BOXES: "Nenhuma foto detectada", LOW_ORIENTATION_CONFIDENCE: "Baixa confiança na orientação",
  };
  const PENDING_STATUSES = new Set(["queued", "reading", "segmenting", "orienting"]);
  const TONE_KEY = "photo-cutter:tone", SCALE_KEY = "photo-cutter:sheet-scale", MAX_PREVIEWS = 6, MAX_PREVIEW_CACHE = 30;
  const $ = (id) => document.getElementById(id);
  const mkEl = (tag, cls, text) => { const n = document.createElement(tag); if (cls) n.className = cls; if (text !== undefined) n.textContent = text; return n; };

  const state = {
    view: "empty", tone: "neutral", sheetScale: 300, sheetFilter: "all", selectedSheetKey: null,
    manifest: null, currentScanId: null, proxyImg: null, scaleX: 1, scaleY: 1, renderedGen: null,
    pollTimer: null, modelPollTimer: null, saveTimer: null, pendingSave: null, toastTimer: null,
    history: new Map(), sheetUndo: [], sheetCells: new Map(),
    isSyncingCanvas: false, wasExporting: false, panMode: false, spaceHeld: false, showGrid: false, loupeOpen: false,
    modelsReady: true, modelsFetching: false, modelBannerDismissed: false,
    zoomPreview: { scanId: null, boxId: null, boxIdx: 0, splitPct: 50, autoLevels: true, restoreColor: true, origCanvas: null, enhCanvas: null, zoom: 1, panX: 0, panY: 0, dragMode: null, lastX: 0, lastY: 0 },
  };
  const canvas = new fabric.Canvas("editor-canvas", { selection: true, preserveObjectStacking: true, centeredScaling: false, stopContextMenu: true });

  function showToast(msg) {
    const t = $("toast-banner"); if (!t) return; t.textContent = msg; t.classList.remove("hidden");
    clearTimeout(state.toastTimer); state.toastTimer = setTimeout(() => t.classList.add("hidden"), 3200);
  }
  async function apiJson(url, options = {}) {
    const method = (options.method || "GET").toUpperCase(), headers = { "Content-Type": "application/json", ...(options.headers || {}) };
    if (["POST", "PUT", "DELETE"].includes(method)) headers["X-Photo-Cutter"] = "1";
    const resp = await fetch(url, { credentials: "same-origin", ...options, headers });
    if (!resp.ok) {
      let detail = `HTTP ${resp.status}`; try { const b = await resp.json(); if (b?.detail || b?.error) detail = b.detail || b.error; } catch (_e) {}
      const err = new Error(detail); err.status = resp.status; throw err;
    }
    return resp.json();
  }
  function syncSliderVars(sl) { if (sl) { sl.style.setProperty("--attr-min", sl.min || 0); sl.style.setProperty("--attr-max", sl.max || 100); sl.style.setProperty("--control-value", sl.value); } }
  function setView(view) { state.view = view; document.body.dataset.view = view; $("btn-approve-scan")?.classList.toggle("hidden", view !== "editor"); if (view === "editor") requestAnimationFrame(() => { resizeCanvasViewport(); fitZoom(); }); }
  function applyTone(tone, persist = true) {
    const valid = ["light", "dark", "neutral"].includes(tone) ? tone : "neutral";
    state.tone = valid; document.body.dataset.tone = valid;
    if (persist) { try { localStorage.setItem(TONE_KEY, valid); } catch (_e) {} }
    $("tone-switcher")?.querySelectorAll("[data-tone]").forEach((b) => { const on = b.dataset.tone === valid; b.classList.toggle("on", on); b.setAttribute("aria-pressed", String(on)); });
    if (state.view === "editor") updateBoxVisualStyles();
  }
  function applySheetScale(val, persist = true) {
    const clamped = Math.max(180, Math.min(480, Number(val) || 300)); state.sheetScale = clamped;
    $("contact-sheet-grid")?.style.setProperty("--cell-min", `${clamped}px`);
    const sl = $("scale-slider"); if (sl) { sl.value = String(clamped); sl.setAttribute("aria-valuetext", `${clamped} px`); syncSliderVars(sl); }
    if (persist) { try { localStorage.setItem(SCALE_KEY, String(clamped)); } catch (_e) {} }
  }
  const getScanById = (id) => state.manifest?.scans.find((s) => s.id === id) || null, currentScan = () => getScanById(state.currentScanId);
  const fmtAngle = (deg) => { const v = Math.abs(deg) < 0.05 ? 0 : deg; return `${v > 0 ? "+" : ""}${v.toFixed(1)}°`; };
  const scanScale = (scan, img) => img?.naturalWidth && img?.naturalHeight && scan?.width > 0 && scan?.height > 0 ? { sx: scan.width / img.naturalWidth, sy: scan.height / img.naturalHeight } : { sx: 1, sy: 1 };

  /* ─── Lazy Preview Cache (Max 6 Concurrent Fetches, LRU Cap 30) ─── */
  const previewCache = new Map(), previewQueue = []; let activePreviews = 0;
  function evictPreviewCache() {
    for (const [id, entry] of previewCache) {
      if (previewCache.size <= MAX_PREVIEW_CACHE) break;
      if (id === state.currentScanId || !entry.img) continue;
      entry.img.src = ""; previewCache.delete(id);
    }
  }
  function pumpPreviewQueue() {
    while (activePreviews < MAX_PREVIEWS && previewQueue.length > 0) {
      const job = previewQueue.shift(); activePreviews += 1; const img = new Image(); img.decoding = "async";
      img.onload = () => { activePreviews -= 1; previewCache.delete(job.scanId); previewCache.set(job.scanId, { ver: job.ver, img }); evictPreviewCache(); job.resolve(img); pumpPreviewQueue(); };
      img.onerror = () => { activePreviews -= 1; previewCache.delete(job.scanId); job.reject(new Error("Falha ao carregar preview")); pumpPreviewQueue(); };
      img.src = `/api/scans/${encodeURIComponent(job.scanId)}/preview?v=${encodeURIComponent(job.ver)}`;
    }
  }
  function loadPreviewImage(scan) {
    const ver = String(scan.mtime_ns || 0), cached = previewCache.get(scan.id);
    if (cached && cached.ver === ver) {
      previewCache.delete(scan.id); previewCache.set(scan.id, cached);
      return cached.img ? Promise.resolve(cached.img) : cached.promise;
    }
    if (cached?.img) cached.img.src = "";
    previewCache.delete(scan.id);
    const promise = new Promise((resolve, reject) => { previewQueue.push({ scanId: scan.id, ver, resolve, reject }); pumpPreviewQueue(); });
    previewCache.set(scan.id, { ver, promise }); return promise;
  }

  /* ─── OBB Coordinate Math & Warped Crop Renderer ─── */
  function normalizeAngleRect(w, h, thetaDeg) {
    let ang = ((thetaDeg + 180) % 360 + 360) % 360 - 180, nw = w, nh = h, rotDelta = 0;
    while (ang <= -45) { ang += 90; [nw, nh] = [nh, nw]; rotDelta = (rotDelta + 90) % 360; }
    while (ang > 45) { ang -= 90; [nw, nh] = [nh, nw]; rotDelta = (rotDelta + 270) % 360; }
    return { w: nw, h: nh, theta_deg: Math.abs(ang) < 1e-6 ? 0 : ang, rotDelta };
  }
  function getObjectCanvasPose(o) { const d = fabric.util.qrDecompose(o.calcTransformMatrix()); return { cx: d.translateX, cy: d.translateY, w: Math.max(8, Math.abs(o.width * d.scaleX)), h: Math.max(8, Math.abs(o.height * d.scaleY)), angle: d.angle || 0 }; }
  function drawCropToCanvas(cv, box, cw, ch, scaleFactor = 1, img = state.proxyImg, sx = state.scaleX, sy = state.scaleY) {
    if (!cv || !img) return; cv.width = cw; cv.height = ch; const ctx = cv.getContext("2d"); if (!ctx) return;
    ctx.fillStyle = "#0A0B0D"; ctx.fillRect(0, 0, cw, ch); ctx.save(); ctx.translate(cw / 2, ch / 2);
    if (scaleFactor !== 1) ctx.scale(scaleFactor, scaleFactor); ctx.rotate(((box.rot90 || 0) * Math.PI) / 180);
    ctx.beginPath(); ctx.rect(-(box.w / sx) / 2, -(box.h / sy) / 2, box.w / sx, box.h / sy); ctx.clip();
    ctx.rotate((-(box.theta_deg || 0) * Math.PI) / 180); ctx.drawImage(img, -(box.cx / sx), -(box.cy / sy)); ctx.restore();
  }
  function renderBoxIntoCanvas(cv, box, img, sx, sy, maxW, maxH) {
    const t90 = box.rot90 === 90 || box.rot90 === 270, dw = t90 ? box.h / sy : box.w / sx, dh = t90 ? box.w / sx : box.h / sy;
    const fit = Math.min(maxW / Math.max(1, dw), maxH / Math.max(1, dh));
    drawCropToCanvas(cv, box, Math.max(16, Math.round(dw * fit)), Math.max(16, Math.round(dh * fit)), fit, img, sx, sy);
  }

  /* ─── AI Model Status & Fetcher ─── */
  function renderModelUi() {
    $("model-banner")?.classList.toggle("hidden", state.modelsReady || state.modelBannerDismissed);
    const btn = $("btn-fetch-models");
    if (btn) { btn.disabled = state.modelsFetching; btn.textContent = state.modelsFetching ? "Baixando modelos (~148 MB)…" : "Baixar modelos IA"; }
  }
  async function checkModelStatus() {
    try {
      const st = await apiJson("/api/models/status");
      state.modelsReady = Boolean(st?.ready); state.modelsFetching = Boolean(st?.models_fetching); renderModelUi();
      if (state.modelsFetching) { clearTimeout(state.modelPollTimer); state.modelPollTimer = setTimeout(checkModelStatus, 1000); }
    } catch (_e) {}
  }
  async function triggerModelFetch() {
    if (state.modelsFetching || state.modelsReady) return;
    state.modelsFetching = true; state.modelBannerDismissed = false; renderModelUi(); showToast("Baixando modelos de IA (~148 MB)…");
    const poll = () => { clearTimeout(state.modelPollTimer); state.modelPollTimer = setTimeout(async () => { await checkModelStatus(); if (state.modelsFetching) poll(); }, 1000); };
    poll();
    try {
      const res = await apiJson("/api/models/fetch", { method: "POST", body: "{}" });
      clearTimeout(state.modelPollTimer); state.modelsFetching = false; state.modelsReady = Boolean(res && (res.models_ready || res.ok)); renderModelUi();
      if (state.modelsReady) showToast("Modelos de IA baixados e prontos.");
    } catch (err) {
      clearTimeout(state.modelPollTimer); state.modelsFetching = false; await checkModelStatus();
      if (!state.modelsReady) showToast(`Falha ao baixar modelos: ${err.message}`);
    }
  }

  /* ─── Contact Sheet (Mesa de Contato) ─── */
  const scanMatchesFilter = (s, f) => (f === "pending" ? s.status !== "approved" : f === "approved" ? s.status === "approved" : true);
  const sheetObserver = "IntersectionObserver" in window
    ? new IntersectionObserver((entries) => { for (const e of entries) if (e.isIntersecting) { sheetObserver.unobserve(e.target); paintSheetCell(e.target); } }, { rootMargin: "300px" }) : null;
  async function paintSheetCell(cell) {
    if (!cell?.isConnected) return;
    const scanId = cell.dataset.scanId, boxIdx = Number(cell.dataset.boxIdx), scan = getScanById(scanId), box = scan?.boxes?.[boxIdx], cv = cell.querySelector("canvas.crop-canvas");
    if (!scan || !box || !cv) return;
    const sig = `${scan.mtime_ns || 0}|${box.cx}|${box.cy}|${box.w}|${box.h}|${box.theta_deg}|${box.rot90}`;
    if (cv.dataset.renderedSig === sig) return; cv.dataset.renderedSig = sig;
    try {
      const img = await loadPreviewImage(scan); if (!cell.isConnected) return;
      const liveScan = getScanById(scanId) || scan, liveBox = liveScan.boxes?.[boxIdx]; if (!liveBox) return;
      const { sx, sy } = scanScale(liveScan, img); renderBoxIntoCanvas(cv, liveBox, img, sx, sy, 520, 520);
    } catch (_e) { cv.dataset.renderedSig = ""; }
  }
  function selectSheetCell(key, scroll = false) {
    state.selectedSheetKey = key;
    $("contact-sheet-grid")?.querySelectorAll(".sheet-cell").forEach((c) => { const s = Boolean(key && c.dataset.key === key); c.classList.toggle("selected", s); c.setAttribute("aria-selected", String(s)); });
    if (scroll && key) $("contact-sheet-grid")?.querySelector(`.sheet-cell[data-key="${CSS.escape(key)}"]`)?.scrollIntoView({ block: "nearest", behavior: "smooth" });
  }
  function mkCellBtn(act, label, title, cls = "") {
    const b = mkEl("button", cls ? `cell-act ${cls}` : "cell-act", label);
    b.type = "button"; b.dataset.action = act; b.title = title; b.setAttribute("aria-label", title); return b;
  }
  function createSheetCell(item) {
    const isCrop = item.kind === "crop", cell = mkEl("article", "sheet-cell");
    cell.tabIndex = 0; cell.setAttribute("role", "gridcell"); cell.dataset.key = item.key; cell.dataset.scanId = item.scan.id; cell.dataset.kind = item.kind;
    if (isCrop) cell.dataset.boxIdx = String(item.boxIdx);
    const stage = mkEl("div", "cell-stage"), actions = mkEl("div", "cell-actions");
    if (isCrop) {
      const print = mkEl("div", "cell-print"); print.appendChild(mkEl("canvas", "crop-canvas"));
      actions.append(mkCellBtn("edit", "Ajustar", "Abrir no editor focado (F)", "cell-act-primary"), mkCellBtn("rot-ccw", "↺", "Girar -90° (Q)"), mkCellBtn("rot-cw", "↻", "Girar +90° (E)"), mkCellBtn("compare", "Comparar", "Comparar Antes/Depois (C)"), mkCellBtn("approve", "Aprovar", "Aprovar / reabrir scan (Enter)"), mkCellBtn("delete", "✕", "Excluir recorte (Del)", "cell-act-danger"));
      stage.append(print, actions);
    } else if (item.kind === "queue-summary") {
      const msg = mkEl("p", "cell-dim");
      stage.append(msg);
    } else {
      actions.append(mkCellBtn("edit", "Abrir no editor", "Abrir no editor", "cell-act-primary")); stage.append(mkEl("p", "cell-dim"), actions);
    }
    const foot = mkEl("div", "cell-foot"), meta = mkEl("div", "cell-meta");
    meta.append(mkEl("span"), mkEl("span", "cell-dim mono")); foot.append(meta, mkEl("span", "cell-status")); cell.append(stage, foot); return cell;
  }
  function syncSheetCell(cell, { scan, kind, box, boxIdx, queuedCount }) {
    const isSel = state.selectedSheetKey === cell.dataset.key, isApp = scan && scan.status === "approved";
    cell.classList.toggle("selected", isSel); cell.setAttribute("aria-selected", String(isSel)); cell.dataset.kind = kind;
    const meta = cell.querySelector(".cell-meta"), status = cell.querySelector(".cell-status");
    if (kind === "crop") {
      const t90 = box.rot90 === 90 || box.rot90 === 270;
      meta.children[0].textContent = `${scan.filename || scan.rel_path} · #${boxIdx + 1}`;
      meta.children[1].textContent = `${Math.round(t90 ? box.h : box.w)}×${Math.round(t90 ? box.w : box.h)} · ${fmtAngle(box.theta_deg)}${box.rot90 ? ` · +${box.rot90}°` : ""}`;
      status.className = `cell-status ${isApp ? "is-approved" : "is-pending"}`; status.textContent = isApp ? "✓ Aprovado" : "Pendente";
      const appBtn = cell.querySelector('[data-action="approve"]');
      if (appBtn) { appBtn.textContent = isApp ? "Reabrir" : "Aprovar"; appBtn.setAttribute("aria-pressed", String(isApp)); }
      const cv = cell.querySelector("canvas.crop-canvas"), sig = `${scan.mtime_ns || 0}|${box.cx}|${box.cy}|${box.w}|${box.h}|${box.theta_deg}|${box.rot90}`;
      if (cv && cv.dataset.renderedSig && cv.dataset.renderedSig !== sig) { cv.dataset.renderedSig = ""; paintSheetCell(cell); }
    } else if (kind === "queue-summary") {
      const msg = cell.querySelector(".cell-stage .cell-dim");
      if (msg) msg.textContent = `+ ${queuedCount} ${queuedCount === 1 ? "folha na fila" : "folhas na fila"}`;
      meta.children[0].textContent = state.manifest?.progress?.queue_active ? "Detecção automática em andamento" : "Fila pausada";
      meta.children[1].textContent = "";
      status.className = "cell-status is-queued";
      status.textContent = `${queuedCount} na fila`;
    } else {
      const msg = cell.querySelector(".cell-stage .cell-dim");
      if (msg) msg.textContent = kind === "processing" ? "Detectando recortes…" : kind === "error" ? scan.error_message || "Erro ao processar" : "Nenhuma foto detectada";
      meta.children[0].textContent = scan.filename || scan.rel_path; meta.children[1].textContent = "";
      status.className = `cell-status ${isApp ? "is-approved" : kind === "processing" ? "is-queued" : "is-pending"}`;
      status.textContent = STATUS_PT_BR[scan.status] || scan.status;
    }
  }
  function renderContactSheet() {
    const scans = state.manifest?.scans || [], counts = { all: scans.length, pending: 0, approved: 0 };
    scans.forEach((s) => { if (s.status === "approved") counts.approved += 1; else counts.pending += 1; });
    $("filter-tabs")?.querySelectorAll("[data-filter]").forEach((b) => { const fk = b.dataset.filter || "all", sel = fk === state.sheetFilter; b.classList.toggle("active", sel); b.setAttribute("aria-selected", String(sel)); const c = b.querySelector(".seg-count"); if (c) c.textContent = String(counts[fk] ?? 0); });
    const grid = $("contact-sheet-grid"); if (!grid) return;
    const desired = [];
    let queuedCount = 0;
    for (const scan of scans.filter((s) => scanMatchesFilter(s, state.sheetFilter))) {
      if (scan.status === "queued") queuedCount += 1;
      else if (PENDING_STATUSES.has(scan.status)) desired.push({ key: `scan:${scan.id}`, kind: "processing", scan });
      else if (scan.status === "error") desired.push({ key: `scan:${scan.id}`, kind: "error", scan });
      else if (!scan.boxes?.length) desired.push({ key: `scan:${scan.id}`, kind: "empty", scan });
      else scan.boxes.forEach((box, boxIdx) => desired.push({ key: `${scan.id}:${boxIdx}`, kind: "crop", scan, box, boxIdx }));
    }
    if (queuedCount > 0) desired.push({ key: "__queue_summary__", kind: "queue-summary", scan: { id: "", status: "queued" }, queuedCount });
    if (!state.selectedSheetKey) {
      const firstCrop = desired.find((d) => d.kind === "crop");
      if (firstCrop) state.selectedSheetKey = firstCrop.key;
    }
    const nextKeys = new Set(desired.map((d) => d.key));
    for (const [k, el] of state.sheetCells.entries()) {
      if (!nextKeys.has(k)) { sheetObserver?.unobserve(el); el.remove(); state.sheetCells.delete(k); }
    }
    $("sheet-empty-filter")?.classList.toggle("hidden", !(desired.length === 0 && scans.length > 0));
    let cursor = grid.firstElementChild;
    for (const item of desired) {
      let cell = state.sheetCells.get(item.key);
      const created = !cell || item.kind !== cell.dataset.kind;
      if (created) {
        if (cell) { sheetObserver?.unobserve(cell); cell.remove(); }
        cell = createSheetCell(item);
        state.sheetCells.set(item.key, cell);
      }
      syncSheetCell(cell, item);
      if (item.kind === "crop" && (created || !cell.querySelector("canvas.crop-canvas")?.dataset.renderedSig)) {
        if (sheetObserver) sheetObserver.observe(cell); else paintSheetCell(cell);
      }
      if (cell !== cursor) grid.insertBefore(cell, cursor);
      else cursor = cursor.nextElementSibling;
    }
    while (cursor) { const next = cursor.nextElementSibling; cursor.remove(); cursor = next; }
  }

  /* ─── Contact Sheet Mutations & Batch Progress ─── */
  async function saveScanBoxesRemote(scanId, boxes, status) {
    const res = await apiJson(`/api/scans/${encodeURIComponent(scanId)}/boxes`, { method: "PUT", body: JSON.stringify({ boxes, status }) });
    if (state.manifest) { const i = state.manifest.scans.findIndex((s) => s.id === scanId); if (i >= 0) state.manifest.scans[i] = res.scan; state.manifest.progress = res.progress; }
    return res.scan;
  }
  async function rotateSheetBox(scanId, boxIdx, delta) {
    const scan = getScanById(scanId); if (!scan?.boxes?.[boxIdx]) return;
    const boxes = scan.boxes.map((b) => ({ ...b })); boxes[boxIdx].rot90 = (((boxes[boxIdx].rot90 || 0) + delta) % 360 + 360) % 360; scan.boxes = boxes;
    try { await saveScanBoxesRemote(scanId, boxes, "edited"); renderProgress(); renderContactSheet(); } catch (err) { showToast(`Erro ao girar: ${err.message}`); }
  }
  async function toggleApproveScan(scanId, explicitNext = null) {
    const scan = getScanById(scanId); if (!scan) return;
    const next = explicitNext || (scan.status === "approved" ? "edited" : "approved");
    try { await saveScanBoxesRemote(scanId, scan.boxes || [], next); renderProgress(); renderContactSheet(); showToast(next === "approved" ? "Scan aprovado" : "Scan reaberto para revisão"); } catch (err) { showToast(`Erro ao atualizar status: ${err.message}`); }
  }
  async function deleteSheetBox(scanId, boxIdx) {
    const scan = getScanById(scanId); if (!scan?.boxes?.[boxIdx]) return;
    const prevBoxes = scan.boxes.map((b) => ({ ...b })); state.sheetUndo.push({ scanId, prevBoxes, prevStatus: scan.status }); if (state.sheetUndo.length > 30) state.sheetUndo.shift();
    const nextBoxes = prevBoxes.filter((_, i) => i !== boxIdx);
    try {
      await saveScanBoxesRemote(scanId, nextBoxes, "edited");
      state.selectedSheetKey = nextBoxes[boxIdx] ? `${scanId}:${boxIdx}` : nextBoxes.length ? `${scanId}:${nextBoxes.length - 1}` : null;
      renderProgress(); renderContactSheet(); showToast("Recorte removido (Ctrl+Z para desfazer)");
    } catch (err) { showToast(`Erro ao excluir recorte: ${err.message}`); }
  }
  async function undoSheetAction() {
    const e = state.sheetUndo.pop(); if (!e) return;
    try { await saveScanBoxesRemote(e.scanId, e.prevBoxes, e.prevStatus === "approved" ? "approved" : "edited"); renderProgress(); renderContactSheet(); showToast("Ação desfeita"); } catch (err) { showToast(`Erro ao desfazer: ${err.message}`); }
  }
  function jumpToNextPendingSheetCell(afterKey) {
    const cells = [...($("contact-sheet-grid")?.querySelectorAll(".sheet-cell") || [])], i = Math.max(0, cells.findIndex((c) => c.dataset.key === afterKey));
    const next = [...cells.slice(i + 1), ...cells.slice(0, i)].find((c) => getScanById(c.dataset.scanId)?.status !== "approved");
    if (next) selectSheetCell(next.dataset.key, true);
  }
  function renderProgress() {
    const m = state.manifest, qBtn = $("btn-queue-action");
    if (!m?.source_dir || !m.progress) { if ($("export-count")) $("export-count").textContent = "0"; if ($("batch-progress-fill")) $("batch-progress-fill").style.width = "0%"; $("batch-progress-bar")?.setAttribute("aria-valuenow", "0"); qBtn?.classList.add("hidden"); return; }
    const p = m.progress, scans = m.scans || [], approved = scans.filter((s) => s.status === "approved").length;
    const queued = scans.filter((s) => PENDING_STATUSES.has(s.status)).length, pendingRev = scans.filter((s) => s.status === "ready" || s.status === "edited"), pct = scans.length > 0 ? Math.round((approved / scans.length) * 100) : 0;
    if ($("export-count")) $("export-count").textContent = String(approved); if ($("batch-progress-fill")) $("batch-progress-fill").style.width = `${pct}%`; $("batch-progress-bar")?.setAttribute("aria-valuenow", String(pct));
    if (qBtn) { const lbl = p.queue_active ? "Pausar fila" : queued > 0 ? `Processar fila (${queued})` : pendingRev.length > 0 ? `Aprovar todas (${pendingRev.length})` : ""; qBtn.classList.toggle("hidden", !lbl); if (lbl) qBtn.textContent = lbl; }
    const resBox = $("export-result-box"), fill = $("export-progress-fill"), statusEl = $("export-progress-status"), errList = $("export-errors-list"), confirmBtn = $("btn-confirm-export");
    if (p.export_active) {
      state.wasExporting = true; const expPct = p.export_total > 0 ? Math.round((p.export_done / p.export_total) * 100) : 0;
      resBox?.classList.remove("hidden"); if (fill) fill.style.width = `${expPct}%`; if (statusEl) statusEl.textContent = `Exportando ${p.export_done} / ${p.export_total} (${expPct}%)…`;
      $("btn-open-output-dir")?.classList.add("hidden"); errList?.classList.add("hidden"); if (confirmBtn) confirmBtn.disabled = true;
    } else {
      if (confirmBtn) confirmBtn.disabled = false;
      if (state.wasExporting) {
        state.wasExporting = false; const rawErrs = p.export_errors, errArr = Array.isArray(rawErrs) ? rawErrs : [], errCount = Array.isArray(rawErrs) ? rawErrs.length : Number(rawErrs || 0);
        resBox?.classList.remove("hidden"); if (fill) fill.style.width = "100%";
        if (statusEl) statusEl.textContent = errCount > 0 ? `${p.export_done}/${p.export_total} concluído com ${errCount} erro(s)` : `Concluído: ${p.export_done} / ${p.export_total} scan(s) salvos!`;
        $("btn-open-output-dir")?.classList.remove("hidden");
        if (errList) {
          errList.innerHTML = ""; const errs = errArr.length ? errArr : scans.filter((s) => s.status === "error" && s.error_message).map((s) => `${s.filename}: ${s.error_message}`);
          if (errCount > 0 && errs.length) { errs.forEach((msg) => errList.appendChild(mkEl("li", "", msg))); errList.classList.remove("hidden"); } else errList.classList.add("hidden");
        }
        showToast(errCount > 0 ? `Exportação terminou com ${errCount} erro(s)` : `Exportação concluída → ${m.output_dir || "pasta de saída"}`);
      }
    }
  }

  /* ─── Focused Editor Viewport, Zoom, Pan & Loupe Strip ─── */
  const boxObjects = () => canvas.getObjects().filter((o) => o && o.isPhotoOBB);
  const afterViewportChange = () => { boxObjects().forEach((o) => o.setCoords()); canvas.requestRenderAll(); if ($("zoom-level")) $("zoom-level").textContent = `${Math.round(canvas.getZoom() * 100)}%`; };
  const resizeCanvasViewport = () => { const r = $("canvas-container")?.getBoundingClientRect(); if (r && r.width >= 20 && r.height >= 20) { canvas.setDimensions({ width: r.width, height: r.height }); canvas.requestRenderAll(); } };

  function fitZoom() {
    if (!state.proxyImg) return;
    const vw = canvas.getWidth(), vh = canvas.getHeight(), iw = state.proxyImg.naturalWidth, ih = state.proxyImg.naturalHeight; if (!vw || !vh || !iw || !ih) return;
    const z = Math.min((vw - 64) / iw, (vh - 64) / ih, 2.0);
    canvas.setViewportTransform([z, 0, 0, z, (vw - iw * z) / 2, (vh - ih * z) / 2]); afterViewportChange();
  }

  function setAbsoluteZoom(z) { if (state.proxyImg) { canvas.zoomToPoint({ x: canvas.getWidth() / 2, y: canvas.getHeight() / 2 }, Math.max(0.15, Math.min(12.0, z))); afterViewportChange(); } }
  const zoomBy = (f) => setAbsoluteZoom(canvas.getZoom() * f);
  function panBy(dx, dy) { if (state.proxyImg) { canvas.viewportTransform[4] += dx; canvas.viewportTransform[5] += dy; afterViewportChange(); } }

  function syncPanInteractivity() {
    const pan = state.panMode || state.spaceHeld;
    canvas.selection = !pan; canvas.defaultCursor = pan ? "grab" : "default"; canvas.setCursor(canvas.defaultCursor);
    boxObjects().forEach((o) => { o.selectable = !pan; o.evented = !pan; });
    const sel = $("btn-select"); if (sel) { sel.classList.toggle("active", !state.panMode); sel.setAttribute("aria-pressed", String(!state.panMode)); }
    canvas.requestRenderAll();
  }

  const togglePanMode = (f) => { state.panMode = typeof f === "boolean" ? f : !state.panMode; syncPanInteractivity(); };
  function toggleAlignmentGrid(f) { state.showGrid = typeof f === "boolean" ? f : !state.showGrid; const b = $("btn-grid"); if (b) { b.classList.toggle("active", state.showGrid); b.setAttribute("aria-pressed", String(state.showGrid)); } canvas.requestRenderAll(); }
  function toggleLoupeStrip(f) { state.loupeOpen = typeof f === "boolean" ? f : !state.loupeOpen; $("editor-loupe-strip")?.classList.toggle("hidden", !state.loupeOpen); const b = $("btn-toggle-loupe"); if (b) { b.classList.toggle("active", state.loupeOpen); b.setAttribute("aria-pressed", String(state.loupeOpen)); } if (state.loupeOpen) renderLoupeStrip(); }

  function zoomToBox(box) {
    if (!state.proxyImg || !box) return;
    const t90 = box.rot90 === 90 || box.rot90 === 270, dw = t90 ? box.h / state.scaleY : box.w / state.scaleX, dh = t90 ? box.w / state.scaleX : box.h / state.scaleY;
    const vw = canvas.getWidth(), vh = canvas.getHeight(), z = Math.max(0.2, Math.min(4.0, Math.min(vw / Math.max(24, dw * 1.4), vh / Math.max(24, dh * 1.4))));
    canvas.setViewportTransform([z, 0, 0, z, vw / 2 - (box.cx / state.scaleX) * z, vh / 2 - (box.cy / state.scaleY) * z]); afterViewportChange();
  }

  /* ─── Editor OBB Serialization, Styles & Loupe Strip ─── */
  const getBoxPalette = () => state.tone === "dark"
    ? { activeStroke: "#60A5FA", activeFill: "rgba(96, 165, 250, 0.14)", activeText: "#0A0B0D", inactiveStroke: "#D97706", inactiveFill: "rgba(217, 119, 6, 0.08)", inactiveText: "#FFFFFF" }
    : { activeStroke: "#2563EB", activeFill: "rgba(37, 99, 235, 0.10)", activeText: "#FFFFFF", inactiveStroke: "#D97706", inactiveFill: "rgba(217, 119, 6, 0.08)", inactiveText: "#FFFFFF" };

  function serializeCanvasBoxes() {
    return boxObjects().map((o) => {
      const p = getObjectCanvasPose(o);
      return { id: o.boxId, cx: p.cx * state.scaleX, cy: p.cy * state.scaleY, w: Math.max(4, p.w * state.scaleX), h: Math.max(4, p.h * state.scaleY), theta_deg: p.angle, rot90: o.dataRot90 || 0, confidence: o.dataConfidence ?? 1.0, warnings: o.dataWarnings || [] };
    });
  }

  function updateSelectionReadouts() {
    const objs = boxObjects(), active = canvas.getActiveObjects().filter((o) => o.isPhotoOBB), primary = active[0] || null, idx = primary ? objs.indexOf(primary) : -1;
    if ($("editor-box-count")) $("editor-box-count").textContent = String(objs.length);
    const readout = $("sel-readout");
    if (readout) {
      if (primary && idx >= 0) {
        const p = getObjectCanvasPose(primary), wPx = Math.round(p.w * state.scaleX), hPx = Math.round(p.h * state.scaleY), t90 = primary.dataRot90 === 90 || primary.dataRot90 === 270;
        readout.textContent = active.length > 1 ? `${active.length} caixas · ${fmtAngle(p.angle)}` : `#${idx + 1} · ${t90 ? hPx : wPx}×${t90 ? wPx : hPx} · ${fmtAngle(p.angle)}`;
      } else readout.textContent = `${objs.length} ${objs.length === 1 ? "foto" : "fotos"}`;
    }
    const grp = $("dock-selection-group");
    if (grp) { const ok = active.length > 0 || objs.length === 1; grp.classList.toggle("is-disabled", !ok); grp.querySelectorAll("[data-cmd]").forEach((b) => { b.disabled = !ok; }); }
  }

  function updateBoxVisualStyles() {
    const pal = getBoxPalette(), activeSet = new Set(canvas.getActiveObjects().map((o) => o.boxId));
    boxObjects().forEach((o) => { const a = activeSet.has(o.boxId); o.set({ stroke: a ? pal.activeStroke : pal.inactiveStroke, strokeWidth: a ? 3 : 2, fill: a ? pal.activeFill : pal.inactiveFill, cornerColor: a ? pal.activeStroke : pal.inactiveStroke }); });
    canvas.requestRenderAll(); updateSelectionReadouts();
  }

  function makeFabricRect(box, idx) {
    const pal = getBoxPalette();
    const rect = new fabric.Rect({
      left: box.cx / state.scaleX, top: box.cy / state.scaleY, width: Math.max(6, box.w / state.scaleX), height: Math.max(6, box.h / state.scaleY),
      angle: box.theta_deg || 0, originX: "center", originY: "center", fill: pal.inactiveFill, stroke: pal.inactiveStroke, strokeWidth: 2, strokeUniform: true,
      cornerColor: pal.activeStroke, cornerStyle: "circle", cornerSize: 9, transparentCorners: false, lockScalingFlip: true,
      selectable: !(state.panMode || state.spaceHeld), evented: !(state.panMode || state.spaceHeld),
    });
    rect.isPhotoOBB = true; rect.boxId = box.id || `box_${String(idx + 1).padStart(2, "0")}`; rect.dataRot90 = box.rot90 || 0; rect.dataConfidence = box.confidence ?? 1.0; rect.dataWarnings = box.warnings || [];
    return rect;
  }

  function renderLoupeStrip() {
    const list = $("editor-loupe-list"); if (!list || !state.loupeOpen) return;
    const boxes = serializeCanvasBoxes(); if ($("editor-box-count")) $("editor-box-count").textContent = String(boxes.length);
    list.innerHTML = ""; if (!currentScan() || !state.proxyImg) return;
    const activeSet = new Set(canvas.getActiveObjects().map((o) => o.boxId));
    boxes.forEach((box, idx) => {
      const item = mkEl("div", "loupe-item" + (activeSet.has(box.id) ? " active" : ""));
      item.addEventListener("click", () => selectBoxById(box.id));
      item.addEventListener("dblclick", () => { selectBoxById(box.id); zoomToBox(box); });
      const tc = document.createElement("canvas"); renderBoxIntoCanvas(tc, box, state.proxyImg, state.scaleX, state.scaleY, 240, 220);
      const meta = mkEl("div", "loupe-meta mono"), t90 = box.rot90 === 90 || box.rot90 === 270;
      meta.append(mkEl("span", "", `#${idx + 1} ↑`), mkEl("span", "", `${Math.round(t90 ? box.h : box.w)}×${Math.round(t90 ? box.w : box.h)} · ${fmtAngle(box.theta_deg)}`));
      item.append(tc, meta); list.appendChild(item);
    });
  }

  let loupeRafId = 0;
  const scheduleLiveLoupeUpdate = () => { if (state.loupeOpen && !loupeRafId) loupeRafId = requestAnimationFrame(() => { loupeRafId = 0; renderLoupeStrip(); updateSelectionReadouts(); }); };

  function pushUndo(scanId, boxes) {
    if (!scanId) return;
    if (!state.history.has(scanId)) state.history.set(scanId, { undo: [], redo: [] });
    const st = state.history.get(scanId), snap = JSON.stringify(boxes);
    if (!st.undo.length || st.undo[st.undo.length - 1] !== snap) { st.undo.push(snap); if (st.undo.length > 40) st.undo.shift(); st.redo = []; }
  }

  function selectBoxById(boxId) { const m = boxObjects().find((o) => o.boxId === boxId); if (!m) return null; canvas.setActiveObject(m); updateBoxVisualStyles(); if (state.loupeOpen) renderLoupeStrip(); return m; }
  function renderCanvasBoxes(boxes) { state.isSyncingCanvas = true; boxObjects().forEach((o) => canvas.remove(o)); boxes.forEach((b, i) => canvas.add(makeFabricRect(b, i))); state.isSyncingCanvas = false; updateBoxVisualStyles(); if (state.loupeOpen) renderLoupeStrip(); }

  /* ─── Client-Side Auto-Levels & Restore-Color Preview (#zoom-dialog) ─── */
  function findHistBounds(hist, loTarget, hiTarget) {
    let acc = 0, lo = 0, hi = 255, loSet = false;
    for (let v = 0; v < 256; v += 1) { acc += hist[v]; if (!loSet && acc >= loTarget) { lo = v; loSet = true; } if (acc >= hiTarget) { hi = v; break; } }
    return [lo, hi];
  }

  function applyAutoLevelsToImageData(imgData) {
    const { data, width, height } = imgData, total = width * height; if (total < 64) return;
    const hist = new Uint32Array(256);
    for (let i = 0; i < data.length; i += 4) hist[Math.max(0, Math.min(255, Math.round(0.299 * data[i] + 0.587 * data[i + 1] + 0.114 * data[i + 2])))] += 1;
    const [lo, hi] = findHistBounds(hist, Math.floor(total * 0.002), Math.floor(total * 0.998));
    if (hi - lo < 24 || (lo <= 2 && hi >= 253)) return;
    const scale = 255.0 / (hi - lo);
    for (let i = 0; i < data.length; i += 4) for (let c = 0; c < 3; c += 1) data[i + c] = Math.max(0, Math.min(255, Math.round(data[i + c] * 0.35 + Math.max(0, Math.min(255, (data[i + c] - lo) * scale)) * 0.65)));
  }

  function applyColorRestoreToImageData(imgData) {
    const { data, width, height } = imgData, total = width * height; if (total < 64) return;
    const hist = [new Uint32Array(256), new Uint32Array(256), new Uint32Array(256)];
    for (let i = 0; i < data.length; i += 4) { hist[0][data[i]] += 1; hist[1][data[i + 1]] += 1; hist[2][data[i + 2]] += 1; }
    const luts = [new Uint8ClampedArray(256), new Uint8ClampedArray(256), new Uint8ClampedArray(256)];
    for (let c = 0; c < 3; c += 1) {
      const [lo, hi] = findHistBounds(hist[c], Math.max(1, Math.floor(total * 0.003)), Math.max(1, Math.floor(total * 0.997)));
      if (hi - lo < 24 || (lo <= 2 && hi >= 253)) { for (let v = 0; v < 256; v += 1) luts[c][v] = v; }
      else { const s = 255.0 / (hi - lo); for (let v = 0; v < 256; v += 1) luts[c][v] = Math.max(0, Math.min(255, Math.round(v * 0.5 + Math.max(0, Math.min(255, (v - lo) * s)) * 0.5))); }
    }
    for (let i = 0; i < data.length; i += 4) { data[i] = luts[0][data[i]]; data[i + 1] = luts[1][data[i + 1]]; data[i + 2] = luts[2][data[i + 2]]; }
  }

  function rebuildZoomEnhancedBuffer() {
    const zp = state.zoomPreview; if (!zp.origCanvas) return;
    if (!zp.enhCanvas) zp.enhCanvas = document.createElement("canvas");
    zp.enhCanvas.width = zp.origCanvas.width; zp.enhCanvas.height = zp.origCanvas.height;
    const oCtx = zp.origCanvas.getContext("2d"), eCtx = zp.enhCanvas.getContext("2d"); if (!oCtx || !eCtx) return;
    const imgData = oCtx.getImageData(0, 0, zp.origCanvas.width, zp.origCanvas.height);
    if (zp.autoLevels) applyAutoLevelsToImageData(imgData);
    if (zp.restoreColor) applyColorRestoreToImageData(imgData);
    eCtx.putImageData(imgData, 0, 0);
  }

  function clampZoomPan(cw, ch) {
    const zp = state.zoomPreview; if (!zp.origCanvas) return;
    if (zp.zoom <= 1.001) { zp.panX = 0; zp.panY = 0; return; }
    const iw = zp.origCanvas.width, ih = zp.origCanvas.height, fit = Math.min((cw - 24) / iw, (ch - 24) / ih), sc = fit * zp.zoom;
    const maxX = Math.max(0, (iw * sc - cw) / 2 + 48), maxY = Math.max(0, (ih * sc - ch) / 2 + 48);
    zp.panX = Math.max(-maxX, Math.min(maxX, zp.panX)); zp.panY = Math.max(-maxY, Math.min(maxY, zp.panY));
  }

  function setCompareZoom(nextZoom, anchorCssX = null, anchorCssY = null) {
    const zp = state.zoomPreview, target = $("zoom-compare-canvas"); if (!target || !zp.origCanvas) return;
    const r = target.getBoundingClientRect(), cw = r.width || 1, ch = r.height || 1;
    const prevZoom = zp.zoom, clamped = Math.max(1, Math.min(6, Math.round(nextZoom * 100) / 100));
    if (anchorCssX !== null && anchorCssY !== null && prevZoom !== clamped) {
      const dx = anchorCssX - cw / 2 - zp.panX, dy = anchorCssY - ch / 2 - zp.panY, ratio = clamped / prevZoom;
      zp.panX -= dx * (ratio - 1); zp.panY -= dy * (ratio - 1);
    }
    zp.zoom = clamped; clampZoomPan(cw, ch); drawZoomCompareSplit(); syncZoomToolbarState();
  }

  function drawZoomCompareSplit() {
    const zp = state.zoomPreview, target = $("zoom-compare-canvas"); if (!target || !zp.origCanvas || !zp.enhCanvas) return;
    const r = target.getBoundingClientRect(), cw = Math.max(200, Math.round(r.width)), ch = Math.max(200, Math.round(r.height)), dpr = Math.min(window.devicePixelRatio || 1, 2);
    if (target.width !== Math.round(cw * dpr) || target.height !== Math.round(ch * dpr)) { target.width = Math.round(cw * dpr); target.height = Math.round(ch * dpr); }
    const ctx = target.getContext("2d"); if (!ctx) return;
    clampZoomPan(cw, ch);
    const iw = zp.origCanvas.width, ih = zp.origCanvas.height, fit = Math.min((cw - 24) / iw, (ch - 24) / ih), sc = fit * zp.zoom;
    const dw = iw * sc, dh = ih * sc, dx = (cw - dw) / 2 + zp.panX, dy = (ch - dh) / 2 + zp.panY;
    const splitX = Math.round((zp.splitPct / 100) * cw);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0); ctx.clearRect(0, 0, cw, ch);
    ctx.imageSmoothingEnabled = true; ctx.imageSmoothingQuality = "high";
    if (splitX > 0) { ctx.save(); ctx.beginPath(); ctx.rect(0, 0, splitX, ch); ctx.clip(); ctx.drawImage(zp.origCanvas, dx, dy, dw, dh); ctx.restore(); }
    if (splitX < cw) { ctx.save(); ctx.beginPath(); ctx.rect(splitX, 0, cw - splitX, ch); ctx.clip(); ctx.drawImage(zp.enhCanvas, dx, dy, dw, dh); ctx.restore(); }
    const hx = Math.max(1, Math.min(cw - 1, splitX)), hy = Math.round(ch / 2), rad = 14;
    ctx.save(); ctx.strokeStyle = "#2563EB"; ctx.lineWidth = 2; ctx.beginPath(); ctx.moveTo(hx, 0); ctx.lineTo(hx, ch); ctx.stroke();
    ctx.fillStyle = "#2563EB"; ctx.beginPath(); ctx.arc(hx, hy, rad, 0, Math.PI * 2); ctx.fill(); ctx.strokeStyle = "#F4F3EF"; ctx.lineWidth = 1.5; ctx.stroke();
    ctx.fillStyle = "#FFFFFF"; for (const d of [-1, 1]) { ctx.beginPath(); ctx.moveTo(hx + d * 6, hy); ctx.lineTo(hx + d * 2, hy - 4); ctx.lineTo(hx + d * 2, hy + 4); ctx.closePath(); ctx.fill(); }
    ctx.restore();
    target.classList.toggle("is-zoomed", zp.zoom > 1.001);
  }

  function syncZoomToolbarState() {
    const zp = state.zoomPreview;
    [["btn-zoom-auto-levels", zp.autoLevels], ["btn-zoom-restore-color", zp.restoreColor]].forEach(([id, on]) => { const b = $(id); if (b) { b.classList.toggle("active", on); b.setAttribute("aria-pressed", String(on)); } });
    const sl = $("compare-slider"); if (sl) { sl.value = String(zp.splitPct); sl.setAttribute("aria-valuetext", `${zp.splitPct}%`); syncSliderVars(sl); }
    if ($("compare-slider-val")) $("compare-slider-val").textContent = `${zp.splitPct}%`;
    if ($("btn-cmp-zoom-reset")) $("btn-cmp-zoom-reset").textContent = `${Math.round(zp.zoom * 100)}%`;
  }

  async function renderZoomCompareModalContents() {
    const zp = state.zoomPreview, scan = getScanById(zp.scanId); if (!scan) return;
    let box, img, sx, sy, idx = zp.boxIdx;
    if (state.view === "editor" && state.currentScanId === zp.scanId && state.proxyImg) {
      const mIdx = boxObjects().findIndex((o) => o.boxId === zp.boxId); idx = mIdx >= 0 ? mIdx : zp.boxIdx;
      box = serializeCanvasBoxes()[idx]; img = state.proxyImg; sx = state.scaleX; sy = state.scaleY;
    } else {
      box = scan.boxes?.[zp.boxIdx]; if (!box) return;
      img = await loadPreviewImage(scan); ({ sx, sy } = scanScale(scan, img));
    }
    if (!box || !img) return;
    const t90 = box.rot90 === 90 || box.rot90 === 270;
    if (!zp.origCanvas) zp.origCanvas = document.createElement("canvas");
    drawCropToCanvas(zp.origCanvas, box, Math.max(48, Math.round(t90 ? box.h / sy : box.w / sx)), Math.max(48, Math.round(t90 ? box.w / sx : box.h / sy)), 1, img, sx, sy);
    rebuildZoomEnhancedBuffer(); drawZoomCompareSplit();
    if ($("zoom-title")) $("zoom-title").textContent = `Comparar recorte #${idx + 1}`;
    if ($("zoom-meta")) $("zoom-meta").textContent = `${Math.round(t90 ? box.h : box.w)}×${Math.round(t90 ? box.w : box.h)} px · ${fmtAngle(box.theta_deg)}${box.rot90 ? ` · +${box.rot90}°` : ""}`;
    syncZoomToolbarState();
  }

  async function openCropPreview(scanId, boxIdx) {
    const scan = getScanById(scanId), box = state.view === "editor" && state.currentScanId === scanId ? serializeCanvasBoxes()[boxIdx] : scan?.boxes?.[boxIdx], dlg = $("zoom-dialog");
    if (!scan || !box || !dlg) return;
    Object.assign(state.zoomPreview, { scanId, boxId: box.id, boxIdx, zoom: 1, panX: 0, panY: 0, dragMode: null });
    if (!dlg.open) dlg.showModal(); await renderZoomCompareModalContents();
  }

  /* ─── Project, Save Flushing & Editor Navigation ─── */
  function updateFolderSummary(m, autoClose = false) {
    if (!m?.source_dir) { if ($("folder-label")) $("folder-label").textContent = "Abrir pasta"; $("folder-count")?.classList.add("hidden"); setView("empty"); return; }
    if ($("folder-label")) $("folder-label").textContent = m.source_dir.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || m.source_dir;
    if ($("folder-count")) { $("folder-count").textContent = `${(m.scans || []).length}`; $("folder-count").classList.remove("hidden"); }
    if ($("btn-folder")) $("btn-folder").title = `${m.source_dir} · clique para trocar`;
    const exp = $("input-export-dir"); if (exp && (!exp.value || exp.dataset.syncedDefault === "1")) { exp.value = m.output_dir || ""; exp.dataset.syncedDefault = "1"; }
    if (autoClose && $("folder-dialog")?.open) $("folder-dialog").close();
    if (state.view === "empty") setView("sheet");
  }
  function renderEditorHeader() {
    const scan = currentScan();
    if ($("editor-scan-name")) $("editor-scan-name").textContent = scan ? scan.filename || scan.rel_path : "—";
    if ($("editor-scan-status")) { $("editor-scan-status").textContent = scan ? STATUS_PT_BR[scan.status] || scan.status : ""; $("editor-scan-status").dataset.status = scan ? scan.status : ""; }
    const appBtn = $("btn-approve-scan");
    if (appBtn) { appBtn.disabled = !scan; const a = Boolean(scan && scan.status === "approved"); appBtn.classList.toggle("is-approved", a); appBtn.textContent = a ? "Aprovada" : "Aprovar & Próxima ↵"; }
    const warnEl = $("editor-warnings");
    if (warnEl) {
      warnEl.innerHTML = "";
      if (scan) { (scan.warnings || []).forEach((w) => warnEl.appendChild(mkEl("span", "warn-pill", WARNING_PT_BR[w] || w))); if (scan.error_message) warnEl.appendChild(mkEl("span", "warn-pill", scan.error_message)); }
    }
    updateSelectionReadouts();
  }
  async function loadScanIntoCanvas(scan, selectBoxIdx = null) {
    if (!scan) { state.proxyImg = null; canvas.discardActiveObject(); canvas.setBackgroundImage(null, canvas.renderAll.bind(canvas)); renderCanvasBoxes([]); renderEditorHeader(); return; }
    try {
      const img = await loadPreviewImage(scan); if (state.currentScanId !== scan.id) return;
      state.proxyImg = img; const live = currentScan() || scan; ({ sx: state.scaleX, sy: state.scaleY } = scanScale(live, img)); state.renderedGen = live.generation;
      canvas.discardActiveObject();
      canvas.setBackgroundImage(new fabric.Image(img, { selectable: false, evented: false }), () => {
        resizeCanvasViewport(); fitZoom(); renderCanvasBoxes(live.boxes || []); pushUndo(live.id, live.boxes || []);
        if (typeof selectBoxIdx === "number" && boxObjects()[selectBoxIdx]) { canvas.setActiveObject(boxObjects()[selectBoxIdx]); updateBoxVisualStyles(); }
        renderEditorHeader(); if (state.loupeOpen) renderLoupeStrip();
      });
    } catch (err) { showToast(`Erro ao carregar scan: ${err.message}`); }
  }
  async function flushPendingSave() { if (state.saveTimer) { clearTimeout(state.saveTimer); state.saveTimer = null; } const p = state.pendingSave; state.pendingSave = null; if (p) await persistBoxes(p.status, p.scanId, p.boxes); }
  async function openScanInEditor(scanId, boxIdx = null) { await flushPendingSave(); state.currentScanId = scanId; setView("editor"); await loadScanIntoCanvas(currentScan(), boxIdx); }
  async function exitEditorToSheet() { await flushPendingSave(); canvas.discardActiveObject(); setView("sheet"); renderProgress(); renderContactSheet(); }
  function stepScan(delta) { const scans = state.manifest?.scans || []; if (!scans.length) return; const idx = scans.findIndex((s) => s.id === state.currentScanId); openScanInEditor(scans[((idx >= 0 ? idx : 0) + delta + scans.length) % scans.length].id); }
  function schedulePollIfActive() { clearTimeout(state.pollTimer); if (state.manifest?.progress?.queue_active || state.manifest?.progress?.export_active) state.pollTimer = setTimeout(pollScans, 400); }
  async function pollScans() {
    try {
      const data = await apiJson("/api/scans"); state.manifest = data; updateFolderSummary(data, false); renderProgress();
      if (state.view === "sheet") renderContactSheet();
      else if (state.view === "editor") {
        const cur = currentScan();
        if (cur && state.proxyImg) ({ sx: state.scaleX, sy: state.scaleY } = scanScale(cur, state.proxyImg));
        if (cur && cur.generation !== state.renderedGen && !canvas.getActiveObject()) loadScanIntoCanvas(cur); else renderEditorHeader();
      }
      schedulePollIfActive();
    } catch (_e) { schedulePollIfActive(); }
  }
  async function persistBoxes(status = "edited", explicitScanId = null, explicitBoxes = null) {
    const targetId = explicitScanId || currentScan()?.id; if (!targetId) return;
    try {
      const updated = await saveScanBoxesRemote(targetId, explicitBoxes || serializeCanvasBoxes(), status);
      if (targetId === state.currentScanId) state.renderedGen = updated.generation;
      renderProgress(); if (state.view === "sheet") renderContactSheet();
      if (targetId === state.currentScanId && state.view === "editor") {
        renderEditorHeader();
        if (status === "approved") { showToast("Scan aprovado"); const next = state.manifest?.scans.find((s) => s.id !== targetId && s.status !== "approved"); if (next) openScanInEditor(next.id); else exitEditorToSheet(); }
      }
    } catch (err) { showToast(`Erro ao salvar: ${err.message}`); }
  }
  function scheduleSave(immediate = false, status = "edited") {
    clearTimeout(state.saveTimer); state.saveTimer = null;
    const scanId = currentScan()?.id; if (!scanId) { state.pendingSave = null; return; }
    const boxes = serializeCanvasBoxes();
    if (immediate) { state.pendingSave = null; persistBoxes(status, scanId, boxes); }
    else { state.pendingSave = { scanId, status, boxes }; state.saveTimer = setTimeout(() => { const p = state.pendingSave; state.saveTimer = null; state.pendingSave = null; if (p) persistBoxes(p.status, p.scanId, p.boxes); }, 250); }
  }
  function commitEdit(immediate = true) { const scan = currentScan(); if (!scan) return; pushUndo(scan.id, serializeCanvasBoxes()); if (state.loupeOpen) renderLoupeStrip(); updateSelectionReadouts(); scheduleSave(immediate, "edited"); }

  /* ─── Canvas Overlay: 3×3 Alignment Grid (G) + #N ↑ Indicator ─── */
  canvas.on("after:render", () => {
    if (state.view !== "editor") return;
    const objs = boxObjects(); if (!objs.length && !state.showGrid) return;
    const pal = getBoxPalette(), activeSet = new Set(canvas.getActiveObjects().map((o) => o.boxId)), ctx = canvas.getContext(), vpt = canvas.viewportTransform, zoom = Math.max(0.15, canvas.getZoom());
    ctx.save(); ctx.transform(vpt[0], vpt[1], vpt[2], vpt[3], vpt[4], vpt[5]);
    if (state.showGrid && state.proxyImg) {
      const iw = state.proxyImg.naturalWidth, ih = state.proxyImg.naturalHeight;
      ctx.save(); ctx.strokeStyle = state.tone === "light" ? "rgba(24,24,27,0.24)" : "rgba(200,205,214,0.28)"; ctx.lineWidth = 1 / zoom; ctx.setLineDash([5 / zoom, 5 / zoom]); ctx.beginPath();
      for (const f of [1 / 3, 2 / 3]) { ctx.moveTo(iw * f, 0); ctx.lineTo(iw * f, ih); ctx.moveTo(0, ih * f); ctx.lineTo(iw, ih * f); }
      ctx.stroke(); ctx.restore();
    }
    objs.forEach((o, idx) => {
      const p = getObjectCanvasPose(o), isAct = activeSet.has(o.boxId);
      if (state.showGrid && (isAct || objs.length === 1)) {
        ctx.save(); ctx.translate(p.cx, p.cy); ctx.rotate((p.angle * Math.PI) / 180);
        ctx.strokeStyle = pal.activeStroke; ctx.globalAlpha = 0.48; ctx.lineWidth = 1 / zoom; ctx.setLineDash([3 / zoom, 3 / zoom]); ctx.beginPath();
        for (const f of [-1 / 6, 1 / 6]) { ctx.moveTo(p.w * f, -p.h / 2); ctx.lineTo(p.w * f, p.h / 2); ctx.moveTo(-p.w / 2, p.h * f); ctx.lineTo(p.w / 2, p.h * f); }
        ctx.stroke(); ctx.restore();
      }
      const phiRad = ((p.angle - (o.dataRot90 || 0)) * Math.PI) / 180, half = ((o.dataRot90 === 90 || o.dataRot90 === 270) ? p.w : p.h) / 2;
      ctx.save(); ctx.translate(p.cx + Math.sin(phiRad) * Math.max(14, half - 14), p.cy - Math.cos(phiRad) * Math.max(14, half - 14)); ctx.rotate(phiRad);
      const label = `#${idx + 1} ↑`; ctx.font = "600 11px 'IBM Plex Mono', ui-monospace, monospace"; const pw = ctx.measureText(label).width + 12;
      ctx.fillStyle = isAct ? pal.activeStroke : pal.inactiveStroke; ctx.beginPath(); ctx.roundRect(-pw / 2, -9, pw, 18, 4); ctx.fill();
      ctx.textAlign = "center"; ctx.textBaseline = "middle"; ctx.fillStyle = isAct ? pal.activeText : pal.inactiveText; ctx.fillText(label, 0, 0.5); ctx.restore();
    });
    ctx.restore();
  });

  /* ─── Clamping & Fabric Canvas Interactions ─── */
  function clampBoxObjToScan(o) {
    if (!o?.isPhotoOBB || !state.proxyImg) return;
    const iw = state.proxyImg.naturalWidth, ih = state.proxyImg.naturalHeight; if (!iw || !ih) return;
    let cw = Math.max(8, o.width * (o.scaleX || 1)), ch = Math.max(8, o.height * (o.scaleY || 1));
    const rad = ((o.angle || 0) * Math.PI) / 180, ca = Math.abs(Math.cos(rad)), sa = Math.abs(Math.sin(rad)), ex = cw * ca + ch * sa, ey = cw * sa + ch * ca;
    if (ex > iw || ey > ih) { const s = Math.min(iw / Math.max(1, ex), ih / Math.max(1, ey)); cw = Math.max(8, cw * s); ch = Math.max(8, ch * s); o.set({ scaleX: cw / Math.max(1, o.width), scaleY: ch / Math.max(1, o.height) }); }
    const hx = (cw * ca + ch * sa) / 2, hy = (cw * sa + ch * ca) / 2;
    o.set({ left: Math.max(hx, Math.min(iw - hx, o.left)), top: Math.max(hy, Math.min(ih - hy, o.top)) }); o.setCoords();
  }

  function clampEventTarget(opt) {
    if (!opt?.target || !state.proxyImg) return;
    if (opt.target.type === "activeSelection") {
      const iw = state.proxyImg.naturalWidth, ih = state.proxyImg.naturalHeight, br = opt.target.getBoundingRect(true, true);
      const dx = br.left < 0 ? -br.left : br.left + br.width > iw ? iw - (br.left + br.width) : 0, dy = br.top < 0 ? -br.top : br.top + br.height > ih ? ih - (br.top + br.height) : 0;
      if (dx || dy) { opt.target.set({ left: opt.target.left + dx, top: opt.target.top + dy }); opt.target.setCoords(); }
      return;
    }
    clampBoxObjToScan(opt.target);
  }

  canvas.on("object:modified", (opt) => {
    if (state.isSyncingCanvas) return;
    const targets = opt.target?.type === "activeSelection" ? opt.target.getObjects() : opt.target ? [opt.target] : [];
    for (const o of targets) {
      if (!o.isPhotoOBB) continue;
      const n = normalizeAngleRect(Math.max(8, o.width * o.scaleX), Math.max(8, o.height * o.scaleY), o.angle || 0);
      o.set({ width: n.w, height: n.h, scaleX: 1, scaleY: 1, angle: n.theta_deg }); o.dataRot90 = ((o.dataRot90 || 0) + n.rotDelta) % 360; clampBoxObjToScan(o);
    }
    commitEdit(false);
  });
  ["object:moving", "object:scaling", "object:rotating"].forEach((ev) => canvas.on(ev, (o) => { clampEventTarget(o); scheduleLiveLoupeUpdate(); }));
  ["selection:created", "selection:updated", "selection:cleared"].forEach((ev) => canvas.on(ev, () => { updateBoxVisualStyles(); if (state.loupeOpen) renderLoupeStrip(); }));
  canvas.on("mouse:wheel", (opt) => {
    const e = opt.e;
    if (e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY)) { panBy(-(e.shiftKey && Math.abs(e.deltaX) < Math.abs(e.deltaY) ? e.deltaY : e.deltaX), e.shiftKey ? 0 : -e.deltaY); e.preventDefault(); e.stopPropagation(); return; }
    canvas.zoomToPoint({ x: e.offsetX, y: e.offsetY }, Math.max(0.15, Math.min(12, canvas.getZoom() * Math.pow(0.999, e.deltaY))));
    afterViewportChange(); e.preventDefault(); e.stopPropagation();
  });

  let isPanning = false, lastPanX = 0, lastPanY = 0, isDrawingBox = false, drawStart = null, draftRect = null;
  canvas.on("mouse:down", (opt) => {
    if (state.panMode || state.spaceHeld || opt.e.altKey || opt.e.button === 1 || opt.e.button === 2 || (!opt.target && !opt.e.shiftKey && opt.e.button === 0)) {
      isPanning = true; lastPanX = opt.e.clientX; lastPanY = opt.e.clientY; canvas.selection = false; canvas.defaultCursor = "grabbing"; canvas.setCursor("grabbing");
    } else if (!opt.target && opt.e.shiftKey && opt.e.button === 0 && state.proxyImg) {
      const raw = canvas.getPointer(opt.e), pal = getBoxPalette();
      const ptr = { x: Math.max(0, Math.min(state.proxyImg.naturalWidth, raw.x)), y: Math.max(0, Math.min(state.proxyImg.naturalHeight, raw.y)) };
      isDrawingBox = true; drawStart = ptr; canvas.selection = false;
      draftRect = new fabric.Rect({ left: ptr.x, top: ptr.y, width: 1, height: 1, originX: "center", originY: "center", fill: pal.activeFill, stroke: pal.activeStroke, strokeWidth: 2, strokeDashArray: [6, 4], strokeUniform: true, selectable: false, evented: false });
      canvas.add(draftRect);
    }
  });
  canvas.on("mouse:move", (opt) => {
    if (isPanning) { canvas.viewportTransform[4] += opt.e.clientX - lastPanX; canvas.viewportTransform[5] += opt.e.clientY - lastPanY; lastPanX = opt.e.clientX; lastPanY = opt.e.clientY; canvas.requestRenderAll(); return; }
    if (isDrawingBox && draftRect && drawStart) {
      const raw = canvas.getPointer(opt.e), px = Math.max(0, Math.min(state.proxyImg ? state.proxyImg.naturalWidth : Infinity, raw.x)), py = Math.max(0, Math.min(state.proxyImg ? state.proxyImg.naturalHeight : Infinity, raw.y));
      const w = Math.max(1, Math.abs(px - drawStart.x)), h = Math.max(1, Math.abs(py - drawStart.y));
      draftRect.set({ left: Math.min(drawStart.x, px) + w / 2, top: Math.min(drawStart.y, py) + h / 2, width: w, height: h }); draftRect.setCoords(); canvas.requestRenderAll();
    }
  });
  canvas.on("mouse:up", () => {
    if (isPanning) { isPanning = false; syncPanInteractivity(); afterViewportChange(); return; }
    if (isDrawingBox) {
      const rect = draftRect; isDrawingBox = false; drawStart = null; draftRect = null; canvas.selection = true;
      if (rect) {
        canvas.remove(rect);
        if (rect.width * state.scaleX >= 24 && rect.height * state.scaleY >= 24) {
          const b = makeFabricRect({ id: `box_${Date.now().toString(36)}`, cx: rect.left * state.scaleX, cy: rect.top * state.scaleY, w: rect.width * state.scaleX, h: rect.height * state.scaleY, theta_deg: 0, rot90: 0, confidence: 1.0, warnings: [] }, boxObjects().length);
          canvas.add(b); canvas.setActiveObject(b); updateBoxVisualStyles(); commitEdit(true); return;
        }
      }
      canvas.discardActiveObject(); updateBoxVisualStyles(); if (state.loupeOpen) renderLoupeStrip();
    }
  });

  /* ─── Editor Box Actions ─── */
  function addBox() {
    if (!currentScan() || !state.proxyImg) return;
    const iw = state.proxyImg.naturalWidth, ih = state.proxyImg.naturalHeight;
    const r = makeFabricRect({ id: `box_${Date.now().toString(36)}`, cx: (iw / 2) * state.scaleX, cy: (ih / 2) * state.scaleY, w: iw * 0.28 * state.scaleX, h: ih * 0.24 * state.scaleY, theta_deg: 0, rot90: 0, confidence: 1.0, warnings: [] }, boxObjects().length);
    canvas.add(r); canvas.setActiveObject(r); updateBoxVisualStyles(); commitEdit(true);
  }
  function duplicateSelectedBox() {
    const active = canvas.getActiveObjects().filter((o) => o.isPhotoOBB); if (!active.length) { showToast("Selecione uma caixa para duplicar."); return; }
    const src = active[0], p = getObjectCanvasPose(src);
    const dup = makeFabricRect({ id: `box_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 5)}`, cx: (p.cx + 18) * state.scaleX, cy: (p.cy + 18) * state.scaleY, w: p.w * state.scaleX, h: p.h * state.scaleY, theta_deg: p.angle, rot90: src.dataRot90 || 0, confidence: 1.0, warnings: [] }, boxObjects().length);
    clampBoxObjToScan(dup); canvas.add(dup); canvas.setActiveObject(dup); updateBoxVisualStyles(); commitEdit(true); showToast("Caixa duplicada");
  }
  function mergeSelected() {
    const active = canvas.getActiveObjects().filter((o) => o.isPhotoOBB); if (active.length < 2) { showToast("Selecione 2 ou mais caixas (Shift + Clique) para unir."); return; }
    const pts = active.flatMap((o) => { const p = getObjectCanvasPose(o), r = (p.angle * Math.PI) / 180, c = Math.cos(r), s = Math.sin(r), hw = p.w / 2, hh = p.h / 2; return [[-hw, -hh], [hw, -hh], [hw, hh], [-hw, hh]].map(([u, v]) => [p.cx + u * c - v * s, p.cy + u * s + v * c]); });
    const dominant = active.reduce((a, b) => (getObjectCanvasPose(b).w * getObjectCanvasPose(b).h > getObjectCanvasPose(a).w * getObjectCanvasPose(a).h ? b : a));
    const angles = new Set(active.map((o) => (getObjectCanvasPose(o).angle * Math.PI) / 180));
    for (let i = 0; i < pts.length; i++) for (let j = i + 1; j < pts.length; j++) angles.add(Math.atan2(pts[j][1] - pts[i][1], pts[j][0] - pts[i][0]));
    let best = null;
    for (const rad of angles) {
      const c = Math.cos(rad), s = Math.sin(rad); let minU = Infinity, maxU = -Infinity, minV = Infinity, maxV = -Infinity;
      for (const [px, py] of pts) { const u = px * c + py * s, v = -px * s + py * c; if (u < minU) minU = u; if (u > maxU) maxU = u; if (v < minV) minV = v; if (v > maxV) maxV = v; }
      const w = maxU - minU, h = maxV - minV, area = w * h;
      if (!best || area < best.area) { const cu = (minU + maxU) / 2, cv = (minV + maxV) / 2; best = { area, cx: cu * c - cv * s, cy: cu * s + cv * c, w, h, angDeg: (rad * 180) / Math.PI }; }
    }
    const n = normalizeAngleRect(best.w, best.h, best.angDeg);
    canvas.discardActiveObject(); active.forEach((o) => canvas.remove(o));
    const m = makeFabricRect({ id: dominant.boxId, cx: best.cx * state.scaleX, cy: best.cy * state.scaleY, w: n.w * state.scaleX, h: n.h * state.scaleY, theta_deg: n.theta_deg, rot90: dominant.dataRot90 || 0 }, 0);
    canvas.add(m); canvas.setActiveObject(m); updateBoxVisualStyles(); commitEdit(true);
  }
  function splitSelected(axis = "v") {
    const active = canvas.getActiveObjects().filter((o) => o.isPhotoOBB); if (active.length !== 1) { showToast("Selecione exatamente 1 caixa para dividir."); return; }
    const o = active[0], p = getObjectCanvasPose(o), r = (p.angle * Math.PI) / 180, c = Math.cos(r), s = Math.sin(r), vertical = axis !== "h";
    const nw = vertical ? p.w / 2 : p.w, nh = vertical ? p.h : p.h / 2, dx = vertical ? (p.w / 4) * c : -(p.h / 4) * s, dy = vertical ? (p.w / 4) * s : (p.h / 4) * c;
    canvas.remove(o);
    const a = makeFabricRect({ id: `${o.boxId}_a`, cx: (p.cx - dx) * state.scaleX, cy: (p.cy - dy) * state.scaleY, w: nw * state.scaleX, h: nh * state.scaleY, theta_deg: p.angle, rot90: o.dataRot90 || 0 }, 0);
    const b = makeFabricRect({ id: `${o.boxId}_b`, cx: (p.cx + dx) * state.scaleX, cy: (p.cy + dy) * state.scaleY, w: nw * state.scaleX, h: nh * state.scaleY, theta_deg: p.angle, rot90: o.dataRot90 || 0 }, 1);
    canvas.add(a, b); canvas.setActiveObject(a); updateBoxVisualStyles(); commitEdit(true);
  }
  function deleteSelected() { const active = canvas.getActiveObjects().filter((o) => o.isPhotoOBB); if (!active.length) return; canvas.discardActiveObject(); active.forEach((o) => canvas.remove(o)); updateBoxVisualStyles(); commitEdit(true); }
  function getPrecisionTargets() { const sel = canvas.getActiveObjects().filter((o) => o.isPhotoOBB); return sel.length ? sel : boxObjects().length === 1 ? boxObjects() : []; }
  function rotateSelected90(delta) { const t = getPrecisionTargets(); if (!t.length) return; t.forEach((o) => { o.dataRot90 = (((o.dataRot90 || 0) + delta) % 360 + 360) % 360; }); canvas.requestRenderAll(); commitEdit(true); }
  function applyWorldMutation(targetObjs, mutator) {
    const activeObj = canvas.getActiveObject(), hadSel = activeObj?.type === "activeSelection", poses = targetObjs.map((o) => ({ o, pose: getObjectCanvasPose(o) }));
    if (hadSel) canvas.discardActiveObject();
    for (const { o, pose } of poses) { mutator(o, pose); clampBoxObjToScan(o); }
    if (hadSel && targetObjs.length > 1) canvas.setActiveObject(new fabric.ActiveSelection(targetObjs, { canvas }));
    else if (targetObjs.length === 1 && canvas.getActiveObject() !== targetObjs[0]) canvas.setActiveObject(targetObjs[0]);
    updateBoxVisualStyles(); canvas.requestRenderAll(); commitEdit(false);
  }
  function nudgeSelectedAngle(deltaDeg) {
    const t = getPrecisionTargets(); if (!t.length) { showToast("Selecione uma caixa para inclinar."); return; }
    applyWorldMutation(t, (o, p) => {
      let ang = p.angle + deltaDeg; if (Math.abs(ang) < 0.025) ang = 0;
      const n = normalizeAngleRect(p.w, p.h, Math.round(ang * 100) / 100);
      o.set({ left: p.cx, top: p.cy, width: n.w, height: n.h, scaleX: 1, scaleY: 1, angle: n.theta_deg }); o.dataRot90 = (((o.dataRot90 || 0) + n.rotDelta) % 360 + 360) % 360;
    });
  }
  function zeroSelectedAngle() { const t = getPrecisionTargets(); if (!t.length) { showToast("Selecione uma caixa para zerar a inclinação."); return; } applyWorldMutation(t, (o, p) => o.set({ left: p.cx, top: p.cy, width: p.w, height: p.h, scaleX: 1, scaleY: 1, angle: 0 })); showToast("Inclinação zerada para 0.0°"); }
  function insetSelectedBoxes(px) {
    const t = getPrecisionTargets(); if (!t.length) { showToast("Selecione uma caixa para ajustar bordas."); return; }
    const dw = (px * 2) / Math.max(0.01, state.scaleX), dh = (px * 2) / Math.max(0.01, state.scaleY);
    applyWorldMutation(t, (o, p) => o.set({ left: p.cx, top: p.cy, width: Math.max(8, p.w + dw), height: Math.max(8, p.h + dh), scaleX: 1, scaleY: 1, angle: p.angle }));
    showToast(px < 0 ? `Bordas encolhidas (${px} px)` : `Bordas expandidas (+${px} px)`);
  }
  function selectAllBoxes() { const objs = boxObjects(); if (!objs.length) return; canvas.discardActiveObject(); canvas.setActiveObject(objs.length === 1 ? objs[0] : new fabric.ActiveSelection(objs, { canvas })); updateBoxVisualStyles(); if (state.loupeOpen) renderLoupeStrip(); }
  function undoRedo(dir) {
    const scan = currentScan(), st = scan && state.history.get(scan.id); if (!st) return;
    if (dir < 0 && st.undo.length > 1) { st.redo.push(st.undo.pop()); renderCanvasBoxes(JSON.parse(st.undo[st.undo.length - 1])); scheduleSave(true, "edited"); }
    else if (dir > 0 && st.redo.length > 0) { const n = st.redo.pop(); st.undo.push(n); renderCanvasBoxes(JSON.parse(n)); scheduleSave(true, "edited"); }
  }
  async function redetectCurrentScan() {
    const scan = currentScan(); if (!scan) return;
    await flushPendingSave(); canvas.discardActiveObject(); canvas.requestRenderAll();
    try { await apiJson(`/api/scans/${encodeURIComponent(scan.id)}/reset`, { method: "POST" }); if (state.manifest?.progress) state.manifest.progress.queue_active = true; await pollScans(); showToast("Scan reenfileirado para IA"); }
    catch (err) { showToast(`Erro ao re-detectar: ${err.message}`); }
  }
  function restoreInitialScanBoxes() {
    const scan = currentScan(), st = scan && state.history.get(scan.id); if (!scan) return;
    if (st && st.undo.length > 1) { const init = JSON.parse(st.undo[0]); st.undo = [st.undo[0]]; st.redo = []; canvas.discardActiveObject(); renderCanvasBoxes(init); scheduleSave(true, "edited"); showToast("Caixas iniciais do scan restauradas"); }
    else redetectCurrentScan();
  }

  /* ─── Recent Folders, Project Opening & Export Dialog ─── */
  const RECENT_KEY = "photo-cutter:recent-folders";
  function loadRecentFolders() {
    try { const arr = JSON.parse(localStorage.getItem(RECENT_KEY) || "[]"); return Array.isArray(arr) ? arr.filter((x) => typeof x === "string" && x.trim()).slice(0, 3) : []; } catch (_e) { return []; }
  }
  function recordRecentFolder(dir) {
    const clean = (dir || "").trim(); if (!clean) return;
    const next = [clean, ...loadRecentFolders().filter((p) => p !== clean)].slice(0, 3);
    try { localStorage.setItem(RECENT_KEY, JSON.stringify(next)); } catch (_e) {}
    renderRecentFolders();
  }
  function renderRecentFolders() {
    const wrap = $("recent-folders"); if (!wrap) return;
    const items = loadRecentFolders(); wrap.innerHTML = "";
    if (!items.length) { wrap.classList.add("hidden"); return; }
    wrap.classList.remove("hidden");
    wrap.appendChild(mkEl("span", "recent-label", "Pastas recentes"));
    const list = mkEl("div", "recent-list");
    items.forEach((dir) => {
      const name = dir.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || dir;
      const btn = mkEl("button", "recent-btn"); btn.type = "button"; btn.title = `Reabrir ${dir}`;
      btn.append(mkEl("span", "recent-name", `Reabrir: ${name}`), mkEl("span", "recent-path mono", dir));
      btn.addEventListener("click", () => openProjectPath(dir, false));
      list.appendChild(btn);
    });
    wrap.appendChild(list);
  }

  async function openProjectPath(sourcePath, autoStart = false) {
    if (!sourcePath?.trim()) { showToast("Informe o caminho da pasta com os scans."); return; }
    try {
      const snap = await apiJson("/api/project/open", { method: "POST", body: JSON.stringify({ source_dir: sourcePath.trim(), auto_start: autoStart }) });
      state.sheetCells.clear(); previewCache.forEach((e) => { if (e.img) e.img.src = ""; }); previewCache.clear(); state.selectedSheetKey = null; state.manifest = snap;
      if ($("input-source-dir")) $("input-source-dir").value = snap.source_dir || sourcePath.trim();
      recordRecentFolder(snap.source_dir || sourcePath.trim());
      setView("sheet"); updateFolderSummary(snap, true); renderProgress(); renderContactSheet(); schedulePollIfActive(); showToast(`${snap.scans.length} arquivo(s) na pasta`);
    } catch (err) { showToast(`Erro ao abrir pasta: ${err.message}`); }
  }

  function openFolderDialog() {
    const dlg = $("folder-dialog"), inp = $("input-source-dir"); if (!dlg) return;
    if (state.manifest?.source_dir && inp) inp.value = state.manifest.source_dir;
    if (!dlg.open) dlg.showModal(); if (inp) { inp.focus(); inp.select(); }
  }

  async function pickFolderOrOpenDialog() {
    try { const r = await apiJson("/api/project/pick-dir", { method: "POST" }); if (r?.path) { await openProjectPath(r.path, false); return; } } catch (_e) {}
    openFolderDialog();
  }

  const getExportScope = () => document.querySelector('input[name="export-scope"]:checked')?.value || "approved";
  const getExportFmt = () => document.querySelector('input[name="export-fmt"]:checked')?.value || "png";

  function updatePrefixPreview() {
    const el = $("export-prefix-preview"); if (!el) return;
    const safe = ($("export-prefix")?.value || "").trim().replace(/[/\\:*?"<>|\x00-\x1f]/g, "_").replace(/_+/g, "_").replace(/_+$/, "");
    const fmt = getExportFmt(), ext = fmt === "jpeg" ? "jpg" : fmt === "tiff" ? "tif" : "png", stem = currentScan() ? currentScan().filename.replace(/\.[^.]+$/, "") : "scan_01";
    el.textContent = safe ? `Exemplo: ${safe}_${stem}_01.${ext}` : `Exemplo: ${stem}_01.${ext}`;
  }

  function updateExportSummary() {
    updatePrefixPreview(); const sum = $("export-summary-text"); if (!sum) return;
    const scans = state.manifest?.scans || [], scope = getExportScope();
    const sel = scope === "selected" ? (currentScan() ? [currentScan()] : []) : scope === "all" ? scans.filter((s) => ["approved", "edited", "ready"].includes(s.status)) : scans.filter((s) => s.status === "approved");
    const photos = sel.reduce((a, s) => a + (s.boxes?.length || 0), 0), fmt = getExportFmt(), fmtLabel = fmt === "jpeg" ? "JPG" : fmt === "tiff" ? "TIFF" : "PNG";
    sum.textContent = sel.length ? `${sel.length} scan(s) · ${photos} foto(s) em ${fmtLabel}.` : "Nenhum scan elegível para o escopo selecionado.";
  }

  function openExportDialog() {
    if (!state.manifest?.source_dir) { showToast("Abra uma pasta de scans primeiro."); return; }
    const dir = $("input-export-dir"), dlg = $("export-dialog");
    if (dir && (!dir.value || dir.dataset.syncedDefault === "1")) { dir.value = state.manifest.output_dir || ""; dir.dataset.syncedDefault = "1"; }
    if ($("export-result-box") && !state.manifest.progress?.export_active) {
      $("export-result-box").classList.add("hidden"); if ($("export-progress-fill")) $("export-progress-fill").style.width = "0%";
      $("btn-open-output-dir")?.classList.add("hidden"); $("export-errors-list")?.classList.add("hidden");
    }
    syncSliderVars($("export-border-inset")); updateExportSummary(); if (dlg && !dlg.open) dlg.showModal();
  }

  /* ─── Light-Dismiss Dialogs & Offline Popover Fallback ─── */
  if (!("closedBy" in HTMLDialogElement.prototype)) {
    ["folder-dialog", "export-dialog", "zoom-dialog"].map($).filter(Boolean).forEach((dlg) => {
      let downOut = false;
      const out = (e) => { const r = dlg.getBoundingClientRect(); return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom; };
      dlg.addEventListener("pointerdown", (e) => { downOut = out(e); });
      dlg.addEventListener("pointerup", (e) => { if (downOut && out(e)) dlg.close(); downOut = false; });
    });
  }

  const hasNativePopover = Object.hasOwn(HTMLElement.prototype, "popover");
  if (!hasNativePopover && $("btn-shortcuts") && $("shortcuts-popover")) {
    const btn = $("btn-shortcuts"), pop = $("shortcuts-popover");
    btn.addEventListener("click", (e) => { e.stopPropagation(); pop.classList.toggle(":popover-open"); });
    document.addEventListener("click", (e) => { if (pop.classList.contains(":popover-open") && !pop.contains(e.target) && e.target !== btn) pop.classList.remove(":popover-open"); });
  }

  /* ─── Command Dispatch & Event Wiring ─── */
  function runCommand(cmd) {
    const cmds = {
      "tilt-ccw-05": () => nudgeSelectedAngle(-0.5), "tilt-ccw-01": () => nudgeSelectedAngle(-0.1), "tilt-zero": zeroSelectedAngle,
      "tilt-cw-01": () => nudgeSelectedAngle(0.1), "tilt-cw-05": () => nudgeSelectedAngle(0.5), "inset-2px": () => insetSelectedBoxes(-2), "expand-2px": () => insetSelectedBoxes(2),
      "rot-ccw": () => rotateSelected90(-90), "rot-cw": () => rotateSelected90(90), "duplicate-box": duplicateSelectedBox, delete: deleteSelected,
      compare: () => { const objs = boxObjects(), p = canvas.getActiveObjects().find((o) => o.isPhotoOBB) || objs[0]; if (p && state.currentScanId) openCropPreview(state.currentScanId, objs.indexOf(p)); },
    };
    cmds[cmd]?.();
  }
  document.addEventListener("click", (e) => {
    const cmdBtn = e.target.closest("[data-cmd]"); if (cmdBtn) { runCommand(cmdBtn.dataset.cmd); return; }
    const toneBtn = e.target.closest("#tone-switcher [data-tone]"); if (toneBtn) { applyTone(toneBtn.dataset.tone); return; }
    const filterBtn = e.target.closest("#filter-tabs [data-filter]"); if (filterBtn) { state.sheetFilter = filterBtn.dataset.filter || "all"; renderContactSheet(); }
  });
  $("contact-sheet-grid")?.addEventListener("click", (e) => {
    const cell = e.target.closest(".sheet-cell"); if (!cell) return;
    const key = cell.dataset.key, scanId = cell.dataset.scanId, boxIdx = Number(cell.dataset.boxIdx || 0), act = e.target.closest("[data-action]")?.dataset.action;
    selectSheetCell(key);
    if (act === "edit") openScanInEditor(scanId, cell.dataset.kind === "crop" ? boxIdx : null);
    else if (act === "rot-ccw") rotateSheetBox(scanId, boxIdx, -90); else if (act === "rot-cw") rotateSheetBox(scanId, boxIdx, 90);
    else if (act === "compare") openCropPreview(scanId, boxIdx); else if (act === "approve") toggleApproveScan(scanId); else if (act === "delete") deleteSheetBox(scanId, boxIdx);
  });
  $("contact-sheet-grid")?.addEventListener("dblclick", (e) => { const c = e.target.closest(".sheet-cell"); if (c && !e.target.closest(".cell-actions")) openScanInEditor(c.dataset.scanId, c.dataset.kind === "crop" ? Number(c.dataset.boxIdx || 0) : null); });
  async function rotateZoomCrop(delta) {
    const zp = state.zoomPreview; if (!zp.scanId) return;
    if (state.view === "editor" && state.currentScanId === zp.scanId) { const obj = boxObjects().find((o) => o.boxId === zp.boxId); if (obj) { canvas.setActiveObject(obj); rotateSelected90(delta); } }
    else await rotateSheetBox(zp.scanId, zp.boxIdx, delta);
    await renderZoomCompareModalContents();
  }
  [
    ["btn-folder", pickFolderOrOpenDialog], ["btn-empty-open-folder", pickFolderOrOpenDialog], ["btn-close-folder-dialog", () => $("folder-dialog")?.close()],
    ["btn-fetch-models", triggerModelFetch], ["btn-dismiss-model-banner", () => { state.modelBannerDismissed = true; renderModelUi(); }],
    ["btn-close-zoom-dialog", () => $("zoom-dialog")?.close()],
    ["btn-zoom-auto-levels", () => { state.zoomPreview.autoLevels = !state.zoomPreview.autoLevels; rebuildZoomEnhancedBuffer(); drawZoomCompareSplit(); syncZoomToolbarState(); }],
    ["btn-zoom-restore-color", () => { state.zoomPreview.restoreColor = !state.zoomPreview.restoreColor; rebuildZoomEnhancedBuffer(); drawZoomCompareSplit(); syncZoomToolbarState(); }],
    ["btn-zoom-rot-ccw", () => rotateZoomCrop(-90)], ["btn-zoom-rot-cw", () => rotateZoomCrop(90)],
    ["btn-zoom-split-reset", () => { state.zoomPreview.splitPct = 50; drawZoomCompareSplit(); syncZoomToolbarState(); }],
    ["btn-cmp-zoom-out", () => setCompareZoom(state.zoomPreview.zoom / 1.35)],
    ["btn-cmp-zoom-reset", () => setCompareZoom(1)],
    ["btn-cmp-zoom-in", () => setCompareZoom(state.zoomPreview.zoom * 1.35)],
    ["btn-export", openExportDialog], ["btn-cancel-export", () => $("export-dialog")?.close()],
    ["btn-back-sheet", exitEditorToSheet], ["btn-prev-scan", () => stepScan(-1)], ["btn-next-scan", () => stepScan(1)],
    ["btn-approve-scan", () => scheduleSave(true, "approved")], ["btn-select", () => togglePanMode(false)], ["btn-add", addBox],
    ["btn-duplicate", duplicateSelectedBox], ["btn-merge", mergeSelected], ["btn-split-v", () => splitSelected("v")], ["btn-split-h", () => splitSelected("h")], ["btn-undo", () => undoRedo(-1)], ["btn-redo", () => undoRedo(1)],
    ["btn-grid", () => { toggleAlignmentGrid(); $("btn-grid")?.blur(); }], ["btn-toggle-loupe", () => { toggleLoupeStrip(); $("btn-toggle-loupe")?.blur(); }],
    ["btn-close-loupe", () => toggleLoupeStrip(false)], ["btn-redetect", redetectCurrentScan], ["btn-reset-scan", restoreInitialScanBoxes],
    ["btn-zoom-out", () => zoomBy(1 / 1.25)], ["zoom-level", () => setAbsoluteZoom(1.0)], ["btn-zoom-in", () => zoomBy(1.25)], ["btn-zoom-fit", fitZoom],
  ].forEach(([id, fn]) => $(id)?.addEventListener("click", fn));
  $("scale-slider")?.addEventListener("input", () => applySheetScale($("scale-slider").value));
  $("compare-slider")?.addEventListener("input", () => { state.zoomPreview.splitPct = Number($("compare-slider").value) || 0; drawZoomCompareSplit(); syncZoomToolbarState(); });
  $("input-export-dir")?.addEventListener("input", () => { $("input-export-dir").dataset.syncedDefault = "0"; });
  $("export-prefix")?.addEventListener("input", updatePrefixPreview);
  document.querySelectorAll('input[name="export-scope"], input[name="export-fmt"]').forEach((el) => el.addEventListener("change", updateExportSummary));
  $("export-border-inset")?.addEventListener("input", () => { const sl = $("export-border-inset"), px = Number(sl.value) || 0; syncSliderVars(sl); sl.setAttribute("aria-valuetext", `${px} px`); if ($("export-border-inset-val")) $("export-border-inset-val").textContent = `${px} px`; });
  $("btn-pick-dir")?.addEventListener("click", async () => { try { const r = await apiJson("/api/project/pick-dir", { method: "POST" }); if (r?.path) { if ($("input-source-dir")) $("input-source-dir").value = r.path; await openProjectPath(r.path, false); $("folder-dialog")?.close(); } } catch (err) { showToast(err.message); } });
  $("btn-open-dir")?.addEventListener("click", async () => { await openProjectPath($("input-source-dir")?.value || "", false); $("folder-dialog")?.close(); });
  $("input-source-dir")?.addEventListener("keydown", async (e) => { if (e.key === "Enter") { e.preventDefault(); await openProjectPath($("input-source-dir").value, false); $("folder-dialog")?.close(); } });
  $("btn-pick-export-dir")?.addEventListener("click", async () => { try { const r = await apiJson("/api/project/pick-dir", { method: "POST" }); if (r?.path && $("input-export-dir")) { $("input-export-dir").value = r.path; $("input-export-dir").dataset.syncedDefault = "0"; } } catch (err) { showToast(err.message); } });
  $("btn-open-output-dir")?.addEventListener("click", async () => { try { await apiJson("/api/project/open-output", { method: "POST", body: JSON.stringify({ output_dir: $("input-export-dir")?.value.trim() || state.manifest?.output_dir || null }) }); } catch (err) { showToast(`Não foi possível abrir pasta: ${err.message}`); } });
  $("btn-queue-action")?.addEventListener("click", async () => {
    const btn = $("btn-queue-action"); if (!btn || btn.disabled) return; btn.disabled = true;
    try {
      const p = state.manifest?.progress, scans = state.manifest?.scans || [];
      if (p?.queue_active) { await apiJson("/api/queue/stop", { method: "POST" }); await pollScans(); showToast("Fila pausada"); return; }
      if (scans.some((s) => PENDING_STATUSES.has(s.status))) { const res = await apiJson("/api/queue/start", { method: "POST" }); if (state.manifest?.progress) state.manifest.progress.queue_active = res.started; schedulePollIfActive(); await pollScans(); showToast(res.started ? "Detecção iniciada" : "Nenhum scan pendente"); return; }
      const pending = scans.filter((s) => s.status === "ready" || s.status === "edited");
      for (let i = 0; i < pending.length; i += 1) { showToast(`Aprovando ${i + 1}/${pending.length}…`); await saveScanBoxesRemote(pending[i].id, pending[i].boxes || [], "approved"); }
      if (pending.length) { renderProgress(); renderContactSheet(); showToast(`${pending.length} scan(s) aprovados!`); }
    } catch (err) { showToast(err.message); } finally { btn.disabled = false; }
  });
  const zCanvas = $("zoom-compare-canvas");
  if (zCanvas) {
    const updateSplit = (x) => { const r = zCanvas.getBoundingClientRect(); if (!r.width) return; state.zoomPreview.splitPct = Math.max(0, Math.min(100, Math.round(((x - r.left) / r.width) * 100))); drawZoomCompareSplit(); syncZoomToolbarState(); };
    zCanvas.addEventListener("wheel", (e) => {
      e.preventDefault(); const r = zCanvas.getBoundingClientRect();
      setCompareZoom(state.zoomPreview.zoom * (e.deltaY < 0 ? 1.2 : 1 / 1.2), e.clientX - r.left, e.clientY - r.top);
    }, { passive: false });
    zCanvas.addEventListener("dblclick", (e) => {
      const r = zCanvas.getBoundingClientRect();
      setCompareZoom(state.zoomPreview.zoom > 1.05 ? 1 : 2.5, e.clientX - r.left, e.clientY - r.top);
    });
    zCanvas.addEventListener("pointerdown", (e) => {
      const zp = state.zoomPreview, r = zCanvas.getBoundingClientRect(), splitClientX = r.left + (zp.splitPct / 100) * r.width;
      const nearSplit = Math.abs(e.clientX - splitClientX) <= 22;
      zp.dragMode = zp.zoom > 1.001 && !nearSplit ? "pan" : "split";
      zp.lastX = e.clientX; zp.lastY = e.clientY;
      try { zCanvas.setPointerCapture(e.pointerId); } catch (_e) {}
      if (zp.dragMode === "split") updateSplit(e.clientX);
      else zCanvas.classList.add("is-panning");
    });
    zCanvas.addEventListener("pointermove", (e) => {
      const zp = state.zoomPreview;
      if (zp.dragMode === "split") { updateSplit(e.clientX); return; }
      if (zp.dragMode === "pan") {
        zp.panX += e.clientX - zp.lastX; zp.panY += e.clientY - zp.lastY;
        zp.lastX = e.clientX; zp.lastY = e.clientY; drawZoomCompareSplit(); return;
      }
      const r = zCanvas.getBoundingClientRect(), splitClientX = r.left + (zp.splitPct / 100) * r.width;
      zCanvas.style.cursor = zp.zoom > 1.001 && Math.abs(e.clientX - splitClientX) > 22 ? "grab" : "ew-resize";
    });
    const stop = (e) => { state.zoomPreview.dragMode = null; zCanvas.classList.remove("is-panning"); try { if (zCanvas.hasPointerCapture(e.pointerId)) zCanvas.releasePointerCapture(e.pointerId); } catch (_e) {} };
    zCanvas.addEventListener("pointerup", stop); zCanvas.addEventListener("pointercancel", stop);
    if ("ResizeObserver" in window) new ResizeObserver(() => { if ($("zoom-dialog")?.open) drawZoomCompareSplit(); }).observe($("zoom-compare-stage"));
  }

  $("btn-confirm-export")?.addEventListener("click", async () => {
    await flushPendingSave(); const scan = currentScan(), outDir = $("input-export-dir")?.value.trim() || "", btn = $("btn-confirm-export");
    if (!outDir) { showToast("Informe a pasta de destino para exportar."); $("input-export-dir")?.focus(); return; }
    try {
      btn.disabled = true; const scope = getExportScope(), fmt = getExportFmt();
      const res = await apiJson("/api/export", {
        method: "POST",
        body: JSON.stringify({
          scope, fmt, output_dir: outDir, scan_ids: scope === "selected" && scan ? [scan.id] : null,
          border_inset_px: Math.max(0, Math.min(24, Number.parseInt($("export-border-inset")?.value || "0", 10) || 0)),
          sharpen: Boolean($("export-sharpen")?.checked), auto_levels: Boolean($("export-auto-levels")?.checked), restore_color: Boolean($("export-restore-color")?.checked),
          filename_prefix: ($("export-prefix")?.value || "").trim() || null, exif_date: ($("export-exif-date")?.value || "").trim() || null,
        }),
      });
      if (state.manifest) state.manifest.output_dir = res.output_dir || outDir;
      $("export-result-box")?.classList.remove("hidden"); $("btn-open-output-dir")?.classList.add("hidden"); $("export-errors-list")?.classList.add("hidden");
      if (res.total === 0) { if ($("export-progress-fill")) $("export-progress-fill").style.width = "0%"; if ($("export-progress-status")) $("export-progress-status").textContent = "Nenhum scan elegível para este escopo."; btn.disabled = false; showToast("Nenhum scan para exportar neste escopo."); return; }
      if (state.manifest?.progress) { Object.assign(state.manifest.progress, { export_active: true, export_done: 0, export_total: res.total }); state.wasExporting = true; }
      if ($("export-progress-fill")) $("export-progress-fill").style.width = "0%"; if ($("export-progress-status")) $("export-progress-status").textContent = `Exportando 0 / ${res.total} (0%)…`;
      renderProgress(); schedulePollIfActive();
    } catch (err) { btn.disabled = false; showToast(`Exportação falhou: ${err.message}`); }
  });

  if ($("canvas-container") && "ResizeObserver" in window) new ResizeObserver(() => { if (state.view === "editor") { resizeCanvasViewport(); fitZoom(); } }).observe($("canvas-container"));

  /* ─── Keyboard Shortcuts (Sheet + Editor) ─── */
  window.addEventListener("keydown", (e) => {
    const tag = e.target?.tagName || ""; if (["INPUT", "TEXTAREA", "SELECT"].includes(tag)) return;
    if ($("zoom-dialog")?.open) {
      if (e.key === "+" || e.key === "=") { e.preventDefault(); setCompareZoom(state.zoomPreview.zoom * 1.35); }
      else if (e.key === "-") { e.preventDefault(); setCompareZoom(state.zoomPreview.zoom / 1.35); }
      else if (e.key === "0") { e.preventDefault(); setCompareZoom(1); }
      return;
    }
    if ($("folder-dialog")?.open || $("export-dialog")?.open) return;
    if (e.key === "Escape" && !hasNativePopover && $("shortcuts-popover")?.classList.contains(":popover-open")) { $("shortcuts-popover").classList.remove(":popover-open"); return; }

    if (state.view === "sheet") {
      const grid = $("contact-sheet-grid"), cells = grid ? [...grid.querySelectorAll(".sheet-cell")] : [], curIdx = cells.findIndex((c) => c.dataset.key === state.selectedSheetKey), selCell = curIdx >= 0 ? cells[curIdx] : null;
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") { e.preventDefault(); undoSheetAction(); return; }
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      const key = e.key.toLowerCase();
      if (["arrowright", "arrowleft", "arrowdown", "arrowup"].includes(key)) {
        if (!cells.length) return; e.preventDefault();
        const cols = Math.max(1, getComputedStyle(grid).gridTemplateColumns.split(" ").filter(Boolean).length), step = key === "arrowright" ? 1 : key === "arrowleft" ? -1 : key === "arrowdown" ? cols : -cols;
        selectSheetCell(cells[Math.max(0, Math.min(cells.length - 1, curIdx < 0 ? 0 : curIdx + step))].dataset.key, true); return;
      }
      if (!selCell) return;
      const scanId = selCell.dataset.scanId, boxIdx = Number(selCell.dataset.boxIdx || 0), isCrop = selCell.dataset.kind === "crop";
      if (e.key === "Enter") { e.preventDefault(); const k = selCell.dataset.key; toggleApproveScan(scanId, "approved").then(() => jumpToNextPendingSheetCell(k)); }
      else if (key === "q" && isCrop) { e.preventDefault(); rotateSheetBox(scanId, boxIdx, -90); }
      else if (key === "e" && isCrop) { e.preventDefault(); rotateSheetBox(scanId, boxIdx, 90); }
      else if ((key === "c" || e.code === "Space") && isCrop) { e.preventDefault(); openCropPreview(scanId, boxIdx); }
      else if (key === "f") { e.preventDefault(); openScanInEditor(scanId, isCrop ? boxIdx : null); }
      else if ((key === "delete" || key === "backspace") && isCrop) { e.preventDefault(); deleteSheetBox(scanId, boxIdx); }
      return;
    }

    if (state.view !== "editor") return;
    if (e.code === "Space" && !e.ctrlKey && !e.metaKey && !e.altKey) { e.preventDefault(); if (!state.spaceHeld) { state.spaceHeld = true; syncPanInteractivity(); } return; }
    if (e.key === "Escape") { if (isDrawingBox && draftRect) { canvas.remove(draftRect); isDrawingBox = false; draftRect = null; drawStart = null; return; } if (state.panMode) { togglePanMode(false); return; } exitEditorToSheet(); return; }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a") { e.preventDefault(); selectAllBoxes(); return; }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") { e.preventDefault(); undoRedo(e.shiftKey ? 1 : -1); return; }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "y") { e.preventDefault(); undoRedo(1); return; }
    if (e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey && e.key.startsWith("Arrow")) { e.preventDefault(); if (e.key === "ArrowLeft") panBy(80, 0); else if (e.key === "ArrowRight") panBy(-80, 0); else if (e.key === "ArrowUp") panBy(0, 80); else if (e.key === "ArrowDown") panBy(0, -80); return; }
    if (!e.ctrlKey && !e.metaKey && !e.altKey && ["[", "]", "{", "}"].includes(e.key)) { e.preventDefault(); nudgeSelectedAngle((e.key === "[" || e.key === "{" ? -1 : 1) * (e.shiftKey ? 0.1 : 0.5)); return; }
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const key = e.key.toLowerCase(), keyMap = {
      v: () => togglePanMode(false), h: () => togglePanMode(), a: addBox, d: duplicateSelectedBox, m: mergeSelected, s: () => splitSelected(e.shiftKey ? "h" : "v"),
      q: () => rotateSelected90(-90), e: () => rotateSelected90(90), g: toggleAlignmentGrid, p: toggleLoupeStrip, r: redetectCurrentScan, c: () => runCommand("compare"),
      1: () => setAbsoluteZoom(1.0), 2: () => setAbsoluteZoom(2.0), delete: deleteSelected, backspace: deleteSelected, "+": () => zoomBy(1.25), "=": () => zoomBy(1.25), "-": () => zoomBy(1 / 1.25), 0: fitZoom,
      enter: () => scheduleSave(true, "approved"), arrowleft: () => stepScan(-1), arrowright: () => stepScan(1),
    };
    if (keyMap[key]) { e.preventDefault(); keyMap[key](); }
    else if (key === "tab") { const objs = boxObjects(); if (!objs.length) return; e.preventDefault(); canvas.setActiveObject(objs[(objs.indexOf(canvas.getActiveObject()) + 1) % objs.length]); updateBoxVisualStyles(); if (state.loupeOpen) renderLoupeStrip(); }
  });
  window.addEventListener("keyup", (e) => { if (e.code === "Space" && state.spaceHeld) { state.spaceHeld = false; syncPanInteractivity(); } });
  window.addEventListener("blur", () => { if (state.spaceHeld) { state.spaceHeld = false; syncPanInteractivity(); } });

  /* ─── Bootstrap ─── */
  try { applyTone(localStorage.getItem(TONE_KEY) || "neutral", false); } catch (_e) { applyTone("neutral", false); }
  try { applySheetScale(localStorage.getItem(SCALE_KEY) || 300, false); } catch (_e) { applySheetScale(300, false); }
  syncSliderVars($("compare-slider")); syncSliderVars($("export-border-inset")); renderRecentFolders(); setView("empty"); checkModelStatus();
  (async () => {
    try {
      const data = await apiJson("/api/scans"); state.manifest = data;
      if (data.source_dir) {
        if ($("input-source-dir")) $("input-source-dir").value = data.source_dir;
        recordRecentFolder(data.source_dir);
      }
      updateFolderSummary(data, Boolean(data.source_dir)); renderProgress();
      if (data.source_dir) { setView("sheet"); renderContactSheet(); }
      schedulePollIfActive();
    } catch (_e) { setView("empty"); }
  })();
})();
