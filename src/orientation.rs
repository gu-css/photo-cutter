use crate::cv::{extract_orientation_patch, resize_rgb_area, RgbImageBuf};
use crate::detector::get_ort_env;
use crate::domain::{resolve_model_paths, PhotoOBB, WARN_LOW_ORIENTATION_CONFIDENCE};
use ort::session::Session;
use ort::value::Tensor;
use std::path::Path;

const IMAGENET_MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const IMAGENET_STD: [f32; 3] = [0.229, 0.224, 0.225];
const CW_CLASS_TO_ANGLE: [i32; 4] = [0, 90, 180, 270];

pub fn load_orientation_session(model_dir: Option<&Path>) -> Result<Session, String> {
    let env = get_ort_env()?;
    let paths = resolve_model_paths(model_dir)?;
    let orient_path = paths
        .get("orientation")
        .ok_or("orientation_model_v2.onnx ausente")?;

    let threads = std::thread::available_parallelism()
        .map(|n| n.get().saturating_sub(1).max(1))
        .unwrap_or(2);

    Session::builder(env)
        .map_err(|e| e.to_string())?
        .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3)
        .map_err(|e| e.to_string())?
        .with_intra_threads(threads)
        .map_err(|e| e.to_string())?
        .commit_from_file(orient_path)
        .map_err(|e| format!("Erro carregando orientation_model_v2.onnx: {e}"))
}

pub fn estimate_rot90(patch_rgb: &RgbImageBuf, session: &mut Session) -> (i32, f64) {
    let patch = if patch_rgb.width != 384 || patch_rgb.height != 384 {
        resize_rgb_area(patch_rgb, 384, 384)
    } else {
        patch_rgb.clone()
    };

    let mut nchw = vec![0.0_f32; 3 * 384 * 384];
    for y in 0..384usize {
        for x in 0..384usize {
            let off = (y * 384 + x) * 3;
            for c in 0..3usize {
                let v = (patch.data[off + c] as f32) / 255.0;
                nchw[c * 384 * 384 + y * 384 + x] = (v - IMAGENET_MEAN[c]) / IMAGENET_STD[c];
            }
        }
    }

    let Ok(input_t) = Tensor::from_array(([1usize, 3, 384, 384], nchw)) else {
        return (0, 1.0);
    };

    let input_name = session
        .inputs()
        .first()
        .map(|i| i.name().to_string())
        .unwrap_or_else(|| "input".to_string());

    let Ok(outputs) = session.run(ort::inputs![input_name.as_str() => input_t]) else {
        return (0, 1.0);
    };

    let Some((_, val)) = outputs.iter().next() else {
        return (0, 1.0);
    };
    let Ok((_, logits_slice)) = val.try_extract_tensor::<f32>() else {
        return (0, 1.0);
    };

    if logits_slice.len() < 4 {
        return (0, 1.0);
    }

    let logits: [f64; 4] = [
        logits_slice[0] as f64,
        logits_slice[1] as f64,
        logits_slice[2] as f64,
        logits_slice[3] as f64,
    ];
    let max_l = logits.iter().copied().fold(f64::MIN, f64::max);
    let exps: [f64; 4] = [
        (logits[0] - max_l).exp(),
        (logits[1] - max_l).exp(),
        (logits[2] - max_l).exp(),
        (logits[3] - max_l).exp(),
    ];
    let sum_exp: f64 = exps.iter().sum();
    let probs: [f64; 4] = [
        exps[0] / sum_exp,
        exps[1] / sum_exp,
        exps[2] / sum_exp,
        exps[3] / sum_exp,
    ];

    let mut best_cls = 0usize;
    for i in 1..4 {
        if probs[i] > probs[best_cls] {
            best_cls = i;
        }
    }

    (CW_CLASS_TO_ANGLE[best_cls], probs[best_cls])
}

pub fn orient_scan_boxes(
    img_rgb: &RgbImageBuf,
    boxes: Vec<PhotoOBB>,
    session: Option<&mut Session>,
    scale_x: f64,
    scale_y: f64,
) -> Vec<PhotoOBB> {
    let Some(sess) = session else {
        return boxes;
    };
    let mut oriented = Vec::with_capacity(boxes.len());
    for mut b in boxes {
        let patch = extract_orientation_patch(img_rgb, &b, scale_x, scale_y);
        let (rot90, prob) = estimate_rot90(&patch, sess);
        if prob < 0.70
            && !b
                .warnings
                .contains(&WARN_LOW_ORIENTATION_CONFIDENCE.to_string())
        {
            b.warnings
                .push(WARN_LOW_ORIENTATION_CONFIDENCE.to_string());
        }
        b.rot90 = rot90;
        b.confidence = (prob * 10000.0).round() / 10000.0;
        oriented.push(b);
    }
    oriented
}
