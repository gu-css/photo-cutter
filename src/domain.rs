use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const STATUS_QUEUED: &str = "queued";
pub const STATUS_READING: &str = "reading";
pub const STATUS_SEGMENTING: &str = "segmenting";
pub const STATUS_ORIENTING: &str = "orienting";
pub const STATUS_READY: &str = "ready";
pub const STATUS_EDITED: &str = "edited";
pub const STATUS_APPROVED: &str = "approved";
pub const STATUS_ERROR: &str = "error";

pub fn status_pt_br(status: &str) -> &'static str {
    match status {
        STATUS_QUEUED => "Na fila",
        STATUS_READING => "Lendo imagem",
        STATUS_SEGMENTING => "Detectando recortes",
        STATUS_ORIENTING => "Calculando orientação",
        STATUS_READY => "Pronto para revisão",
        STATUS_EDITED => "Editado",
        STATUS_APPROVED => "Aprovado",
        STATUS_ERROR => "Erro",
        _ => "Aguardando",
    }
}

pub const WARN_LOW_EDGE_CONTRAST: &str = "LOW_EDGE_CONTRAST";
pub const WARN_BORDER_CONTACT: &str = "BORDER_CONTACT";
pub const WARN_OVERLAP: &str = "OVERLAP";
pub const WARN_ZERO_BOXES: &str = "ZERO_BOXES";
pub const WARN_LOW_ORIENTATION_CONFIDENCE: &str = "LOW_ORIENTATION_CONFIDENCE";

fn default_one() -> f64 {
    1.0
}

fn default_platen() -> [u8; 3] {
    [255, 255, 255]
}

fn default_schema_version() -> u32 {
    2
}

pub fn normalize_angle_rect(w: f64, h: f64, theta_deg: f64) -> (f64, f64, f64) {
    let mut angle = ((theta_deg + 180.0).rem_euclid(360.0)) - 180.0;
    let mut width = w.max(1.0);
    let mut height = h.max(1.0);
    while angle <= -45.0 {
        angle += 90.0;
        std::mem::swap(&mut width, &mut height);
    }
    while angle > 45.0 {
        angle -= 90.0;
        std::mem::swap(&mut width, &mut height);
    }
    if angle.abs() < 1e-12 {
        angle = 0.0;
    }
    (width, height, angle)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PhotoOBB {
    pub id: String,
    pub cx: f64,
    pub cy: f64,
    pub w: f64,
    pub h: f64,
    #[serde(default)]
    pub theta_deg: f64,
    #[serde(default)]
    pub rot90: i32,
    #[serde(default = "default_one")]
    pub confidence: f64,
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl PhotoOBB {
    pub fn normalized(mut self) -> Self {
        let (nw, nh, ntheta) = normalize_angle_rect(self.w, self.h, self.theta_deg);
        self.w = (nw * 10000.0).round() / 10000.0;
        self.h = (nh * 10000.0).round() / 10000.0;
        self.theta_deg = (ntheta * 100000.0).round() / 100000.0;
        self.cx = (self.cx * 10000.0).round() / 10000.0;
        self.cy = (self.cy * 10000.0).round() / 10000.0;
        self.rot90 = self.rot90.rem_euclid(360);
        if !matches!(self.rot90, 0 | 90 | 180 | 270) {
            self.rot90 = 0;
        }
        self.confidence = (self.confidence.clamp(0.0, 1.0) * 10000.0).round() / 10000.0;
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanRecord {
    pub id: String,
    pub filename: String,
    pub rel_path: String,
    #[serde(default)]
    pub source_path: Option<String>,
    pub size_bytes: u64,
    pub mtime_ns: u128,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub sha256: Option<String>,
    pub dpi: Option<[f64; 2]>,
    #[serde(default)]
    pub has_icc: bool,
    #[serde(default = "default_platen")]
    pub platen_rgb: [u8; 3],
    #[serde(default)]
    pub bezel_inset: [u32; 4],
    pub status: String,
    pub stage_detail: String,
    pub error_message: Option<String>,
    #[serde(default)]
    pub generation: u64,
    #[serde(default)]
    pub user_locked: bool,
    #[serde(default)]
    pub exported_files: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub boxes: Vec<PhotoOBB>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgressInfo {
    pub queue_active: bool,
    pub export_active: bool,
    pub processed: usize,
    pub total: usize,
    pub export_done: usize,
    pub export_total: usize,
    #[serde(default)]
    pub export_errors: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchManifest {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub project_id: String,
    pub source_dir: String,
    pub output_dir: String,
    pub state_dir: String,
    pub scans: Vec<ScanRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceSnapshot {
    pub schema_version: u32,
    pub project_id: Option<String>,
    pub source_dir: Option<String>,
    pub output_dir: Option<String>,
    pub state_dir: Option<String>,
    pub scans: Vec<ScanRecord>,
    pub progress: ProgressInfo,
}

pub fn obb_to_corners(obb: &PhotoOBB) -> [[f64; 2]; 4] {
    let rad = obb.theta_deg.to_radians();
    let cos_t = rad.cos();
    let sin_t = rad.sin();
    let hw = obb.w / 2.0;
    let hh = obb.h / 2.0;
    let local = [[-hw, -hh], [hw, -hh], [hw, hh], [-hw, hh]];
    let mut out = [[0.0; 2]; 4];
    for (i, [u, v]) in local.iter().enumerate() {
        out[i] = [
            obb.cx + u * cos_t - v * sin_t,
            obb.cy + u * sin_t + v * cos_t,
        ];
    }
    out
}

pub fn normalize_min_area_rect(pts: &[[f64; 2]; 4]) -> (f64, f64, f64, f64, f64) {
    let cx = pts.iter().map(|p| p[0]).sum::<f64>() / 4.0;
    let cy = pts.iter().map(|p| p[1]).sum::<f64>() / 4.0;
    let edge0 = [pts[1][0] - pts[0][0], pts[1][1] - pts[0][1]];
    let edge1 = [pts[2][0] - pts[1][0], pts[2][1] - pts[1][1]];
    let len0 = edge0[0].hypot(edge0[1]).max(1.0);
    let len1 = edge1[0].hypot(edge1[1]).max(1.0);
    let theta0 = edge0[1].atan2(edge0[0]).to_degrees();
    let (w, h, theta) = normalize_angle_rect(len0, len1, theta0);
    (cx, cy, w, h, theta)
}

pub fn is_axis_aligned(theta_deg: f64, threshold: f64) -> bool {
    theta_deg.abs() < threshold
}

pub fn build_subregion_affine_matrix(
    obb: &PhotoOBB,
    out_w: Option<u32>,
    out_h: Option<u32>,
    scale_x: f64,
    scale_y: f64,
) -> ([f64; 6], u32, u32) {
    let src_cx = obb.cx * scale_x;
    let src_cy = obb.cy * scale_y;
    let src_w = (obb.w * scale_x).max(1e-6);
    let src_h = (obb.h * scale_y).max(1e-6);

    let target_w = out_w.unwrap_or_else(|| src_w.round().max(1.0) as u32).max(1);
    let target_h = out_h.unwrap_or_else(|| src_h.round().max(1.0) as u32).max(1);

    let dst_cx = (target_w as f64 - 1.0) / 2.0;
    let dst_cy = (target_h as f64 - 1.0) / 2.0;
    let sx = target_w as f64 / src_w;
    let sy = target_h as f64 / src_h;

    let rad = obb.theta_deg.to_radians();
    let cos_t = rad.cos();
    let sin_t = rad.sin();

    let a = sx * cos_t;
    let b = sx * sin_t;
    let c = -sy * sin_t;
    let d = sy * cos_t;
    let tx = dst_cx - (a * src_cx + b * src_cy);
    let ty = dst_cy - (c * src_cx + d * src_cy);

    ([a, b, tx, c, d, ty], target_w, target_h)
}

pub fn spatial_sort_boxes(boxes: Vec<PhotoOBB>, band_ratio: f64) -> Vec<PhotoOBB> {
    if boxes.len() <= 1 {
        return boxes;
    }
    let mut heights: Vec<f64> = boxes.iter().map(|b| b.h).collect();
    heights.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median_h = heights[heights.len() / 2];
    let band_tol = (median_h * band_ratio).max(20.0);

    let mut by_y = boxes;
    by_y.sort_by(|a, b| a.cy.partial_cmp(&b.cy).unwrap_or(std::cmp::Ordering::Equal));

    let mut rows: Vec<Vec<PhotoOBB>> = vec![vec![by_y[0].clone()]];
    let mut row_anchor = by_y[0].cy;
    for b in by_y.into_iter().skip(1) {
        if (b.cy - row_anchor).abs() <= band_tol {
            rows.last_mut().unwrap().push(b);
        } else {
            row_anchor = b.cy;
            rows.push(vec![b]);
        }
    }

    let mut ordered = Vec::new();
    for mut row in rows {
        row.sort_by(|a, b| a.cx.partial_cmp(&b.cx).unwrap_or(std::cmp::Ordering::Equal));
        ordered.extend(row);
    }
    ordered
}

pub struct ModelSpec {
    pub key: &'static str,
    pub filename: &'static str,
    pub sha256: &'static str,
    pub urls: &'static [&'static str],
}

pub const MODEL_SPECS: &[ModelSpec] = &[
    ModelSpec {
        key: "sam2_encoder",
        filename: "vision_encoder_int8.onnx",
        sha256: "d848e08b747ba44ee59b31246988528d5ecc67d1e1c0a2f5c08395c86d92176f",
        urls: &[
            "https://huggingface.co/onnx-community/sam2.1-hiera-tiny-ONNX/resolve/main/onnx/vision_encoder_int8.onnx",
        ],
    },
    ModelSpec {
        key: "sam2_encoder_data",
        filename: "vision_encoder_int8.onnx_data",
        sha256: "4359d45f8aafcbc69f945e714af7fb06b74b24c753b5af86b6a230ecd0e737bc",
        urls: &[
            "https://huggingface.co/onnx-community/sam2.1-hiera-tiny-ONNX/resolve/main/onnx/vision_encoder_int8.onnx_data",
        ],
    },
    ModelSpec {
        key: "sam2_decoder",
        filename: "prompt_encoder_mask_decoder.onnx",
        sha256: "874414704c5d686db7d206a35f6e15d26563d50c8c4468fccc6739bd7e491dcf",
        urls: &[
            "https://huggingface.co/onnx-community/sam2.1-hiera-tiny-ONNX/resolve/main/onnx/prompt_encoder_mask_decoder.onnx",
        ],
    },
    ModelSpec {
        key: "sam2_decoder_data",
        filename: "prompt_encoder_mask_decoder.onnx_data",
        sha256: "e9874d900dd4134ed60eab1e97910327c2419e0b2954485d8fd6e7f1a1470f47",
        urls: &[
            "https://huggingface.co/onnx-community/sam2.1-hiera-tiny-ONNX/resolve/main/onnx/prompt_encoder_mask_decoder.onnx_data",
        ],
    },
    ModelSpec {
        key: "orientation",
        filename: "orientation_model_v2.onnx",
        sha256: "cffe911c1dff47fbfbbd90110aaab9c07134645c460d35b3ae8832079bea91ba",
        urls: &[
            "https://github.com/duartebarbosadev/deep-image-orientation-detection/releases/download/v2/orientation_model_v2_0.9882.onnx",
            "https://github.com/Madnex/ScanSplitter/releases/download/models-v1/orientation_model_v2.onnx",
        ],
    },
];

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn candidate_model_dirs(explicit_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(d) = explicit_dir {
        dirs.push(d.to_path_buf());
    }
    if let Ok(env_d) = std::env::var("PHOTO_CUTTER_MODEL_DIR") {
        if !env_d.trim().is_empty() {
            dirs.push(PathBuf::from(env_d));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            dirs.push(exe_dir.join("models"));
            dirs.push(exe_dir.join("../share/photo-cutter/models"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("models"));
    }
    let home = home_dir();
    dirs.push(home.join(".cache/photo-cutter/models"));

    let pipx_lib = home.join(".local/share/pipx/venvs/scansplitter/lib");
    if let Ok(entries) = std::fs::read_dir(pipx_lib) {
        for ent in entries.flatten() {
            let p = ent.path().join("site-packages/scansplitter/model_cache");
            if p.is_dir() {
                dirs.push(p);
            }
        }
    }
    dirs
}

pub fn resolve_model_paths(explicit_dir: Option<&Path>) -> Result<HashMap<String, PathBuf>, String> {
    let search_dirs = candidate_model_dirs(explicit_dir);
    let mut found = HashMap::new();
    for spec in MODEL_SPECS {
        for base in &search_dirs {
            let cand = base.join(spec.filename);
            if cand.is_file() {
                found.insert(spec.key.to_string(), cand);
                break;
            }
        }
    }

    if found.len() != MODEL_SPECS.len() {
        let missing: Vec<&str> = MODEL_SPECS
            .iter()
            .filter(|s| !found.contains_key(s.key))
            .map(|s| s.filename)
            .collect();
        return Err(format!(
            "Modelos ONNX não encontrados: {}. Execute `photo-cutter fetch-models`.",
            missing.join(", ")
        ));
    }
    Ok(found)
}
