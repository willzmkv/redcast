//! A synthetic scene (never a camera frame): room, shelf, window, frames and a faceless figure.
//! Shared by the UI prototype and the mock engine so they never fork the picture.

/// RGBA8 pixels, `w * h * 4` bytes. `soften` is the processed look (blurred background); `t` animates
/// the figure (seconds), `t = 0.0` is the still used by snapshots.
pub fn scene_rgba(w: u32, h: u32, soften: bool, t: f32) -> Vec<u8> {
    let mut out = vec![255u8; (w * h * 4) as usize];
    let (wf, hf) = (w as f32, h as f32);
    let sway = 0.012 * (t * 1.3).sin();
    let bob = 0.004 * (t * 2.1).sin();
    let k = if soften { 0.2 } else { 0.0 };
    let soft = |v: u8| ((v as f32) * (1.0 - k) + 52.0 * k) as u8;
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 / wf, y as f32 / hf);
            let mut c = [
                (0x3a as f32 * (1.0 - fy) + 0x1d as f32 * fy) as u8,
                (0x2c as f32 * (1.0 - fy) + 0x2a as f32 * fy) as u8,
                (0x36 as f32 * (1.0 - fy) + 0x35 as f32 * fy) as u8,
            ];
            if fy > 0.83 {
                c = [0x10, 0x16, 0x1c];
            }
            if (0.58..0.79).contains(&fx) && (0.13..0.55).contains(&fy) {
                c = [0xdd, 0x9c, 0x78];
            }
            if (0.27..0.37).contains(&fx) && (0.15..0.29).contains(&fy) {
                c = [0xc9, 0xa1, 0x5a];
            }
            if (0.39..0.47).contains(&fx) && (0.11..0.32).contains(&fy) {
                c = [0x5a, 0x7e, 0xa6];
            }
            if fx > 0.82 && ((fy - 0.58).abs() < 0.008 || (fy - 0.73).abs() < 0.008) {
                c = [0x7b, 0x6a, 0x74];
            }
            c = [soft(c[0]), soft(c[1]), soft(c[2])];
            let cx = 0.497 + sway;
            let fyb = fy - bob;
            let head = ((fx - cx) / 0.07).powi(2) + ((fyb - 0.46) / 0.155).powi(2) < 1.0;
            let neck = (fx - cx).abs() < 0.026 && (0.56..0.70).contains(&fyb);
            let dx = (fx - cx) / 0.23;
            let shoulders = fyb > 0.69 && dx.abs() < 1.0 && fyb > 0.69 + 0.28 * dx * dx * 0.55;
            let hair =
                ((fx - cx) / 0.075).powi(2) + ((fyb - 0.40) / 0.12).powi(2) < 1.0 && fyb < 0.43;
            if shoulders {
                c = [0x3b, 0x45, 0x60];
            }
            if neck {
                c = [0xc9, 0x95, 0x78];
            }
            if head {
                c = [0xd9, 0xa9, 0x8c];
            }
            if hair {
                c = [0x2a, 0x1d, 0x1a];
            }
            let i = ((y * w + x) * 4) as usize;
            out[i] = c[0];
            out[i + 1] = c[1];
            out[i + 2] = c[2];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_is_exact_and_alpha_is_opaque() {
        let p = scene_rgba(64, 36, true, 0.0);
        assert_eq!(p.len(), 64 * 36 * 4);
        assert!(p.chunks(4).all(|px| px[3] == 255));
    }

    #[test]
    fn deterministic_and_animated() {
        assert_eq!(scene_rgba(64, 36, true, 1.0), scene_rgba(64, 36, true, 1.0));
        assert_ne!(scene_rgba(64, 36, true, 0.0), scene_rgba(64, 36, true, 2.0));
        assert_ne!(
            scene_rgba(64, 36, true, 0.0),
            scene_rgba(64, 36, false, 0.0)
        );
    }
}
