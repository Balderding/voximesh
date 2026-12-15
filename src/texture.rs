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

/// Where the atlas sits in the written picture, and so where a picture UV goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub sprite_w: usize,
    pub sprite_h: usize,
    /// Written texels per atlas pixel (whole, nearest).
    pub k: usize,
    pub tex_w: usize,
    pub tex_h: usize,
    /// A square RGBA picture for a game (`--texture-square`); else the bare atlas as RGB.
    pub square: bool,
}

impl Layout {
    /// The bare atlas: `2 * w` x `h`.
    pub fn atlas(w: usize, h: usize) -> Layout {
        Layout { sprite_w: w, sprite_h: h, k: 1, tex_w: 2 * w, tex_h: h, square: false }
    }

    /// A `side` x `side` picture with the atlas in its top left corner, enlarged by the largest whole factor
    /// that fits (a 32 px sprite in 256: its 64 x 32 atlas x 4 = 256 x 128, the top half). `side` is a power
    /// of two from 16 to 4096.
    pub fn square(w: usize, h: usize, side: usize) -> Result<Layout, String> {
        if !side.is_power_of_two() || !(16..=4096).contains(&side) {
            return Err(format!("texture: square size {side} is not a power of two from 16 to 4096"));
        }
        let k = side / (2 * w).max(h).max(1);
        if k == 0 || w == 0 || h == 0 {
            return Err(format!("texture: the {}x{h} atlas of a {w}x{h} sprite does not fit {side}x{side}", 2 * w));
        }
        Ok(Layout { sprite_w: w, sprite_h: h, k, tex_w: side, tex_h: side, square: true })
    }

    /// A picture UV (`planar_uv`, v up) into the written picture: the left atlas half for front and back
    /// faces, the right half for side faces. Exact (every texel at its own width on a face), but the right edge
    /// and the foot stay a hair (1/1000 atlas pixel) inside, so nearest sampling (the glb sampler, uwr's texel
    /// fetch) at a face corner never reads the other half or past the atlas. Pulling corners half a texel
    /// inside, for linear sampling, squeezed the picture by up to a texel across a face.
    pub fn uv(&self, uv: [f64; 2], side: bool) -> [f64; 2] {
        let (w, h, k) = (self.sprite_w as f64, self.sprite_h as f64, self.k as f64);
        let x = (uv[0] * w).clamp(0.0, w - 1e-3) + if side { w } else { 0.0 };
        if self.k == 1 && self.tex_h == self.sprite_h {
            return [x / self.tex_w as f64, uv[1]];
        }
        let down = ((1.0 - uv[1]) * h).clamp(0.0, h - 1e-3);
        [x * k / self.tex_w as f64, 1.0 - down * k / self.tex_h as f64]
    }

    /// The written picture's pixels from the atlas (`atlas_of`): enlarged `k` times; past the atlas (square
    /// pictures) its last column and row go on, so nothing unpainted can bleed in.
    pub fn pixels(&self, atlas: &Texture) -> Vec<[u8; 3]> {
        let mut px = Vec::with_capacity(self.tex_w * self.tex_h);
        for y in 0..self.tex_h {
            let sy = (y / self.k).min(atlas.h - 1);
            for x in 0..self.tex_w {
                px.push(atlas.px[(x / self.k).min(atlas.w - 1) + sy * atlas.w]);
            }
        }
        px
    }

    /// The PNG file: the bare atlas as 8-bit RGB, a square picture as 8-bit RGBA (opaque everywhere).
    pub fn png(&self, atlas: &Texture) -> Vec<u8> {
        let px = self.pixels(atlas);
        if self.square {
            let rgba: Vec<[u8; 4]> = px.iter().map(|p| [p[0], p[1], p[2], 255]).collect();
            crate::png::png_encode_rgba(self.tex_w, self.tex_h, &rgba)
        } else {
            crate::png::png_encode_rgb(self.tex_w, self.tex_h, &px)
        }
    }

    /// The OBJ header line that says what the texture file is.
    pub fn describe(&self, name: &str) -> String {
        if self.square {
            format!(
                "texture: {name} {}x{} RGBA = sprite pixels x{}, planar from the front, nearest; atlas {}x{} in the top left (left half front and back, right half sides)",
                self.tex_w,
                self.tex_h,
                self.k,
                2 * self.sprite_w * self.k,
                self.sprite_h * self.k
            )
        } else {
            format!("texture: {name} = sprite pixels, planar from the front, nearest")
        }
    }
}

/// Fill order for a pixel's neighbours: the four sides first (nearer), then the corners.
const NB8: [(i32, i32); 8] = [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)];

/// Body = opaque and not on the outline (`outline_mask_dark(s, outline_dark)`: black, or with
/// `outline_dark` above 0 the dark border). Body pixels keep their colour; every other pixel takes
/// the colour of its nearest body pixel, grown out one ring at a time (each ring reads only the rings
/// before it; per pixel the first filled neighbour in `NB8` order wins), so the result does not depend
/// on the visiting order. Lines drawn inside the body (black separator runs, or pixels at or below
/// `outline_dark`) keep their colour but do not grow: else a black wedge grows from a line into the
/// background beside it (pile of bones 204 at 32 px), which front faces past the body edge show.
pub fn texture_of(s: &Sprite, outline_dark: u8) -> Texture {
    let (w, h) = (s.w, s.h);
    let line = outline_mask_dark(s, outline_dark);
    let body: Vec<bool> = (0..w * h).map(|i| s.px[i][3] > 0 && !line[i]).collect();
    let mut px: Vec<[u8; 3]> = s.px.iter().map(|p| [p[0], p[1], p[2]]).collect();
    let average = mean(px.iter().zip(&body).filter(|(_, &f)| f).map(|(p, _)| *p))
        .or_else(|| mean(s.px.iter().filter(|p| p[3] > 0).map(|p| [p[0], p[1], p[2]])))
        .unwrap_or([128, 128, 128]);
    if !body.iter().any(|&f| f) {
        return Texture { w, h, px: vec![average; w * h], average };
    }
    let drawn_line = |i: usize| s.px[i][0].max(s.px[i][1]).max(s.px[i][2]) <= outline_dark;
    let mut filled: Vec<bool> = (0..w * h).map(|i| body[i] && !drawn_line(i)).collect();
    if !filled.iter().any(|&f| f) {
        filled = body.clone(); // nothing but lines: they are the colour
    }
    let keep: Vec<bool> = (0..w * h).map(|i| body[i] && !filled[i]).collect();
    ring_fill(w, h, &mut px, &mut filled);
    for i in (0..w * h).filter(|&i| keep[i]) {
        px[i] = [s.px[i][0], s.px[i][1], s.px[i][2]];
    }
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
        // but it is not a colour to grow: the outline above and below it, and the background, take body colours
        assert!(t.px.iter().enumerate().all(|(i, &p)| i == 3 + 7 || p == R || p == B), "{:?}", t.px);
        // an inner line next to the background (pile of bones 204 at 32 px: a black wedge grew into the gap)
        let s = sp(&["rrkbb", "rrkbb", ".....", "....."]);
        let t = texture_of(&s, 0);
        assert_eq!((t.px[2], t.px[2 + 5]), ([0, 0, 0], [0, 0, 0]));
        assert!(t.px[10..].iter().all(|&p| p == R || p == B), "{:?}", t.px);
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
        let l = Layout::atlas(8, 4);
        assert_eq!((l.tex_w, l.tex_h, l.k, l.square), (16, 4, 1, false));
        // inside the picture: the plain mapping, bit for bit
        assert_eq!(l.uv([0.25, 0.3], false), [0.125, 0.3]);
        assert_eq!(l.uv([0.25, 0.3], true), [0.625, 0.3]);
        assert_eq!(l.uv([0.7, 0.85], true), [(0.7 * 8.0 + 8.0) / 16.0, 0.85]);
        // at the border: exact, but for the right edge, a hair short so nearest sampling stays in its half
        assert_eq!(l.uv([0.0, 0.0], false), [0.0, 0.0]);
        assert_eq!(l.uv([0.0, 0.5], true), [0.5, 0.5]);
        assert_eq!(l.uv([1.0, 1.0], false), [(8.0 - 1e-3) / 16.0, 1.0]);
        assert_eq!((l.uv([1.0, 0.0], false)[0] * 16.0).floor(), 7.0);
        assert_eq!((l.uv([1.0, 0.0], true)[0] * 16.0).floor(), 15.0);
        // a face over the whole picture shows every texel at its own width: the face's point at t across reads
        // texel floor(t * 8) (corners pulled half a texel inside squeezed the picture: the edge texels half as wide)
        let (a, b) = (l.uv([0.0, 0.5], false)[0], l.uv([1.0, 0.5], false)[0]);
        for i in 0..80 {
            let t = (i as f64 + 0.5) / 80.0;
            assert_eq!(((a + (b - a) * t) * 16.0).floor() as usize, (t * 8.0) as usize, "{t}");
        }
    }

    #[test]
    fn square_layout() {
        // 32 px sprite in 256: atlas 64 x 32, x4 = 256 x 128 in the top half
        let l = Layout::square(32, 32, 256).unwrap();
        assert_eq!((l.tex_w, l.tex_h, l.k, l.square), (256, 256, 4, true));
        assert_eq!(l.uv([0.5, 0.5], false), [0.25, 0.75]);
        assert_eq!(l.uv([0.5, 0.5], true), [0.75, 0.75]);
        // the picture's top is v = 1, its foot v = 0.5 (a hair above, as the right edge a hair left: nearest
        // sampling stays on the atlas's own texels)
        assert_eq!(l.uv([0.0, 1.0], false), [0.0, 1.0]);
        assert_eq!(l.uv([1.0, 0.0], true), [(32.0 - 1e-3 + 32.0) * 4.0 / 256.0, 1.0 - (32.0 - 1e-3) * 4.0 / 256.0]);
        assert_eq!((l.uv([1.0, 0.0], false)[0] * 256.0).floor(), 127.0);
        assert_eq!(((1.0 - l.uv([1.0, 0.0], false)[1]) * 256.0).floor(), 127.0);
        // 128 px sprite: 256 x 128, x1; in 128 it does not fit; a wide sprite is limited by its width
        assert_eq!(Layout::square(128, 128, 256).unwrap().k, 1);
        assert_eq!(Layout::square(128, 128, 128).unwrap_err(), "texture: the 256x128 atlas of a 128x128 sprite does not fit 128x128");
        assert_eq!(Layout::square(16, 16, 128).unwrap().k, 4);
        assert_eq!(Layout::square(20, 60, 128).unwrap().k, 2);
        for bad in [0, 8, 100, 8192] {
            assert!(Layout::square(16, 16, bad).unwrap_err().contains("power of two"), "{bad}");
        }
        assert!(Layout::square(0, 16, 64).is_err());
    }

    #[test]
    fn square_pixels_and_png() {
        let s = sp(&[".kkkkk.", ".krkbk.", ".kkkkk."]);
        let a = atlas_of(&s, 0);
        // the bare layout is the atlas itself
        let bare = Layout::atlas(7, 3);
        assert_eq!(bare.pixels(&a), a.px);
        assert_eq!(bare.png(&a), crate::png::png_encode_rgb(14, 3, &a.px));
        // square 32: 14 x 3 atlas x2 = 28 x 6; the rest repeats the last column and row
        let l = Layout::square(7, 3, 32).unwrap();
        assert_eq!(l.k, 2);
        let px = l.pixels(&a);
        assert_eq!(px.len(), 32 * 32);
        for y in 0..32 {
            for x in 0..32 {
                assert_eq!(px[x + y * 32], a.px[(x / 2).min(13) + (y / 2).min(2) * 14], "{x} {y}");
            }
        }
        // every uv of the layout reads, nearest, the atlas pixel the bare layout reads
        for side in [false, true] {
            for (u, v) in [(0.0, 0.0), (1.0, 1.0), (0.31, 0.77), (0.5, 0.5), (0.99, 0.01)] {
                let at = |l: &Layout, px: &[[u8; 3]]| {
                    let q = l.uv([u, v], side);
                    px[((q[0] * l.tex_w as f64) as usize).min(l.tex_w - 1) + (((1.0 - q[1]) * l.tex_h as f64) as usize).min(l.tex_h - 1) * l.tex_w]
                };
                assert_eq!(at(&l, &px), at(&bare, &a.px), "{u} {v} {side}");
            }
        }
        // the file: RGBA, opaque everywhere
        let im = crate::png::png_decode(&l.png(&a)).unwrap();
        assert_eq!((im.w, im.h), (32, 32));
        assert!(im.px.iter().zip(&px).all(|(q, p)| q[3] == 255 && q[..3] == p[..]));
        assert_eq!(l.describe("7.png"), "texture: 7.png 32x32 RGBA = sprite pixels x2, planar from the front, nearest; atlas 28x6 in the top left (left half front and back, right half sides)");
        assert_eq!(bare.describe("7.png"), "texture: 7.png = sprite pixels, planar from the front, nearest");
    }

    #[test]
    fn uv_maps_the_picture_corners() {
        assert_eq!(planar_uv([0.0, 5.0, 0.0], 64.0, 32.0), [0.0, 0.0]);
        assert_eq!(planar_uv([64.0, -3.0, 32.0], 64.0, 32.0), [1.0, 1.0]);
        assert_eq!(planar_uv([16.0, 0.0, 8.0], 64.0, 32.0), [0.25, 0.25]);
        assert_eq!(planar_uv([-0.01, 0.0, 32.5], 64.0, 32.0), [0.0, 1.0]);
    }
}
