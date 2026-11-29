use crate::detector::{detect_scan_obbs, load_sam_sessions, SamSessions};
use crate::domain::{
    home_dir, status_pt_br, BatchManifest, PhotoOBB, ProgressInfo, ScanRecord, WorkspaceSnapshot,
    STATUS_APPROVED, STATUS_EDITED, STATUS_ERROR, STATUS_ORIENTING, STATUS_QUEUED, STATUS_READING,
    STATUS_READY, STATUS_SEGMENTING, WARN_ZERO_BOXES,
};
use crate::exporter::{decode_scan_rgb, export_scan_crops, select_scans_for_export, write_jpeg_preview};
use crate::orientation::{load_orientation_session, orient_scan_boxes};
use ort::session::Session;
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::UNIX_EPOCH;

static CACHED_SAM: OnceLock<Mutex<Option<SamSessions>>> = OnceLock::new();
static CACHED_ORIENT: OnceLock<Mutex<Option<Session>>> = OnceLock::new();

const SUPPORTED_EXTS: &[&str] = &["png", "jpg", "jpeg", "tif", "tiff", "bmp", "webp", "pdf"];

pub fn default_state_dir_for(source_dir: &Path) -> PathBuf {
    let canonical = source_dir
        .canonicalize()
        .unwrap_or_else(|_| source_dir.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(canonical.to_string_lossy().as_bytes());
    let digest = &hex::encode(hasher.finalize())[..16];
    home_dir().join(".cache/photo-cutter").join(digest)
}

pub fn default_output_dir_for(source_dir: &Path) -> PathBuf {
    let canonical = source_dir
        .canonicalize()
        .unwrap_or_else(|_| source_dir.to_path_buf());
    let parent = canonical.parent().unwrap_or_else(|| Path::new("."));
    let name = canonical
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("scans");
    parent.join(format!("{name}_output"))
}

pub fn ensure_within(target: &Path, root: &Path) -> Result<PathBuf, String> {
    let root_canon = root
        .canonicalize()
        .unwrap_or_else(|_| root.to_path_buf());
    let target_canon = if target.exists() {
        target
            .canonicalize()
            .map_err(|e| format!("Caminho inválido {}: {e}", target.display()))?
    } else if let Some(parent) = target.parent() {
        let p_canon = parent
            .canonicalize()
            .unwrap_or_else(|_| parent.to_path_buf());
        p_canon.join(target.file_name().unwrap_or_default())
    } else {
        target.to_path_buf()
    };

    if !target_canon.starts_with(&root_canon) {
        return Err(format!(
            "Acesso negado fora da pasta raiz: {}",
            target.display()
        ));
    }
    Ok(target_canon)
}

fn atomic_write_bytes(target: &Path, payload: &[u8]) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = target.with_extension("tmp.json");
    fs::write(&tmp, payload).map_err(|e| e.to_string())?;
    crate::exporter::replace_file(&tmp, target).map_err(|e| e.to_string())?;
    Ok(())
}

fn sanitize_pdf_stem(stem: &str) -> String {
    let mut out = String::with_capacity(stem.len());
    let mut prev_us = false;
    for c in stem.chars() {
        if c.is_ascii_alphanumeric() || c == '-' {
            out.push(c);
            prev_us = false;
        } else if !prev_us {
            out.push('_');
            prev_us = true;
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "pdf".to_string()
    } else {
        trimmed.to_string()
    }
}

fn collect_sorted_pdf_pages(cache_dir: &Path) -> Vec<(usize, PathBuf)> {
    let Ok(rd) = fs::read_dir(cache_dir) else {
        return Vec::new();
    };
    let mut pages = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some(num_str) = name.strip_prefix("page-").and_then(|s| s.strip_suffix(".png")) else {
            continue;
        };
        if let Ok(page_num) = num_str.parse::<usize>() {
            pages.push((page_num, path));
        }
    }
    pages.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    pages
}

fn render_pdf_pages_cached(
    pdf_path: &Path,
    rel_posix: &str,
    state_dir: &Path,
    size_bytes: u64,
    mtime_secs: u64,
) -> Vec<(usize, PathBuf)> {
    let stem = pdf_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("pdf");
    let mut hasher = Sha256::new();
    hasher.update(rel_posix.as_bytes());
    let short_hash = &hex::encode(hasher.finalize())[..8];
    let cache_dir = state_dir
        .join("pdf_pages")
        .join(format!("{}_{}", sanitize_pdf_stem(stem), short_hash));
    let meta_path = cache_dir.join(".meta");
    let meta_val = format!("{size_bytes}:{mtime_secs}");

    if let Ok(existing_meta) = fs::read_to_string(&meta_path) {
        if existing_meta.trim() == meta_val {
            let cached = collect_sorted_pdf_pages(&cache_dir);
            if !cached.is_empty() {
                return cached;
            }
        }
    }

    if cache_dir.exists() {
        let _ = fs::remove_dir_all(&cache_dir);
    }
    if let Err(e) = fs::create_dir_all(&cache_dir) {
        eprintln!(
            "Aviso: falha ao criar cache de PDF {}: {e}",
            cache_dir.display()
        );
        return Vec::new();
    }

    let prefix = cache_dir.join("page");
    let output = match std::process::Command::new("pdftoppm")
        .args(["-png", "-r", "300"])
        .arg(pdf_path)
        .arg(&prefix)
        .output()
    {
        Ok(o) => o,
        Err(e) => {
            eprintln!(
                "Aviso: pdftoppm indisponível ou falhou ao processar {}: {e}",
                pdf_path.display()
            );
            return Vec::new();
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        eprintln!(
            "Aviso: pdftoppm falhou ({}) para {}: {}",
            output.status,
            pdf_path.display(),
            stderr.trim()
        );
        return Vec::new();
    }

    let pages = collect_sorted_pdf_pages(&cache_dir);
    if pages.is_empty() {
        eprintln!(
            "Aviso: pdftoppm não gerou páginas PNG para {}",
            pdf_path.display()
        );
        return Vec::new();
    }
    let _ = fs::write(&meta_path, &meta_val);
    pages
}

fn resolve_scan_source_path(
    scan: &ScanRecord,
    source_dir: &Path,
    state_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    if let Some(ref sp) = scan.source_path {
        let pdf_root = state_dir
            .ok_or("state_dir não inicializado")?
            .join("pdf_pages");
        ensure_within(Path::new(sp), &pdf_root)
    } else {
        ensure_within(&source_dir.join(&scan.rel_path), source_dir)
    }
}

pub struct WorkspaceInner {
    pub model_dir: Option<PathBuf>,
    pub manifest: Option<BatchManifest>,
    pub source_dir: Option<PathBuf>,
    pub output_dir: Option<PathBuf>,
    pub last_output_dir: Option<String>,
    pub state_dir: Option<PathBuf>,
    pub previews_dir: Option<PathBuf>,
    pub queue_active: bool,
    pub priority_only: bool,
    pub export_active: bool,
    pub export_done: usize,
    pub export_total: usize,
    pub export_errors: usize,
    pub export_last_error: Option<String>,
    pub priority_ids: VecDeque<String>,
    pub worker_handle: Option<std::thread::JoinHandle<()>>,
}

#[derive(Clone)]
pub struct SharedWorkspace {
    pub inner: Arc<Mutex<WorkspaceInner>>,
    pub worker_stop: Arc<AtomicBool>,
    pub worker_running: Arc<AtomicBool>,
}

impl SharedWorkspace {
    pub fn new(
        source_dir: Option<PathBuf>,
        output_dir: Option<PathBuf>,
        state_dir: Option<PathBuf>,
        model_dir: Option<PathBuf>,
    ) -> Self {
        let ws = Self {
            inner: Arc::new(Mutex::new(WorkspaceInner {
                model_dir,
                manifest: None,
                source_dir: None,
                output_dir: output_dir.clone(),
                last_output_dir: None,
                state_dir: state_dir.clone(),
                previews_dir: None,
                queue_active: false,
                priority_only: false,
                export_active: false,
                export_done: 0,
                export_total: 0,
                export_errors: 0,
                export_last_error: None,
                priority_ids: VecDeque::new(),
                worker_handle: None,
            })),
            worker_stop: Arc::new(AtomicBool::new(false)),
            worker_running: Arc::new(AtomicBool::new(false)),
        };

        if let Some(src) = source_dir {
            let _ = ws.open_dir(&src, output_dir.as_deref(), state_dir.as_deref());
        }
        ws
    }

    pub fn output_dir_hint(&self) -> Option<PathBuf> {
        let guard = self.inner.lock().unwrap();
        if let Some(ref last) = guard.last_output_dir {
            if !last.trim().is_empty() {
                return Some(PathBuf::from(last));
            }
        }
        if let Some(ref out) = guard.output_dir {
            return Some(out.clone());
        }
        guard.source_dir.as_deref().map(default_output_dir_for)
    }

    pub fn open_dir(
        &self,
        source_dir: &Path,
        output_dir: Option<&Path>,
        state_dir: Option<&Path>,
    ) -> Result<WorkspaceSnapshot, String> {
        {
            let guard = self.inner.lock().unwrap();
            if guard.export_active {
                return Err(
                    "Aguarde a exportação em andamento terminar antes de trocar de pasta."
                        .to_string(),
                );
            }
        }
        self.stop_worker();

        let src = source_dir
            .canonicalize()
            .map_err(|_| format!("Pasta não encontrada: {}", source_dir.display()))?;
        if !src.is_dir() {
            return Err(format!("Não é um diretório: {}", src.display()));
        }

        let out = output_dir
            .map(Path::to_path_buf)
            .unwrap_or_else(|| default_output_dir_for(&src));
        let st = state_dir
            .map(Path::to_path_buf)
            .unwrap_or_else(|| default_state_dir_for(&src));
        let previews = st.join("previews");

        fs::create_dir_all(&out).map_err(|e| e.to_string())?;
        fs::create_dir_all(&previews).map_err(|e| e.to_string())?;

        let manifest_path = st.join("manifest.json");
        let mut existing_map: HashMap<String, ScanRecord> = HashMap::new();
        let mut next_idx = 1usize;

        if manifest_path.is_file() {
            if let Ok(raw) = fs::read_to_string(&manifest_path) {
                if let Ok(old_m) = serde_json::from_str::<BatchManifest>(&raw) {
                    for rec in old_m.scans {
                        if let Some(num_str) = rec.id.strip_prefix("scan_") {
                            if let Ok(n) = num_str.parse::<usize>() {
                                next_idx = next_idx.max(n + 1);
                            }
                        }
                        existing_map.insert(rec.rel_path.clone(), rec);
                    }
                }
            }
        }

        let out_canon = out.canonicalize().unwrap_or_else(|_| out.clone());
        let st_canon = st.canonicalize().unwrap_or_else(|_| st.clone());

        struct RawWalkItem {
            rel_posix: String,
            resolved: PathBuf,
            filename: String,
            ext: String,
            size_bytes: u64,
            mtime_ns: u128,
            mtime_secs: u64,
        }
        struct DiscoveredItem {
            sort_key: (String, usize),
            rel_path: String,
            filename: String,
            size_bytes: u64,
            mtime_ns: u128,
            source_path: Option<String>,
        }

        let mut raw_files: Vec<RawWalkItem> = Vec::new();
        fn walk_dir(
            cur: &Path,
            src_root: &Path,
            out_ex: &Path,
            st_ex: &Path,
            acc: &mut Vec<RawWalkItem>,
        ) {
            let Ok(rd) = fs::read_dir(cur) else { return };
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                let path = entry.path();
                let Ok(resolved) = path.canonicalize() else {
                    continue;
                };
                if !resolved.starts_with(src_root)
                    || resolved.starts_with(out_ex)
                    || resolved.starts_with(st_ex)
                {
                    continue;
                }
                if resolved.is_dir() {
                    walk_dir(&resolved, src_root, out_ex, st_ex, acc);
                } else if resolved.is_file() {
                    let ext = resolved
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if !SUPPORTED_EXTS.contains(&ext.as_str()) {
                        continue;
                    }
                    let Ok(meta) = fs::metadata(&resolved) else {
                        continue;
                    };
                    let size_bytes = meta.len();
                    let modified_dur = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
                    let mtime_ns = modified_dur.map(|d| d.as_nanos()).unwrap_or(0);
                    let mtime_secs = modified_dur.map(|d| d.as_secs()).unwrap_or(0);
                    if let Ok(rel) = path.strip_prefix(src_root) {
                        let rel_posix = rel.to_string_lossy().replace('\\', "/");
                        acc.push(RawWalkItem {
                            rel_posix,
                            resolved,
                            filename: name,
                            ext,
                            size_bytes,
                            mtime_ns,
                            mtime_secs,
                        });
                    }
                }
            }
        }

        walk_dir(&src, &src, &out_canon, &st_canon, &mut raw_files);
        let mut discovered: Vec<DiscoveredItem> = Vec::with_capacity(raw_files.len());
        for item in raw_files {
            if item.ext == "pdf" {
                let pdf_stem = Path::new(&item.filename)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("pdf");
                let pdf_parent = Path::new(&item.rel_posix)
                    .parent()
                    .and_then(|p| p.to_str())
                    .unwrap_or("");
                let pages = render_pdf_pages_cached(
                    &item.resolved,
                    &item.rel_posix,
                    &st,
                    item.size_bytes,
                    item.mtime_secs,
                );
                for (page_num, png_path) in pages {
                    let Ok(pmeta) = fs::metadata(&png_path) else {
                        continue;
                    };
                    let p_size = pmeta.len();
                    let p_mtime_ns = pmeta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos())
                        .unwrap_or(0);
                    let page_filename = format!("{pdf_stem}_p{page_num:02}.png");
                    let page_rel_path = if pdf_parent.is_empty() {
                        page_filename.clone()
                    } else {
                        format!("{pdf_parent}/{page_filename}")
                    };
                    discovered.push(DiscoveredItem {
                        sort_key: (item.rel_posix.clone(), page_num),
                        rel_path: page_rel_path,
                        filename: page_filename,
                        size_bytes: p_size,
                        mtime_ns: p_mtime_ns,
                        source_path: Some(png_path.to_string_lossy().to_string()),
                    });
                }
            } else {
                discovered.push(DiscoveredItem {
                    sort_key: (item.rel_posix.clone(), 0),
                    rel_path: item.rel_posix,
                    filename: item.filename,
                    size_bytes: item.size_bytes,
                    mtime_ns: item.mtime_ns,
                    source_path: None,
                });
            }
        }
        discovered.sort_by(|a, b| a.sort_key.cmp(&b.sort_key));

        let mut scans = Vec::with_capacity(discovered.len());
        for item in discovered {
            if let Some(mut prior) = existing_map.remove(&item.rel_path) {
                if prior.size_bytes == item.size_bytes
                    && prior.mtime_ns == item.mtime_ns
                    && prior.source_path == item.source_path
                {
                    if matches!(
                        prior.status.as_str(),
                        STATUS_READING | STATUS_SEGMENTING | STATUS_ORIENTING
                    ) && !prior.user_locked
                    {
                        prior.status = STATUS_QUEUED.to_string();
                        prior.stage_detail = status_pt_br(STATUS_QUEUED).to_string();
                    }
                    scans.push(prior);
                    continue;
                }
            }
            let scan_id = format!("scan_{next_idx:03}");
            next_idx += 1;
            scans.push(ScanRecord {
                id: scan_id,
                filename: item.filename,
                rel_path: item.rel_path,
                source_path: item.source_path,
                size_bytes: item.size_bytes,
                mtime_ns: item.mtime_ns,
                width: None,
                height: None,
                sha256: None,
                dpi: None,
                has_icc: false,
                platen_rgb: [255, 255, 255],
                bezel_inset: [0, 0, 0, 0],
                status: STATUS_QUEUED.to_string(),
                stage_detail: status_pt_br(STATUS_QUEUED).to_string(),
                error_message: None,
                generation: 0,
                user_locked: false,
                exported_files: Vec::new(),
                warnings: Vec::new(),
                boxes: Vec::new(),
            });
        }

        let mut hasher = Sha256::new();
        hasher.update(src.to_string_lossy().as_bytes());
        let slug = &hex::encode(hasher.finalize())[..8];
        let proj_name = src
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("batch")
            .to_lowercase()
            .replace(' ', "-");

        let manifest = BatchManifest {
            schema_version: 2,
            project_id: format!("{proj_name}-{slug}"),
            source_dir: src.to_string_lossy().to_string(),
            output_dir: out.to_string_lossy().to_string(),
            state_dir: st.to_string_lossy().to_string(),
            scans,
        };

        {
            let mut guard = self.inner.lock().unwrap();
            guard.source_dir = Some(src);
            guard.output_dir = Some(out);
            guard.last_output_dir = None;
            guard.state_dir = Some(st);
            guard.previews_dir = Some(previews);
            guard.manifest = Some(manifest);
            guard.priority_ids.clear();
            Self::save_manifest_locked(&guard);
        }

        Ok(self.snapshot())
    }

    pub fn save_manifest_locked(inner: &WorkspaceInner) {
        if let (Some(ref m), Some(ref st)) = (&inner.manifest, &inner.state_dir) {
            if let Ok(bytes) = serde_json::to_vec_pretty(m) {
                let _ = atomic_write_bytes(&st.join("manifest.json"), &bytes);
            }
        }
    }

    pub fn snapshot(&self) -> WorkspaceSnapshot {
        let guard = self.inner.lock().unwrap();
        let Some(ref m) = guard.manifest else {
            return WorkspaceSnapshot {
                schema_version: 2,
                project_id: None,
                source_dir: None,
                output_dir: None,
                state_dir: None,
                scans: Vec::new(),
                progress: ProgressInfo {
                    queue_active: false,
                    export_active: false,
                    processed: 0,
                    total: 0,
                    export_done: 0,
                    export_total: 0,
                    export_errors: 0,
                },
            };
        };

        let processed = m
            .scans
            .iter()
            .filter(|s| {
                matches!(
                    s.status.as_str(),
                    STATUS_READY | STATUS_EDITED | STATUS_APPROVED | STATUS_ERROR
                )
            })
            .count();

        WorkspaceSnapshot {
            schema_version: m.schema_version,
            project_id: Some(m.project_id.clone()),
            source_dir: Some(m.source_dir.clone()),
            output_dir: Some(m.output_dir.clone()),
            state_dir: Some(m.state_dir.clone()),
            scans: m.scans.clone(),
            progress: ProgressInfo {
                queue_active: guard.queue_active,
                export_active: guard.export_active,
                processed,
                total: m.scans.len(),
                export_done: guard.export_done,
                export_total: guard.export_total,
                export_errors: guard.export_errors,
            },
        }
    }

    pub fn ensure_preview(&self, scan_id: &str) -> Result<PathBuf, String> {
        let (preview_path, src_path, need_dims) = {
            let guard = self.inner.lock().unwrap();
            let previews_dir = guard
                .previews_dir
                .as_ref()
                .ok_or("Workspace não inicializado")?;
            let source_dir = guard
                .source_dir
                .as_ref()
                .ok_or("source_dir não inicializado")?;
            let m = guard.manifest.as_ref().ok_or("Manifesto vazio")?;
            let scan = m
                .scans
                .iter()
                .find(|s| s.id == scan_id)
                .ok_or_else(|| format!("Scan desconhecido: {scan_id}"))?;
            let p_path = previews_dir.join(format!("{}.jpg", scan.id));
            let s_path = resolve_scan_source_path(scan, source_dir, guard.state_dir.as_deref())?;
            let nd = scan.width.unwrap_or(0) == 0 || scan.height.unwrap_or(0) == 0;
            (p_path, s_path, nd)
        };

        if !preview_path.is_file() || need_dims {
            let (rgb, meta) = decode_scan_rgb(&src_path)?;
            if !preview_path.is_file() {
                write_jpeg_preview(&rgb, &preview_path, 1600, 88)?;
            }
            let mut guard = self.inner.lock().unwrap();
            if let Some(ref mut m) = guard.manifest {
                if let Some(live) = m.scans.iter_mut().find(|s| s.id == scan_id) {
                    if live.width.is_none() {
                        live.width = Some(meta.width);
                    }
                    if live.height.is_none() {
                        live.height = Some(meta.height);
                    }
                }
            }
        }
        Ok(preview_path)
    }

    pub fn update_boxes(
        &self,
        scan_id: &str,
        boxes: Vec<PhotoOBB>,
        status: &str,
    ) -> Result<(ScanRecord, ProgressInfo), String> {
        if status != STATUS_EDITED && status != STATUS_APPROVED {
            return Err(format!("Status inválido: {status}"));
        }
        let norm_boxes: Vec<PhotoOBB> = boxes.into_iter().map(PhotoOBB::normalized).collect();
        {
            let mut guard = self.inner.lock().unwrap();
            let m = guard.manifest.as_mut().ok_or("Sem projeto ativo")?;
            let scan = m
                .scans
                .iter_mut()
                .find(|s| s.id == scan_id)
                .ok_or_else(|| format!("Scan não encontrado: {scan_id}"))?;
            scan.boxes = norm_boxes;
            scan.user_locked = true;
            scan.generation += 1;
            scan.status = status.to_string();
            scan.error_message = None;
            scan.stage_detail = if !scan.boxes.is_empty() || status == STATUS_APPROVED {
                format!("{} foto(s) - {}", scan.boxes.len(), status_pt_br(status))
            } else {
                status_pt_br(status).to_string()
            };
            if !scan.boxes.is_empty() {
                scan.warnings.retain(|w| w != WARN_ZERO_BOXES);
            }
            Self::save_manifest_locked(&guard);
        }
        let snap = self.snapshot();
        let updated = snap
            .scans
            .into_iter()
            .find(|s| s.id == scan_id)
            .ok_or("Scan perdido")?;
        Ok((updated, snap.progress))
    }

    pub fn reset_scan(&self, scan_id: &str) -> Result<(ScanRecord, ProgressInfo), String> {
        let was_running = self.worker_running.load(Ordering::SeqCst);
        {
            let mut guard = self.inner.lock().unwrap();
            let m = guard.manifest.as_mut().ok_or("Sem projeto ativo")?;
            let scan = m
                .scans
                .iter_mut()
                .find(|s| s.id == scan_id)
                .ok_or_else(|| format!("Scan não encontrado: {scan_id}"))?;
            scan.user_locked = false;
            scan.generation += 1;
            scan.status = STATUS_QUEUED.to_string();
            scan.stage_detail = status_pt_br(STATUS_QUEUED).to_string();
            scan.error_message = None;
            scan.warnings.clear();
            scan.boxes.clear();
            guard.priority_ids.push_front(scan_id.to_string());
            if !was_running {
                guard.priority_only = true;
            }
            Self::save_manifest_locked(&guard);
        }
        self.spawn_worker_thread();
        let snap = self.snapshot();
        let updated = snap
            .scans
            .into_iter()
            .find(|s| s.id == scan_id)
            .ok_or("Scan perdido")?;
        Ok((updated, snap.progress))
    }

    pub fn queued_count(&self) -> usize {
        let guard = self.inner.lock().unwrap();
        let Some(ref m) = guard.manifest else {
            return 0;
        };
        m.scans
            .iter()
            .filter(|s| s.status == STATUS_QUEUED && !s.user_locked)
            .count()
    }

    fn pop_next_queued(&self) -> Option<(ScanRecord, u64, String, PathBuf, Option<PathBuf>, Option<PathBuf>)> {
        let mut guard = self.inner.lock().unwrap();
        let source_dir = guard.source_dir.clone()?;
        let state_dir = guard.state_dir.clone();
        let previews_dir = guard.previews_dir.clone();

        while let Some(pid) = guard.priority_ids.pop_front() {
            if let Some(ref m) = guard.manifest {
                if let Some(s) = m
                    .scans
                    .iter()
                    .find(|s| s.id == pid && s.status == STATUS_QUEUED && !s.user_locked)
                {
                    return Some((
                        s.clone(),
                        s.generation,
                        m.project_id.clone(),
                        source_dir,
                        state_dir,
                        previews_dir,
                    ));
                }
            }
        }
        if guard.priority_only {
            return None;
        }
        let m = guard.manifest.as_ref()?;
        let s = m
            .scans
            .iter()
            .find(|s| s.status == STATUS_QUEUED && !s.user_locked)?;
        Some((
            s.clone(),
            s.generation,
            m.project_id.clone(),
            source_dir,
            state_dir,
            previews_dir,
        ))
    }

    fn spawn_worker_thread(&self) -> bool {
        if self
            .worker_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return true;
        }
        let prev_handle = {
            let mut guard = self.inner.lock().unwrap();
            guard.worker_handle.take()
        };
        if let Some(h) = prev_handle {
            if h.thread().id() != std::thread::current().id() {
                let _ = h.join();
            }
        }

        let mut guard = self.inner.lock().unwrap();
        self.worker_stop.store(false, Ordering::SeqCst);
        guard.queue_active = true;

        let ws = self.clone();
        match std::thread::Builder::new()
            .name("photo-cutter-worker".to_string())
            .spawn(move || {
                ws.run_worker_loop();
            }) {
            Ok(handle) => {
                guard.worker_handle = Some(handle);
                true
            }
            Err(_) => {
                guard.queue_active = false;
                self.worker_running.store(false, Ordering::SeqCst);
                false
            }
        }
    }

    pub fn start_worker(&self) -> bool {
        if self.queued_count() == 0 {
            return false;
        }
        {
            let mut guard = self.inner.lock().unwrap();
            guard.priority_only = false;
        }
        self.spawn_worker_thread()
    }

    pub fn stop_worker(&self) {
        self.worker_stop.store(true, Ordering::SeqCst);
        let handle = {
            let mut guard = self.inner.lock().unwrap();
            guard.queue_active = false;
            guard.priority_only = false;
            guard.worker_handle.take()
        };
        if let Some(h) = handle {
            if h.thread().id() != std::thread::current().id() {
                let _ = h.join();
            }
        }
    }

    fn update_stage_if_current(
        &self,
        project_id: &str,
        scan_id: &str,
        gen: u64,
        status: &str,
    ) -> bool {
        let mut guard = self.inner.lock().unwrap();
        let Some(ref mut m) = guard.manifest else {
            return false;
        };
        if m.project_id != project_id {
            return false;
        }
        let Some(rec) = m.scans.iter_mut().find(|s| s.id == scan_id) else {
            return false;
        };
        if rec.user_locked || rec.generation != gen {
            return false;
        }
        rec.status = status.to_string();
        rec.stage_detail = status_pt_br(status).to_string();
        Self::save_manifest_locked(&guard);
        true
    }

    fn run_worker_loop(&self) {
        let model_dir = { self.inner.lock().unwrap().model_dir.clone() };
        let mut sam_sessions = CACHED_SAM.get_or_init(|| Mutex::new(None)).lock().unwrap();
        let mut orient_session = CACHED_ORIENT.get_or_init(|| Mutex::new(None)).lock().unwrap();

        while !self.worker_stop.load(Ordering::SeqCst) {
            let Some((rec, snapshot_gen, snap_project_id, source_dir, state_dir, previews_dir)) =
                self.pop_next_queued()
            else {
                break;
            };
            let scan_id = rec.id.clone();

            if !self.update_stage_if_current(&snap_project_id, &scan_id, snapshot_gen, STATUS_READING) {
                continue;
            }

            let step_res: Result<(), String> = (|| {
                let src_path = resolve_scan_source_path(&rec, &source_dir, state_dir.as_deref())?;
                let (rgb, meta) = decode_scan_rgb(&src_path)?;

                if let Some(ref p_dir) = previews_dir {
                    let _ = write_jpeg_preview(&rgb, &p_dir.join(format!("{scan_id}.jpg")), 1600, 88);
                }

                {
                    let mut guard = self.inner.lock().unwrap();
                    let Some(ref mut m) = guard.manifest else {
                        return Ok(());
                    };
                    if m.project_id != snap_project_id {
                        return Ok(());
                    }
                    let Some(live) = m.scans.iter_mut().find(|s| s.id == scan_id) else {
                        return Ok(());
                    };
                    if live.user_locked || live.generation != snapshot_gen {
                        return Ok(());
                    }
                    live.status = STATUS_SEGMENTING.to_string();
                    live.stage_detail = status_pt_br(STATUS_SEGMENTING).to_string();
                    live.width = Some(meta.width);
                    live.height = Some(meta.height);
                    live.sha256 = Some(meta.sha256);
                    live.dpi = meta.dpi;
                    live.has_icc = meta.has_icc;
                    Self::save_manifest_locked(&guard);
                }

                if sam_sessions.is_none() {
                    match load_sam_sessions(model_dir.as_deref()) {
                        Ok(s) => *sam_sessions = Some(s),
                        Err(err) => {
                            eprintln!("[photo-cutter] Aviso: falha ao carregar modelos SAM: {err}");
                        }
                    }
                }
                if orient_session.is_none() {
                    match load_orientation_session(model_dir.as_deref()) {
                        Ok(s) => *orient_session = Some(s),
                        Err(err) => {
                            eprintln!("[photo-cutter] Aviso: falha ao carregar modelo de orientação: {err}");
                        }
                    }
                }

                let (boxes, platen_rgb, bezel_inset, warns) =
                    detect_scan_obbs(&rgb, sam_sessions.as_mut(), 1600, 32);

                if !self.update_stage_if_current(
                    &snap_project_id,
                    &scan_id,
                    snapshot_gen,
                    STATUS_ORIENTING,
                ) {
                    return Ok(());
                }

                let oriented =
                    orient_scan_boxes(&rgb, boxes, orient_session.as_mut(), 1.0, 1.0);

                let mut guard = self.inner.lock().unwrap();
                if let Some(ref mut m) = guard.manifest {
                    if m.project_id == snap_project_id {
                        if let Some(live) = m.scans.iter_mut().find(|s| s.id == scan_id) {
                            if !live.user_locked && live.generation == snapshot_gen {
                                live.platen_rgb = platen_rgb;
                                live.bezel_inset = bezel_inset;
                                live.warnings = warns;
                                live.stage_detail = if oriented.is_empty() {
                                    "0 fotos detectadas".to_string()
                                } else {
                                    format!("{} foto(s) detectada(s)", oriented.len())
                                };
                                live.boxes = oriented;
                                live.status = STATUS_READY.to_string();
                                live.error_message = None;
                                live.generation += 1;
                                Self::save_manifest_locked(&guard);
                            }
                        }
                    }
                }
                Ok(())
            })();

            if let Err(err_msg) = step_res {
                let mut guard = self.inner.lock().unwrap();
                if let Some(ref mut m) = guard.manifest {
                    if m.project_id == snap_project_id {
                        if let Some(live) = m.scans.iter_mut().find(|s| s.id == scan_id) {
                            if !live.user_locked && live.generation == snapshot_gen {
                                live.status = STATUS_ERROR.to_string();
                                live.stage_detail = status_pt_br(STATUS_ERROR).to_string();
                                live.error_message = Some(err_msg);
                                Self::save_manifest_locked(&guard);
                            }
                        }
                    }
                }
            }
        }

        {
            let mut guard = self.inner.lock().unwrap();
            guard.queue_active = false;
            guard.priority_only = false;
        }
        self.worker_running.store(false, Ordering::SeqCst);
    }

    pub fn trigger_export(
        &self,
        scope: String,
        fmt: String,
        jpeg_quality: u8,
        output_dir_override: Option<String>,
        scan_ids: Option<Vec<String>>,
        post: crate::exporter::ExportPostOptions,
        blocking: bool,
    ) -> Result<(usize, String, usize), String> {
        let (targets, all_scans, snap_project_id, source_dir, state_dir, output_dir) = {
            let mut guard = self.inner.lock().unwrap();
            if guard.export_active {
                return Err("Exportação já em andamento.".to_string());
            }
            let source_dir = guard
                .source_dir
                .clone()
                .ok_or("Nenhum projeto aberto.")?;
            let state_dir = guard.state_dir.clone();
            if let Some(ref custom_out) = output_dir_override {
                let trimmed = custom_out.trim();
                if !trimmed.is_empty() {
                    let out_path = PathBuf::from(trimmed);
                    fs::create_dir_all(&out_path)
                        .map_err(|e| format!("Pasta de saída inválida: {e}"))?;
                    guard.output_dir = Some(out_path.clone());
                    if let Some(ref mut m) = guard.manifest {
                        m.output_dir = out_path.to_string_lossy().to_string();
                    }
                    Self::save_manifest_locked(&guard);
                }
            }
            let output_dir = guard
                .output_dir
                .clone()
                .unwrap_or_else(|| default_output_dir_for(&source_dir));
            guard.last_output_dir = Some(output_dir.to_string_lossy().to_string());
            let m = guard.manifest.as_ref().ok_or("Nenhum projeto aberto.")?;
            let snap_project_id = m.project_id.clone();
            let all_scans = m.scans.clone();
            let targets = select_scans_for_export(&all_scans, &scope, scan_ids.as_deref());
            guard.export_active = true;
            guard.export_done = 0;
            guard.export_total = targets.len();
            guard.export_errors = 0;
            guard.export_last_error = None;
            (
                targets,
                all_scans,
                snap_project_id,
                source_dir,
                state_dir,
                output_dir,
            )
        };

        let total_targets = targets.len();
        let out_dir_str = output_dir.to_string_lossy().to_string();

        struct ExportActiveGuard {
            ws: SharedWorkspace,
        }
        impl Drop for ExportActiveGuard {
            fn drop(&mut self) {
                let mut guard = self.ws.inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.export_active = false;
            }
        }

        let ws = self.clone();
        let run_export = move || -> usize {
            let _export_guard = ExportActiveGuard { ws: ws.clone() };
            let written: usize = targets
                .par_iter()
                .map(|scan_rec| {
                    let res = resolve_scan_source_path(scan_rec, &source_dir, state_dir.as_deref())
                        .and_then(|src_path| {
                            export_scan_crops(
                                scan_rec,
                                &src_path,
                                &output_dir,
                                &all_scans,
                                &fmt,
                                jpeg_quality,
                                post.clone(),
                            )
                        });
                    let mut guard = ws.inner.lock().unwrap();
                    if let Some(ref mut m) = guard.manifest {
                        if m.project_id == snap_project_id {
                            if let Some(live) = m.scans.iter_mut().find(|s| s.id == scan_rec.id) {
                                match res {
                                    Ok(ref files) => {
                                        live.exported_files = files.clone();
                                        live.error_message = None;
                                    }
                                    Err(ref e) => {
                                        live.error_message = Some(e.clone());
                                    }
                                }
                            }
                        }
                    }
                    if res.is_err() {
                        guard.export_errors += 1;
                    }
                    guard.export_done += 1;
                    res.map(|f| f.len()).unwrap_or(0)
                })
                .sum();
            let guard = ws.inner.lock().unwrap();
            if let Some(ref m) = guard.manifest {
                if m.project_id == snap_project_id {
                    SharedWorkspace::save_manifest_locked(&guard);
                }
            }
            written
        };

        if blocking {
            let written = run_export();
            Ok((total_targets, out_dir_str, written))
        } else {
            if let Err(err) = std::thread::Builder::new()
                .name("photo-cutter-export".to_string())
                .spawn(move || {
                    let _ = run_export();
                })
            {
                let msg = format!("Falha ao iniciar thread de exportação: {err}");
                let mut guard = self.inner.lock().unwrap();
                guard.export_active = false;
                guard.export_last_error = Some(msg.clone());
                return Err(msg);
            }
            Ok((total_targets, out_dir_str, 0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "photo_cutter_{name}_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_ensure_within_rejects_traversal() {
        let base = test_temp_dir("ensure_within");
        let root = base.join("root");
        fs::create_dir_all(&root).unwrap();
        let inside = root.join("scan.png");
        fs::write(&inside, b"png").unwrap();

        assert!(ensure_within(&inside, &root).is_ok());
        assert!(ensure_within(&root.join("future.png"), &root).is_ok());
        assert!(ensure_within(&root.join("../outside.png"), &root).is_err());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_session_open_edit_export_and_error_tracking() {
        let base = test_temp_dir("session_export");
        let src_dir = base.join("src");
        let out_dir = base.join("out");
        let state_dir = base.join("state");
        fs::create_dir_all(&src_dir).unwrap();

        let src_png = src_dir.join("sample.png");
        image::RgbImage::from_pixel(120, 100, image::Rgb([180, 120, 90]))
            .save(&src_png)
            .unwrap();

        let ws = SharedWorkspace::new(None, None, None, None);
        let snap = ws
            .open_dir(&src_dir, Some(&out_dir), Some(&state_dir))
            .unwrap();
        assert_eq!(snap.scans.len(), 1);
        let scan_id = snap.scans[0].id.clone();

        let obb = PhotoOBB {
            id: "box_1".to_string(),
            cx: 60.0,
            cy: 50.0,
            w: 80.0,
            h: 60.0,
            theta_deg: 0.0,
            rot90: 0,
            confidence: 1.0,
            warnings: Vec::new(),
        };
        ws.update_boxes(&scan_id, vec![obb.clone()], STATUS_APPROVED)
            .unwrap();

        let (total, _out, written) = ws
            .trigger_export(
                "approved".to_string(),
                "png".to_string(),
                95,
                None,
                None,
                Default::default(),
                true,
            )
            .unwrap();
        assert_eq!(total, 1);
        assert_eq!(written, 1);

        let snap_after = ws.snapshot();
        assert_eq!(snap_after.progress.export_errors, 0);
        assert!(!snap_after.progress.export_active);
        assert_eq!(snap_after.scans[0].exported_files.len(), 1);
        let exported_path = out_dir.join(&snap_after.scans[0].exported_files[0]);
        assert!(exported_path.is_file());

        // Deleting the box and re-exporting removes the stale exported file
        ws.update_boxes(&scan_id, Vec::new(), STATUS_APPROVED)
            .unwrap();
        let (total2, _out2, written2) = ws
            .trigger_export(
                "approved".to_string(),
                "png".to_string(),
                95,
                None,
                None,
                Default::default(),
                true,
            )
            .unwrap();
        assert_eq!(total2, 1);
        assert_eq!(written2, 0);
        assert!(!exported_path.exists());

        // Missing source image increments export_errors
        fs::remove_file(&src_png).unwrap();
        ws.update_boxes(&scan_id, vec![obb], STATUS_APPROVED)
            .unwrap();
        let (total3, _out3, written3) = ws
            .trigger_export(
                "approved".to_string(),
                "png".to_string(),
                95,
                None,
                None,
                Default::default(),
                true,
            )
            .unwrap();
        assert_eq!(total3, 1);
        assert_eq!(written3, 0);
        let snap_err = ws.snapshot();
        assert_eq!(snap_err.progress.export_errors, 1);
        assert!(!snap_err.progress.export_active);

        let _ = fs::remove_dir_all(&base);
    }

    fn write_minimal_two_page_pdf(path: &Path) {
        let objs = [
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>\nendobj\n",
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 72] >>\nendobj\n",
            "4 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 72] >>\nendobj\n",
        ];
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        for obj in objs {
            offsets.push(pdf.len());
            pdf.push_str(obj);
        }
        let xref_off = pdf.len();
        pdf.push_str("xref\n0 5\n0000000000 65535 f \n");
        for off in offsets {
            pdf.push_str(&format!("{off:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref_off}\n%%EOF\n"
        ));
        fs::write(path, pdf.as_bytes()).unwrap();
    }

    #[test]
    fn test_pdf_natural_sort_cache_and_output_hint() {
        let base = test_temp_dir("pdf_pages");
        let cache_dir = base.join("cache_sort");
        fs::create_dir_all(&cache_dir).unwrap();
        for p in [10, 2, 1] {
            fs::write(cache_dir.join(format!("page-{p}.png")), b"png").unwrap();
        }
        let sorted = collect_sorted_pdf_pages(&cache_dir);
        let nums: Vec<usize> = sorted.iter().map(|(n, _)| *n).collect();
        assert_eq!(nums, vec![1, 2, 10]);

        let src_dir = base.join("src");
        let out_dir = base.join("out");
        let state_dir = base.join("state");
        fs::create_dir_all(&src_dir).unwrap();
        image::RgbImage::from_pixel(64, 64, image::Rgb([100, 120, 140]))
            .save(src_dir.join("a_scan.png"))
            .unwrap();
        fs::write(src_dir.join("broken.pdf"), b"not a valid pdf").unwrap();

        let has_pdftoppm = std::process::Command::new("pdftoppm")
            .arg("-v")
            .output()
            .is_ok();
        if has_pdftoppm {
            write_minimal_two_page_pdf(&src_dir.join("album.pdf"));
        }

        let ws = SharedWorkspace::new(None, None, None, None);
        assert_eq!(ws.output_dir_hint(), None);

        let snap = ws
            .open_dir(&src_dir, Some(&out_dir), Some(&state_dir))
            .unwrap();
        assert_eq!(ws.output_dir_hint(), Some(out_dir.clone()));

        if has_pdftoppm {
            assert_eq!(snap.scans.len(), 3);
            assert_eq!(snap.scans[0].filename, "a_scan.png");
            assert_eq!(snap.scans[1].filename, "album_p01.png");
            assert_eq!(snap.scans[2].filename, "album_p02.png");
            assert!(snap.scans[1].source_path.is_some());

            let preview_p1 = ws.ensure_preview(&snap.scans[1].id).unwrap();
            assert!(preview_p1.is_file());

            // Second open_dir reuses cached PNGs and preserves scan IDs
            let snap2 = ws
                .open_dir(&src_dir, Some(&out_dir), Some(&state_dir))
                .unwrap();
            assert_eq!(snap2.scans[1].id, snap.scans[1].id);
            assert_eq!(snap2.scans[2].id, snap.scans[2].id);

            let custom_out = base.join("custom_out");
            let obb = PhotoOBB {
                id: "b1".to_string(),
                cx: 100.0,
                cy: 100.0,
                w: 80.0,
                h: 60.0,
                theta_deg: 0.0,
                rot90: 0,
                confidence: 1.0,
                warnings: Vec::new(),
            };
            ws.update_boxes(&snap.scans[1].id, vec![obb], STATUS_APPROVED)
                .unwrap();
            let (_total, returned_out, written) = ws
                .trigger_export(
                    "approved".to_string(),
                    "jpg".to_string(),
                    90,
                    Some(custom_out.to_string_lossy().to_string()),
                    None,
                    crate::exporter::ExportPostOptions {
                        filename_prefix: Some("1994-Natal".to_string()),
                        exif_date: Some("1994-12-25".to_string()),
                        ..Default::default()
                    },
                    true,
                )
                .unwrap();
            assert_eq!(written, 1);
            assert_eq!(returned_out, custom_out.to_string_lossy());
            assert_eq!(ws.output_dir_hint(), Some(custom_out.clone()));
            assert!(custom_out.join("1994-Natal_album_p01_01.jpg").is_file());
        } else {
            assert_eq!(snap.scans.len(), 1);
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_open_dir_rejected_while_export_active() {
        let base = test_temp_dir("open_dir_export_active");
        let ws = SharedWorkspace::new(None, None, None, None);
        {
            let mut guard = ws.inner.lock().unwrap();
            guard.export_active = true;
        }
        let err = ws.open_dir(&base, None, None).unwrap_err();
        assert!(err.contains("exportação"));
        let _ = fs::remove_dir_all(&base);
    }
}
