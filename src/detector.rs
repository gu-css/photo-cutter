use crate::cv::{
    estimate_scan_background_lab, extract_connected_components, mask_scanner_lid_borders,
    min_area_rect_from_points, pad_scan_background, propose_foreground_rects, resize_rgb_area,
    RgbImageBuf,
};
use crate::domain::{
    home_dir, obb_to_corners, resolve_model_paths, spatial_sort_boxes, PhotoOBB,
    WARN_BORDER_CONTACT, WARN_LOW_EDGE_CONTRAST, WARN_OVERLAP, WARN_ZERO_BOXES,
};
use ort::environment::Environment;
use ort::session::Session;
use ort::value::{Tensor, TensorRef};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static ORT_ENV: OnceLock<Result<Environment, String>> = OnceLock::new();

pub fn find_onnxruntime_dylib() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("ORT_DYLIB_PATH") {
        let pb = PathBuf::from(&p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    let dylib_names = if cfg!(target_os = "windows") {
        vec!["onnxruntime.dll"]
    } else if cfg!(target_os = "macos") {
        vec!["libonnxruntime.dylib"]
    } else {
        vec![
            "libonnxruntime.so",
            "libonnxruntime.so.1.32.0",
            "libonnxruntime.so.1.31.1",
            "libonnxruntime.so.1.23.2",
            "libonnxruntime.so.1",
        ]
    };

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for sub in [".", "lib", "../lib"] {
                let base = dir.join(sub);
                for name in &dylib_names {
                    let cand = base.join(name);
                    if cand.is_file() {
                        return Some(cand);
                    }
                }
            }
        }
    }

    let home = home_dir();
    let candidates = [
        home.join(".cache/photo-cutter/lib"),
        home.join(".local/share/pipx/venvs/scansplitter/lib/python3.13/site-packages/onnxruntime/capi"),
        home.join(".local/share/pipx/venvs/scansplitter/lib/python3.12/site-packages/onnxruntime/capi"),
    ];
    for dir in &candidates {
        for name in &dylib_names {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    // Fallback: search uv cache if present
    let uv_cache = home.join(".cache/uv/archive-v0");
    if let Ok(entries) = std::fs::read_dir(uv_cache) {
        for ent in entries.flatten() {
            let p1 = ent.path().join("onnxruntime/capi");
            let p2 = ent.path().join("lib/python3.13/site-packages/onnxruntime/capi");
            for dir in [p1, p2] {
                for name in &dylib_names {
                    let cand = dir.join(name);
                    if cand.is_file() {
                        return Some(cand);
                    }
                }
            }
        }
    }

    None
}

pub fn get_ort_env() -> Result<&'static Environment, String> {
    ORT_ENV
        .get_or_init(|| {
            if let Some(dylib) = find_onnxruntime_dylib() {
                std::env::set_var("ORT_DYLIB_PATH", &dylib);
                ort::init_from(&dylib)
                    .map_err(|e| format!("Falha ao carregar libonnxruntime ({}): {e}", dylib.display()))?
                    .build()
                    .map_err(|e| format!("Falha ao inicializar ambiente ONNX Runtime: {e}"))
            } else {
                ort::init()
                    .build()
                    .map_err(|e| format!("libonnxruntime não encontrado: {e}"))
            }
        })
        .as_ref()
        .map_err(|e| e.clone())
}

pub struct SamSessions {
    pub encoder: Session,
    pub decoder: Session,
}

pub fn load_sam_sessions(model_dir: Option<&Path>) -> Result<SamSessions, String> {
    let env = get_ort_env()?;
    let paths = resolve_model_paths(model_dir)?;
    let (Some(enc_path), Some(dec_path)) = (paths.get("sam2_encoder"), paths.get("sam2_decoder"))
    else {
        return Err("Modelo SAM 2.1 Hiera-Tiny não encontrado".to_string());
    };

    let threads = std::thread::available_parallelism()
        .map(|n| n.get().saturating_sub(1).max(1))
        .unwrap_or(2);

    let encoder = Session::builder(env)
        .map_err(|e| e.to_string())?
        .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3)
        .map_err(|e| e.to_string())?
        .with_intra_threads(threads)
        .map_err(|e| e.to_string())?
        .commit_from_file(enc_path)
        .map_err(|e| format!("Erro carregando SAM 2.1 Hiera-Tiny encoder: {e}"))?;

    let decoder = Session::builder(env)
        .map_err(|e| e.to_string())?
        .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3)
        .map_err(|e| e.to_string())?
        .with_intra_threads(threads)
        .map_err(|e| e.to_string())?
        .commit_from_file(dec_path)
        .map_err(|e| format!("Erro carregando SAM 2.1 Hiera-Tiny decoder: {e}"))?;

    Ok(SamSessions { encoder, decoder })
}

pub fn rect_iou_aabb(a: (f64, f64, f64, f64, f64), b: (f64, f64, f64, f64, f64)) -> f64 {
    let ax0 = a.0 - a.2 / 2.0;
    let ay0 = a.1 - a.3 / 2.0;
    let ax1 = a.0 + a.2 / 2.0;
    let ay1 = a.1 + a.3 / 2.0;

    let bx0 = b.0 - b.2 / 2.0;
    let by0 = b.1 - b.3 / 2.0;
    let bx1 = b.0 + b.2 / 2.0;
    let by1 = b.1 + b.3 / 2.0;

    let ix0 = ax0.max(bx0);
    let iy0 = ay0.max(by0);
    let ix1 = ax1.min(bx1);
    let iy1 = ay1.min(by1);

    let inter = (ix1 - ix0).max(0.0) * (iy1 - iy0).max(0.0);
    let union = (a.2 * a.3 + b.2 * b.3 - inter).max(1e-6);
    inter / union
}

struct Sam2Embeddings {
    e0: ([usize; 4], Vec<f32>),
    e1: ([usize; 4], Vec<f32>),
    e2: ([usize; 4], Vec<f32>),
}

fn proposal_box_prompt(
    proposal: (f64, f64, f64, f64, f64),
    sx: f64,
    sy: f64,
    max_x: f64,
    max_y: f64,
) -> [f32; 4] {
    let (cx, cy, bw, bh, theta) = proposal;
    let dummy = PhotoOBB {
        id: "p".to_string(),
        cx,
        cy,
        w: bw,
        h: bh,
        theta_deg: theta,
        rot90: 0,
        confidence: 1.0,
        warnings: Vec::new(),
    };
    let corners = obb_to_corners(&dummy);
    let x1 = corners.iter().map(|c| c[0]).fold(f64::MAX, f64::min);
    let y1 = corners.iter().map(|c| c[1]).fold(f64::MAX, f64::min);
    let x2 = corners.iter().map(|c| c[0]).fold(f64::MIN, f64::max);
    let y2 = corners.iter().map(|c| c[1]).fold(f64::MIN, f64::max);
    let margin = 0.015 * (x2 - x1).min(y2 - y1);
    [
        ((x1 - margin) * sx).clamp(0.0, max_x) as f32,
        ((y1 - margin) * sy).clamp(0.0, max_y) as f32,
        ((x2 + margin) * sx).clamp(0.0, max_x) as f32,
        ((y2 + margin) * sy).clamp(0.0, max_y) as f32,
    ]
}

fn select_best_mask_obb(
    mask_slice: &[f32],
    mw: usize,
    mh: usize,
    min_pixels: usize,
    inv_sx: f64,
    inv_sy: f64,
    proposal: (f64, f64, f64, f64, f64),
) -> Option<(f64, f64, f64, f64, f64)> {
    if mask_slice.len() < mw * mh {
        return None;
    }
    let binary: Vec<u8> = mask_slice[..mw * mh]
        .iter()
        .map(|&v| if v > 0.0 { 255 } else { 0 })
        .collect();
    let blobs = extract_connected_components(&binary, mw, mh, min_pixels);
    let prop_area = (proposal.2 * proposal.3).max(1.0);
    let mut best: Option<(f64, (f64, f64, f64, f64, f64))> = None;

    for blob in blobs {
        // Map mask boundary points into padded_rgb before min_area_rect so non-square scans preserve angles
        let pts: Vec<[f64; 2]> = blob
            .boundary_pts
            .iter()
            .map(|&[x, y]| [x * inv_sx, y * inv_sy])
            .collect();
        let cand = min_area_rect_from_points(&pts);
        let rect_area = cand.2 * cand.3;
        if rect_area <= 1.0 {
            continue;
        }
        let cnt_area = blob.pixels.len() as f64 * inv_sx * inv_sy;
        let rectangularity = cnt_area / rect_area;
        let area_ratio = rect_area / prop_area;
        // Reject masks that shrink onto a sub-region (e.g. sky half)
        if rectangularity < 0.72 || !(0.78..=1.22).contains(&area_ratio) {
            continue;
        }
        let overlap = rect_iou_aabb(cand, proposal);
        if overlap < 0.76 {
            continue;
        }
        let score = rectangularity + 0.5 * overlap;
        if best.is_none() || score > best.unwrap().0 {
            best = Some((score, cand));
        }
    }

    best.map(|(_, cand)| cand)
}

fn encode_sam2(padded_rgb: &RgbImageBuf, encoder: &mut Session) -> Option<Sam2Embeddings> {
    const SIZE: usize = 1024;
    const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
    const STD: [f32; 3] = [0.229, 0.224, 0.225];
    let enc_rgb = resize_rgb_area(padded_rgb, SIZE as u32, SIZE as u32);
    let plane = SIZE * SIZE;
    let mut nchw = vec![0.0_f32; 3 * plane];
    for (i, px) in enc_rgb.data.chunks_exact(3).enumerate() {
        for c in 0..3 {
            nchw[c * plane + i] = (px[c] as f32 / 255.0 - MEAN[c]) / STD[c];
        }
    }
    let input_t = Tensor::from_array(([1usize, 3, SIZE, SIZE], nchw)).ok()?;
    let outputs = encoder.run(ort::inputs!["pixel_values" => input_t]).ok()?;
    let get_4d = |name: &str| -> Option<([usize; 4], Vec<f32>)> {
        let (shape, slice) = outputs.get(name)?.try_extract_tensor::<f32>().ok()?;
        (shape.len() == 4).then(|| {
            (
                [
                    shape[0] as usize,
                    shape[1] as usize,
                    shape[2] as usize,
                    shape[3] as usize,
                ],
                slice.to_vec(),
            )
        })
    };
    Some(Sam2Embeddings {
        e0: get_4d("image_embeddings.0")?,
        e1: get_4d("image_embeddings.1")?,
        e2: get_4d("image_embeddings.2")?,
    })
}

fn refine_box_with_sam2(
    embeddings: &Sam2Embeddings,
    pad_hw: (u32, u32),
    proposal: (f64, f64, f64, f64, f64),
    decoder: &mut Session,
) -> ((f64, f64, f64, f64, f64), f64) {
    let sx = 1024.0 / pad_hw.1 as f64;
    let sy = 1024.0 / pad_hw.0 as f64;
    let [px1, py1, px2, py2] = proposal_box_prompt(proposal, sx, sy, 1023.0, 1023.0);

    let (Ok(pts_t), Ok(lbl_t), Ok(box_t), Ok(e0_t), Ok(e1_t), Ok(e2_t)) = (
        Tensor::from_array(([1usize, 1, 0, 2], Vec::<f32>::new())),
        Tensor::from_array(([1usize, 1, 0], Vec::<i64>::new())),
        Tensor::from_array(([1usize, 1, 4], vec![px1, py1, px2, py2])),
        TensorRef::from_array_view((embeddings.e0.0, embeddings.e0.1.as_slice())),
        TensorRef::from_array_view((embeddings.e1.0, embeddings.e1.1.as_slice())),
        TensorRef::from_array_view((embeddings.e2.0, embeddings.e2.1.as_slice())),
    ) else {
        return (proposal, 1.0);
    };

    let Ok(outputs) = decoder.run(ort::inputs![
        "input_points" => pts_t,
        "input_labels" => lbl_t,
        "input_boxes" => box_t,
        "image_embeddings.0" => e0_t,
        "image_embeddings.1" => e1_t,
        "image_embeddings.2" => e2_t,
    ]) else {
        return (proposal, 1.0);
    };

    let (best_m, best_iou) = outputs
        .get("iou_scores")
        .and_then(|v| v.try_extract_tensor::<f32>().ok())
        .and_then(|(_, s)| {
            s.iter()
                .take(3)
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(i, &v)| (i, v as f64))
        })
        .unwrap_or((0, 0.0));

    if best_iou < 0.70 {
        return (proposal, best_iou);
    }

    let Some((_, mask_slice)) = outputs
        .get("pred_masks")
        .and_then(|v| v.try_extract_tensor::<f32>().ok())
    else {
        return (proposal, best_iou);
    };

    let stride = 256 * 256;
    let start = best_m * stride;
    let Some(mask) = mask_slice.get(start..start + stride) else {
        return (proposal, best_iou);
    };

    let cand = select_best_mask_obb(
        mask,
        256,
        256,
        16,
        pad_hw.1 as f64 / 256.0,
        pad_hw.0 as f64 / 256.0,
        proposal,
    );
    (cand.unwrap_or(proposal), best_iou)
}

/// Merge two adjacent/overlapping pieces that belong to the SAME physical photo
/// (e.g. a bright sky or seam split a single print into two aligned halves).
/// Unlike a blind gap merge, this explicitly checks that the seam between them is NOT
/// pure scanner platen background, so two separate photos with a white platen gap never merge.
fn should_merge_split_photo_pair(
    a: &PhotoOBB,
    b: &PhotoOBB,
    img_lab: &[[u8; 3]],
    bg_lab_centers: &[[f32; 3]],
    w: usize,
    h: usize,
    min_dim: f64,
) -> bool {
    if (a.theta_deg - b.theta_deg).abs() > 3.5 {
        return false;
    }
    let max_gap = (0.008 * min_dim).max(6.0);
    let align_tol = 0.035 * min_dim;
    let min_overlap = -0.18 * min_dim;

    let ax0 = a.cx - a.w / 2.0;
    let ax1 = a.cx + a.w / 2.0;
    let ay0 = a.cy - a.h / 2.0;
    let ay1 = a.cy + a.h / 2.0;

    let bx0 = b.cx - b.w / 2.0;
    let bx1 = b.cx + b.w / 2.0;
    let by0 = b.cy - b.h / 2.0;
    let by1 = b.cy + b.h / 2.0;

    let axes = [
        ((ay0, ay1), (by0, by1), (ax0, ax1), (bx0, bx1), h, w, true),
        ((ax0, ax1), (bx0, bx1), (ay0, ay1), (by0, by1), w, h, false),
    ];

    for (a_perp, b_perp, a_par, b_par, max_perp, max_par, is_x) in axes {
        let (first_end, second_start) = if a_par.0 <= b_par.0 {
            (a_par.1, b_par.0)
        } else {
            (b_par.1, a_par.0)
        };
        let gap = second_start - first_end;
        let a_par_len = (a_par.1 - a_par.0).max(1.0);
        let b_par_len = (b_par.1 - b_par.0).max(1.0);
        let perp_len = (a_perp.1 - a_perp.0).max(b_perp.1 - b_perp.0).max(1.0);
        let merged_par = a_par.1.max(b_par.1) - a_par.0.min(b_par.0);
        let merged_aspect = merged_par.max(perp_len) / merged_par.min(perp_len).max(1.0);

        // Recover a tiny detached fragment (e.g. drawing/head above a bright white wall in Foto-37)
        // sitting directly against a truncated photo within its perpendicular span.
        let (small_perp, big_perp, small_par, big_par) = if a.w * a.h <= b.w * b.h {
            (a_perp, b_perp, a_par_len, b_par_len)
        } else {
            (b_perp, a_perp, b_par_len, a_par_len)
        };
        let big_perp_len = (big_perp.1 - big_perp.0).max(1.0);
        let small_short = small_par.min(small_perp.1 - small_perp.0);
        let big_aspect = big_par.max(big_perp_len) / big_par.min(big_perp_len);
        let within_big_span = small_perp.0 >= big_perp.0 - align_tol
            && small_perp.1 <= big_perp.1 + align_tol;
        if within_big_span
            && small_short < 0.14 * min_dim
            && big_aspect < 1.45
            && merged_aspect <= 1.75
            && (min_overlap..=(0.03 * min_dim)).contains(&gap)
        {
            return true;
        }

        if (a_perp.0 - b_perp.0).abs() > align_tol || (a_perp.1 - b_perp.1).abs() > align_tol {
            continue;
        }

        // Recover single photos split in two by an interior white wall/sky (e.g. Foto-14, Foto-17):
        // one half is an abnormally narrow sliver (aspect >= 2.15), both are tightly aligned,
        // and merging them restores a standard photo aspect ratio (<= 1.75).
        let min_par = a_par_len.min(b_par_len);
        let max_par_piece = a_par_len.max(b_par_len);
        let sliver_aspect = perp_len / min_par;
        let other_aspect = perp_len.max(max_par_piece) / perp_len.min(max_par_piece);
        let tight_align = (a_perp.0 - b_perp.0).abs() <= 0.025 * min_dim
            && (a_perp.1 - b_perp.1).abs() <= 0.025 * min_dim;
        if tight_align
            && sliver_aspect >= 2.15
            && other_aspect < 1.35
            && merged_aspect <= 1.75
            && (min_overlap..=(0.08 * min_dim)).contains(&gap)
        {
            return true;
        }

        if !(min_overlap..=max_gap).contains(&gap) {
            continue;
        }
        // Sample pixels strictly inside the gap when gap > 0 so dark photo edges don't pollute a narrow white strip
        let (p0, p1) = if gap > 1.0 {
            let s0 = (first_end.ceil() as isize).max(0) as usize;
            let s1 = (second_start.floor() as isize).max(s0 as isize + 1) as usize;
            (s0.min(max_par), s1.min(max_par))
        } else {
            let s0 = (first_end.min(second_start).round() as isize - 1).max(0) as usize;
            let s1 = (first_end.max(second_start).round() as usize + 1).min(max_par);
            (s0, s1)
        };
        let q0 = ((a_perp.0.max(b_perp.0) + 6.0).round() as isize).max(0) as usize;
        let q1 = ((a_perp.1.min(b_perp.1) - 6.0).round() as isize)
            .max(0)
            .min(max_perp as isize) as usize;
        if p1 <= p0 || q1 <= q0 {
            return false;
        }
        // Check each slice (row/col) across the seam: if ANY slice is mostly platen (>= 65%),
        // there is a real white gap between two separate photos and we must NOT merge them.
        let mut max_slice_bg_frac = 0.0f64;
        for p in p0..p1 {
            let mut slice_total = 0usize;
            let mut slice_bg = 0usize;
            for q in (q0..q1).step_by(2) {
                let lab = if is_x {
                    img_lab[q * w + p]
                } else {
                    img_lab[p * w + q]
                };
                let lf = [lab[0] as f32, lab[1] as f32, lab[2] as f32];
                let mut min_d2 = f32::MAX;
                for c in bg_lab_centers {
                    let d2 = (lf[0] - c[0]).powi(2)
                        + (lf[1] - c[1]).powi(2)
                        + (lf[2] - c[2]).powi(2);
                    if d2 < min_d2 {
                        min_d2 = d2;
                    }
                }
                slice_total += 1;
                if min_d2.sqrt() <= 8.5 {
                    slice_bg += 1;
                }
            }
            if slice_total > 0 {
                let frac = (slice_bg as f64) / (slice_total as f64);
                if frac > max_slice_bg_frac {
                    max_slice_bg_frac = frac;
                }
            }
        }
        // Merge only if no slice in the seam is platen background (< 55% platen-like pixels)
        if max_slice_bg_frac < 0.55 {
            return true;
        }
    }

    false
}

fn drop_contained_boxes(boxes: Vec<PhotoOBB>) -> Vec<PhotoOBB> {
    let mut keep = vec![true; boxes.len()];
    for i in 0..boxes.len() {
        if !keep[i] {
            continue;
        }
        for j in (i + 1)..boxes.len() {
            if !keep[j] {
                continue;
            }
            let ax0 = boxes[i].cx - boxes[i].w / 2.0;
            let ax1 = boxes[i].cx + boxes[i].w / 2.0;
            let ay0 = boxes[i].cy - boxes[i].h / 2.0;
            let ay1 = boxes[i].cy + boxes[i].h / 2.0;
            let bx0 = boxes[j].cx - boxes[j].w / 2.0;
            let bx1 = boxes[j].cx + boxes[j].w / 2.0;
            let by0 = boxes[j].cy - boxes[j].h / 2.0;
            let by1 = boxes[j].cy + boxes[j].h / 2.0;

            let inter = (ax1.min(bx1) - ax0.max(bx0)).max(0.0)
                * (ay1.min(by1) - ay0.max(by0)).max(0.0);
            let area_a = boxes[i].w * boxes[i].h;
            let area_b = boxes[j].w * boxes[j].h;
            let min_a = area_a.min(area_b).max(1.0);
            if inter / min_a > 0.55 {
                if area_a >= area_b {
                    keep[j] = false;
                } else {
                    keep[i] = false;
                    break;
                }
            }
        }
    }
    boxes
        .into_iter()
        .zip(keep)
        .filter_map(|(b, k)| if k { Some(b) } else { None })
        .collect()
}

pub fn merge_split_photo_candidates(
    obbs: Vec<PhotoOBB>,
    img_lab: &[[u8; 3]],
    bg_lab_centers: &[[f32; 3]],
    w: usize,
    h: usize,
    min_dim: f64,
) -> Vec<PhotoOBB> {
    // Drop phantom inner sub-boxes BEFORE merging so an adjacent photo never steals a contained piece
    let mut items = drop_contained_boxes(obbs);
    let mut changed = true;
    while changed && items.len() > 1 {
        changed = false;
        let mut best_pair: Option<(f64, usize, usize)> = None;
        for i in 0..items.len() {
            for j in (i + 1)..items.len() {
                if should_merge_split_photo_pair(
                    &items[i],
                    &items[j],
                    img_lab,
                    bg_lab_centers,
                    w,
                    h,
                    min_dim,
                ) {
                    let dx = (items[i].cx - items[j].cx).abs() - 0.5 * (items[i].w + items[j].w);
                    let dy = (items[i].cy - items[j].cy).abs() - 0.5 * (items[i].h + items[j].h);
                    let gap = dx.max(dy);
                    if best_pair.is_none() || gap < best_pair.unwrap().0 {
                        best_pair = Some((gap, i, j));
                    }
                }
            }
        }
        if let Some((_, i, j)) = best_pair {
            let merged = merge_two_obbs(&items[i], &items[j], items[i].id.clone());
            items[i] = merged;
            items.remove(j);
            changed = true;
        }
    }
    items
}

/// Remove redundant contained boxes and trim slight edge overlaps so detected boxes never overlap.
fn resolve_box_overlaps(boxes: Vec<PhotoOBB>) -> Vec<PhotoOBB> {
    let mut boxes = drop_contained_boxes(boxes);

    // 2. Trim shallow edge overlaps at the midpoint along the shallower penetration axis
    for i in 0..boxes.len() {
        for j in (i + 1)..boxes.len() {
            let ax0 = boxes[i].cx - boxes[i].w / 2.0;
            let ax1 = boxes[i].cx + boxes[i].w / 2.0;
            let ay0 = boxes[i].cy - boxes[i].h / 2.0;
            let ay1 = boxes[i].cy + boxes[i].h / 2.0;
            let bx0 = boxes[j].cx - boxes[j].w / 2.0;
            let bx1 = boxes[j].cx + boxes[j].w / 2.0;
            let by0 = boxes[j].cy - boxes[j].h / 2.0;
            let by1 = boxes[j].cy + boxes[j].h / 2.0;

            let ox = ax1.min(bx1) - ax0.max(bx0);
            let oy = ay1.min(by1) - ay0.max(by0);
            if ox > 0.0 && oy > 0.0 {
                if ox <= oy {
                    let cut = (ax0.max(bx0) + ax1.min(bx1)) * 0.5;
                    if boxes[i].cx <= boxes[j].cx {
                        let nw_i = (cut - ax0).max(16.0);
                        let nw_j = (bx1 - cut).max(16.0);
                        boxes[i].cx = ax0 + nw_i * 0.5;
                        boxes[i].w = nw_i;
                        boxes[j].cx = bx1 - nw_j * 0.5;
                        boxes[j].w = nw_j;
                    } else {
                        let nw_j = (cut - bx0).max(16.0);
                        let nw_i = (ax1 - cut).max(16.0);
                        boxes[j].cx = bx0 + nw_j * 0.5;
                        boxes[j].w = nw_j;
                        boxes[i].cx = ax1 - nw_i * 0.5;
                        boxes[i].w = nw_i;
                    }
                } else {
                    let cut = (ay0.max(by0) + ay1.min(by1)) * 0.5;
                    if boxes[i].cy <= boxes[j].cy {
                        let nh_i = (cut - ay0).max(16.0);
                        let nh_j = (by1 - cut).max(16.0);
                        boxes[i].cy = ay0 + nh_i * 0.5;
                        boxes[i].h = nh_i;
                        boxes[j].cy = by1 - nh_j * 0.5;
                        boxes[j].h = nh_j;
                    } else {
                        let nh_j = (cut - by0).max(16.0);
                        let nh_i = (ay1 - cut).max(16.0);
                        boxes[j].cy = by0 + nh_j * 0.5;
                        boxes[j].h = nh_j;
                        boxes[i].cy = ay1 - nh_i * 0.5;
                        boxes[i].h = nh_i;
                    }
                }
            }
        }
    }

    boxes
}

pub fn merge_two_obbs(a: &PhotoOBB, b: &PhotoOBB, merged_id: String) -> PhotoOBB {
    let ca = obb_to_corners(a);
    let cb = obb_to_corners(b);
    let mut pts = Vec::with_capacity(8);
    pts.extend_from_slice(&ca);
    pts.extend_from_slice(&cb);
    let (cx, cy, w, h, theta) = min_area_rect_from_points(&pts);
    let rot90 = if a.w * a.h >= b.w * b.h {
        a.rot90
    } else {
        b.rot90
    };
    let mut warnings = a.warnings.clone();
    for w_code in &b.warnings {
        if !warnings.contains(w_code) {
            warnings.push(w_code.clone());
        }
    }
    PhotoOBB {
        id: merged_id,
        cx,
        cy,
        w,
        h,
        theta_deg: theta,
        rot90,
        confidence: (a.confidence + b.confidence) / 2.0,
        warnings,
    }
    .normalized()
}

fn clamp_box_to_bounds(
    box_in: PhotoOBB,
    x_min: f64,
    x_max: f64,
    y_min: f64,
    y_max: f64,
) -> (PhotoOBB, bool) {
    let corners = obb_to_corners(&box_in);
    let min_x = corners.iter().map(|c| c[0]).fold(f64::MAX, f64::min);
    let max_x = corners.iter().map(|c| c[0]).fold(f64::MIN, f64::max);
    let min_y = corners.iter().map(|c| c[1]).fold(f64::MAX, f64::min);
    let max_y = corners.iter().map(|c| c[1]).fold(f64::MIN, f64::max);

    let touched = min_x <= x_min + 2.0
        || max_x >= x_max - 2.0
        || min_y <= y_min + 2.0
        || max_y >= y_max - 2.0;

    if box_in.theta_deg.abs() < 0.03 {
        let x0 = (box_in.cx - box_in.w / 2.0).max(x_min);
        let x1 = (box_in.cx + box_in.w / 2.0).min(x_max);
        let y0 = (box_in.cy - box_in.h / 2.0).max(y_min);
        let y1 = (box_in.cy + box_in.h / 2.0).min(y_max);
        let nw = (x1 - x0).max(1.0);
        let nh = (y1 - y0).max(1.0);
        return (
            PhotoOBB {
                cx: (x0 + x1) / 2.0,
                cy: (y0 + y1) / 2.0,
                w: nw,
                h: nh,
                ..box_in
            }
            .normalized(),
            touched,
        );
    }

    let dx = if min_x < x_min {
        x_min - min_x
    } else if max_x > x_max {
        x_max - max_x
    } else {
        0.0
    };
    let dy = if min_y < y_min {
        y_min - min_y
    } else if max_y > y_max {
        y_max - max_y
    } else {
        0.0
    };

    let clamped_cx = (box_in.cx + dx).clamp(x_min + 1.0, x_max - 1.0);
    let clamped_cy = (box_in.cy + dy).clamp(y_min + 1.0, y_max - 1.0);
    let clamped_w = box_in.w.min((x_max - x_min).max(1.0));
    let clamped_h = box_in.h.min((y_max - y_min).max(1.0));

    (
        PhotoOBB {
            cx: clamped_cx,
            cy: clamped_cy,
            w: clamped_w,
            h: clamped_h,
            ..box_in
        }
        .normalized(),
        touched,
    )
}

pub fn detect_scan_obbs(
    img_rgb: &RgbImageBuf,
    sam: Option<&mut SamSessions>,
    max_work_dim: u32,
    pad_px: u32,
) -> (Vec<PhotoOBB>, [u8; 3], [u32; 4], Vec<String>) {
    let orig_w = img_rgb.width;
    let orig_h = img_rgb.height;
    let scale = (1.0f64).min((max_work_dim as f64) / (orig_h.max(orig_w) as f64));
    let work_w = ((orig_w as f64 * scale).round() as u32).max(1);
    let work_h = ((orig_h as f64 * scale).round() as u32).max(1);
    let work_rgb = if scale < 1.0 {
        resize_rgb_area(img_rgb, work_w, work_h)
    } else {
        img_rgb.clone()
    };

    let (bg_lab_centers, platen_rgb) = estimate_scan_background_lab(&work_rgb);
    let (cleaned_rgb, work_bezel) = mask_scanner_lid_borders(&work_rgb, platen_rgb);
    let full_bezel = [
        ((work_bezel[0] as f64) / scale).round() as u32,
        ((work_bezel[1] as f64) / scale).round() as u32,
        ((work_bezel[2] as f64) / scale).round() as u32,
        ((work_bezel[3] as f64) / scale).round() as u32,
    ];

    let padded_rgb = pad_scan_background(&cleaned_rgb, platen_rgb, pad_px);
    let (proposals, padded_lab) =
        propose_foreground_rects(&padded_rgb, &bg_lab_centers, 0.012, 0.90);

    let mut scan_warnings = Vec::new();
    if proposals.is_empty() {
        scan_warnings.push(WARN_ZERO_BOXES.to_string());
        return (Vec::new(), platen_rgb, full_bezel, scan_warnings);
    }

    let pad_w = padded_rgb.width;
    let pad_h = padded_rgb.height;

    let finalize_obb = |idx: usize, rect: (f64, f64, f64, f64, f64), iou: f64| -> PhotoOBB {
        let warnings = if iou < 0.70 {
            vec![WARN_LOW_EDGE_CONTRAST.to_string()]
        } else {
            Vec::new()
        };
        PhotoOBB {
            id: format!("box_{:02}", idx + 1),
            cx: rect.0,
            cy: rect.1,
            w: rect.2,
            h: rect.3,
            theta_deg: rect.4,
            rot90: 0,
            confidence: iou.clamp(0.0, 1.0),
            warnings,
        }
        .normalized()
    };

    let mut refined_padded = Vec::with_capacity(proposals.len());

    if let Some(sam_sessions) = sam {
        let embeddings_opt = encode_sam2(&padded_rgb, &mut sam_sessions.encoder);
        for (idx, prop) in proposals.iter().enumerate() {
            let (ref_rect, iou) = if let Some(ref emb) = embeddings_opt {
                refine_box_with_sam2(emb, (pad_h, pad_w), *prop, &mut sam_sessions.decoder)
            } else {
                (*prop, 1.0)
            };
            refined_padded.push(finalize_obb(idx, ref_rect, iou));
        }
    } else {
        for (idx, prop) in proposals.iter().enumerate() {
            refined_padded.push(finalize_obb(idx, *prop, 1.0));
        }
    }

    let merged_padded: Vec<PhotoOBB> = merge_split_photo_candidates(
        refined_padded,
        &padded_lab,
        &bg_lab_centers,
        pad_w as usize,
        pad_h as usize,
        work_h.min(work_w) as f64,
    )
    .into_iter()
    .map(|b| {
        let angle_fitted = crate::cv::fit_obb_angle_from_platen_edges(
            &padded_lab,
            &bg_lab_centers,
            pad_w as usize,
            pad_h as usize,
            (b.cx, b.cy, b.w, b.h, b.theta_deg),
        );
        let tightened = crate::cv::tighten_obb_to_photo_edges(
            &padded_lab,
            &bg_lab_centers,
            pad_w as usize,
            pad_h as usize,
            angle_fitted,
        );
        PhotoOBB {
            cx: tightened.0,
            cy: tightened.1,
            w: tightened.2,
            h: tightened.3,
            theta_deg: tightened.4,
            ..b
        }
        .normalized()
    })
    .collect();

    let x_min = full_bezel[3] as f64;
    let x_max = (orig_w.saturating_sub(full_bezel[1])) as f64;
    let y_min = full_bezel[0] as f64;
    let y_max = (orig_h.saturating_sub(full_bezel[2])) as f64;

    let mut full_boxes = Vec::new();
    for b in merged_padded {
        let mapped = PhotoOBB {
            id: b.id,
            cx: (b.cx - pad_px as f64) / scale,
            cy: (b.cy - pad_px as f64) / scale,
            w: b.w / scale,
            h: b.h / scale,
            theta_deg: b.theta_deg,
            rot90: b.rot90,
            confidence: b.confidence,
            warnings: b.warnings,
        }
        .normalized();

        let (mut clamped, touched) = clamp_box_to_bounds(mapped, x_min, x_max, y_min, y_max);
        let trimmed = crate::cv::trim_fullres_white_slivers(
            img_rgb,
            platen_rgb,
            (clamped.cx, clamped.cy, clamped.w, clamped.h, clamped.theta_deg),
        );
        clamped.cx = trimmed.0;
        clamped.cy = trimmed.1;
        clamped.w = trimmed.2;
        clamped.h = trimmed.3;
        clamped.theta_deg = trimmed.4;
        clamped = clamped.normalized();
        if touched && !clamped.warnings.contains(&WARN_BORDER_CONTACT.to_string()) {
            clamped.warnings.push(WARN_BORDER_CONTACT.to_string());
        }
        full_boxes.push(clamped);
    }

    for i in 0..full_boxes.len() {
        let bi = (
            full_boxes[i].cx,
            full_boxes[i].cy,
            full_boxes[i].w,
            full_boxes[i].h,
            full_boxes[i].theta_deg,
        );
        for j in (i + 1)..full_boxes.len() {
            let bj = (
                full_boxes[j].cx,
                full_boxes[j].cy,
                full_boxes[j].w,
                full_boxes[j].h,
                full_boxes[j].theta_deg,
            );
            if rect_iou_aabb(bi, bj) > 0.15 {
                if !full_boxes[i].warnings.contains(&WARN_OVERLAP.to_string()) {
                    full_boxes[i].warnings.push(WARN_OVERLAP.to_string());
                }
                if !full_boxes[j].warnings.contains(&WARN_OVERLAP.to_string()) {
                    full_boxes[j].warnings.push(WARN_OVERLAP.to_string());
                }
            }
        }
    }

    let full_boxes = resolve_box_overlaps(full_boxes);

    let mut sorted = spatial_sort_boxes(full_boxes, 0.35);
    for (idx, b) in sorted.iter_mut().enumerate() {
        b.id = format!("box_{:02}", idx + 1);
    }

    (sorted, platen_rgb, full_bezel, scan_warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires local ONNX Runtime and SAM 2.1 weights"]
    fn test_sam2_encoder_and_decoder_shapes_and_refinement() {
        let mut sam = load_sam_sessions(None).expect("load SAM sessions");

        let mut img = RgbImageBuf::new(400, 300, [248, 248, 248]);
        for y in 40..140 {
            for x in 40..160 {
                img.set_rgb(x, y, [40, 90, 180]);
            }
        }

        let emb = encode_sam2(&img, &mut sam.encoder).expect("SAM 2.1 encoder failed");
        assert_eq!(emb.e0.0, [1, 32, 256, 256]);
        assert_eq!(emb.e1.0, [1, 64, 128, 128]);
        assert_eq!(emb.e2.0, [1, 256, 64, 64]);

        let (refined, iou) = refine_box_with_sam2(
            &emb,
            (img.height, img.width),
            (100.0, 90.0, 120.0, 100.0, 0.0),
            &mut sam.decoder,
        );
        assert!(iou > 0.70 && iou < 1.0, "unexpected SAM 2.1 IoU={iou}");
        assert!((refined.0 - 100.0).abs() < 6.0 && (refined.1 - 90.0).abs() < 6.0);
        assert!((refined.2 - 120.0).abs() < 10.0 && (refined.3 - 100.0).abs() < 10.0);
    }
}
