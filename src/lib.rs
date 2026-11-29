pub mod cv;
pub mod detector;
pub mod domain;
pub mod exporter;
pub mod orientation;
pub mod session;

#[cfg(test)]
mod tests {
    use crate::cv::{min_area_rect_from_points, warp_affine_rgb, RgbImageBuf};
    use crate::detector::detect_scan_obbs;
    use crate::domain::{normalize_angle_rect, obb_to_corners, spatial_sort_boxes, PhotoOBB};
    use crate::exporter::crop_single_obb;

    #[test]
    fn test_obb_canonicalization_and_corners() {
        let (w, h, theta) = normalize_angle_rect(80.0, 50.0, 50.0);
        assert!((-45.0..=45.0).contains(&theta));
        assert!((w - 50.0).abs() < 1e-6);
        assert!((h - 80.0).abs() < 1e-6);

        let obb = PhotoOBB {
            id: "box_01".to_string(),
            cx: 50.0,
            cy: 50.0,
            w: 40.0,
            h: 20.0,
            theta_deg: 0.0,
            rot90: 0,
            confidence: 1.0,
            warnings: vec![],
        };
        let corners = obb_to_corners(&obb);
        assert!((corners[0][0] - 30.0).abs() < 1e-6);
        assert!((corners[0][1] - 40.0).abs() < 1e-6);
        assert!((corners[2][0] - 70.0).abs() < 1e-6);
        assert!((corners[2][1] - 60.0).abs() < 1e-6);
    }

    #[test]
    fn test_min_area_rect_and_spatial_sort() {
        let pts = vec![[10.0, 20.0], [110.0, 20.0], [110.0, 80.0], [10.0, 80.0]];
        let (cx, cy, w, h, theta) = min_area_rect_from_points(&pts);
        assert!((cx - 60.0).abs() < 1.0);
        assert!((cy - 50.0).abs() < 1.0);
        assert!((w - 100.0).abs() < 1.0);
        assert!((h - 60.0).abs() < 1.0);
        assert!(theta.abs() < 1.0);

        let b1 = PhotoOBB {
            id: "b1".into(),
            cx: 300.0,
            cy: 100.0,
            w: 50.0,
            h: 50.0,
            theta_deg: 0.0,
            rot90: 0,
            confidence: 1.0,
            warnings: vec![],
        };
        let b2 = PhotoOBB {
            id: "b2".into(),
            cx: 100.0,
            cy: 105.0,
            w: 50.0,
            h: 50.0,
            theta_deg: 0.0,
            rot90: 0,
            confidence: 1.0,
            warnings: vec![],
        };
        let sorted = spatial_sort_boxes(vec![b1, b2], 0.35);
        assert_eq!(sorted[0].id, "b2");
        assert_eq!(sorted[1].id, "b1");
    }

    #[test]
    fn test_synthetic_scan_detection_and_crop() {
        let mut img = RgbImageBuf::new(400, 300, [248, 248, 248]);
        for y in 40..140 {
            for x in 40..160 {
                let off = (y * 400 + x) * 3;
                img.data[off] = 40;
                img.data[off + 1] = 90;
                img.data[off + 2] = 180;
            }
        }
        for y in 160..260 {
            for x in 220..350 {
                let off = (y * 400 + x) * 3;
                img.data[off] = 190;
                img.data[off + 1] = 60;
                img.data[off + 2] = 50;
            }
        }
        let (boxes, platen, bezel, warnings) = detect_scan_obbs(&img, None, 400, 24);
        assert!(warnings.is_empty(), "warnings={warnings:?} boxes={boxes:?}");
        assert_eq!(boxes.len(), 2);

        let cropped = crop_single_obb(&img, &boxes[0], platen, bezel);
        assert!(cropped.width >= 100 && cropped.height >= 80);

        let warped = warp_affine_rgb(&img, &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0], 50, 50, false, true, [255, 255, 255]);
        assert_eq!(warped.width, 50);
        assert_eq!(warped.height, 50);
    }

    #[test]
    #[ignore = "requires local ONNX Runtime and SAM 2.1 weights"]
    fn test_onnx_sam2_and_orientation_sessions() {
        let mut sam = crate::detector::load_sam_sessions(None).expect("load SAM 2.1 sessions");
        let mut orient = crate::orientation::load_orientation_session(None)
            .expect("load orientation session");

        let mut img = RgbImageBuf::new(400, 300, [248, 248, 248]);
        for y in 40..140 {
            for x in 40..160 {
                let off = (y * 400 + x) * 3;
                img.data[off] = 40;
                img.data[off + 1] = 90;
                img.data[off + 2] = 180;
            }
        }
        let (boxes, _platen, _bezel, warnings) = detect_scan_obbs(&img, Some(&mut sam), 400, 24);
        assert!(warnings.is_empty());
        assert!(!boxes.is_empty());

        let oriented = crate::orientation::orient_scan_boxes(&img, boxes, Some(&mut orient), 1.0, 1.0);
        assert!(!oriented.is_empty());
    }

    #[test]
    fn test_export_post_processing_and_lanczos3() {
        let mut img = RgbImageBuf::new(64, 64, [120, 130, 140]);
        for y in 10..54 {
            for x in 10..54 {
                img.set_rgb(x, y, [40, 80, 190]);
            }
        }
        // Lanczos3 deskew with border_replicate=true
        let warped = warp_affine_rgb(
            &img,
            &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            64,
            64,
            true,
            true,
            [255, 255, 255],
        );
        assert_eq!(warped.get_rgb(32, 32), [40, 80, 190]);

        let mut trimmed = crate::exporter::trim_border_inset(&warped, 4);
        assert_eq!((trimmed.width, trimmed.height), (56, 56));
        crate::exporter::apply_auto_levels(&mut trimmed);
        crate::exporter::apply_gentle_unsharp(&mut trimmed, 0.35);
        assert_eq!(trimmed.data.len(), 56 * 56 * 3);
    }

    #[test]
    fn test_narrow_gutter_split_and_dark_top_edge() {
        // Two dark photos separated by a 2px white gutter + touching y=0
        let mut img = RgbImageBuf::new(400, 500, [252, 252, 252]);
        for y in 0..190 {
            for x in 10..390 {
                img.set_rgb(x, y, [40, 60, 90]);
            }
        }
        // 2px pure-white gutter at y=190..192
        for y in 192..380 {
            for x in 10..390 {
                img.set_rgb(x, y, [70, 45, 50]);
            }
        }
        let (boxes, _platen, bezel, _warnings) = detect_scan_obbs(&img, None, 500, 24);
        assert_eq!(bezel[0], 0, "dark photo touching y=0 must not be masked as lid bezel");
        assert_eq!(boxes.len(), 2, "2px white gutter must split into 2 separate photos");
    }

    #[test]
    fn test_tighten_obb_strips_sliver_preserves_sky() {
        // 300x200 image: photo at x=30..270, y=30..170; inside photo, left 25% (x=30..90) is white sky
        let mut img = RgbImageBuf::new(300, 200, [252, 252, 252]);
        for y in 30..170 {
            for x in 90..270 {
                img.set_rgb(x, y, [50, 90, 140]);
            }
        }
        let lab = crate::cv::image_rgb_to_lab_cv8(&img);
        let bg = vec![[253.0f32, 128.0, 128.0]];
        // Box has 8px white sliver on top, bottom, right; left starts at x=30 (25% white sky inside)
        let tightened = crate::cv::tighten_obb_to_photo_edges(
            &lab,
            &bg,
            300,
            200,
            (154.0, 100.0, 248.0, 156.0, 0.0),
        );
        // Top/bottom 8px slivers trimmed (~140 -> ~138), left sky NOT trimmed (x0 stays ~30)
        assert!(tightened.3 <= 142.0, "top/bottom white slivers must be trimmed, got h={}", tightened.3);
        let x0 = tightened.0 - tightened.2 * 0.5;
        assert!(x0 <= 32.0, "real 25% white sky must be preserved, got x0={x0}");
    }

    #[test]
    fn test_fit_obb_angle_recovers_straight_and_tilted() {
        // 1. Straight 0° photo with wrong +1.8° initial guess -> must snap to 0.0°
        let mut img = RgbImageBuf::new(300, 300, [252, 252, 252]);
        for y in 60..240 {
            for x in 50..250 {
                img.set_rgb(x, y, [50, 70, 120]);
            }
        }
        let lab = crate::cv::image_rgb_to_lab_cv8(&img);
        let bg = vec![[253.0f32, 128.0, 128.0]];
        let fitted = crate::cv::fit_obb_angle_from_platen_edges(&lab, &bg, 300, 300, (150.0, 150.0, 200.0, 180.0, 1.8));
        assert!(fitted.4.abs() < 0.05, "straight photo must snap to 0°, got {}", fitted.4);

        // 2. Photo rotated +3.0° CW with 0.0° initial guess -> must recover ~+3.0°
        let mut img2 = RgbImageBuf::new(300, 300, [252, 252, 252]);
        let rad = 3.0f64.to_radians();
        let (ct, st) = (rad.cos(), rad.sin());
        for y in 0..300 {
            for x in 0..300 {
                let dx = x as f64 - 150.0;
                let dy = y as f64 - 150.0;
                let u = dx * ct + dy * st;
                let v = -dx * st + dy * ct;
                if u.abs() <= 90.0 && v.abs() <= 70.0 {
                    img2.set_rgb(x, y, [80, 60, 50]);
                }
            }
        }
        let lab2 = crate::cv::image_rgb_to_lab_cv8(&img2);
        let fitted2 = crate::cv::fit_obb_angle_from_platen_edges(&lab2, &bg, 300, 300, (150.0, 150.0, 180.0, 140.0, 0.0));
        assert!((fitted2.4 - 3.0).abs() <= 0.35, "3° CW photo must recover ~+3°, got {}", fitted2.4);
    }

    #[test]
    fn test_trim_fullres_white_slivers_strips_thin_edge_keeps_frame() {
        // 400x400 image: dark photo at x=20..380, y=20..380, with a 6px white sliver on top (y=14..20)
        // and a 40px white sky/frame on left (x=20..60)
        let mut img = RgbImageBuf::new(400, 400, [255, 255, 255]);
        for y in 20..380 {
            for x in 60..380 {
                img.set_rgb(x, y, [50, 70, 100]);
            }
        }
        // Box includes 6px white sliver on top (y=14..380) and 40px white sky on left (x=20..380)
        let trimmed = crate::cv::trim_fullres_white_slivers(
            &img,
            [255, 255, 255],
            (200.0, 197.0, 360.0, 366.0, 0.0),
        );
        let y0 = trimmed.1 - trimmed.3 * 0.5;
        let x0 = trimmed.0 - trimmed.2 * 0.5;
        assert!(y0 >= 20.0 && y0 <= 23.0, "6px top white sliver must be trimmed to y0~21, got {y0}");
        assert!((x0 - 20.0).abs() <= 1.0, "40px white sky/frame must be preserved, got x0={x0}");
    }

    #[test]
    fn test_dark_platen_white_bordered_photos() {
        // Dark/black scanner platen RGB(16, 16, 16) with 2 white-bordered photos (one rotated ~6 deg)
        let mut img = RgbImageBuf::new(500, 400, [16, 16, 16]);

        // Photo 1: axis-aligned white border RGB(245, 245, 245) + colorful center
        for y in 40..170 {
            for x in 40..200 {
                let is_border = !(52..158).contains(&y) || !(52..188).contains(&x);
                let rgb = if is_border { [245, 245, 245] } else { [40, 100, 180] };
                img.set_rgb(x, y, rgb);
            }
        }

        // Photo 2: rotated ~6 deg white border RGB(245, 245, 245) + colorful center
        let rad = 6.0f64.to_radians();
        let (ct, st) = (rad.cos(), rad.sin());
        let (cx2, cy2) = (355.0, 265.0);
        for y in 0..400u32 {
            for x in 0..500u32 {
                let dx = x as f64 - cx2;
                let dy = y as f64 - cy2;
                let u = dx * ct + dy * st;
                let v = -dx * st + dy * ct;
                if u.abs() <= 80.0 && v.abs() <= 60.0 {
                    let is_border = u.abs() > 68.0 || v.abs() > 48.0;
                    let rgb = if is_border { [245, 245, 245] } else { [190, 70, 50] };
                    img.set_rgb(x, y, rgb);
                }
            }
        }

        let (bg_centers, platen_rgb) = crate::cv::estimate_scan_background_lab(&img);
        assert!(
            bg_centers[0][0] < 35.0,
            "expected dark platen L < 35, got {} (platen_rgb={platen_rgb:?})",
            bg_centers[0][0]
        );

        let (cleaned, bezel) = crate::cv::mask_scanner_lid_borders(&img, platen_rgb);
        assert_eq!(bezel, [0, 0, 0, 0]);
        let (proposals, _lab) = crate::cv::propose_foreground_rects(&cleaned, &bg_centers, 0.012, 0.90);
        assert_eq!(proposals.len(), 2, "expected 2 white-bordered photo proposals, got {proposals:?}");
    }

    #[test]
    fn test_rejects_low_solidity_debris_keeps_tilted_photo() {
        let mut img = RgbImageBuf::new(400, 300, [250, 250, 250]);

        // Thin L-shaped wispy debris (~5px thick, spanning 110x110 -> ~1075 px vs ~12100 OBB area)
        for y in 30..35 {
            for x in 30..140 {
                img.set_rgb(x, y, [70, 70, 70]);
            }
        }
        for y in 35..140 {
            for x in 30..35 {
                img.set_rgb(x, y, [70, 70, 70]);
            }
        }

        // Real tilted photo (~14 deg)
        let rad = 14.0f64.to_radians();
        let (ct, st) = (rad.cos(), rad.sin());
        for y in 0..300u32 {
            for x in 0..400u32 {
                let dx = x as f64 - 270.0;
                let dy = y as f64 - 170.0;
                let u = dx * ct + dy * st;
                let v = -dx * st + dy * ct;
                if u.abs() <= 65.0 && v.abs() <= 45.0 {
                    img.set_rgb(x, y, [50, 95, 165]);
                }
            }
        }

        let (bg_centers, _platen_rgb) = crate::cv::estimate_scan_background_lab(&img);
        let (proposals, _lab) = crate::cv::propose_foreground_rects(&img, &bg_centers, 0.012, 0.90);
        assert_eq!(proposals.len(), 1, "expected wispy L-debris rejected and 1 tilted photo kept, got {proposals:?}");
        assert!((proposals[0].0 - 270.0).abs() < 5.0 && (proposals[0].1 - 170.0).abs() < 5.0);
    }
}
