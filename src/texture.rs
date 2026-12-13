//! The texture of a converted sprite (`--texture`, recipe `"texture": true`): the sprite's own pixels,
//! with its outline and background replaced by the nearest body colour, so the planar projection from
//! the sprite camera can streak edge pixels down the sides without streaking the black outline.

use crate::sprite::{outline_mask_dark, Sprite};

pub struct Texture {
    pub w: usize,
    pub h: usize,
    /// Row-major from the top row, like the sprite.
    pub px: Vec<[u8; 3]>,
    /// Mean colour of the body pixels (the material's `Kd`).
    pub average: [u8; 3],
}

/// Side faces never take pixels with max(r, g, b) at or below max(outline_dark, this).
pub const SIDE_DARK: u8 = 40;

/// The texture png: a 2-wide atlas, `2 * sprite w` x `sprite h`. Left half = `texture_of` (front and back
/// faces). Right half = the side copy: like the left, but every near-black pixel (max(r, g, b) <=
/// max(outline_dark, SIDE_DARK), lines drawn inside the picture too) is refilled from the nearest other
/// body colour with the same ring fill, so side faces do not streak black lines. When nothing but
/// near-black is left, the side half is the front half.
pub fn atlas_of(s: &Sprite, outline_dark: u8) -> Texture {
    let front = texture_of(s, outline_dark);
    let (w, h) = (s.w, s.h);
    let line = outline_mask_dark(s, outline_dark);
    let lim = outline_dark.max(SIDE_DARK);
    let mut filled: Vec<bool> =
        (0..w * h).map(|i| s.px[i][3] > 0 && !line[i] && s.px[i][0].max(s.px[i][1]).max(s.px[i][2]) > lim).collect();
    let side = if filled.iter().any(|&f| f) {
        let mut px: Vec<[u8; 3]> = s.px.iter().map(|p| [p[0], p[1], p[2]]).collect();
        ring_fill(w, h, &mut px, &mut filled);
        px
    } else {
        front.px.clone()
    };
    let mut px = Vec::with_capacity(2 * w * h);
    for y in 0..h {
        px.extend_from_slice(&front.px[y * w..(y + 1) * w]);
        px.extend_from_slice(&side[y * w..(y + 1) * w]);
    }
    Texture { w: 2 * w, h, px, average: front.average }
}

/// A side face: its normal is more than 45 degrees away from the camera axis (y).
pub fn is_side(n: [f64; 3]) -> bool {
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    l > 0.0 && n[1].abs() < std::f64::consts::FRAC_1_SQRT_2 * l
}

/// A picture UV (`planar_uv`) into the atlas half: left for front/back, right for side faces. u stays
/// inside its half (a hair short of the half's right edge), so nearest sampling never reads the other half.
pub fn atlas_uv(uv: [f64; 2], side: bool, sprite_w: usize) -> [f64; 2] {
    let w = sprite_w as f64;
    let x = (uv[0] * w).clamp(0.0, w - 1e-3) + if side { w } else { 0.0 };
    [x / (2.0 * w), uv[1]]
}

/// Fill order for a pixel's neighbours: the four sides first (nearer), then the corners.
const NB8: [(i32, i32); 8] = [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)];

/// Body = opaque and not on the outline (`outline_mask_dark(s, outline_dark)`: black, or with
/// `outline_dark` above 0 the dark border). Body pixels keep their colour; every other pixel takes
/// the colour of its nearest body pixel, grown out one ring at a time (each ring reads only the rings
/// before it; per pixel the first filled neighbour in `NB8` order wins), so the result does not depend
/// on the visiting order.
pub fn texture_of(s: &Sprite, outline_dark: u8) -> Texture {
    let (w, h) = (s.w, s.h);
    let line = outline_mask_dark(s, outline_dark);
    let mut filled: Vec<bool> = (0..w * h).map(|i| s.px[i][3] > 0 && !line[i]).collect();
    let mut px: Vec<[u8; 3]> = s.px.iter().map(|p| [p[0], p[1], p[2]]).collect();
    let average = mean(px.iter().zip(&filled).filter(|(_, &f)| f).map(|(p, _)| *p))
        .or_else(|| mean(s.px.iter().filter(|p| p[3] > 0).map(|p| [p[0], p[1], p[2]])))
        .unwrap_or([128, 128, 128]);
    if !filled.iter().any(|&f| f) {
        return Texture { w, h, px: vec![average; w * h], average };
    }
    ring_fill(w, h, &mut px, &mut filled);
    Texture { w, h, px, average }
}

/// Grows the `filled` pixels' colours into the others, one ring at a time (see `texture_of`).
fn ring_fill(w: usize, h: usize, px: &mut [[u8; 3]], filled: &mut [bool]) {
    loop {
        let mut ring: Vec<(usize, [u8; 3])> = Vec::new();
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let i = x as usize + y as usize * w;
                if filled[i] {
                    continue;
                }
                let src = NB8.iter().find_map(|&(dx, dy)| {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                        return None;
                    }
                    let j = nx as usize + ny as usize * w;
                    if filled[j] { Some(px[j]) } else { None }
                });
                if let Some(c) = src {
                    ring.push((i, c));
                }
            }
        }
        if ring.is_empty() {
            break;
        }
        for (i, c) in ring {
            px[i] = c;
            filled[i] = true;
        }
    }
}

fn mean(it: impl Iterator<Item = [u8; 3]>) -> Option<[u8; 3]> {
    let (mut n, mut sum) = (0u64, [0u64; 3]);
    for p in it {
        n += 1;
        for k in 0..3 {
            sum[k] += p[k] as u64;
        }
    }
    if n == 0 {
        return None;
    }
    Some(sum.map(|v| ((v * 2 + n) / (2 * n)) as u8))
}

/// Planar UV from the sprite camera, in the converted mesh's own space (x right, z up, `w` x `h`
/// voxels = the whole picture): u = x / w, v = z / h, i.e. u = px / sprite w and v = 1 - py / sprite h
/// for a sprite pixel (px, py) counted from the top left. Clamped to [0, 1] (smoothing may poke a
/// vertex a hair past the picture edge).
pub fn planar_uv(p: [f64; 3], w: f64, h: f64) -> [f64; 2] {
    [(p[0] / w).clamp(0.0, 1.0), (p[2] / h).clamp(0.0, 1.0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `.` transparent, `k` black, `r` red, `b` blue, `d` dark grey (20, 20, 20).
    fn sp(rows: &[&str]) -> Sprite {
        let (w, h) = (rows[0].len(), rows.len());
        let mut px = Vec::new();
        for r in rows {
            for c in r.chars() {
                px.push(match c {
                    '.' => [0, 0, 0, 0],
                    'k' => [0, 0, 0, 255],
                    'r' => [200, 0, 0, 255],
                    'b' => [0, 0, 200, 255],
                    'd' => [20, 20, 20, 255],
                    _ => panic!("{c}"),
                });
            }
        }
        Sprite { w, h, px }
    }

    const R: [u8; 3] = [200, 0, 0];
    const B: [u8; 3] = [0, 0, 200];

    #[test]
    fn outline_and_background_take_the_nearest_body_colour() {
        let s = sp(&["......", ".kkkk.", ".krbk.", ".kkkk.", "......"]);
        let t = texture_of(&s, 0);
        assert_eq!((t.w, t.h), (6, 5));
        // body pixels unchanged
        assert_eq!(t.px[2 + 2 * 6], R);
        assert_eq!(t.px[3 + 2 * 6], B);
        // no black and no untouched background anywhere
        assert!(t.px.iter().all(|&p| p == R || p == B), "{:?}", t.px);
        // left half grows red, right half blue
        assert_eq!(t.px[0 + 2 * 6], R);
        assert_eq!(t.px[5 + 2 * 6], B);
        assert_eq!(t.px[0], R);
        assert_eq!(t.px[5 + 4 * 6], B);
        assert_eq!(t.average, [100, 0, 100]);
    }

    #[test]
    fn inner_black_lines_stay() {
        // a separator run between two colours is drawn detail, not outline
        let s = sp(&[".kkkkk.", ".krkbk.", ".kkkkk."]);
        let t = texture_of(&s, 0);
        assert_eq!(t.px[3 + 7], [0, 0, 0]);
        assert_eq!(t.px[1 + 7], R);
        assert_eq!(t.px[5 + 7], B);
    }

    #[test]
    fn dark_outline_goes_with_outline_dark() {
        let s = sp(&["dddd", "drrd", "dddd"]);
        assert_eq!(texture_of(&s, 0).px[0], [20, 20, 20]);
        let t = texture_of(&s, 30);
        assert!(t.px.iter().all(|&p| p == R));
        assert_eq!(t.average, R);
    }

    #[test]
    fn fill_is_deterministic_and_total() {
        let s = sp(&["r.......", "........", "......b.", "........"]);
        let a = texture_of(&s, 0);
        let b = texture_of(&s, 0);
        assert_eq!(a.px, b.px);
        assert_eq!(a.px[7 + 3 * 8], B);
        assert_eq!(a.px[1 + 8], R);
        // nothing opaque: the whole texture is grey
        let e = texture_of(&sp(&["..", ".."]), 0);
        assert!(e.px.iter().all(|&p| p == [128, 128, 128]));
        // only outline: mean of the opaque pixels
        let k = texture_of(&sp(&["kk", "kk"]), 0);
        assert!(k.px.iter().all(|&p| p == [0, 0, 0]));
    }

    #[test]
    fn atlas_side_half_has_no_dark_lines() {
        // red | inner black line | blue, outlined
        let s = sp(&[".kkkkk.", ".krkbk.", ".kkkkk."]);
        let a = atlas_of(&s, 0);
        assert_eq!((a.w, a.h), (14, 3));
        // left half = the front texture
        let f = texture_of(&s, 0);
        for y in 0..3 {
            assert_eq!(a.px[y * 14..y * 14 + 7], f.px[y * 7..y * 7 + 7]);
        }
        assert_eq!(a.px[3 + 14], [0, 0, 0]);
        // right half: the line is refilled (from the left, red, first in fill order)
        assert_eq!(a.px[7 + 3 + 14], R);
        assert!(a.px.iter().skip(7).step_by(1).enumerate().all(|(k, p)| (k + 7) % 14 < 7 || *p == R || *p == B));
        // dark grey (20) counts as near-black for the side; with nothing else left, side = front
        let d = sp(&["kkkk", "kddk", "kkkk"]);
        let ad = atlas_of(&d, 0);
        assert_eq!(ad.px[4 + 1 + 8], ad.px[1 + 8]);
        assert_eq!(atlas_of(&s, 0).px, a.px);
    }

    #[test]
    fn side_faces_and_atlas_uv() {
        assert!(!is_side([0.0, -1.0, 0.0]));
        assert!(!is_side([0.3, 1.0, 0.2]));
        assert!(is_side([1.0, 0.0, 0.0]));
        assert!(is_side([0.0, 0.5, 1.0]));
        assert!(!is_side([0.0, 0.0, 0.0]));
        assert_eq!(atlas_uv([0.0, 0.3], false, 8), [0.0, 0.3]);
        assert_eq!(atlas_uv([0.0, 0.3], true, 8), [0.5, 0.3]);
        assert_eq!(atlas_uv([0.25, 1.0], true, 8), [0.625, 1.0]);
        // the right edge stays inside its half for nearest sampling
        let e = atlas_uv([1.0, 0.0], false, 8)[0];
        assert!(e < 0.5 && (e * 16.0).floor() == 7.0);
        let e = atlas_uv([1.0, 0.0], true, 8)[0];
        assert!(e < 1.0 && (e * 16.0).floor() == 15.0);
    }

    #[test]
    fn uv_maps_the_picture_corners() {
        assert_eq!(planar_uv([0.0, 5.0, 0.0], 64.0, 32.0), [0.0, 0.0]);
        assert_eq!(planar_uv([64.0, -3.0, 32.0], 64.0, 32.0), [1.0, 1.0]);
        assert_eq!(planar_uv([16.0, 0.0, 8.0], 64.0, 32.0), [0.25, 0.25]);
        assert_eq!(planar_uv([-0.01, 0.0, 32.5], 64.0, 32.0), [0.0, 1.0]);
    }
}
