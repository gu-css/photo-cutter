use axum::{
    extract::{Path as AxumPath, Request, State},
    http::{header, Method, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use photo_cutter::domain::{home_dir, PhotoOBB, MODEL_SPECS};
use photo_cutter::session::{default_state_dir_for, SharedWorkspace};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

static MODELS_FETCHING: AtomicBool = AtomicBool::new(false);

struct ModelsFetchingGuard;
impl Drop for ModelsFetchingGuard {
    fn drop(&mut self) {
        MODELS_FETCHING.store(false, Ordering::SeqCst);
    }
}

const INDEX_HTML: &str = include_str!("../static/index.html");
const STYLES_CSS: &str = include_str!("../static/styles.css");
const APP_JS: &str = include_str!("../static/app.js");
const FABRIC_MIN_JS: &[u8] = include_bytes!("../static/vendor/fabric.min.js");
const FONT_SANS_LATIN: &[u8] = include_bytes!("../static/fonts/ibm-plex-sans-latin.woff2");
const FONT_SANS_LATIN_EXT: &[u8] = include_bytes!("../static/fonts/ibm-plex-sans-latin-ext.woff2");
const FONT_MONO_400_LATIN: &[u8] = include_bytes!("../static/fonts/ibm-plex-mono-400-latin.woff2");
const FONT_MONO_400_LATIN_EXT: &[u8] =
    include_bytes!("../static/fonts/ibm-plex-mono-400-latin-ext.woff2");
const FONT_MONO_500_LATIN: &[u8] = include_bytes!("../static/fonts/ibm-plex-mono-500-latin.woff2");
const FONT_MONO_500_LATIN_EXT: &[u8] =
    include_bytes!("../static/fonts/ibm-plex-mono-500-latin-ext.woff2");

#[derive(Deserialize)]
struct OpenProjectPayload {
    source_dir: String,
    output_dir: Option<String>,
    state_dir: Option<String>,
    #[serde(default)]
    auto_start: bool,
}

#[derive(Deserialize)]
struct UpdateBoxesPayload {
    boxes: Vec<PhotoOBB>,
    #[serde(default = "default_edited_status")]
    status: String,
}

fn default_edited_status() -> String {
    "edited".to_string()
}

#[derive(Deserialize)]
struct ExportPayload {
    scan_ids: Option<Vec<String>>,
    #[serde(default = "default_approved_scope")]
    scope: String,
    #[serde(default = "default_png_fmt")]
    fmt: String,
    #[serde(default = "default_jpeg_quality")]
    jpeg_quality: u8,
    output_dir: Option<String>,
    #[serde(default)]
    border_inset_px: u32,
    #[serde(default)]
    auto_levels: bool,
    #[serde(default)]
    sharpen: bool,
    #[serde(default)]
    restore_color: bool,
    #[serde(default)]
    filename_prefix: Option<String>,
    #[serde(default)]
    exif_date: Option<String>,
}

#[derive(Deserialize, Default)]
struct OpenOutputPayload {
    output_dir: Option<String>,
}

fn default_approved_scope() -> String {
    "approved".to_string()
}
fn default_png_fmt() -> String {
    "png".to_string()
}
fn default_jpeg_quality() -> u8 {
    95
}

#[derive(Serialize)]
struct ErrorDetail {
    detail: String,
}

fn err_response(code: StatusCode, msg: impl Into<String>) -> Response {
    (
        code,
        Json(ErrorDetail {
            detail: msg.into(),
        }),
    )
        .into_response()
}

fn pick_directory_native() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = Command::new("zenity")
            .args([
                "--file-selection",
                "--directory",
                "--title=Selecionar pasta de scans",
            ])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
            return None;
        }
        if let Ok(out) = Command::new("kdialog")
            .args([
                "--getexistingdirectory",
                home_dir().to_string_lossy().as_ref(),
            ])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
            return None;
        }
    }

    #[cfg(target_os = "windows")]
    {
        let ps_script = "Add-Type -AssemblyName System.Windows.Forms; $f = New-Object System.Windows.Forms.FolderBrowserDialog; $f.Description = 'Selecionar pasta de scans'; if ($f.ShowDialog() -eq 'OK') { Write-Output $f.SelectedPath }";
        if let Ok(out) = Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", ps_script])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = Command::new("osascript")
            .args([
                "-e",
                "POSIX path of (choose folder with prompt \"Selecionar pasta de scans\")",
            ])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
    }

    None
}

async fn handle_index() -> impl IntoResponse {
    Html(INDEX_HTML)
}

async fn handle_static(AxumPath(asset): AxumPath<String>) -> Response {
    match asset.as_str() {
        "styles.css" => (
            [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
            STYLES_CSS,
        )
            .into_response(),
        "app.js" => (
            [(
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            )],
            APP_JS,
        )
            .into_response(),
        "vendor/fabric.min.js" => (
            [(
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            )],
            FABRIC_MIN_JS,
        )
            .into_response(),
        "fonts/ibm-plex-sans-latin.woff2" => font_response(FONT_SANS_LATIN),
        "fonts/ibm-plex-sans-latin-ext.woff2" => font_response(FONT_SANS_LATIN_EXT),
        "fonts/ibm-plex-mono-400-latin.woff2" => font_response(FONT_MONO_400_LATIN),
        "fonts/ibm-plex-mono-400-latin-ext.woff2" => font_response(FONT_MONO_400_LATIN_EXT),
        "fonts/ibm-plex-mono-500-latin.woff2" => font_response(FONT_MONO_500_LATIN),
        "fonts/ibm-plex-mono-500-latin-ext.woff2" => font_response(FONT_MONO_500_LATIN_EXT),
        _ => err_response(StatusCode::NOT_FOUND, "Static asset not found"),
    }
}

fn font_response(bytes: &'static [u8]) -> Response {
    (
        [
            (header::CONTENT_TYPE, "font/woff2"),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        bytes,
    )
        .into_response()
}

async fn handle_health() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "pid": std::process::id(),
        "models_fetching": MODELS_FETCHING.load(Ordering::Relaxed),
    }))
}

async fn handle_pick_dir() -> Response {
    let chosen = tokio::task::spawn_blocking(pick_directory_native)
        .await
        .unwrap_or(None);
    Json(json!({ "path": chosen })).into_response()
}

async fn handle_open_project(
    State(ws): State<SharedWorkspace>,
    Json(payload): Json<OpenProjectPayload>,
) -> Response {
    let src = PathBuf::from(&payload.source_dir);
    let out = payload.output_dir.as_deref().map(PathBuf::from);
    let st = payload.state_dir.as_deref().map(PathBuf::from);
    let ws_clone = ws.clone();
    let res = tokio::task::spawn_blocking(move || {
        ws_clone.open_dir(&src, out.as_deref(), st.as_deref())
    })
    .await;
    match res {
        Ok(Ok(_snap)) => {
            if payload.auto_start {
                ws.start_worker();
            }
            Json(ws.snapshot()).into_response()
        }
        Ok(Err(e)) => err_response(StatusCode::NOT_FOUND, e),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn handle_queue_start(State(ws): State<SharedWorkspace>) -> Json<Value> {
    let started = ws.start_worker();
    Json(json!({ "started": started, "queued_count": ws.queued_count() }))
}

async fn handle_queue_stop(State(ws): State<SharedWorkspace>) -> Json<Value> {
    ws.stop_worker();
    Json(json!({ "stopped": true, "queued_count": ws.queued_count() }))
}

async fn handle_get_scans(State(ws): State<SharedWorkspace>) -> Json<Value> {
    Json(serde_json::to_value(ws.snapshot()).unwrap_or_else(|_| json!({})))
}

async fn handle_get_preview(
    State(ws): State<SharedWorkspace>,
    AxumPath(scan_id): AxumPath<String>,
) -> Response {
    let ws_clone = ws.clone();
    let res = tokio::task::spawn_blocking(move || ws_clone.ensure_preview(&scan_id)).await;
    match res {
        Ok(Ok(path)) => match fs::read(&path) {
            Ok(bytes) => (
                [
                    (header::CONTENT_TYPE, "image/jpeg"),
                    (header::CACHE_CONTROL, "no-cache"),
                ],
                bytes,
            )
                .into_response(),
            Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        },
        Ok(Err(e)) => err_response(StatusCode::NOT_FOUND, e),
        Err(e) => err_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn handle_put_boxes(
    State(ws): State<SharedWorkspace>,
    AxumPath(scan_id): AxumPath<String>,
    Json(payload): Json<UpdateBoxesPayload>,
) -> Response {
    match ws.update_boxes(&scan_id, payload.boxes, &payload.status) {
        Ok((scan, progress)) => Json(json!({ "scan": scan, "progress": progress })).into_response(),
        Err(e) => err_response(StatusCode::UNPROCESSABLE_ENTITY, e),
    }
}

async fn handle_reset_scan(
    State(ws): State<SharedWorkspace>,
    AxumPath(scan_id): AxumPath<String>,
) -> Response {
    match ws.reset_scan(&scan_id) {
        Ok((scan, progress)) => Json(json!({ "scan": scan, "progress": progress })).into_response(),
        Err(e) => err_response(StatusCode::NOT_FOUND, e),
    }
}

async fn handle_export(
    State(ws): State<SharedWorkspace>,
    Json(payload): Json<ExportPayload>,
) -> Response {
    match ws.trigger_export(
        payload.scope.clone(),
        payload.fmt,
        payload.jpeg_quality.clamp(50, 100),
        payload.output_dir,
        payload.scan_ids,
        photo_cutter::exporter::ExportPostOptions {
            border_inset_px: payload.border_inset_px.min(24),
            auto_levels: payload.auto_levels,
            sharpen: payload.sharpen,
            restore_color: payload.restore_color,
            filename_prefix: payload.filename_prefix,
            exif_date: payload.exif_date,
        },
        false,
    ) {
        Ok((total, out_dir, _)) => (
            StatusCode::ACCEPTED,
            Json(json!({
                "started": true,
                "total": total,
                "output_dir": out_dir,
                "scope": payload.scope
            })),
        )
            .into_response(),
        Err(e) => err_response(StatusCode::BAD_REQUEST, e),
    }
}

fn open_in_os(target: &str) -> std::io::Result<std::process::Child> {
    #[cfg(target_os = "windows")]
    return Command::new("explorer").arg(target).spawn();
    #[cfg(target_os = "macos")]
    return Command::new("open").arg(target).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    return Command::new("xdg-open").arg(target).spawn();
}

fn non_root_dir_parent(p: &Path) -> Option<PathBuf> {
    p.parent()
        .filter(|par| !par.as_os_str().is_empty() && par.is_dir() && par.parent().is_some())
        .map(Path::to_path_buf)
}

fn resolve_output_target(ws: &SharedWorkspace, requested: Option<&str>) -> Result<PathBuf, String> {
    if let Some(dir) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(dir);
        if p.is_dir() {
            return Ok(p);
        }
        if !p.exists() {
            return non_root_dir_parent(&p)
                .ok_or_else(|| format!("Pasta de saída não encontrada: {}", p.display()));
        }
        return Err(format!("Caminho não é uma pasta: {}", p.display()));
    }

    if let Some(hint) = ws.output_dir_hint() {
        if hint.is_dir() {
            return Ok(hint);
        }
        if let Some(par) = non_root_dir_parent(&hint) {
            return Ok(par);
        }
    }

    let snap = ws.snapshot();
    let Some(src) = snap.source_dir.as_deref() else {
        return Err("Nenhum projeto aberto.".to_string());
    };
    let src_path = PathBuf::from(src);
    if src_path.is_dir() {
        Ok(src_path)
    } else {
        Err("Pasta do projeto não encontrada.".to_string())
    }
}

async fn handle_open_output(
    State(ws): State<SharedWorkspace>,
    payload: Option<Json<OpenOutputPayload>>,
) -> Response {
    let requested = payload.and_then(|Json(p)| p.output_dir);
    let target_dir = match resolve_output_target(&ws, requested.as_deref()) {
        Ok(dir) => dir,
        Err(msg) => return err_response(StatusCode::NOT_FOUND, msg),
    };

    let path_str = target_dir.to_string_lossy().to_string();
    match open_in_os(&path_str) {
        Ok(_) => Json(json!({ "ok": true, "path": path_str })).into_response(),
        Err(e) => err_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Falha ao abrir pasta: {e}"),
        ),
    }
}

async fn handle_models_status(State(ws): State<SharedWorkspace>) -> Json<Value> {
    let model_dir = ws.inner.lock().unwrap().model_dir.clone();
    let fetching = MODELS_FETCHING.load(Ordering::Relaxed);
    match photo_cutter::domain::resolve_model_paths(model_dir.as_deref()) {
        Ok(_) => Json(json!({
            "ready": true,
            "missing": [],
            "models_fetching": fetching,
        })),
        Err(msg) => {
            let missing: Vec<String> = msg
                .strip_prefix("Modelos ONNX não encontrados: ")
                .and_then(|s| s.split(". Execute").next())
                .map(|s| {
                    s.split(", ")
                        .map(|f| f.trim().to_string())
                        .filter(|f| !f.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            Json(json!({
                "ready": false,
                "missing": missing,
                "models_fetching": fetching,
            }))
        }
    }
}

async fn handle_models_fetch(State(ws): State<SharedWorkspace>) -> Response {
    if MODELS_FETCHING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return (
            StatusCode::CONFLICT,
            Json(json!({ "error": "Download dos modelos já está em andamento." })),
        )
            .into_response();
    }
    let guard = ModelsFetchingGuard;
    let model_dir = ws.inner.lock().unwrap().model_dir.clone();
    let res = tokio::task::spawn_blocking(move || {
        let _guard = guard;
        fetch_models_cli(model_dir.as_deref())
    })
    .await;

    match res {
        Ok(Ok(())) => Json(json!({ "ok": true, "models_ready": true })).into_response(),
        Ok(Err(msg)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": msg })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Erro interno no download dos modelos: {e}") })),
        )
            .into_response(),
    }
}

async fn csrf_guard(req: Request, next: Next) -> Response {
    if req.method() == Method::POST || req.method() == Method::PUT {
        let headers = req.headers();
        let has_custom_header = headers
            .get("x-photo-cutter")
            .and_then(|v| v.to_str().ok())
            == Some("1");
        if !has_custom_header {
            if let Some(origin_val) = headers.get(header::ORIGIN) {
                let allowed = origin_val.to_str().ok().is_some_and(|origin| {
                    origin.starts_with("http://127.0.0.1:")
                        || origin.starts_with("http://localhost:")
                        || origin == "http://127.0.0.1"
                        || origin == "http://localhost"
                });
                if !allowed {
                    return err_response(StatusCode::FORBIDDEN, "Origem não autorizada");
                }
            } else if headers
                .get("sec-fetch-site")
                .and_then(|v| v.to_str().ok())
                == Some("cross-site")
            {
                return err_response(StatusCode::FORBIDDEN, "Origem não autorizada");
            }
        }
    }
    next.run(req).await
}

fn build_router(ws: SharedWorkspace) -> Router {
    Router::new()
        .route("/", get(handle_index))
        .route("/static/*asset", get(handle_static))
        .route("/api/health", get(handle_health))
        .route("/api/models/status", get(handle_models_status))
        .route("/api/models/fetch", post(handle_models_fetch))
        .route("/api/project/pick-dir", post(handle_pick_dir))
        .route("/api/project/open", post(handle_open_project))
        .route("/api/project/open-output", post(handle_open_output))
        .route("/api/queue/start", post(handle_queue_start))
        .route("/api/queue/stop", post(handle_queue_stop))
        .route("/api/scans", get(handle_get_scans))
        .route("/api/scans/:scan_id/preview", get(handle_get_preview))
        .route("/api/scans/:scan_id/boxes", put(handle_put_boxes))
        .route("/api/scans/:scan_id/reset", post(handle_reset_scan))
        .route("/api/export", post(handle_export))
        .with_state(ws)
        .layer(middleware::from_fn(csrf_guard))
}

fn find_free_port(start_port: u16) -> u16 {
    for offset in 0..100 {
        let port = start_port + offset;
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
    TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(8000)
}

fn file_sha256(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Some(hex::encode(hasher.finalize()))
}

fn fetch_models_cli(model_dir: Option<&Path>) -> Result<(), String> {
    let dest_dir = model_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| home_dir().join(".cache/photo-cutter/models"));
    fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(15))
        .timeout_read(std::time::Duration::from_secs(60))
        .build();

    for spec in MODEL_SPECS {
        let target = dest_dir.join(spec.filename);
        if target.is_file() {
            if let Some(h) = file_sha256(&target) {
                if h.eq_ignore_ascii_case(spec.sha256) {
                    println!("{}: {}", spec.key, target.display());
                    continue;
                }
            }
        }
        let part = dest_dir.join(format!("{}.part", spec.filename));
        let mut downloaded = false;
        for &url in spec.urls {
            println!("Baixando {} de {} ...", spec.filename, url);
            let Ok(resp) = agent.get(url).call() else {
                continue;
            };
            let mut reader = resp.into_reader();
            let mut file = fs::File::create(&part).map_err(|e| e.to_string())?;
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; 64 * 1024];
            let mut read_ok = true;
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if let Err(e) = file.write_all(&buf[..n]) {
                            let _ = fs::remove_file(&part);
                            return Err(e.to_string());
                        }
                        hasher.update(&buf[..n]);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => {
                        read_ok = false;
                        break;
                    }
                }
            }
            drop(file);
            if !read_ok {
                let _ = fs::remove_file(&part);
                continue;
            }
            let digest = hex::encode(hasher.finalize());
            if digest.eq_ignore_ascii_case(spec.sha256) {
                photo_cutter::exporter::replace_file(&part, &target)
                    .map_err(|e| e.to_string())?;
                println!("{}: {}", spec.key, target.display());
                downloaded = true;
                break;
            } else {
                let _ = fs::remove_file(&part);
                eprintln!(
                    "SHA-256 inválido para {}: esperado {}, obtido {}",
                    spec.filename, spec.sha256, digest
                );
            }
        }
        if !downloaded {
            return Err(format!("Falha ao baixar {}", spec.filename));
        }
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
fn run_native_window(url: &str, ws: SharedWorkspace) -> Result<(), String> {
    use tao::{
        dpi::LogicalSize,
        event::{Event, WindowEvent},
        event_loop::{ControlFlow, EventLoop},
        window::WindowBuilder,
    };
    #[cfg(target_os = "linux")]
    use tao::platform::unix::WindowExtUnix;
    use wry::WebViewBuilder;
    #[cfg(target_os = "linux")]
    use wry::WebViewBuilderExtUnix;

    #[cfg(target_os = "linux")]
    {
        // Avoid WebKitGTK DMABUF / GPU compositing white-screen bug on Linux drivers
        if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
            std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        }
    }

    let event_loop = EventLoop::new();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title("Photo Cutter — Separador de Fotos Escaneadas")
        .with_inner_size(LogicalSize::new(1440.0, 900.0))
        .with_min_inner_size(LogicalSize::new(960.0, 620.0))
        .build(&event_loop)
        .map_err(|e| format!("Falha criando janela nativa: {e}"))?;

    let ws_drop = ws.clone();
    let builder = WebViewBuilder::new()
        .with_url(url)
        .with_background_color((11, 11, 13, 255))
        .with_drag_drop_handler(move |event| {
            if let wry::DragDropEvent::Drop { paths, .. } = event {
                let target_dir = paths.into_iter().find_map(|p| {
                    if p.is_dir() {
                        Some(p)
                    } else if p.is_file() {
                        let ext = p
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        if matches!(
                            ext.as_str(),
                            "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "webp" | "pdf"
                        ) {
                            p.parent().map(Path::to_path_buf)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                });
                if let Some(dir) = target_dir {
                    let ws = ws_drop.clone();
                    let proxy = proxy.clone();
                    std::thread::spawn(move || {
                        if ws.open_dir(&dir, None, None).is_ok() {
                            ws.start_worker();
                            let _ = proxy.send_event(());
                        }
                    });
                }
            }
            true
        });

    #[cfg(target_os = "linux")]
    let webview = {
        let vbox = window
            .default_vbox()
            .ok_or_else(|| "Janela GTK sem default_vbox".to_string())?;
        builder
            .build_gtk(vbox)
            .map_err(|e| format!("Falha iniciando WebView GTK: {e}"))?
    };

    #[cfg(not(target_os = "linux"))]
    let webview = builder
        .build(&window)
        .map_err(|e| format!("Falha iniciando WebView nativo: {e}"))?;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                ws.stop_worker();
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(()) => {
                let _ = webview.evaluate_script("window.location.reload();");
            }
            _ => {}
        }
    });
}

fn print_help() {
    println!(
        "Uso:
  photo-cutter [PASTA] [OPÇÕES]
  photo-cutter fetch-models [--model-dir <DIR>]

Opções:
  --dir <DIR>          Pasta com scans e PDFs
  --output <DIR>       Pasta de saída das fotos cortadas
  --state-dir <DIR>    Pasta de estado (manifest.json e previews)
  --model-dir <DIR>    Pasta dos modelos ONNX
  --port <PORTA>       Porta HTTP local (padrão: 8000+)
  --server             Inicia o servidor HTTP e abre no navegador
  --no-browser         Inicia sem janela nativa nem navegador
  --auto-start         Inicia fila de detecção automaticamente
  --headless-export    Exporta manifest revisado sem abrir interface
  -h, --help           Mostra esta ajuda"
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("fetch-models") {
        let mut model_dir: Option<PathBuf> = None;
        let mut i = 1;
        while i < args.len() {
            if args[i] == "--model-dir" && i + 1 < args.len() {
                model_dir = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            } else {
                i += 1;
            }
        }
        if let Err(e) = fetch_models_cli(model_dir.as_deref()) {
            eprintln!("Erro: {e}");
            std::process::exit(1);
        }
        return;
    }

    let mut source_dir: Option<PathBuf> = None;
    let mut output_dir: Option<PathBuf> = None;
    let mut state_dir: Option<PathBuf> = None;
    let mut model_dir: Option<PathBuf> = None;
    let mut port_opt: Option<u16> = None;
    let mut server_mode = false;
    let mut no_browser = false;
    let mut auto_start = false;
    let mut headless_export = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dir" if i + 1 < args.len() => {
                source_dir = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--output" if i + 1 < args.len() => {
                output_dir = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--state-dir" if i + 1 < args.len() => {
                state_dir = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--model-dir" if i + 1 < args.len() => {
                model_dir = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--port" if i + 1 < args.len() => {
                port_opt = args[i + 1].parse::<u16>().ok();
                i += 2;
            }
            "--server" => {
                server_mode = true;
                i += 1;
            }
            "--no-browser" => {
                no_browser = true;
                i += 1;
            }
            "--auto-start" => {
                auto_start = true;
                i += 1;
            }
            "--headless-export" => {
                headless_export = true;
                i += 1;
            }
            "--help" | "-h" => {
                print_help();
                return;
            }
            arg if !arg.starts_with('-') && source_dir.is_none() => {
                source_dir = Some(PathBuf::from(arg));
                i += 1;
            }
            _ => {
                i += 1;
            }
        }
    }

    if headless_export {
        let Some(ref src) = source_dir else {
            eprintln!("Error: --headless-export requires a scan folder via [dir] or --dir.");
            std::process::exit(2);
        };
        let resolved_state = state_dir
            .clone()
            .unwrap_or_else(|| default_state_dir_for(src));
        let manifest_file = resolved_state.join("manifest.json");
        if !manifest_file.is_file() {
            eprintln!(
                "Error: No reviewed manifest found at {}. Run interactive review first.",
                manifest_file.display()
            );
            std::process::exit(2);
        }
        let ws = SharedWorkspace::new(
            Some(src.clone()),
            output_dir,
            Some(resolved_state),
            model_dir,
        );
        match ws.trigger_export(
            "all".to_string(),
            "png".to_string(),
            95,
            None,
            None,
            photo_cutter::exporter::ExportPostOptions::default(),
            true,
        ) {
            Ok((scans_processed, _, files_written)) => {
                println!("Exported {files_written} file(s) across {scans_processed} scan(s).");
                return;
            }
            Err(e) => {
                eprintln!("Error: {e}");
                std::process::exit(2);
            }
        }
    }

    let ws = SharedWorkspace::new(source_dir.clone(), output_dir, state_dir, model_dir);
    if auto_start && source_dir.is_some() {
        ws.start_worker();
    }

    let port = port_opt.unwrap_or_else(|| find_free_port(8000));
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let url = format!("http://127.0.0.1:{port}/");
    println!("photo-cutter running at {url}");

    let router = build_router(ws.clone());

    let has_display = std::env::var("DISPLAY").is_ok()
        || std::env::var("WAYLAND_DISPLAY").is_ok()
        || cfg!(target_os = "windows")
        || cfg!(target_os = "macos");

    if !server_mode && !no_browser && has_display {
        // Spawn Tokio HTTP server on background thread, run native desktop window on main thread
        std::thread::Builder::new()
            .name("photo-cutter-http".to_string())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .expect("Tokio runtime");
                rt.block_on(async move {
                    let listener = tokio::net::TcpListener::bind(addr)
                        .await
                        .expect("Bind localhost port");
                    axum::serve(listener, router).await.ok();
                });
            })
            .expect("Spawn server thread");

        // Wait briefly for localhost socket to listen
        for _ in 0..50 {
            if std::net::TcpStream::connect(addr).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        {
            if let Err(e) = run_native_window(&url, ws) {
                eprintln!("Aviso WebView nativo ({e}); abrindo navegador...");
                let _ = open_in_os(&url);
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(3600));
                }
            }
        }
    } else {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("Tokio runtime");
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::bind(addr)
                .await
                .expect("Bind localhost port");
            if server_mode && !no_browser {
                let _ = open_in_os(&url);
            }
            axum::serve(listener, router).await.ok();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_models_fetching_guard_resets_on_drop_and_panic() {
        assert!(!MODELS_FETCHING.load(Ordering::SeqCst));
        {
            MODELS_FETCHING.store(true, Ordering::SeqCst);
            let _guard = ModelsFetchingGuard;
            assert!(MODELS_FETCHING.load(Ordering::SeqCst));
        }
        assert!(!MODELS_FETCHING.load(Ordering::SeqCst));

        let _ = std::panic::catch_unwind(|| {
            MODELS_FETCHING.store(true, Ordering::SeqCst);
            let _guard = ModelsFetchingGuard;
            panic!("simulated failure");
        });
        assert!(!MODELS_FETCHING.load(Ordering::SeqCst));
    }

    #[test]
    fn test_resolve_output_target_cases() {
        let base = std::env::temp_dir().join(format!("pc_open_out_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("scans");
        let out = base.join("out");
        let state = base.join("state");
        fs::create_dir_all(&src).unwrap();

        let ws = SharedWorkspace::new(None, None, None, None);
        assert!(resolve_output_target(&ws, None).is_err());
        assert_eq!(
            resolve_output_target(&ws, Some(src.to_str().unwrap())).unwrap(),
            src
        );
        assert_eq!(
            resolve_output_target(&ws, Some(src.join("future_sub").to_str().unwrap())).unwrap(),
            src
        );
        assert!(
            resolve_output_target(&ws, Some(base.join("missing/deep").to_str().unwrap())).is_err()
        );

        ws.open_dir(&src, Some(&out), Some(&state)).unwrap();
        assert_eq!(resolve_output_target(&ws, None).unwrap(), out);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_csrf_guard_blocks_cross_origin_and_allows_custom_header() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let handle = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let addr = listener.local_addr().unwrap();
                tx.send(addr).unwrap();
                let router = build_router(SharedWorkspace::new(None, None, None, None));
                let _ = axum::serve(listener, router)
                    .with_graceful_shutdown(async {
                        let _ = shutdown_rx.await;
                    })
                    .await;
            });
        });
        let addr = rx.recv().unwrap();
        let base = format!("http://{addr}");

        let blocked = ureq::post(&format!("{base}/api/queue/stop"))
            .set("Origin", "https://evil.example")
            .call()
            .unwrap_err();
        assert!(matches!(blocked, ureq::Error::Status(403, _)));

        let allowed = ureq::post(&format!("{base}/api/queue/stop"))
            .set("X-Photo-Cutter", "1")
            .call()
            .unwrap();
        assert_eq!(allowed.status(), 200);

        let health = ureq::get(&format!("{base}/api/health")).call().unwrap();
        assert_eq!(health.status(), 200);

        let _ = shutdown_tx.send(());
        let _ = handle.join();
    }

    #[test]
    fn test_resolve_output_target_rejects_root_and_uses_hint() {
        let ws = SharedWorkspace::new(None, None, None, None);
        assert!(resolve_output_target(&ws, Some("/nonexistent_photo_cutter_xyz")).is_err());

        let base = std::env::temp_dir().join(format!("pc_out_hint_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("scans");
        let state = base.join("state");
        fs::create_dir_all(&src).unwrap();

        ws.open_dir(&src, None, Some(&state)).unwrap();
        assert_eq!(resolve_output_target(&ws, None).unwrap(), base.join("scans_output"));

        let _ = fs::remove_dir_all(&base);
    }
}
