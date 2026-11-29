use super::image::{image_rgb_to_lab_cv8, rgb_to_lab_cv8, RgbImageBuf};
use crate::domain::normalize_min_area_rect;
use rayon::prelude::*;
use std::collections::VecDeque;

fn median_u8(vals: &mut [u8]) -> u8 {
    if vals.is_empty() {
        return 255;
    }
    vals.sort_unstable();
    let mid = vals.len() / 2;
    if vals.len() % 2 == 1 {
        vals[mid]
    } else {
        ((vals[mid - 1] as u16 + vals[mid] as u16) / 2) as u8
    }
}

pub fn estimate_scan_background_lab(img: &RgbImageBuf) -> (Vec<[f32; 3]>, [u8; 3]) {
    let h = img.height;
    let w = img.width;
    let margin_y = ((h as f64 * 0.03).round() as u32).max(4).min(h);
    let margin_x = ((w as f64 * 0.03).round() as u32).max(4).min(w);

    let mut border_rgb = Vec::new();
    for y in 0..margin_y {
        for x in 0..w {
            border_rgb.push(img.get_rgb(x, y));
        }
    }
    for y in (h - margin_y)..h {
        for x in 0..w {
            border_rgb.push(img.get_rgb(x, y));
        }
    }
    for y in 0..h {
        for x in 0..margin_x {
            border_rgb.push(img.get_rgb(x, y));
        }
    }
    for y in 0..h {
        for x in (w - margin_x)..w {
            border_rgb.push(img.get_rgb(x, y));
        }
    }

    if border_rgb.len() > 6000 {
        let n = border_rgb.len();
        let mut sub = Vec::with_capacity(6000);
        for i in 0..6000 {
            let idx = i * (n - 1) / 5999;
            sub.push(border_rgb[idx]);
        }
        border_rgb = sub;
    }

    let border_lab: Vec<[u8; 3]> = border_rgb
        .iter()
        .map(|&[r, g, b]| rgb_to_lab_cv8(r, g, b))
        .collect();

    let is_neutral = |lab: &[u8; 3]| -> bool {
        let da = lab[1] as f32 - 128.0;
        let db = lab[2] as f32 - 128.0;
        da.hypot(db) <= 16.0
    };
    let neutral_count = border_lab.iter().filter(|lab| is_neutral(lab)).count();
    let dark_neutral_indices: Vec<usize> = border_lab
        .iter()
        .enumerate()
        .filter_map(|(i, lab)| {
            if lab[0] <= 60 && is_neutral(lab) {
                Some(i)
            } else {
                None
            }
        })
        .collect();
    let light_neutral_count = border_lab
        .iter()
        .filter(|lab| lab[0] >= 115 && is_neutral(lab))
        .count();

    // Detect dark/black scanner platens (e.g. black cardboard or open lid) without misclassifying
    // white-lid scans that merely have a thin dark outer bezel.
    let is_dark_platen = dark_neutral_indices.len() >= 16.max((border_lab.len() * 40) / 100)
        && neutral_count > 0
        && dark_neutral_indices.len() * 100 > neutral_count * 55
        && light_neutral_count * 100 < neutral_count * 25;

    let light_indices: Vec<usize> = border_lab
        .iter()
        .enumerate()
        .filter_map(|(i, lab)| if lab[0] >= 115 { Some(i) } else { None })
        .collect();

    let (samples_rgb, samples_lab): (Vec<[u8; 3]>, Vec<[f32; 3]>) = if is_dark_platen {
        dark_neutral_indices
            .into_iter()
            .map(|i| {
                let l = border_lab[i];
                (border_rgb[i], [l[0] as f32, l[1] as f32, l[2] as f32])
            })
            .unzip()
    } else if light_indices.len() >= 16.max((border_lab.len() * 15) / 100) {
        light_indices
            .into_iter()
            .map(|i| {
                let l = border_lab[i];
                (border_rgb[i], [l[0] as f32, l[1] as f32, l[2] as f32])
            })
            .unzip()
    } else {
        border_rgb
            .into_iter()
            .zip(border_lab)
            .map(|(rgb, l)| (rgb, [l[0] as f32, l[1] as f32, l[2] as f32]))
            .unzip()
    };

    if samples_lab.len() < 12 {
        let mut rs: Vec<u8> = samples_rgb.iter().map(|c| c[0]).collect();
        let mut gs: Vec<u8> = samples_rgb.iter().map(|c| c[1]).collect();
        let mut bs: Vec<u8> = samples_rgb.iter().map(|c| c[2]).collect();
        let med_rgb = [median_u8(&mut rs), median_u8(&mut gs), median_u8(&mut bs)];
        let med_lab = rgb_to_lab_cv8(med_rgb[0], med_rgb[1], med_rgb[2]);
        return (
            vec![[med_lab[0] as f32, med_lab[1] as f32, med_lab[2] as f32]],
            med_rgb,
        );
    }

    let k = 3.min(samples_lab.len());
    let mut centers = Vec::with_capacity(k);
    for c_idx in 0..k {
        let pos = c_idx * (samples_lab.len() - 1) / (k.max(2) - 1);
        centers.push(samples_lab[pos]);
    }
    let mut labels = vec![0usize; samples_lab.len()];

    for _iter in 0..20 {
        let mut changed = false;
        for (i, s) in samples_lab.iter().enumerate() {
            let mut best_k = 0;
            let mut best_d = f32::MAX;
            for (ck, c) in centers.iter().enumerate() {
                let d = (s[0] - c[0]).powi(2) + (s[1] - c[1]).powi(2) + (s[2] - c[2]).powi(2);
                if d < best_d {
                    best_d = d;
                    best_k = ck;
                }
            }
            if labels[i] != best_k {
                labels[i] = best_k;
                changed = true;
            }
        }
        let mut sums = vec![[0.0f32; 3]; k];
        let mut counts = vec![0usize; k];
        for (s, &lbl) in samples_lab.iter().zip(labels.iter()) {
            sums[lbl][0] += s[0];
            sums[lbl][1] += s[1];
            sums[lbl][2] += s[2];
            counts[lbl] += 1;
        }
        for ck in 0..k {
            if counts[ck] > 0 {
                let n = counts[ck] as f32;
                centers[ck] = [sums[ck][0] / n, sums[ck][1] / n, sums[ck][2] / n];
            }
        }
        if !changed {
            break;
        }
    }

    let mut counts = vec![0usize; k];
    for &lbl in &labels {
        counts[lbl] += 1;
    }

    let min_primary = ((samples_lab.len() as f32) * 0.12) as usize;
    // On dark platens pick the dominant dark neutral cluster; on light lids pick the brightest substantial cluster.
    let primary_idx = if is_dark_platen {
        (0..k).max_by_key(|&i| counts[i]).unwrap_or(0)
    } else {
        (0..k)
            .filter(|&i| counts[i] >= min_primary)
            .max_by(|&a, &b| {
                centers[a][0]
                    .partial_cmp(&centers[b][0])
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or_else(|| (0..k).max_by_key(|&i| counts[i]).unwrap_or(0))
    };

    let mut rs = Vec::new();
    let mut gs = Vec::new();
    let mut bs = Vec::new();
    for (rgb, &lbl) in samples_rgb.iter().zip(labels.iter()) {
        if lbl == primary_idx {
            rs.push(rgb[0]);
            gs.push(rgb[1]);
            bs.push(rgb[2]);
        }
    }
    let platen_rgb = [median_u8(&mut rs), median_u8(&mut gs), median_u8(&mut bs)];
    let platen_lab = rgb_to_lab_cv8(platen_rgb[0], platen_rgb[1], platen_rgb[2]);
    let platen_center = [platen_lab[0] as f32, platen_lab[1] as f32, platen_lab[2] as f32];

    let min_count = ((samples_lab.len() as f32) * 0.05) as usize;
    let mut kept_centers: Vec<[f32; 3]> = vec![platen_center];
    for i in 0..k {
        if counts[i] < min_count {
            continue;
        }
        let c = centers[i];
        let dl = (c[0] - platen_center[0]).abs();
        let d_chroma = (c[1] - platen_center[1]).hypot(c[2] - platen_center[2]);
        let de = ((c[0] - platen_center[0]).powi(2)
            + (c[1] - platen_center[1]).powi(2)
            + (c[2] - platen_center[2]).powi(2))
        .sqrt();
        // Only keep secondary clusters that are genuinely the same neutral platen (not cream/yellow photo borders)
        if de >= 2.0 && de <= 10.0 && dl <= 10.0 && d_chroma <= 4.0 {
            kept_centers.push(c);
        }
    }
    (kept_centers, platen_rgb)
}

pub fn mask_scanner_lid_borders(img: &RgbImageBuf, platen_rgb: [u8; 3]) -> (RgbImageBuf, [u32; 4]) {
    let platen_lab = rgb_to_lab_cv8(platen_rgb[0], platen_rgb[1], platen_rgb[2]);
    let dark_platen = (platen_lab[0] as f32) < 115.0;
    if dark_platen {
        return (img.clone(), [0, 0, 0, 0]);
    }

    let h = img.height;
    let w = img.width;

    let max_top = ((h as f64 * 0.02).round() as u32).max(2).min(h / 4);
    let max_side = ((w as f64 * 0.02).round() as u32).max(2).min(w / 4);

    let is_dark_line = |horiz: bool, line_idx: u32| -> bool {
        let len = if horiz { w } else { h };
        let dark_cnt = (0..len)
            .filter(|&i| {
                let (x, y) = if horiz { (i, line_idx) } else { (line_idx, i) };
                let rgb = img.get_rgb(x, y);
                rgb_to_lab_cv8(rgb[0], rgb[1], rgb[2])[0] < 115
            })
            .count();
        (dark_cnt as f64) / (len as f64) >= 0.80
    };

    let detect_bezel = |horiz: bool, from_end: bool| -> u32 {
        let (max_d, full_len) = if horiz { (max_top, h) } else { (max_side, w) };
        let line_at = |offset: u32| if from_end { full_len - 1 - offset } else { offset };
        let mut depth = 0u32;
        for offset in 0..max_d {
            if is_dark_line(horiz, line_at(offset)) {
                depth = offset + 1;
            } else {
                break;
            }
        }
        // If darkness continues past max_d, it's dark photo content touching the edge, not a thin lid bezel.
        if depth == max_d && max_d < full_len && is_dark_line(horiz, line_at(max_d)) {
            depth = 0;
        }
        depth
    };

    let top = detect_bezel(true, false);
    let bottom = detect_bezel(true, true);
    let left = detect_bezel(false, false);
    let right = detect_bezel(false, true);

    let mut cleaned = img.clone();
    for y in 0..top {
        for x in 0..w {
            cleaned.set_rgb(x, y, platen_rgb);
        }
    }
    for y in (h - bottom)..h {
        for x in 0..w {
            cleaned.set_rgb(x, y, platen_rgb);
        }
    }
    for y in 0..h {
        for x in 0..left {
            cleaned.set_rgb(x, y, platen_rgb);
        }
        for x in (w - right)..w {
            cleaned.set_rgb(x, y, platen_rgb);
        }
    }

    // Per-column/per-row thin glass-shadow & partial bezel eraser over empty platen:
    // if an outer edge strip (<=1.2% depth) transitions into >=3 consecutive pure-platen pixels,
    // it is a scanner glass bezel/shadow over empty platen (never a photo touching the edge).
    let platen_lab = rgb_to_lab_cv8(platen_rgb[0], platen_rgb[1], platen_rgb[2]);
    let pl = [platen_lab[0] as f32, platen_lab[1] as f32, platen_lab[2] as f32];
    let is_platen_px = |x: u32, y: u32| -> bool {
        let rgb = img.get_rgb(x, y);
        let p = rgb_to_lab_cv8(rgb[0], rgb[1], rgb[2]);
        let d2 = (p[0] as f32 - pl[0]).powi(2)
            + (p[1] as f32 - pl[1]).powi(2)
            + (p[2] as f32 - pl[2]).powi(2);
        d2 <= 7.5 * 7.5
    };
    let max_sh_y = ((h as f64 * 0.012).round() as u32).clamp(4, 24).min(h / 8);
    let max_sh_x = ((w as f64 * 0.012).round() as u32).clamp(4, 24).min(w / 8);

    let erase_shadow = |cleaned: &mut RgbImageBuf, horiz: bool, from_end: bool| {
        let (border, full_len, max_sh, span_len) = if horiz {
            (if from_end { bottom } else { top }, h, max_sh_y, w)
        } else {
            (if from_end { right } else { left }, w, max_sh_x, h)
        };
        if border >= full_len {
            return;
        }
        let start = if from_end { full_len - 1 - border } else { border };
        let steps = if from_end {
            start - start.saturating_sub(max_sh + 3) + 1
        } else {
            start.saturating_add(max_sh + 3).min(full_len) - start
        };
        let coord = |cross: u32, d: u32| -> (u32, u32) {
            let main = if from_end { start - d } else { start + d };
            if horiz { (cross, main) } else { (main, cross) }
        };
        for cross in 0..span_len {
            let (sx, sy) = coord(cross, 0);
            if is_platen_px(sx, sy) {
                continue;
            }
            let mut run = 0u32;
            for d in 0..steps {
                let (px, py) = coord(cross, d);
                if is_platen_px(px, py) {
                    run += 1;
                    if run >= 3 {
                        for cd in 0..(d + 1 - run) {
                            let (cx, cy) = coord(cross, cd);
                            cleaned.set_rgb(cx, cy, platen_rgb);
                        }
                        break;
                    }
                } else {
                    run = 0;
                }
            }
        }
    };

    erase_shadow(&mut cleaned, true, false);
    erase_shadow(&mut cleaned, true, true);
    erase_shadow(&mut cleaned, false, false);
    erase_shadow(&mut cleaned, false, true);

    (cleaned, [top, right, bottom, left])
}

pub fn pad_scan_background(img: &RgbImageBuf, platen_rgb: [u8; 3], pad_px: u32) -> RgbImageBuf {
    if pad_px == 0 {
        return img.clone();
    }
    let nw = img.width + 2 * pad_px;
    let nh = img.height + 2 * pad_px;
    let mut padded = RgbImageBuf::new(nw, nh, platen_rgb);
    for y in 0..img.height {
        let src_off = (y as usize) * (img.width as usize) * 3;
        let dst_off = (((y + pad_px) as usize) * (nw as usize) + (pad_px as usize)) * 3;
        let row_bytes = (img.width as usize) * 3;
        padded.data[dst_off..dst_off + row_bytes]
            .copy_from_slice(&img.data[src_off..src_off + row_bytes]);
    }
    padded
}

fn dilate_rect(mask: &[u8], w: usize, h: usize, k: usize) -> Vec<u8> {
    let radius = k / 2;
    let mut tmp = vec![0u8; w * h];
    tmp.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let src_row = &mask[y * w..(y + 1) * w];
        for x in 0..w {
            let x0 = x.saturating_sub(radius);
            let x1 = (x + radius + 1).min(w);
            if src_row[x0..x1].iter().any(|&v| v != 0) {
                row[x] = 255;
            }
        }
    });
    let mut out = vec![0u8; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let y0 = y.saturating_sub(radius);
        let y1 = (y + radius + 1).min(h);
        for x in 0..w {
            for yy in y0..y1 {
                if tmp[yy * w + x] != 0 {
                    row[x] = 255;
                    break;
                }
            }
        }
    });
    out
}

fn erode_rect(mask: &[u8], w: usize, h: usize, k: usize) -> Vec<u8> {
    let radius = k / 2;
    let mut tmp = vec![0u8; w * h];
    tmp.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let src_row = &mask[y * w..(y + 1) * w];
        for x in 0..w {
            let x0 = x.saturating_sub(radius);
            let x1 = (x + radius + 1).min(w);
            if src_row[x0..x1].iter().all(|&v| v != 0) {
                row[x] = 255;
            }
        }
    });
    let mut out = vec![0u8; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let y0 = y.saturating_sub(radius);
        let y1 = (y + radius + 1).min(h);
        for x in 0..w {
            let mut all_on = true;
            for yy in y0..y1 {
                if tmp[yy * w + x] == 0 {
                    all_on = false;
                    break;
                }
            }
            if all_on {
                row[x] = 255;
            }
        }
    });
    out
}

fn fill_interior_holes(mask: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut visited_bg = vec![false; w * h];
    let mut q = VecDeque::new();

    for x in 0..w {
        if mask[x] == 0 {
            visited_bg[x] = true;
            q.push_back(x);
        }
        let bot = (h - 1) * w + x;
        if mask[bot] == 0 && !visited_bg[bot] {
            visited_bg[bot] = true;
            q.push_back(bot);
        }
    }
    for y in 0..h {
        let left = y * w;
        if mask[left] == 0 && !visited_bg[left] {
            visited_bg[left] = true;
            q.push_back(left);
        }
        let right = y * w + (w - 1);
        if mask[right] == 0 && !visited_bg[right] {
            visited_bg[right] = true;
            q.push_back(right);
        }
    }

    while let Some(idx) = q.pop_front() {
        let x = idx % w;
        let y = idx / w;
        if x > 0 {
            let n = idx - 1;
            if mask[n] == 0 && !visited_bg[n] {
                visited_bg[n] = true;
                q.push_back(n);
            }
        }
        if x + 1 < w {
            let n = idx + 1;
            if mask[n] == 0 && !visited_bg[n] {
                visited_bg[n] = true;
                q.push_back(n);
            }
        }
        if y > 0 {
            let n = idx - w;
            if mask[n] == 0 && !visited_bg[n] {
                visited_bg[n] = true;
                q.push_back(n);
            }
        }
        if y + 1 < h {
            let n = idx + w;
            if mask[n] == 0 && !visited_bg[n] {
                visited_bg[n] = true;
                q.push_back(n);
            }
        }
    }

    visited_bg
        .into_iter()
        .map(|is_ext_bg| if is_ext_bg { 0 } else { 255 })
        .collect()
}

pub fn convex_hull_2d(pts: &[[f64; 2]]) -> Vec<[f64; 2]> {
    if pts.len() <= 2 {
        return pts.to_vec();
    }
    let mut sorted = pts.to_vec();
    sorted.sort_by(|a, b| {
        a[0].partial_cmp(&b[0])
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a[1].partial_cmp(&b[1]).unwrap_or(std::cmp::Ordering::Equal))
    });
    sorted.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6);
    if sorted.len() <= 2 {
        return sorted;
    }

    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| -> f64 {
        (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
    };

    let mut lower: Vec<[f64; 2]> = Vec::new();
    for &p in &sorted {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], p) <= 0.0 {
            lower.pop();
        }
        lower.push(p);
    }

    let mut upper: Vec<[f64; 2]> = Vec::new();
    for &p in sorted.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], p) <= 0.0 {
            upper.pop();
        }
        upper.push(p);
    }

    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

pub fn min_area_rect_from_points(pts: &[[f64; 2]]) -> (f64, f64, f64, f64, f64) {
    let hull = convex_hull_2d(pts);
    if hull.is_empty() {
        return (0.0, 0.0, 1.0, 1.0, 0.0);
    }
    if hull.len() == 1 {
        return (hull[0][0], hull[0][1], 1.0, 1.0, 0.0);
    }

    let mut best_area = f64::MAX;
    let mut best_corners = [[0.0; 2]; 4];

    for i in 0..hull.len() {
        let p0 = hull[i];
        let p1 = hull[(i + 1) % hull.len()];
        let dx = p1[0] - p0[0];
        let dy = p1[1] - p0[1];
        let len = dx.hypot(dy);
        if len < 1e-9 {
            continue;
        }
        let ux = dx / len;
        let uy = dy / len;
        let vx = -uy;
        let vy = ux;

        let mut min_u = f64::MAX;
        let mut max_u = f64::MIN;
        let mut min_v = f64::MAX;
        let mut max_v = f64::MIN;

        for &hp in &hull {
            let u = hp[0] * ux + hp[1] * uy;
            let v = hp[0] * vx + hp[1] * vy;
            if u < min_u {
                min_u = u;
            }
            if u > max_u {
                max_u = u;
            }
            if v < min_v {
                min_v = v;
            }
            if v > max_v {
                max_v = v;
            }
        }

        let w = (max_u - min_u).max(1.0);
        let h = (max_v - min_v).max(1.0);
        let area = w * h;
        if area < best_area {
            best_area = area;
            best_corners = [
                [min_u * ux + min_v * vx, min_u * uy + min_v * vy],
                [max_u * ux + min_v * vx, max_u * uy + min_v * vy],
                [max_u * ux + max_v * vx, max_u * uy + max_v * vy],
                [min_u * ux + max_v * vx, min_u * uy + max_v * vy],
            ];
        }
    }

    normalize_min_area_rect(&best_corners)
}

pub struct ComponentBlob {
    pub boundary_pts: Vec<[f64; 2]>,
    pub bbox: (usize, usize, usize, usize), // (x, y, w, h)
    pub pixels: Vec<usize>,
}

pub fn extract_connected_components(mask: &[u8], w: usize, h: usize, min_pixels: usize) -> Vec<ComponentBlob> {
    let mut visited = vec![false; w * h];
    let mut blobs = Vec::new();
    let mut q = VecDeque::new();

    for start in 0..(w * h) {
        if mask[start] == 0 || visited[start] {
            continue;
        }
        visited[start] = true;
        q.push_back(start);

        let mut pixels = Vec::new();
        let mut boundary_pts = Vec::new();
        let mut min_x = w;
        let mut max_x = 0;
        let mut min_y = h;
        let mut max_y = 0;

        while let Some(idx) = q.pop_front() {
            pixels.push(idx);
            let x = idx % w;
            let y = idx / w;
            if x < min_x {
                min_x = x;
            }
            if x > max_x {
                max_x = x;
            }
            if y < min_y {
                min_y = y;
            }
            if y > max_y {
                max_y = y;
            }

            let is_border = x == 0
                || x + 1 == w
                || y == 0
                || y + 1 == h
                || mask[idx - 1] == 0
                || mask[idx + 1] == 0
                || mask[idx - w] == 0
                || mask[idx + w] == 0;
            if is_border {
                boundary_pts.push([x as f64, y as f64]);
            }

            let y0 = y.saturating_sub(1);
            let y1 = (y + 1).min(h - 1);
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(w - 1);
            for ny in y0..=y1 {
                for nx in x0..=x1 {
                    let n_idx = ny * w + nx;
                    if mask[n_idx] != 0 && !visited[n_idx] {
                        visited[n_idx] = true;
                        q.push_back(n_idx);
                    }
                }
            }
        }

        if pixels.len() >= min_pixels {
            blobs.push(ComponentBlob {
                boundary_pts,
                bbox: (min_x, min_y, max_x - min_x + 1, max_y - min_y + 1),
                pixels,
            });
        }
    }

    blobs
}

fn widest_contiguous_run(indices: &[usize], min_len: usize) -> Option<(usize, usize)> {
    if indices.len() < min_len {
        return None;
    }
    let mut best_start = indices[0];
    let mut best_end = indices[0];
    let mut best_count = 1usize;

    let mut cur_start = indices[0];
    let mut cur_end = indices[0];
    let mut cur_count = 1usize;

    for &idx in indices.iter().skip(1) {
        if idx <= cur_end + 2 {
            cur_end = idx;
            cur_count += 1;
        } else {
            if cur_count > best_count {
                best_count = cur_count;
                best_start = cur_start;
                best_end = cur_end;
            }
            cur_start = idx;
            cur_end = idx;
            cur_count = 1;
        }
    }
    if cur_count > best_count {
        best_count = cur_count;
        best_start = cur_start;
        best_end = cur_end;
    }

    if best_count >= min_len {
        Some((best_start, best_end))
    } else {
        None
    }
}

fn split_mask_on_gutter(
    mask: &[u8],
    mask_origin: (usize, usize),
    mask_stride: usize,
    bg_mask: &[bool],
    w: usize,
    bbox: (usize, usize, usize, usize),
    min_area: f64,
) -> Vec<ComponentBlob> {
    let (bx, by, bw, bh) = bbox;
    let (mx0, my0) = mask_origin;
    if bw < 60 && bh < 60 {
        return Vec::new();
    }
    let mask_at = |x: usize, y: usize| mask[(y - my0) * mask_stride + (x - mx0)];

    let mut best_split: Option<(&str, (usize, usize))> = None;

    if bw >= 80 {
        let lo = (bw * 14) / 100;
        let hi = (bw * 86) / 100;
        let mut gutter_cols = Vec::new();
        let mut strong_cols = Vec::new();
        for dx in lo..hi {
            let x = bx + dx;
            let bg_cnt = (by..(by + bh)).filter(|&y| bg_mask[y * w + x]).count();
            let frac = (bg_cnt as f64) / (bh as f64);
            if frac >= 0.88 {
                gutter_cols.push(dx);
            }
            if frac >= 0.93 {
                strong_cols.push(dx);
            }
        }
        let run = widest_contiguous_run(&gutter_cols, 2)
            .or_else(|| widest_contiguous_run(&strong_cols, 1));
        if let Some((r0, r1)) = run {
            let has_left = (by..(by + bh)).any(|y| (bx..(bx + r0)).any(|x| mask_at(x, y) != 0));
            let has_right =
                (by..(by + bh)).any(|y| ((bx + r1 + 1)..(bx + bw)).any(|x| mask_at(x, y) != 0));
            if has_left && has_right {
                best_split = Some(("x", (r0, r1)));
            }
        }
    }

    if best_split.is_none() && bh >= 80 {
        let lo = (bh * 14) / 100;
        let hi = (bh * 86) / 100;
        let mut gutter_rows = Vec::new();
        let mut strong_rows = Vec::new();
        for dy in lo..hi {
            let y = by + dy;
            let bg_cnt = (bx..(bx + bw)).filter(|&x| bg_mask[y * w + x]).count();
            let frac = (bg_cnt as f64) / (bw as f64);
            if frac >= 0.88 {
                gutter_rows.push(dy);
            }
            if frac >= 0.93 {
                strong_rows.push(dy);
            }
        }
        let run = widest_contiguous_run(&gutter_rows, 2)
            .or_else(|| widest_contiguous_run(&strong_rows, 1));
        if let Some((r0, r1)) = run {
            let has_top = (by..(by + r0)).any(|y| (bx..(bx + bw)).any(|x| mask_at(x, y) != 0));
            let has_bot =
                ((by + r1 + 1)..(by + bh)).any(|y| (bx..(bx + bw)).any(|x| mask_at(x, y) != 0));
            if has_top && has_bot {
                best_split = Some(("y", (r0, r1)));
            }
        }
    }

    let Some((axis, (r0, r1))) = best_split else {
        return Vec::new();
    };

    let mut sub_roi = vec![0u8; bw * bh];
    for dy in 0..bh {
        for dx in 0..bw {
            sub_roi[dy * bw + dx] = mask_at(bx + dx, by + dy);
        }
    }

    if axis == "x" {
        let g0 = r0.saturating_sub(1);
        let g1 = (r1 + 2).min(bw);
        for dy in 0..bh {
            for dx in g0..g1 {
                sub_roi[dy * bw + dx] = 0;
            }
        }
    } else {
        let g0 = r0.saturating_sub(1);
        let g1 = (r1 + 2).min(bh);
        for dy in g0..g1 {
            for dx in 0..bw {
                sub_roi[dy * bw + dx] = 0;
            }
        }
    }

    let sub_blobs = extract_connected_components(&sub_roi, bw, bh, 64);
    let mut valid_subs = Vec::new();
    for sb in sub_blobs {
        let (_, _, rw, rh, _) = min_area_rect_from_points(&sb.boundary_pts);
        if rw * rh >= min_area {
            let shifted_pixels: Vec<usize> = sb
                .pixels
                .into_iter()
                .map(|p| {
                    let lx = p % bw;
                    let ly = p / bw;
                    (by + ly) * w + (bx + lx)
                })
                .collect();
            // Reject pure-platen/sky slivers so white-sky photos never split in half
            let non_bg_cnt = shifted_pixels.iter().filter(|&&p| !bg_mask[p]).count();
            if (non_bg_cnt as f64) / (shifted_pixels.len().max(1) as f64) < 0.25 {
                continue;
            }
            let shifted_pts: Vec<[f64; 2]> = sb
                .boundary_pts
                .into_iter()
                .map(|[px, py]| [px + bx as f64, py + by as f64])
                .collect();
            valid_subs.push(ComponentBlob {
                boundary_pts: shifted_pts,
                bbox: (bx + sb.bbox.0, by + sb.bbox.1, sb.bbox.2, sb.bbox.3),
                pixels: shifted_pixels,
            });
        }
    }

    if valid_subs.len() < 2 {
        return Vec::new();
    }

    let mut final_subs = Vec::new();
    for sub in valid_subs {
        let (sbx, sby, sbw, sbh) = sub.bbox;
        let mut sub_mask = vec![0u8; sbw * sbh];
        for &p in &sub.pixels {
            let x = p % w;
            let y = p / w;
            sub_mask[(y - sby) * sbw + (x - sbx)] = 255;
        }
        let nested = split_mask_on_gutter(
            &sub_mask,
            (sbx, sby),
            sbw,
            bg_mask,
            w,
            sub.bbox,
            min_area,
        );
        if nested.is_empty() {
            final_subs.push(sub);
        } else {
            final_subs.extend(nested);
        }
    }
    final_subs
}

pub fn propose_foreground_rects(
    padded_rgb: &RgbImageBuf,
    bg_lab_centers: &[[f32; 3]],
    min_area_ratio: f64,
    max_area_ratio: f64,
) -> (Vec<(f64, f64, f64, f64, f64)>, Vec<[u8; 3]>) {
    let w = padded_rgb.width as usize;
    let h = padded_rgb.height as usize;
    let img_lab = image_rgb_to_lab_cv8(padded_rgb);

    let mut gray = vec![0f32; w * h];
    gray.par_iter_mut().enumerate().for_each(|(i, g)| {
        let off = i * 3;
        *g = 0.299 * (padded_rgb.data[off] as f32)
            + 0.587 * (padded_rgb.data[off + 1] as f32)
            + 0.114 * (padded_rgb.data[off + 2] as f32);
    });

    let mut lab_dists = vec![0.0f32; w * h];
    let mut grad_mags = vec![0.0f32; w * h];
    lab_dists
        .par_chunks_mut(w)
        .zip(grad_mags.par_chunks_mut(w))
        .enumerate()
        .for_each(|(y, (d_row, g_row))| {
            let ym1 = y.saturating_sub(1);
            let yp1 = (y + 1).min(h - 1);
            let row_off = y * w;
            let row_m1 = ym1 * w;
            let row_p1 = yp1 * w;
            for x in 0..w {
                let idx = row_off + x;
                let lab = img_lab[idx];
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
                d_row[x] = min_d2.sqrt();

                let xm1 = x.saturating_sub(1);
                let xp1 = (x + 1).min(w - 1);

                let gx = -gray[row_m1 + xm1] + gray[row_m1 + xp1] - 2.0 * gray[row_off + xm1]
                    + 2.0 * gray[row_off + xp1]
                    - gray[row_p1 + xm1]
                    + gray[row_p1 + xp1];
                let gy = -gray[row_m1 + xm1] - 2.0 * gray[row_m1 + x] - gray[row_m1 + xp1]
                    + gray[row_p1 + xm1]
                    + 2.0 * gray[row_p1 + x]
                    + gray[row_p1 + xp1];
                let lx0 = img_lab[row_off + xm1];
                let lx1 = img_lab[row_off + xp1];
                let ly0 = img_lab[row_m1 + x];
                let ly1 = img_lab[row_p1 + x];
                let da_x = (lx1[1] as f32) - (lx0[1] as f32);
                let db_x = (lx1[2] as f32) - (lx0[2] as f32);
                let da_y = (ly1[1] as f32) - (ly0[1] as f32);
                let db_y = (ly1[2] as f32) - (ly0[2] as f32);
                let c_grad = (da_x.hypot(db_x) + da_y.hypot(db_y)) * 1.5;
                g_row[x] = gx.hypot(gy).max(c_grad);
            }
        });

    // Adaptive platen noise threshold from outer 3% border frame (median + 3.5*MAD)
    let bx = (w * 3 / 100).max(2);
    let by = (h * 3 / 100).max(2);
    let mut border_d = Vec::with_capacity(2 * (w * by + h * bx));
    for y in 0..h {
        let on_tb = y < by || y >= h - by;
        let step = if on_tb { 2 } else { 1 };
        let mut x = 0;
        while x < w {
            if on_tb || x < bx || x >= w - bx {
                border_d.push(lab_dists[y * w + x]);
                x += step;
            } else {
                x = w - bx;
            }
        }
    }
    let adaptive_lab_thresh = if border_d.len() >= 32 {
        border_d.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let med = border_d[border_d.len() / 2];
        let mut abs_dev: Vec<f32> = border_d.iter().map(|&v| (v - med).abs()).collect();
        abs_dev.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let mad = abs_dev[abs_dev.len() / 2];
        (med + 3.5 * (mad * 1.4826).max(0.8)).clamp(4.2, 8.0)
    } else {
        6.2
    };

    let mut bg_mask = vec![false; w * h];
    let mut platen_color_mask = vec![false; w * h];
    bg_mask
        .par_iter_mut()
        .zip(platen_color_mask.par_iter_mut())
        .enumerate()
        .for_each(|(idx, (is_bg, is_platen_color))| {
            let close_color = lab_dists[idx] <= adaptive_lab_thresh;
            *is_platen_color = close_color;
            *is_bg = close_color && grad_mags[idx] <= 11.0;
        });
    let fg_raw: Vec<u8> = bg_mask.iter().map(|&b| if b { 0 } else { 255 }).collect();

    // Filter dust specks < 8 px
    let raw_blobs = extract_connected_components(&fg_raw, w, h, 8);
    let mut fg_filtered = vec![0u8; w * h];
    for b in raw_blobs {
        for p in b.pixels {
            fg_filtered[p] = 255;
        }
    }

    // Minimal 3x3 closing heals 1-2px border pinholes without fusing nearby photos
    let k_close = 3usize;
    let d1 = dilate_rect(&fg_filtered, w, h, k_close);
    let fg_closed = erode_rect(&d1, w, h, k_close);

    let fg_filled = fill_interior_holes(&fg_closed, w, h);

    let k_open = 3usize;
    let eo = erode_rect(&fg_filled, w, h, k_open);
    let fg_clean = dilate_rect(&eo, w, h, k_open);

    let total_area = (w * h) as f64;
    let min_area = min_area_ratio * total_area;
    let max_area = max_area_ratio * total_area;

    let blobs = extract_connected_components(&fg_clean, w, h, 64);
    let mut final_blobs = Vec::new();
    for blob in blobs {
        let (_, _, rw, rh, _) = min_area_rect_from_points(&blob.boundary_pts);
        if rw * rh < min_area {
            continue;
        }
        // Use pure platen color mask (without Sobel grad) so narrow 2-3px white gutters between dark photos split cleanly
        let split_subs = split_mask_on_gutter(
            &fg_clean,
            (0, 0),
            w,
            &platen_color_mask,
            w,
            blob.bbox,
            min_area,
        );
        if split_subs.is_empty() {
            final_blobs.push(blob);
        } else {
            final_blobs.extend(split_subs);
        }
    }

    let min_side_px = (w.min(h) as f64) * 0.04;
    let is_scanner_artifact_bar = |rect: (f64, f64, f64, f64, f64)| -> bool {
        let short_side = rect.2.min(rect.3);
        let long_side = rect.2.max(rect.3);
        let aspect = long_side / short_side.max(1.0);
        if aspect < 2.6 {
            return false;
        }
        let is_horiz = rect.2 >= rect.3;
        let span_ratio = if is_horiz {
            rect.2 / (w as f64)
        } else {
            rect.3 / (h as f64)
        };
        if span_ratio < 0.86 {
            return false;
        }
        let x0 = ((rect.0 - rect.2 * 0.5).round() as isize).clamp(1, (w as isize) - 2) as usize;
        let x1 = ((rect.0 + rect.2 * 0.5).round() as isize).clamp(2, (w as isize) - 1) as usize;
        let y0 = ((rect.1 - rect.3 * 0.5).round() as isize).clamp(1, (h as isize) - 2) as usize;
        let y1 = ((rect.1 + rect.3 * 0.5).round() as isize).clamp(2, (h as isize) - 1) as usize;
        if x1 <= x0 + 4 || y1 <= y0 + 4 {
            return false;
        }
        let mut sum_dx = 0.0f64;
        let mut sum_dy = 0.0f64;
        let mut sum_chroma = 0.0f64;
        let mut cnt = 0usize;
        for y in (y0..y1).step_by(2) {
            for x in (x0..x1).step_by(2) {
                let idx = y * w + x;
                let lab = img_lab[idx];
                sum_chroma += (lab[1] as f64 - 128.0).hypot(lab[2] as f64 - 128.0);
                sum_dx += (gray[idx + 1] - gray[idx - 1]).abs() as f64;
                sum_dy += (gray[idx + w] - gray[idx - w]).abs() as f64;
                cnt += 1;
            }
        }
        if cnt == 0 {
            return false;
        }
        let mean_chroma = sum_chroma / cnt as f64;
        let (g_par, g_perp) = if is_horiz {
            (sum_dx, sum_dy)
        } else {
            (sum_dy, sum_dx)
        };
        mean_chroma <= 8.0 && g_perp >= 2.8 * g_par.max(1.0)
    };
    let is_valid_photo_rect = |blob: &ComponentBlob, rect: (f64, f64, f64, f64, f64), max_a: f64| -> bool {
        let area = rect.2 * rect.3;
        let short_side = rect.2.min(rect.3);
        let long_side = rect.2.max(rect.3);
        let aspect = long_side / short_side.max(1.0);
        let fill_ratio = (blob.pixels.len() as f64) / area.max(1.0);
        // Reject wispy scratches / L-shaped debris while never dropping huge or bright-sky photos
        let low_solidity_debris = area < 0.25 * total_area && fill_ratio < 0.24;
        area >= min_area
            && area <= max_a
            && short_side >= min_side_px
            && aspect <= 6.0
            && !low_solidity_debris
            && !is_scanner_artifact_bar(rect)
    };

    let mut proposals = Vec::new();
    for blob in final_blobs {
        let rect = min_area_rect_from_points(&blob.boundary_pts);
        if is_valid_photo_rect(&blob, rect, max_area) {
            proposals.push(rect);
        }
    }

    // Fallback: if all blobs were rejected only because a merged block exceeded max_area,
    // allow up to 98% of scan area so full-bed / tightly-packed scans never return ZERO_BOXES.
    if proposals.is_empty() {
        let fallback_blobs = extract_connected_components(&fg_clean, w, h, 64);
        for blob in fallback_blobs {
            let rect = min_area_rect_from_points(&blob.boundary_pts);
            if is_valid_photo_rect(&blob, rect, 0.98 * total_area) {
                proposals.push(rect);
            }
        }
    }

    (proposals, img_lab)
}

/// Measure true photo skew directly from platen->photo edge transitions on all 4 sides
/// using Theil-Sen median slope (immune to interior contrast, rounded corners, and white skies).
pub fn fit_obb_angle_from_platen_edges(
    img_lab: &[[u8; 3]],
    bg_lab_centers: &[[f32; 3]],
    w: usize,
    h: usize,
    obb: (f64, f64, f64, f64, f64),
) -> (f64, f64, f64, f64, f64) {
    let (cx, cy, bw, bh, base_theta) = obb;
    if bw < 32.0 || bh < 32.0 {
        return obb;
    }
    let rad = base_theta.to_radians();
    let ct = rad.cos();
    let st = rad.sin();
    let wf = w as f64;
    let hf = h as f64;
    // Tighter platen tolerance (5.5 Lab units) preserves cream/off-white vintage photo borders
    let thresh2 = 5.5f32 * 5.5f32;

    let is_platen = |px: f64, py: f64| -> bool {
        if px < 0.0 || py < 0.0 || px >= wf || py >= hf {
            return true;
        }
        let ix = px.round().clamp(0.0, wf - 1.0) as usize;
        let iy = py.round().clamp(0.0, hf - 1.0) as usize;
        let lab = img_lab[iy * w + ix];
        let lf = [lab[0] as f32, lab[1] as f32, lab[2] as f32];
        bg_lab_centers.iter().any(|c| {
            (lf[0] - c[0]).powi(2) + (lf[1] - c[1]).powi(2) + (lf[2] - c[2]).powi(2) <= thresh2
        })
    };

    let samples = 32usize;
    let mut side_deltas: Vec<(f64, usize)> = Vec::with_capacity(4);

    // (is_u_axis, edge_sign, delta_sign)
    // Top:    v=-bh/2, inward=+v, delta = +atan(dd/du)
    // Bottom: v=+bh/2, inward=-v, delta = -atan(dd/du)
    // Left:   u=-bw/2, inward=+u, delta = -atan(dd/dv)
    // Right:  u=+bw/2, inward=-u, delta = +atan(dd/dv)
    let sides = [
        (false, -1.0f64, 1.0f64),
        (false, 1.0f64, -1.0f64),
        (true, -1.0f64, -1.0f64),
        (true, 1.0f64, 1.0f64),
    ];

    for (is_u_axis, edge_sign, delta_sign) in sides {
        let side_len = if is_u_axis { bw } else { bh };
        let span_len = if is_u_axis { bh } else { bw };
        let max_in = ((0.06 * side_len).round() as i32).clamp(8, 16);
        let mut hits: Vec<(f64, f64)> = Vec::with_capacity(samples);

        for k in 0..samples {
            let t = -0.38 + 0.76 * (k as f64 / (samples - 1) as f64);
            let q = t * span_len;
            let mut saw_platen = 0usize;
            for d in -8..=max_in {
                let p = edge_sign * (side_len * 0.5 - d as f64);
                let (u, v) = if is_u_axis { (p, q) } else { (q, p) };
                let px = cx + u * ct - v * st;
                let py = cy + u * st + v * ct;
                if is_platen(px, py) {
                    saw_platen += 1;
                } else if saw_platen >= 2 {
                    // Confirm next pixel inward is also non-platen (ignore 1px dust specks)
                    let p2 = edge_sign * (side_len * 0.5 - (d + 1) as f64);
                    let (u2, v2) = if is_u_axis { (p2, q) } else { (q, p2) };
                    let px2 = cx + u2 * ct - v2 * st;
                    let py2 = cy + u2 * st + v2 * ct;
                    if !is_platen(px2, py2) {
                        hits.push((q, d as f64));
                        break;
                    }
                }
            }
        }

        // Require >=70% of rays to hit a real edge near the outer boundary (skips white-sky/white-border sides)
        if hits.len() < 22 {
            continue;
        }
        let half = hits.len() / 2;
        let mut slopes: Vec<f64> = Vec::with_capacity(half);
        for i in 0..half {
            let dq = hits[i + half].0 - hits[i].0;
            if dq.abs() > 1e-3 {
                slopes.push((hits[i + half].1 - hits[i].1) / dq);
            }
        }
        if slopes.is_empty() {
            continue;
        }
        slopes.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let med_slope = slopes[slopes.len() / 2];

        let mut intercepts: Vec<f64> = hits.iter().map(|&(q, d)| d - med_slope * q).collect();
        intercepts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let med_b = intercepts[intercepts.len() / 2];

        // A true paper edge is laser-straight (<= 0.9px residual on >= 80% of hits); jagged sky/roof edges fail this
        let inliers = hits
            .iter()
            .filter(|&&(q, d)| (d - (med_slope * q + med_b)).abs() <= 0.9)
            .count();
        if inliers >= 20 && (inliers as f64) / (hits.len() as f64) >= 0.80 && med_b.abs() <= 8.0 {
            let delta_deg = delta_sign * med_slope.atan().to_degrees();
            if delta_deg.abs() <= 6.0 {
                side_deltas.push((delta_deg, inliers));
            }
        }
    }

    let new_theta = if !side_deltas.is_empty() {
        side_deltas.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let total_w: usize = side_deltas.iter().map(|x| x.1).sum();
        let mut acc = 0usize;
        let mut chosen_delta = side_deltas[side_deltas.len() / 2].0;
        for &(d, wt) in &side_deltas {
            acc += wt;
            if acc * 2 >= total_w {
                chosen_delta = d;
                break;
            }
        }
        let t = base_theta + chosen_delta;
        if t.abs() < 0.30 { 0.0 } else { t }
    } else if base_theta.abs() < 0.30 {
        0.0
    } else {
        base_theta
    };

    (cx, cy, bw, bh, new_theta)
}

/// Tighten each of the 4 edges of an OBB inward to strip white scanner platen slivers ("filetes brancos")
/// without ever cropping into real white skies/walls inside a normal-aspect photo.
pub fn tighten_obb_to_photo_edges(
    img_lab: &[[u8; 3]],
    bg_lab_centers: &[[f32; 3]],
    w: usize,
    h: usize,
    obb: (f64, f64, f64, f64, f64),
) -> (f64, f64, f64, f64, f64) {
    let (mut cx, mut cy, mut bw, mut bh, theta_deg) = obb;
    if bw < 32.0 || bh < 32.0 {
        return obb;
    }
    let rad = theta_deg.to_radians();
    let ct = rad.cos();
    let st = rad.sin();
    let wf = w as f64;
    let hf = h as f64;
    // Tighter platen tolerance (5.5 Lab units) strips pure white platen slivers without eating cream/off-white photo borders
    let thresh2 = 5.5f32 * 5.5f32;

    let is_platen = |px: f64, py: f64| -> bool {
        if px < 0.0 || py < 0.0 || px >= wf || py >= hf {
            return true;
        }
        let ix = px.round().clamp(0.0, wf - 1.0) as usize;
        let iy = py.round().clamp(0.0, hf - 1.0) as usize;
        let lab = img_lab[iy * w + ix];
        let lf = [lab[0] as f32, lab[1] as f32, lab[2] as f32];
        bg_lab_centers.iter().any(|c| {
            (lf[0] - c[0]).powi(2) + (lf[1] - c[1]).powi(2) + (lf[2] - c[2]).powi(2) <= thresh2
        })
    };

    let aspect = bw.max(bh) / bw.min(bh).max(1.0);
    let samples = 48usize;

    // Measure how many pixels of pure platen sit along one edge:
    // dir_u/dir_v is the outward unit normal in local (u,v) coords.
    let measure_trim = |is_u_axis: bool, sign: f64, cur_cx: f64, cur_cy: f64, cur_w: f64, cur_h: f64| -> f64 {
        let side_len = if is_u_axis { cur_w } else { cur_h };
        let span_len = if is_u_axis { cur_h } else { cur_w };
        let is_long_side = if is_u_axis { cur_w >= cur_h } else { cur_h >= cur_w };
        let elongated_long = aspect > 1.80 && is_long_side;
        let max_trim = ((if elongated_long { 0.55 } else { 0.065 }) * side_len).floor() as usize;
        if max_trim == 0 {
            return 0.0;
        }

        let slice_platen_frac = |depth: isize| -> f64 {
            let local_p = sign * (side_len * 0.5 - depth as f64);
            let mut platen_cnt = 0usize;
            for k in 0..samples {
                // Skip outermost 8% corners so slight skew/bezel lines at corners don't block trimming
                let t = -0.42 + 0.84 * (k as f64 / (samples - 1) as f64);
                let local_q = t * span_len;
                let (u, v) = if is_u_axis {
                    (local_p, local_q)
                } else {
                    (local_q, local_p)
                };
                let px = cur_cx + u * ct - v * st;
                let py = cur_cy + u * st + v * ct;
                if is_platen(px, py) {
                    platen_cnt += 1;
                }
            }
            platen_cnt as f64 / samples as f64
        };

        let edge_platen = slice_platen_frac(0);
        if edge_platen >= 0.86 {
            let mut trim = 0usize;
            while trim < max_trim && slice_platen_frac(trim as isize) >= 0.86 {
                trim += 1;
            }
            // If a normal-aspect photo is STILL >=86% platen at max_trim, it's a real white sky/wall inside the photo: keep it!
            if !elongated_long && trim >= max_trim && slice_platen_frac(max_trim as isize) >= 0.86 {
                return 0.0;
            }
            if trim > 0 {
                // Tuck 1px inward past the last platen row/col to eliminate anti-aliased white fringes
                (trim + 1).min(max_trim) as f64
            } else {
                0.0
            }
        } else if edge_platen <= 0.45 {
            // Edge sits inside photo content (e.g. SAM 256x256 inward rounding): snap outward
            // stopping as soon as platen appears (>= 40%) so we never push into a white fringe
            let max_expand = 10isize;
            for d in 1..=max_expand {
                if slice_platen_frac(-d) >= 0.40 {
                    return -((d - 1) as f64);
                }
            }
            0.0
        } else {
            0.0
        }
    };

    let trim_left = measure_trim(true, -1.0, cx, cy, bw, bh);
    let trim_right = measure_trim(true, 1.0, cx, cy, bw, bh);
    let trim_top = measure_trim(false, -1.0, cx, cy, bw, bh);
    let trim_bot = measure_trim(false, 1.0, cx, cy, bw, bh);

    if bw - trim_left - trim_right >= 24.0 {
        let du = (trim_left - trim_right) * 0.5;
        cx += du * ct;
        cy += du * st;
        bw -= trim_left + trim_right;
    }
    if bh - trim_top - trim_bot >= 24.0 {
        let dv = (trim_top - trim_bot) * 0.5;
        cx += -dv * st;
        cy += dv * ct;
        bh -= trim_top + trim_bot;
    }

    (cx, cy, bw, bh, theta_deg)
}

/// Full-resolution micro-trim (<= 24px) that strips remaining 1-12px white scanner slivers
/// ("filetes brancos") on each of the 4 edges without touching real white skies or thick white photo frames.
pub fn trim_fullres_white_slivers(
    img_rgb: &RgbImageBuf,
    platen_rgb: [u8; 3],
    obb: (f64, f64, f64, f64, f64),
) -> (f64, f64, f64, f64, f64) {
    let (mut cx, mut cy, mut bw, mut bh, theta_deg) = obb;
    if bw < 64.0 || bh < 64.0 {
        return obb;
    }
    let rad = theta_deg.to_radians();
    let ct = rad.cos();
    let st = rad.sin();
    let wf = img_rgb.width as f64;
    let hf = img_rgb.height as f64;
    let pl_u8 = rgb_to_lab_cv8(platen_rgb[0], platen_rgb[1], platen_rgb[2]);
    let pl = [pl_u8[0] as f32, pl_u8[1] as f32, pl_u8[2] as f32];
    let thresh2 = 6.5f32 * 6.5f32;

    let is_platen = |px: f64, py: f64| -> bool {
        if px < 0.0 || py < 0.0 || px >= wf || py >= hf {
            return true;
        }
        let ix = px.round().clamp(0.0, wf - 1.0) as u32;
        let iy = py.round().clamp(0.0, hf - 1.0) as u32;
        let rgb = img_rgb.get_rgb(ix, iy);
        let lab = rgb_to_lab_cv8(rgb[0], rgb[1], rgb[2]);
        let d2 = (lab[0] as f32 - pl[0]).powi(2)
            + (lab[1] as f32 - pl[1]).powi(2)
            + (lab[2] as f32 - pl[2]).powi(2);
        d2 <= thresh2
    };

    let samples = 64usize;
    let measure_micro_trim = |is_u_axis: bool, sign: f64| -> f64 {
        let side_len = if is_u_axis { bw } else { bh };
        let span_len = if is_u_axis { bh } else { bw };
        let max_d = ((side_len * 0.025).round() as usize).clamp(8, 28);

        let frac_at = |depth: usize| -> f64 {
            let local_p = sign * (side_len * 0.5 - depth as f64);
            let mut cnt = 0usize;
            for k in 0..samples {
                let t = -0.42 + 0.84 * (k as f64 / (samples - 1) as f64);
                let local_q = t * span_len;
                let (u, v) = if is_u_axis {
                    (local_p, local_q)
                } else {
                    (local_q, local_p)
                };
                let px = cx + u * ct - v * st;
                let py = cy + u * st + v * ct;
                if is_platen(px, py) {
                    cnt += 1;
                }
            }
            cnt as f64 / samples as f64
        };

        let f0 = frac_at(0);
        if f0 < 0.25 {
            return 0.0;
        }
        let f_ref = frac_at(max_d);
        // Only trim if whiteness drops sharply inward (distinguishes thin scanner sliver from real white sky/frame)
        if f0 - f_ref < 0.20 {
            return 0.0;
        }
        let stop_thresh = (f_ref + 0.08).max(0.18);
        let mut trim = 0usize;
        while trim < max_d && frac_at(trim) >= stop_thresh {
            trim += 1;
        }
        if trim > 0 {
            // +1px inward tuck removes 1px anti-aliased white halo
            (trim + 1).min(max_d) as f64
        } else {
            0.0
        }
    };

    let tl = measure_micro_trim(true, -1.0);
    let tr = measure_micro_trim(true, 1.0);
    let tt = measure_micro_trim(false, -1.0);
    let tb = measure_micro_trim(false, 1.0);

    if bw - tl - tr >= 48.0 {
        let du = (tl - tr) * 0.5;
        cx += du * ct;
        cy += du * st;
        bw -= tl + tr;
    }
    if bh - tt - tb >= 48.0 {
        let dv = (tt - tb) * 0.5;
        cx += -dv * st;
        cy += dv * ct;
        bh -= tt + tb;
    }

    (cx, cy, bw, bh, theta_deg)
}
