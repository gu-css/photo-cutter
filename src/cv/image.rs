use crate::domain::{build_subregion_affine_matrix, PhotoOBB};
use rayon::prelude::*;
use std::sync::OnceLock;

fn srgb_to_lin_lut() -> &'static [f32; 256] {
    static LUT: OnceLock<[f32; 256]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = [0.0f32; 256];
        for i in 0..256 {
            let v = (i as f32) / 255.0;
            table[i] = if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            };
        }
        table
    })
}

const LANCZOS_LUT_STEPS: usize = 1024;

fn lanczos3_lut() -> &'static [f64; LANCZOS_LUT_STEPS + 1] {
    static LUT: OnceLock<[f64; LANCZOS_LUT_STEPS + 1]> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = [0.0f64; LANCZOS_LUT_STEPS + 1];
        table[0] = 1.0;
        for i in 1..=LANCZOS_LUT_STEPS {
            let x = (i as f64) * 3.0 / (LANCZOS_LUT_STEPS as f64);
            let px = std::f64::consts::PI * x;
            let px3 = px / 3.0;
            table[i] = (px.sin() / px) * (px3.sin() / px3);
        }
        table
    })
}

#[inline]
fn lanczos3_weight(x: f64) -> f64 {
    let ax = x.abs();
    if ax >= 3.0 {
        return 0.0;
    }
    let lut = lanczos3_lut();
    let pos = ax * (LANCZOS_LUT_STEPS as f64 / 3.0);
    let idx = (pos as usize).min(LANCZOS_LUT_STEPS - 1);
    let frac = pos - (idx as f64);
    lut[idx] + (lut[idx + 1] - lut[idx]) * frac
}

#[derive(Debug, Clone)]
pub struct RgbImageBuf {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl RgbImageBuf {
    pub fn new(width: u32, height: u32, fill: [u8; 3]) -> Self {
        let len = (width as usize) * (height as usize);
        let mut data = Vec::with_capacity(len * 3);
        for _ in 0..len {
            data.extend_from_slice(&fill);
        }
        Self { width, height, data }
    }

    #[inline]
    pub fn get_rgb(&self, x: u32, y: u32) -> [u8; 3] {
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 3;
        [self.data[idx], self.data[idx + 1], self.data[idx + 2]]
    }

    #[inline]
    pub fn set_rgb(&mut self, x: u32, y: u32, rgb: [u8; 3]) {
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 3;
        self.data[idx] = rgb[0];
        self.data[idx + 1] = rgb[1];
        self.data[idx + 2] = rgb[2];
    }
}

#[inline]
pub fn rgb_to_lab_cv8(r: u8, g: u8, b: u8) -> [u8; 3] {
    let lut = srgb_to_lin_lut();
    let rl = lut[r as usize];
    let gl = lut[g as usize];
    let bl = lut[b as usize];

    let x = (0.412453 * rl + 0.357580 * gl + 0.180423 * bl) / 0.950456;
    let y = 0.212671 * rl + 0.715160 * gl + 0.072169 * bl;
    let z = (0.019334 * rl + 0.119193 * gl + 0.950227 * bl) / 1.088754;

    let f = |t: f32| -> f32 {
        if t > 0.008856 {
            t.cbrt()
        } else {
            7.787 * t + 16.0 / 116.0
        }
    };
    let fx = f(x);
    let fy = f(y);
    let fz = f(z);

    let l = if y > 0.008856 {
        116.0 * fy - 16.0
    } else {
        903.3 * y
    };
    let a = 500.0 * (fx - fy);
    let b_val = 200.0 * (fy - fz);

    let l_cv = (l * 255.0 / 100.0).round().clamp(0.0, 255.0) as u8;
    let a_cv = (a + 128.0).round().clamp(0.0, 255.0) as u8;
    let b_cv = (b_val + 128.0).round().clamp(0.0, 255.0) as u8;
    [l_cv, a_cv, b_cv]
}

pub fn image_rgb_to_lab_cv8(img: &RgbImageBuf) -> Vec<[u8; 3]> {
    let n = (img.width as usize) * (img.height as usize);
    let mut out = vec![[0u8; 3]; n];
    out.par_iter_mut().enumerate().for_each(|(i, dst)| {
        let base = i * 3;
        *dst = rgb_to_lab_cv8(img.data[base], img.data[base + 1], img.data[base + 2]);
    });
    out
}

pub fn resize_rgb_area(img: &RgbImageBuf, dst_w: u32, dst_h: u32) -> RgbImageBuf {
    if img.width == dst_w && img.height == dst_h {
        return img.clone();
    }
    let sx = (img.width as f64) / (dst_w as f64);
    let sy = (img.height as f64) / (dst_h as f64);
    let mut out = vec![0u8; (dst_w as usize) * (dst_h as usize) * 3];

    out.par_chunks_mut((dst_w as usize) * 3)
        .enumerate()
        .for_each(|(dy, row_buf)| {
            let y0 = (dy as f64) * sy;
            let y1 = ((dy + 1) as f64) * sy;
            let iy0 = (y0.floor() as u32).min(img.height - 1);
            let iy1 = (y1.ceil() as u32).min(img.height).max(iy0 + 1);

            for dx in 0..dst_w {
                let x0 = (dx as f64) * sx;
                let x1 = ((dx + 1) as f64) * sx;
                let ix0 = (x0.floor() as u32).min(img.width - 1);
                let ix1 = (x1.ceil() as u32).min(img.width).max(ix0 + 1);

                let mut sum_r = 0u32;
                let mut sum_g = 0u32;
                let mut sum_b = 0u32;
                let mut cnt = 0u32;
                for yy in iy0..iy1 {
                    let row_off = (yy as usize) * (img.width as usize) * 3;
                    for xx in ix0..ix1 {
                        let off = row_off + (xx as usize) * 3;
                        sum_r += img.data[off] as u32;
                        sum_g += img.data[off + 1] as u32;
                        sum_b += img.data[off + 2] as u32;
                        cnt += 1;
                    }
                }
                let out_off = (dx as usize) * 3;
                if cnt > 0 {
                    row_buf[out_off] = ((sum_r + cnt / 2) / cnt) as u8;
                    row_buf[out_off + 1] = ((sum_g + cnt / 2) / cnt) as u8;
                    row_buf[out_off + 2] = ((sum_b + cnt / 2) / cnt) as u8;
                }
            }
        });

    RgbImageBuf {
        width: dst_w,
        height: dst_h,
        data: out,
    }
}

pub fn warp_affine_rgb(
    src: &RgbImageBuf,
    forward_matrix: &[f64; 6],
    out_w: u32,
    out_h: u32,
    high_quality: bool,
    border_replicate: bool,
    border_val: [u8; 3],
) -> RgbImageBuf {
    let [a, b, tx, c, d, ty] = *forward_matrix;
    let det = a * d - b * c;
    if det.abs() < 1e-12 {
        return RgbImageBuf::new(out_w, out_h, border_val);
    }
    let inv_det = 1.0 / det;
    let ia = d * inv_det;
    let ib = -b * inv_det;
    let ic = -c * inv_det;
    let id = a * inv_det;
    let itx = -(ia * tx + ib * ty);
    let ity = -(ic * tx + id * ty);

    let sw = src.width as i32;
    let sh = src.height as i32;
    let mut out = vec![0u8; (out_w as usize) * (out_h as usize) * 3];

    let sample_px = |ix: i32, iy: i32| -> [f64; 3] {
        if ix >= 0 && ix < sw && iy >= 0 && iy < sh {
            let p = src.get_rgb(ix as u32, iy as u32);
            [p[0] as f64, p[1] as f64, p[2] as f64]
        } else if border_replicate {
            let cx = ix.clamp(0, sw - 1) as u32;
            let cy = iy.clamp(0, sh - 1) as u32;
            let p = src.get_rgb(cx, cy);
            [p[0] as f64, p[1] as f64, p[2] as f64]
        } else {
            [border_val[0] as f64, border_val[1] as f64, border_val[2] as f64]
        }
    };

    out.par_chunks_mut((out_w as usize) * 3)
        .enumerate()
        .for_each(|(dy, row_buf)| {
            let y_f = dy as f64;
            for dx in 0..out_w {
                let x_f = dx as f64;
                let sx = ia * x_f + ib * y_f + itx;
                let sy = ic * x_f + id * y_f + ity;

                let out_off = (dx as usize) * 3;
                if !high_quality {
                    let x0 = sx.floor() as i32;
                    let y0 = sy.floor() as i32;
                    let fx = sx - (x0 as f64);
                    let fy = sy - (y0 as f64);

                    let p00 = sample_px(x0, y0);
                    let p10 = sample_px(x0 + 1, y0);
                    let p01 = sample_px(x0, y0 + 1);
                    let p11 = sample_px(x0 + 1, y0 + 1);

                    for ch in 0..3 {
                        let v0 = p00[ch] * (1.0 - fx) + p10[ch] * fx;
                        let v1 = p01[ch] * (1.0 - fx) + p11[ch] * fx;
                        let v = v0 * (1.0 - fy) + v1 * fy;
                        row_buf[out_off + ch] = v.round().clamp(0.0, 255.0) as u8;
                    }
                } else {
                    // Lanczos3 (6x6 kernel) preserves fine film grain & print sharpness on deskew
                    let x0 = sx.floor() as i32;
                    let y0 = sy.floor() as i32;
                    let fx = sx - (x0 as f64);
                    let fy = sy - (y0 as f64);

                    let mut wx = [0.0f64; 6];
                    let mut wy = [0.0f64; 6];
                    let mut sum_wx = 0.0;
                    let mut sum_wy = 0.0;
                    for k in 0..6 {
                        let d = (k as i32 - 2) as f64;
                        wx[k] = lanczos3_weight(fx - d);
                        wy[k] = lanczos3_weight(fy - d);
                        sum_wx += wx[k];
                        sum_wy += wy[k];
                    }
                    let inv_norm = 1.0 / (sum_wx * sum_wy).max(1e-12);

                    let mut acc = [0.0f64; 3];
                    for j in 0..6 {
                        let py = y0 - 2 + (j as i32);
                        let wj = wy[j];
                        for i in 0..6 {
                            let px = x0 - 2 + (i as i32);
                            let w_ij = wx[i] * wj;
                            let p = sample_px(px, py);
                            acc[0] += p[0] * w_ij;
                            acc[1] += p[1] * w_ij;
                            acc[2] += p[2] * w_ij;
                        }
                    }
                    row_buf[out_off] = (acc[0] * inv_norm).round().clamp(0.0, 255.0) as u8;
                    row_buf[out_off + 1] = (acc[1] * inv_norm).round().clamp(0.0, 255.0) as u8;
                    row_buf[out_off + 2] = (acc[2] * inv_norm).round().clamp(0.0, 255.0) as u8;
                }
            }
        });

    RgbImageBuf {
        width: out_w,
        height: out_h,
        data: out,
    }
}

/// Extract aspect-preserving 384x384 patch (letterboxed on neutral gray) so portrait/panoramic
/// photos keep heads, feet, and horizons intact for orientation_model_v2.onnx.
pub fn extract_orientation_patch(
    img: &RgbImageBuf,
    obb: &PhotoOBB,
    scale_x: f64,
    scale_y: f64,
) -> RgbImageBuf {
    let target = 384u32;
    let src_w = (obb.w * scale_x).max(1.0);
    let src_h = (obb.h * scale_y).max(1.0);
    let fit = (target as f64) / src_w.max(src_h);
    let fit_w = (src_w * fit).round().clamp(1.0, target as f64) as u32;
    let fit_h = (src_h * fit).round().clamp(1.0, target as f64) as u32;

    let (matrix, out_w, out_h) = build_subregion_affine_matrix(
        obb,
        Some(fit_w),
        Some(fit_h),
        scale_x,
        scale_y,
    );
    let warped = warp_affine_rgb(img, &matrix, out_w, out_h, false, true, [128, 128, 128]);
    if fit_w == target && fit_h == target {
        return warped;
    }
    let mut canvas = RgbImageBuf::new(target, target, [128, 128, 128]);
    let ox = (target - fit_w) / 2;
    let oy = (target - fit_h) / 2;
    for y in 0..fit_h {
        let src_start = (y as usize * fit_w as usize) * 3;
        let dst_start = ((oy + y) as usize * target as usize + ox as usize) * 3;
        let row_bytes = fit_w as usize * 3;
        canvas.data[dst_start..dst_start + row_bytes]
            .copy_from_slice(&warped.data[src_start..src_start + row_bytes]);
    }
    canvas
}
