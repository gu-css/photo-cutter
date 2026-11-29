use crate::cv::{resize_rgb_area, warp_affine_rgb, RgbImageBuf};
use crate::domain::{
    build_subregion_affine_matrix, is_axis_aligned, obb_to_corners, spatial_sort_boxes, PhotoOBB,
    ScanRecord, STATUS_APPROVED, STATUS_EDITED, STATUS_READY,
};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::tiff::TiffEncoder;
use image::{ExtendedColorType, ImageDecoder, ImageEncoder, ImageReader};
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

pub fn replace_file(tmp: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    if dst.exists() {
        let _ = std::fs::remove_file(dst);
    }
    std::fs::rename(tmp, dst)
}

#[derive(Debug, Clone)]
pub struct ScanMetadata {
    pub sha256: String,
    pub width: u32,
    pub height: u32,
    pub dpi: Option<[f64; 2]>,
    pub has_icc: bool,
    pub raw_png_phys: Option<Vec<u8>>,
    pub raw_png_iccp: Option<Vec<u8>>,
    pub raw_jpeg_app2_icc: Vec<Vec<u8>>,
    pub raw_icc_profile: Option<Vec<u8>>,
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn parse_png_metadata(bytes: &[u8]) -> (Option<[f64; 2]>, Option<Vec<u8>>, Option<Vec<u8>>) {
    const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < 8 || &bytes[0..8] != PNG_SIG {
        return (None, None, None);
    }
    let mut pos = 8usize;
    let mut dpi = None;
    let mut phys_chunk = None;
    let mut iccp_chunk = None;

    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let ctype = &bytes[pos + 4..pos + 8];
        let chunk_end = pos + 12 + len;
        if chunk_end > bytes.len() {
            break;
        }
        let data = &bytes[pos + 8..pos + 8 + len];
        if ctype == b"pHYs" && len == 9 {
            let ppu_x = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
            let ppu_y = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
            let unit = data[8];
            if unit == 1 && ppu_x > 0 && ppu_y > 0 {
                dpi = Some([ppu_x as f64 * 0.0254, ppu_y as f64 * 0.0254]);
                phys_chunk = Some(bytes[pos..chunk_end].to_vec());
            }
        } else if ctype == b"iCCP" {
            iccp_chunk = Some(bytes[pos..chunk_end].to_vec());
        } else if ctype == b"IDAT" || ctype == b"IEND" {
            break;
        }
        pos = chunk_end;
    }
    (dpi, phys_chunk, iccp_chunk)
}

fn parse_jpeg_metadata(bytes: &[u8]) -> (Option<[f64; 2]>, Vec<Vec<u8>>) {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return (None, Vec::new());
    }
    let mut pos = 2usize;
    let mut dpi = None;
    let mut app2_segments = Vec::new();

    while pos + 4 <= bytes.len() && bytes[pos] == 0xFF {
        let marker = bytes[pos + 1];
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        if marker == 0xFF {
            pos += 1;
            continue;
        }
        let seg_len = u16::from_be_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
        if seg_len < 2 || pos + 2 + seg_len > bytes.len() {
            break;
        }
        let payload = &bytes[pos + 4..pos + 2 + seg_len];
        if marker == 0xE0 && payload.len() >= 12 && &payload[0..5] == b"JFIF\0" {
            let units = payload[7];
            let xd = u16::from_be_bytes([payload[8], payload[9]]) as f64;
            let yd = u16::from_be_bytes([payload[10], payload[11]]) as f64;
            if xd > 0.0 && yd > 0.0 {
                if units == 1 {
                    dpi = Some([xd, yd]);
                } else if units == 2 {
                    dpi = Some([xd * 2.54, yd * 2.54]);
                }
            }
        } else if marker == 0xE2 && payload.len() > 14 && payload.starts_with(b"ICC_PROFILE\0") {
            app2_segments.push(bytes[pos..pos + 2 + seg_len].to_vec());
        }
        pos += 2 + seg_len;
    }

    (dpi, app2_segments)
}

pub fn decode_scan_rgb(path: &Path) -> Result<(RgbImageBuf, ScanMetadata), String> {
    let bytes = fs::read(path).map_err(|e| format!("Erro lendo {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let sha256 = hex::encode(hasher.finalize());

    let (png_dpi, raw_png_phys, raw_png_iccp) = parse_png_metadata(&bytes);
    let (jpg_dpi, raw_jpeg_app2_icc) = parse_jpeg_metadata(&bytes);
    let dpi = png_dpi.or(jpg_dpi);
    let raw_icc_profile = ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .ok()
        .and_then(|reader| reader.into_decoder().ok())
        .and_then(|mut decoder| decoder.icc_profile().ok().flatten())
        .filter(|icc| !icc.is_empty());
    let has_icc =
        raw_icc_profile.is_some() || raw_png_iccp.is_some() || !raw_jpeg_app2_icc.is_empty();

    let dyn_img = image::load_from_memory(&bytes)
        .map_err(|e| format!("Falha ao decodificar imagem {}: {e}", path.display()))?;
    let rgb8 = dyn_img.to_rgb8();
    let width = rgb8.width();
    let height = rgb8.height();
    let data = rgb8.into_raw();

    Ok((
        RgbImageBuf {
            width,
            height,
            data,
        },
        ScanMetadata {
            sha256,
            width,
            height,
            dpi,
            has_icc,
            raw_png_phys,
            raw_png_iccp,
            raw_jpeg_app2_icc,
            raw_icc_profile,
        },
    ))
}

pub fn rotate_rgb_cw(img: &RgbImageBuf, rot90: i32) -> RgbImageBuf {
    let r = rot90.rem_euclid(360);
    if r == 0 {
        return img.clone();
    }
    let w = img.width;
    let h = img.height;
    if r == 90 {
        let mut out = RgbImageBuf::new(h, w, [0, 0, 0]);
        for y in 0..h {
            for x in 0..w {
                out.set_rgb(h - 1 - y, x, img.get_rgb(x, y));
            }
        }
        out
    } else if r == 180 {
        let mut out = RgbImageBuf::new(w, h, [0, 0, 0]);
        for y in 0..h {
            for x in 0..w {
                out.set_rgb(w - 1 - x, h - 1 - y, img.get_rgb(x, y));
            }
        }
        out
    } else if r == 270 {
        let mut out = RgbImageBuf::new(h, w, [0, 0, 0]);
        for y in 0..h {
            for x in 0..w {
                out.set_rgb(y, w - 1 - x, img.get_rgb(x, y));
            }
        }
        out
    } else {
        img.clone()
    }
}

pub fn crop_single_obb(
    full_res: &RgbImageBuf,
    obb: &PhotoOBB,
    platen_rgb: [u8; 3],
    bezel_inset: [u32; 4],
) -> RgbImageBuf {
    let img_w = full_res.width as i32;
    let img_h = full_res.height as i32;
    let [top_b, right_b, bot_b, left_b] = bezel_inset;

    let x_min = (left_b as i32).clamp(0, (img_w - 1).max(0));
    let x_max = (img_w - (right_b as i32).max(0)).clamp(x_min + 1, img_w);
    let y_min = (top_b as i32).clamp(0, (img_h - 1).max(0));
    let y_max = (img_h - (bot_b as i32).max(0)).clamp(y_min + 1, img_h);

    let crop = if is_axis_aligned(obb.theta_deg, 0.03) {
        let x0 = ((obb.cx - obb.w / 2.0).round() as i32).clamp(x_min, x_max - 1);
        let x1 = ((obb.cx + obb.w / 2.0).round() as i32).clamp(x0 + 1, x_max);
        let y0 = ((obb.cy - obb.h / 2.0).round() as i32).clamp(y_min, y_max - 1);
        let y1 = ((obb.cy + obb.h / 2.0).round() as i32).clamp(y0 + 1, y_max);

        let cw = (x1 - x0) as u32;
        let ch = (y1 - y0) as u32;
        let mut sub = Vec::with_capacity((cw as usize) * (ch as usize) * 3);
        for yy in (y0 as u32)..(y1 as u32) {
            let start = ((yy * full_res.width + (x0 as u32)) as usize) * 3;
            let len = (cw as usize) * 3;
            sub.extend_from_slice(&full_res.data[start..start + len]);
        }
        RgbImageBuf {
            width: cw,
            height: ch,
            data: sub,
        }
    } else {
        let corners = obb_to_corners(obb);
        let min_cx = corners.iter().map(|c| c[0]).fold(f64::MAX, f64::min);
        let max_cx = corners.iter().map(|c| c[0]).fold(f64::MIN, f64::max);
        let min_cy = corners.iter().map(|c| c[1]).fold(f64::MAX, f64::min);
        let max_cy = corners.iter().map(|c| c[1]).fold(f64::MIN, f64::max);

        let roi_x0 = ((min_cx.floor() as i32) - 4).max(x_min);
        let roi_x1 = ((max_cx.ceil() as i32) + 4).min(x_max);
        let roi_y0 = ((min_cy.floor() as i32) - 4).max(y_min);
        let roi_y1 = ((max_cy.ceil() as i32) + 4).min(y_max);

        let out_w = (obb.w.round() as u32).max(1);
        let out_h = (obb.h.round() as u32).max(1);

        if roi_x1 <= roi_x0 || roi_y1 <= roi_y0 {
            RgbImageBuf::new(out_w, out_h, platen_rgb)
        } else {
            let rw = (roi_x1 - roi_x0) as u32;
            let rh = (roi_y1 - roi_y0) as u32;
            let mut roi_data = Vec::with_capacity((rw as usize) * (rh as usize) * 3);
            for yy in (roi_y0 as u32)..(roi_y1 as u32) {
                let start = ((yy * full_res.width + (roi_x0 as u32)) as usize) * 3;
                let len = (rw as usize) * 3;
                roi_data.extend_from_slice(&full_res.data[start..start + len]);
            }
            let roi_img = RgbImageBuf {
                width: rw,
                height: rh,
                data: roi_data,
            };
            let local_obb = PhotoOBB {
                id: obb.id.clone(),
                cx: obb.cx - (roi_x0 as f64),
                cy: obb.cy - (roi_y0 as f64),
                w: obb.w,
                h: obb.h,
                theta_deg: obb.theta_deg,
                rot90: obb.rot90,
                confidence: obb.confidence,
                warnings: Vec::new(),
            };
            let (matrix, tw, th) =
                build_subregion_affine_matrix(&local_obb, Some(out_w), Some(out_h), 1.0, 1.0);
            warp_affine_rgb(&roi_img, &matrix, tw, th, true, true, platen_rgb)
        }
    };

    rotate_rgb_cw(&crop, obb.rot90)
}

#[derive(Debug, Clone, Default)]
pub struct ExportPostOptions {
    pub border_inset_px: u32,
    pub auto_levels: bool,
    pub sharpen: bool,
    pub restore_color: bool,
    pub filename_prefix: Option<String>,
    pub exif_date: Option<String>,
}

pub fn trim_border_inset(img: &RgbImageBuf, inset: u32) -> RgbImageBuf {
    if inset == 0 || img.width <= inset * 2 + 8 || img.height <= inset * 2 + 8 {
        return img.clone();
    }
    let nw = img.width - inset * 2;
    let nh = img.height - inset * 2;
    let mut data = Vec::with_capacity((nw as usize) * (nh as usize) * 3);
    for y in inset..(img.height - inset) {
        let start = ((y * img.width + inset) as usize) * 3;
        let len = (nw as usize) * 3;
        data.extend_from_slice(&img.data[start..start + len]);
    }
    RgbImageBuf {
        width: nw,
        height: nh,
        data,
    }
}

/// Subtle scanner haze removal (0.2%–99.8% luminance stretch with 65% blend to preserve vintage tone).
pub fn apply_auto_levels(img: &mut RgbImageBuf) {
    let total = (img.width as usize) * (img.height as usize);
    if total < 64 {
        return;
    }
    let mut hist = [0usize; 256];
    for px in img.data.chunks_exact(3) {
        let y = (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32)
            .round()
            .clamp(0.0, 255.0) as usize;
        hist[y] += 1;
    }
    let lo_target = (total as f64 * 0.002) as usize;
    let hi_target = (total as f64 * 0.998) as usize;
    let mut acc = 0usize;
    let mut lo = 0u8;
    let mut hi = 255u8;
    let mut lo_set = false;
    for (v, &c) in hist.iter().enumerate() {
        acc += c;
        if !lo_set && acc >= lo_target {
            lo = v as u8;
            lo_set = true;
        }
        if acc >= hi_target {
            hi = v as u8;
            break;
        }
    }
    let span = (hi as f32) - (lo as f32);
    if span < 24.0 || (lo <= 2 && hi >= 253) {
        return;
    }
    let scale = 255.0 / span;
    let blend = 0.65f32;
    for ch in img.data.iter_mut() {
        let orig = *ch as f32;
        let stretched = ((orig - lo as f32) * scale).clamp(0.0, 255.0);
        *ch = (orig * (1.0 - blend) + stretched * blend).round().clamp(0.0, 255.0) as u8;
    }
}

/// Gentle per-channel 0.3%–99.7% white balance with 50% blend to restore faded/yellowed vintage photos.
pub fn apply_color_restore(img: &mut RgbImageBuf) {
    let total = (img.width as usize) * (img.height as usize);
    if total < 64 {
        return;
    }
    let mut hist = [[0usize; 256]; 3];
    for px in img.data.chunks_exact(3) {
        hist[0][px[0] as usize] += 1;
        hist[1][px[1] as usize] += 1;
        hist[2][px[2] as usize] += 1;
    }
    let lo_target = ((total as f64 * 0.003) as usize).max(1);
    let hi_target = ((total as f64 * 0.997) as usize).max(1);
    let mut luts = [[0u8; 256]; 3];
    for c in 0..3 {
        let mut acc = 0usize;
        let mut lo = 0u8;
        let mut hi = 255u8;
        let mut lo_set = false;
        for (v, &count) in hist[c].iter().enumerate() {
            acc += count;
            if !lo_set && acc >= lo_target {
                lo = v as u8;
                lo_set = true;
            }
            if acc >= hi_target {
                hi = v as u8;
                break;
            }
        }
        let span = (hi as f32) - (lo as f32);
        if span < 24.0 || (lo <= 2 && hi >= 253) {
            for v in 0..256 {
                luts[c][v] = v as u8;
            }
        } else {
            let scale = 255.0 / span;
            for v in 0..256 {
                let orig = v as f32;
                let stretched = ((orig - lo as f32) * scale).clamp(0.0, 255.0);
                luts[c][v] = (orig * 0.5 + stretched * 0.5).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    for px in img.data.chunks_exact_mut(3) {
        px[0] = luts[0][px[0] as usize];
        px[1] = luts[1][px[1] as usize];
        px[2] = luts[2][px[2] as usize];
    }
}

/// Gentle 3x3 unsharp mask to recover print crispness after deskew resampling.
pub fn apply_gentle_unsharp(img: &mut RgbImageBuf, amount: f32) {
    let w = img.width as usize;
    let h = img.height as usize;
    if w < 3 || h < 3 {
        return;
    }
    let src = img.data.clone();
    let row_stride = w * 3;
    img.data
        .par_chunks_exact_mut(row_stride)
        .enumerate()
        .for_each(|(y, dst_row)| {
            if y == 0 || y + 1 >= h {
                return;
            }
            let row_up = (y - 1) * row_stride;
            let row_cur = y * row_stride;
            let row_dn = (y + 1) * row_stride;
            for x in 1..(w - 1) {
                let cx = x * 3;
                for c in 0..3 {
                    let orig = src[row_cur + cx + c] as f32;
                    let blur = (orig * 4.0
                        + src[row_up + cx + c] as f32
                        + src[row_dn + cx + c] as f32
                        + src[row_cur + cx - 3 + c] as f32
                        + src[row_cur + cx + 3 + c] as f32)
                        / 8.0;
                    let sharp = orig + amount * (orig - blur);
                    dst_row[cx + c] = sharp.round().clamp(0.0, 255.0) as u8;
                }
            }
        });
}

fn make_png_chunk(chunk_type: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut chunk = Vec::with_capacity(12 + data.len());
    chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
    chunk.extend_from_slice(chunk_type);
    chunk.extend_from_slice(data);
    let crc = crc32_ieee(&chunk[4..]);
    chunk.extend_from_slice(&crc.to_be_bytes());
    chunk
}

fn make_png_phys_chunk(dpi: [f64; 2]) -> Vec<u8> {
    let ppu_x = (dpi[0] / 0.0254).round().max(1.0) as u32;
    let ppu_y = (dpi[1] / 0.0254).round().max(1.0) as u32;
    let mut data = [0u8; 9];
    data[0..4].copy_from_slice(&ppu_x.to_be_bytes());
    data[4..8].copy_from_slice(&ppu_y.to_be_bytes());
    data[8] = 1u8; // meters
    make_png_chunk(b"pHYs", &data)
}

pub fn normalize_exif_datetime(raw: &str) -> Option<[u8; 20]> {
    let s = raw
        .trim_matches(|c: char| c.is_whitespace() || c == '\0')
        .as_bytes();
    let (y, m, d, hh, mm, ss) = match s.len() {
        10 if matches!(s[4], b'-' | b':') && s[7] == s[4] => (
            &s[0..4],
            &s[5..7],
            &s[8..10],
            b"12".as_slice(),
            b"00".as_slice(),
            b"00".as_slice(),
        ),
        19 if matches!(s[4], b'-' | b':')
            && s[7] == s[4]
            && matches!(s[10], b' ' | b'T')
            && s[13] == b':'
            && s[16] == b':' =>
        {
            (&s[0..4], &s[5..7], &s[8..10], &s[11..13], &s[14..16], &s[17..19])
        }
        _ => return None,
    };
    let parse_u16 = |b: &[u8]| -> Option<u16> {
        b.iter()
            .all(|c| c.is_ascii_digit())
            .then(|| std::str::from_utf8(b).ok()?.parse::<u16>().ok())?
    };
    let (yv, mv, dv) = (parse_u16(y)?, parse_u16(m)?, parse_u16(d)?);
    let (hv, minv, sv) = (parse_u16(hh)?, parse_u16(mm)?, parse_u16(ss)?);
    if !(1..=9999).contains(&yv)
        || !(1..=12).contains(&mv)
        || !(1..=31).contains(&dv)
        || hv > 23
        || minv > 59
        || sv > 59
    {
        return None;
    }
    let mut out = [0u8; 20];
    let formatted = format!("{yv:04}:{mv:02}:{dv:02} {hv:02}:{minv:02}:{sv:02}\0");
    out.copy_from_slice(formatted.as_bytes());
    Some(out)
}

pub fn build_exif_tiff_bytes(dt: &[u8; 20]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(88);
    buf.extend_from_slice(b"MM\x00\x2a\x00\x00\x00\x08");
    let push_ifd_entry = |b: &mut Vec<u8>, tag: u16, ty: u16, count: u32, val: u32| {
        b.extend_from_slice(&tag.to_be_bytes());
        b.extend_from_slice(&ty.to_be_bytes());
        b.extend_from_slice(&count.to_be_bytes());
        b.extend_from_slice(&val.to_be_bytes());
    };
    // IFD0 (offset 8) -> ExifIFD (offset 38) -> shared 20-byte ASCII datetime (offset 68)
    buf.extend_from_slice(&2u16.to_be_bytes());
    push_ifd_entry(&mut buf, 0x0132, 2, 20, 68);
    push_ifd_entry(&mut buf, 0x8769, 4, 1, 38);
    buf.extend_from_slice(&0u32.to_be_bytes());
    buf.extend_from_slice(&2u16.to_be_bytes());
    push_ifd_entry(&mut buf, 0x9003, 2, 20, 68);
    push_ifd_entry(&mut buf, 0x9004, 2, 20, 68);
    buf.extend_from_slice(&0u32.to_be_bytes());
    buf.extend_from_slice(dt);
    buf
}

pub fn save_crop_with_metadata(
    crop: &RgbImageBuf,
    target_path: &Path,
    meta: &ScanMetadata,
    fmt: &str,
    jpeg_quality: u8,
    exif_date: Option<&str>,
) -> Result<(), String> {
    let norm_fmt = fmt.trim_start_matches('.').to_ascii_lowercase();
    let exif_tiff = exif_date
        .and_then(normalize_exif_datetime)
        .map(|dt| build_exif_tiff_bytes(&dt));
    let mut raw_encoded = Vec::new();

    if matches!(norm_fmt.as_str(), "jpg" | "jpeg") {
        let mut cursor = Cursor::new(&mut raw_encoded);
        let mut enc = JpegEncoder::new_with_quality(&mut cursor, jpeg_quality);
        if meta.raw_jpeg_app2_icc.is_empty() {
            if let Some(ref icc) = meta.raw_icc_profile {
                let _ = enc.set_icc_profile(icc.clone());
            }
        }
        enc.encode(&crop.data, crop.width, crop.height, ExtendedColorType::Rgb8)
            .map_err(|e| format!("Erro codificando JPEG: {e}"))?;

        // Update JFIF DPI density if present and inject APP2 ICC segments
        if raw_encoded.len() >= 20
            && raw_encoded[0..4] == [0xFF, 0xD8, 0xFF, 0xE0]
            && &raw_encoded[6..11] == b"JFIF\0"
        {
            if let Some(dpi) = meta.dpi {
                let xd = (dpi[0].round() as u16).max(1);
                let yd = (dpi[1].round() as u16).max(1);
                raw_encoded[13] = 1; // dots per inch
                raw_encoded[14..16].copy_from_slice(&xd.to_be_bytes());
                raw_encoded[16..18].copy_from_slice(&yd.to_be_bytes());
            }
            if !meta.raw_jpeg_app2_icc.is_empty() {
                let app0_len = u16::from_be_bytes([raw_encoded[4], raw_encoded[5]]) as usize;
                let insert_pos = 4 + app0_len;
                if insert_pos <= raw_encoded.len() {
                    let mut with_icc = Vec::new();
                    with_icc.extend_from_slice(&raw_encoded[..insert_pos]);
                    for seg in &meta.raw_jpeg_app2_icc {
                        with_icc.extend_from_slice(seg);
                    }
                    with_icc.extend_from_slice(&raw_encoded[insert_pos..]);
                    raw_encoded = with_icc;
                }
            }
        }

        if let Some(ref tiff) = exif_tiff {
            if raw_encoded.len() >= 2 && raw_encoded[0..2] == [0xFF, 0xD8] {
                let seg_len = (2 + 6 + tiff.len()) as u16;
                let mut with_exif = Vec::with_capacity(raw_encoded.len() + 4 + 6 + tiff.len());
                with_exif.extend_from_slice(&raw_encoded[..2]);
                with_exif.extend_from_slice(&[0xFF, 0xE1]);
                with_exif.extend_from_slice(&seg_len.to_be_bytes());
                with_exif.extend_from_slice(b"Exif\0\0");
                with_exif.extend_from_slice(tiff);
                with_exif.extend_from_slice(&raw_encoded[2..]);
                raw_encoded = with_exif;
            }
        }
    } else if matches!(norm_fmt.as_str(), "tif" | "tiff") {
        let mut cursor = Cursor::new(&mut raw_encoded);
        let mut enc = TiffEncoder::new(&mut cursor);
        if let Some(ref icc) = meta.raw_icc_profile {
            let _ = enc.set_icc_profile(icc.clone());
        }
        enc.write_image(&crop.data, crop.width, crop.height, ExtendedColorType::Rgb8)
            .map_err(|e| format!("Erro codificando TIFF: {e}"))?;
    } else {
        let mut cursor = Cursor::new(&mut raw_encoded);
        let mut enc = PngEncoder::new(&mut cursor);
        if meta.raw_png_iccp.is_none() {
            if let Some(ref icc) = meta.raw_icc_profile {
                let _ = enc.set_icc_profile(icc.clone());
            }
        }
        enc.write_image(&crop.data, crop.width, crop.height, ExtendedColorType::Rgb8)
            .map_err(|e| format!("Erro codificando PNG: {e}"))?;

        // Inject eXIf, iCCP, and pHYs right after IHDR chunk (offset 33)
        if raw_encoded.len() > 33
            && (exif_tiff.is_some()
                || meta.dpi.is_some()
                || meta.raw_png_phys.is_some()
                || meta.raw_png_iccp.is_some())
        {
            let mut with_chunks = Vec::with_capacity(raw_encoded.len() + 4096);
            with_chunks.extend_from_slice(&raw_encoded[..33]);
            if let Some(ref tiff) = exif_tiff {
                with_chunks.extend_from_slice(&make_png_chunk(b"eXIf", tiff));
            }
            if let Some(ref iccp) = meta.raw_png_iccp {
                with_chunks.extend_from_slice(iccp);
            }
            if let Some(dpi) = meta.dpi {
                let phys = make_png_phys_chunk(dpi);
                with_chunks.extend_from_slice(&phys);
            } else if let Some(ref phys) = meta.raw_png_phys {
                with_chunks.extend_from_slice(phys);
            }
            with_chunks.extend_from_slice(&raw_encoded[33..]);
            raw_encoded = with_chunks;
        }
    }

    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = target_path.with_extension(format!("tmp.{seq}.part"));
    fs::write(&tmp_path, &raw_encoded).map_err(|e| e.to_string())?;
    replace_file(&tmp_path, target_path).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn write_jpeg_preview(
    img: &RgbImageBuf,
    dest: &Path,
    max_dim: u32,
    quality: u8,
) -> Result<(), String> {
    let max_side = img.width.max(img.height);
    let scaled = if max_side > max_dim {
        let scale = (max_dim as f64) / (max_side as f64);
        let nw = ((img.width as f64 * scale).round() as u32).max(1);
        let nh = ((img.height as f64 * scale).round() as u32).max(1);
        resize_rgb_area(img, nw, nh)
    } else {
        img.clone()
    };

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut buf = Vec::new();
    {
        let mut cursor = Cursor::new(&mut buf);
        let mut enc = JpegEncoder::new_with_quality(&mut cursor, quality);
        enc.encode(
            &scaled.data,
            scaled.width,
            scaled.height,
            ExtendedColorType::Rgb8,
        )
        .map_err(|e| e.to_string())?;
    }
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dest.with_extension(format!("tmp.{seq}.jpg"));
    fs::write(&tmp_path, &buf).map_err(|e| e.to_string())?;
    replace_file(&tmp_path, dest).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn sanitize_filename_prefix(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    let mut prev_underscore = false;
    for ch in raw.trim().chars() {
        let mapped = if matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            || ch.is_control()
        {
            '_'
        } else {
            ch
        };
        if mapped == '_' {
            if !prev_underscore {
                out.push('_');
                prev_underscore = true;
            }
        } else {
            out.push(mapped);
            prev_underscore = false;
        }
    }
    let trimmed = out.trim_end_matches('_');
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn build_crop_output_paths(
    scan: &ScanRecord,
    all_scans: &[ScanRecord],
    output_dir: &Path,
    ext: &str,
    count: usize,
    filename_prefix: Option<&str>,
) -> Vec<PathBuf> {
    let norm_ext = ext.trim_start_matches('.').to_ascii_lowercase();
    let suffix = match norm_ext.as_str() {
        "jpg" | "jpeg" => ".jpg",
        "tif" | "tiff" => ".tif",
        _ => ".png",
    };

    let mut stem_counts: HashMap<String, usize> = HashMap::new();
    for s in all_scans {
        let st = Path::new(&s.rel_path)
            .file_stem()
            .and_then(|x| x.to_str())
            .unwrap_or(&s.filename)
            .to_string();
        *stem_counts.entry(st).or_insert(0) += 1;
    }

    let rel = Path::new(&scan.rel_path);
    let stem = rel
        .file_stem()
        .and_then(|x| x.to_str())
        .unwrap_or(&scan.filename);
    let base_stem = if stem_counts.get(stem).copied().unwrap_or(1) <= 1 {
        stem.to_string()
    } else {
        let ext_tag = rel
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or("img")
            .to_ascii_lowercase();
        let parent_str = rel
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or("")
            .replace(['/', '\\'], "__");
        if parent_str.is_empty() {
            format!("{stem}__{ext_tag}")
        } else {
            format!("{parent_str}__{stem}__{ext_tag}")
        }
    };

    let prefixed_stem = match filename_prefix.and_then(sanitize_filename_prefix) {
        Some(prefix) => format!("{prefix}_{base_stem}"),
        None => base_stem,
    };

    (1..=count)
        .map(|idx| output_dir.join(format!("{prefixed_stem}_{idx:02}{suffix}")))
        .collect()
}

pub fn export_scan_crops(
    scan: &ScanRecord,
    source_path: &Path,
    output_dir: &Path,
    all_scans: &[ScanRecord],
    fmt: &str,
    jpeg_quality: u8,
    post: ExportPostOptions,
) -> Result<Vec<String>, String> {
    fs::create_dir_all(output_dir).map_err(|e| e.to_string())?;
    let sorted_boxes = spatial_sort_boxes(scan.boxes.clone(), 0.35);
    let target_paths = build_crop_output_paths(
        scan,
        all_scans,
        output_dir,
        fmt,
        sorted_boxes.len(),
        post.filename_prefix.as_deref(),
    );

    if !sorted_boxes.is_empty() {
        let (rgb, meta) = decode_scan_rgb(source_path)?;
        for (box_obb, target_path) in sorted_boxes.iter().zip(target_paths.iter()) {
            let mut crop = crop_single_obb(&rgb, box_obb, scan.platen_rgb, scan.bezel_inset);
            if post.border_inset_px > 0 {
                crop = trim_border_inset(&crop, post.border_inset_px);
            }
            if post.auto_levels {
                apply_auto_levels(&mut crop);
            }
            if post.restore_color {
                apply_color_restore(&mut crop);
            }
            if post.sharpen {
                apply_gentle_unsharp(&mut crop, 0.35);
            }
            save_crop_with_metadata(
                &crop,
                target_path,
                &meta,
                fmt,
                jpeg_quality,
                post.exif_date.as_deref(),
            )?;
        }
    }

    let new_names: Vec<String> = target_paths
        .iter()
        .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(String::from))
        .collect();
    let new_set: HashSet<&String> = new_names.iter().collect();

    for old_name in &scan.exported_files {
        if !new_set.contains(old_name) {
            let stale = output_dir.join(old_name);
            let _ = fs::remove_file(stale);
        }
    }
    Ok(new_names)
}

pub fn select_scans_for_export(
    scans: &[ScanRecord],
    scope: &str,
    scan_ids: Option<&[String]>,
) -> Vec<ScanRecord> {
    if scope == "selected" {
        let set: HashSet<&str> = scan_ids
            .unwrap_or(&[])
            .iter()
            .map(String::as_str)
            .collect();
        return scans
            .iter()
            .filter(|s| set.contains(s.id.as_str()))
            .cloned()
            .collect();
    }
    if scope == "all" {
        return scans
            .iter()
            .filter(|s| {
                matches!(
                    s.status.as_str(),
                    STATUS_APPROVED | STATUS_EDITED | STATUS_READY
                )
            })
            .cloned()
            .collect();
    }
    scans
        .iter()
        .filter(|s| s.status == STATUS_APPROVED)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tiff_paths_and_roundtrip_icc() {
        let scan = ScanRecord {
            id: "s1".into(),
            filename: "scan_01.png".into(),
            rel_path: "scan_01.png".into(),
            source_path: None,
            size_bytes: 0,
            mtime_ns: 0,
            width: Some(16),
            height: Some(16),
            sha256: None,
            dpi: Some([300.0, 300.0]),
            has_icc: false,
            platen_rgb: [255, 255, 255],
            bezel_inset: [0; 4],
            status: STATUS_READY.into(),
            stage_detail: String::new(),
            error_message: None,
            generation: 0,
            user_locked: false,
            exported_files: Vec::new(),
            warnings: Vec::new(),
            boxes: Vec::new(),
        };
        let paths = build_crop_output_paths(&scan, std::slice::from_ref(&scan), Path::new("/tmp"), "tiff", 2, None);
        assert_eq!(paths[0], Path::new("/tmp/scan_01_01.tif"));
        assert_eq!(paths[1], Path::new("/tmp/scan_01_02.tif"));

        let dir = std::env::temp_dir().join("photo_cutter_exporter_test");
        let _ = fs::create_dir_all(&dir);
        let tiff_path = dir.join("roundtrip.tif");
        let crop = RgbImageBuf::new(32, 32, [120, 140, 160]);
        let meta = ScanMetadata {
            sha256: String::new(),
            width: 32,
            height: 32,
            dpi: None,
            has_icc: true,
            raw_png_phys: None,
            raw_png_iccp: None,
            raw_jpeg_app2_icc: Vec::new(),
            raw_icc_profile: Some(vec![0, 0, 2, 0, b'A', b'D', b'B', b'E']),
        };
        save_crop_with_metadata(&crop, &tiff_path, &meta, "tif", 95, None).unwrap();
        let (decoded, decoded_meta) = decode_scan_rgb(&tiff_path).unwrap();
        assert_eq!(decoded.width, 32);
        assert_eq!(decoded.height, 32);
        assert_eq!(decoded.get_rgb(0, 0), [120, 140, 160]);
        assert!(decoded_meta.has_icc);
        assert_eq!(
            decoded_meta.raw_icc_profile.as_deref(),
            Some(&[0, 0, 2, 0, b'A', b'D', b'B', b'E'][..])
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_color_restore_and_parallel_unsharp() {
        let mut faded = RgbImageBuf::new(16, 16, [200, 180, 100]);
        for x in 0..8u32 {
            faded.set_rgb(x, 0, [140, 120, 60]);
        }
        apply_color_restore(&mut faded);
        // Blue channel had range 60..100 (span 40), so 60 shifts toward 0 and 100 shifts toward 255
        assert!(faded.get_rgb(0, 0)[2] < 60);
        assert!(faded.get_rgb(15, 15)[2] > 100);

        let mut img = RgbImageBuf::new(5, 5, [100, 100, 100]);
        img.set_rgb(2, 2, [200, 200, 200]);
        apply_gentle_unsharp(&mut img, 0.35);
        assert!(img.get_rgb(2, 2)[0] > 200);
        assert_eq!(img.get_rgb(0, 0), [100, 100, 100]);
    }

    #[test]
    fn test_filename_prefix_sanitization_and_paths() {
        assert_eq!(sanitize_filename_prefix(""), None);
        assert_eq!(sanitize_filename_prefix("   ///:::*?\"<>|\x01  "), None);
        assert_eq!(
            sanitize_filename_prefix("  1994:Natal//Praia_  "),
            Some("1994_Natal_Praia".to_string())
        );

        let scan = ScanRecord {
            id: "s1".into(),
            filename: "Foto-01.png".into(),
            rel_path: "Foto-01.png".into(),
            source_path: None,
            size_bytes: 0,
            mtime_ns: 0,
            width: None,
            height: None,
            sha256: None,
            dpi: None,
            has_icc: false,
            platen_rgb: [255, 255, 255],
            bezel_inset: [0; 4],
            status: STATUS_READY.into(),
            stage_detail: String::new(),
            error_message: None,
            generation: 0,
            user_locked: false,
            exported_files: Vec::new(),
            warnings: Vec::new(),
            boxes: Vec::new(),
        };
        let prefixed = build_crop_output_paths(
            &scan,
            std::slice::from_ref(&scan),
            Path::new("/tmp"),
            "jpg",
            2,
            Some("1994-Natal"),
        );
        assert_eq!(prefixed[0], Path::new("/tmp/1994-Natal_Foto-01_01.jpg"));
        assert_eq!(prefixed[1], Path::new("/tmp/1994-Natal_Foto-01_02.jpg"));

        let blank_prefixed = build_crop_output_paths(
            &scan,
            std::slice::from_ref(&scan),
            Path::new("/tmp"),
            "jpg",
            1,
            Some("///"),
        );
        assert_eq!(blank_prefixed[0], Path::new("/tmp/Foto-01_01.jpg"));
    }

    #[test]
    fn test_normalize_exif_datetime_and_tiff_bytes() {
        assert_eq!(
            normalize_exif_datetime("1994-12-25").as_ref(),
            Some(b"1994:12:25 12:00:00\0")
        );
        assert_eq!(
            normalize_exif_datetime("1994:12:25 08:30:45").as_ref(),
            Some(b"1994:12:25 08:30:45\0")
        );
        assert_eq!(
            normalize_exif_datetime("1994-12-25 08:30:45").as_ref(),
            Some(b"1994:12:25 08:30:45\0")
        );
        assert_eq!(normalize_exif_datetime(""), None);
        assert_eq!(normalize_exif_datetime("1994-13-01"), None);
        assert_eq!(normalize_exif_datetime("1994-12-32"), None);
        assert_eq!(normalize_exif_datetime("1994-12-25 24:00:00"), None);
        assert_eq!(normalize_exif_datetime("not-a-date"), None);

        let dt = normalize_exif_datetime("1994-12-25").unwrap();
        let tiff = build_exif_tiff_bytes(&dt);
        assert_eq!(&tiff[0..8], b"MM\x00\x2a\x00\x00\x00\x08");
        assert_eq!(u16::from_be_bytes([tiff[8], tiff[9]]), 2);
        assert_eq!(u16::from_be_bytes([tiff[10], tiff[11]]), 0x0132);
        assert_eq!(u16::from_be_bytes([tiff[22], tiff[23]]), 0x8769);
        let exif_ifd_off = u32::from_be_bytes([tiff[30], tiff[31], tiff[32], tiff[33]]) as usize;
        assert_eq!(exif_ifd_off, 38);
        assert_eq!(u16::from_be_bytes([tiff[exif_ifd_off], tiff[exif_ifd_off + 1]]), 2);
        assert_eq!(u16::from_be_bytes([tiff[exif_ifd_off + 2], tiff[exif_ifd_off + 3]]), 0x9003);
        assert_eq!(u16::from_be_bytes([tiff[exif_ifd_off + 14], tiff[exif_ifd_off + 15]]), 0x9004);
        assert_eq!(&tiff[68..88], b"1994:12:25 12:00:00\0");
    }

    #[test]
    fn test_jpeg_and_png_exif_date_injection() {
        let dir = std::env::temp_dir().join(format!("photo_cutter_exif_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let crop = RgbImageBuf::new(24, 24, [100, 140, 180]);
        let icc = vec![0, 0, 2, 0, b'A', b'D', b'B', b'E'];
        let meta = ScanMetadata {
            sha256: String::new(),
            width: 24,
            height: 24,
            dpi: Some([300.0, 300.0]),
            has_icc: true,
            raw_png_phys: None,
            raw_png_iccp: None,
            raw_jpeg_app2_icc: Vec::new(),
            raw_icc_profile: Some(icc.clone()),
        };

        let jpg_path = dir.join("dated.jpg");
        save_crop_with_metadata(&crop, &jpg_path, &meta, "jpg", 92, Some("1994-12-25")).unwrap();
        let jpg_bytes = fs::read(&jpg_path).unwrap();
        assert_eq!(&jpg_bytes[0..4], &[0xFF, 0xD8, 0xFF, 0xE1]);
        let app1_len = u16::from_be_bytes([jpg_bytes[4], jpg_bytes[5]]) as usize;
        assert_eq!(&jpg_bytes[6..12], b"Exif\0\0");
        let tiff = &jpg_bytes[12..4 + app1_len];
        assert_eq!(&tiff[0..4], b"MM\x00\x2a");
        assert!(tiff.windows(20).any(|w| w == b"1994:12:25 12:00:00\0"));
        let (_dec_j, dec_j_meta) = decode_scan_rgb(&jpg_path).unwrap();
        assert_eq!(dec_j_meta.dpi, Some([300.0, 300.0]));
        assert_eq!(dec_j_meta.raw_icc_profile.as_deref(), Some(icc.as_slice()));

        let png_path = dir.join("dated.png");
        save_crop_with_metadata(&crop, &png_path, &meta, "png", 95, Some("1994-12-25 20:15:00")).unwrap();
        let png_bytes = fs::read(&png_path).unwrap();
        assert_eq!(&png_bytes[37..41], b"eXIf");
        let chunk_len = u32::from_be_bytes([png_bytes[33], png_bytes[34], png_bytes[35], png_bytes[36]]) as usize;
        let payload = &png_bytes[41..41 + chunk_len];
        assert_eq!(&payload[0..4], b"MM\x00\x2a");
        assert!(payload.windows(20).any(|w| w == b"1994:12:25 20:15:00\0"));
        let stored_crc = u32::from_be_bytes([
            png_bytes[41 + chunk_len],
            png_bytes[42 + chunk_len],
            png_bytes[43 + chunk_len],
            png_bytes[44 + chunk_len],
        ]);
        assert_eq!(stored_crc, crc32_ieee(&png_bytes[37..41 + chunk_len]));
        let (_dec_p, dec_p_meta) = decode_scan_rgb(&png_path).unwrap();
        assert!(dec_p_meta.dpi.is_some());
        assert_eq!(dec_p_meta.raw_icc_profile.as_deref(), Some(icc.as_slice()));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_replace_file_overwrites_existing() {
        let dir = std::env::temp_dir().join(format!("photo_cutter_replace_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let tmp = dir.join("tmp.part");
        let dst = dir.join("target.txt");
        fs::write(&dst, b"old-content").unwrap();
        fs::write(&tmp, b"new-content").unwrap();

        replace_file(&tmp, &dst).unwrap();
        assert!(!tmp.exists());
        assert_eq!(fs::read(&dst).unwrap(), b"new-content");

        let _ = fs::remove_dir_all(&dir);
    }
}
