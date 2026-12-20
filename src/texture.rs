//! The texture of a converted sprite (`--texture`, recipe `"texture": true`): the sprite's own pixels,
//! with its outline and background replaced by the nearest body colour, so the planar projection from
//! the sprite camera can streak edge pixels down the sides without streaking the black outline.

use crate::sprite::{outline_mask_dark, Sprite};
use crate::stage0::{Crate, Solid};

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

    /// The OBJ header line that says what the texture file is. `crated`: with the crate texture
    /// on, crate faces take their UV from the sprite region drawn for them, so the line must not
    /// claim the whole surface is the planar projection from the front.
    pub fn describe(&self, name: &str, crated: bool) -> String {
        let map = if crated {
            "crate faces to their drawn sectors, the rest planar from the front"
        } else {
            "planar from the front"
        };
        if self.square {
            format!(
                "texture: {name} {}x{} RGBA = sprite pixels x{}, {map}, nearest; atlas {}x{} in the top left (left half front and back, right half sides)",
                self.tex_w,
                self.tex_h,
                self.k,
                2 * self.sprite_w * self.k,
                self.sprite_h * self.k
            )
        } else {
            format!("texture: {name} = sprite pixels, {map}, nearest")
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

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// A crate's six faces as a texture source (`--crate-texture`, recipe `"crate_texture": true`):
/// each face takes its texture from the sprite region drawn for it -- the sector of the drawn
/// hexagon that face covers, per-pixel shading included -- instead of the planar projection from
/// the sprite camera, so a textured crate shows its own drawing on all six faces.
///
/// One frame is built per crate in voxel units (the space `convert` works in, after the
/// `stand_up` turn when it was applied): the crate's drawn near corner and its three drawn edges
/// are mapped through the same chain the mesh went through (`add_crate`'s to_vox, then the turn),
/// giving a written near corner and written edges. A corner's face pair is the edge its normal is
/// most parallel to (a cuboid face's normal is exactly +- its edge), and the corner's edge
/// coordinates are its projections on the written edges -- the drawn edges are mutually
/// orthogonal, so each projection is that one coordinate. The drawn pixel of a corner is then the
/// drawn near corner's pixel plus those coordinates times the drawn edges, the same basis
/// `stage0`'s `crate_sector` splits the hexagon with.
///
/// With a front hint, the rear uses the plain side (see `Crate::chest_coords`).
/// By default, the three hidden faces (far side of a pair, edge coordinate near 1) reuse their visible face's
/// drawn sector mirrored: seen from outside, a pair's two faces are mirror images of each other,
/// so mirroring makes the drawing read the same way from either side. The mirrored coordinate is
/// the more horizontal of the pair's two other drawn edges (the smaller |v|), which keeps the
/// mirror axis vertical: the drawing flips left-right and stays the right way up whatever the
/// pose and edge order. Crate faces always take the atlas's front (left) half (`is_side` is not
/// consulted): a face sampling its own compact sector has no streaking, and the drawn edge
/// definition is kept.
pub struct CrateUV {
    /// One entry per crate of the solid, in `Solid::crates` order.
    crates: Vec<CrateFace>,
}

struct CrateFace {
    front: Option<usize>,
    lid: usize,
    /// Voxel-space near corner (edge coordinates 0, 0, 0) and the voxel images of the three drawn
    /// edges, after the `stand_up` turn when one was applied.
    near: [f64; 3],
    edge: [[f64; 3]; 3],
    /// Drawn-space near corner (u, v) and drawn (2D) edges, in sprite pixels from the bottom left.
    near2: [f64; 2],
    d2: [[f64; 2]; 3],
    /// Picture size the drawn coordinates are fractions of (the sprite's w and h).
    w: f64,
    h: f64,
}

impl CrateUV {
    /// One frame per crate of `so`. `turn` is `convert::stand_up_turn`'s result: the rotation and
    /// shift the mesh was turned by (None when it was not). Positions handed to `uv` must be in
    /// the same voxel space, i.e. after the turn when one was applied.
    pub fn new(so: &Solid, turn: Option<([[f64; 3]; 3], [f64; 3])>) -> CrateUV {
        // drawn (u, v, t) -> voxel units, as add_crate's to_vox
        let scale = so.scale as f64;
        let to_vox = |p: [f64; 3]| [p[0] * scale, p[2] * scale + so.y_mid, p[1] * scale];
        let turn_pt = |p: [f64; 3]| match &turn {
            Some((r, shift)) => [0, 1, 2].map(|a| (0..3).map(|c| r[a][c] * p[c]).sum::<f64>() + shift[a]),
            None => p,
        };
        let mut crates = Vec::new();
        for cr in &so.crates {
            let near = turn_pt(to_vox(cr.near));
            let mut edge = [[0.0; 3]; 3];
            for a in 0..3 {
                // the voxel image of the drawn edge, turned by the same rotation the mesh was
                // turned by (the shift cancels in the difference)
                let p0 = to_vox(cr.near);
                let p1 = to_vox([cr.near[0] + cr.edge[a][0], cr.near[1] + cr.edge[a][1], cr.near[2] + cr.edge[a][2]]);
                let v = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
                edge[a] = match &turn {
                    Some((r, _)) => [0, 1, 2].map(|i| dot3([r[i][0], r[i][1], r[i][2]], v)),
                    None => v,
                };
            }
            crates.push(CrateFace {
                front: cr.front,
                lid: cr.lid,
                near,
                edge,
                near2: [cr.near[0], cr.near[1]],
                d2: [
                    [cr.edge[0][0], cr.edge[0][1]],
                    [cr.edge[1][0], cr.edge[1][1]],
                    [cr.edge[2][0], cr.edge[2][1]],
                ],
                // so.w/so.h are the voxel grid (the drawing times the scale) while near2/d2 are
                // sprite pixels: the fractions must divide by the picture's own size
                w: (so.w as f64) / scale,
                h: (so.h as f64) / scale,
            });
        }
        CrateUV { crates }
    }

    /// The UV (u right, v up, fractions of the picture) of the corner `p` (voxel units, after the
    /// turn when one was applied) on the face with normal `n` (same space, any length), or None
    /// when it is not on a face of any crate -- the caller then falls back to its own projection.
    pub fn uv(&self, p: [f64; 3], n: [f64; 3]) -> Option<[f64; 2]> {
        let nl = dot3(n, n).sqrt();
        if nl == 0.0 {
            return None;
        }
        for f in &self.crates {
            // face pair a: the edge the normal is most parallel to. A cuboid face's normal is
            // exactly +- its edge, so the largest |cos| decides without ambiguity.
            let mut a = 0;
            let mut best = 0.0;
            for i in 0..3 {
                let el = dot3(f.edge[i], f.edge[i]).sqrt();
                if el == 0.0 {
                    continue;
                }
                let c = dot3(n, f.edge[i]) / (el * nl);
                if c.abs() > best {
                    best = c.abs();
                    a = i;
                }
            }
            if best < 0.7 {
                continue;
            }
            // edge coordinates of the corner from the near corner; the edges are mutually
            // orthogonal, so each projection is that one coordinate
            let s: [f64; 3] = [0, 1, 2].map(|i| dot3(sub3(p, f.near), f.edge[i]) / dot3(f.edge[i], f.edge[i]));
            let (j, k) = Crate::others(a);
            // on a face of the pair: the pair coordinate is 0 (visible) or 1 (hidden), the other
            // two span the face
            let hidden = (s[a] - 1.0).abs() < 1e-6;
            if !(s[a].abs() < 1e-6 || hidden) || !(0.0 - 1e-6..=1.0 + 1e-6).contains(&s[j]) || !(0.0 - 1e-6..=1.0 + 1e-6).contains(&s[k]) {
                continue;
            }
            if let Some(front) = f.front {
                let c = Crate::chest_coords(front, f.lid, f.d2, a, s);
                let uv = [0, 1].map(|i| f.near2[i] + (0..3).map(|k| c[k] * f.d2[k][i]).sum::<f64>());
                return Some([(uv[0] / f.w).clamp(0.0, 1.0), (uv[1] / f.h).clamp(0.0, 1.0)]);
            }
            // the hidden face of the pair mirrors one of its two other drawn edges, so the drawn
            // picture reads the same way from outside either face of the pair. The mirror axis is
            // the other edge: keep it the more vertical one (the larger |v|) and the flip is
            // left-right, so the drawing stays the right way up whatever the pose and edge order.
            // A drawn edge of zero length (an axis-aligned drawing seen face on) has no
            // direction to mirror along, so the other edge takes the mirror.
            let degenerate = |e: [f64; 2]| e[0] * e[0] + e[1] * e[1] < 1e-12;
            let mirror_j = match (degenerate(f.d2[j]), degenerate(f.d2[k])) {
                (true, _) => false,
                (false, true) => true,
                _ => f.d2[j][1].abs() <= f.d2[k][1].abs(),
            };
            let (jm, km) = if mirror_j { (j, k) } else { (k, j) };
            let sj = s[jm];
            let sk = s[km];
            let sj = if hidden { 1.0 - sj } else { sj };
            let uv = [
                f.near2[0] + sj * f.d2[jm][0] + sk * f.d2[km][0],
                f.near2[1] + sj * f.d2[jm][1] + sk * f.d2[km][1],
            ];
            return Some([(uv[0] / f.w).clamp(0.0, 1.0), (uv[1] / f.h).clamp(0.0, 1.0)]);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chest_hint_orients_the_latch_and_keeps_it_off_the_rear() {
        let (s, _, _) = crate::stage0::test_crate_sprite();
        for side in ["left", "right"] {
            let recipe = crate::recipe::parse_recipe(&format!(
                r#"{{"voximesh_recipe":1,"scale":1,"parts":[{{"name":"box","rest":true,"recipe":"crate","front":"{side}"}}]}}"#
            )).unwrap();
            let so = crate::stage0::build(&s, &recipe).unwrap();
            let cr = &so.crates[0];
            let front = cr.front.unwrap();
            let other = 3 - front - cr.lid;
            assert!(cr.edge[cr.lid][1] < 0.0);
            assert_eq!(cr.edge[other][0] > 0.0, side == "right");
            let turn = crate::convert::stand_up_turn(&so);
            let cu = CrateUV::new(&so, turn);
            let frame = &cu.crates[0];
            assert!(frame.edge[front][1] > 0.0);
            assert!(frame.edge[cr.lid][2] < 0.0);
            let centre = |axis: usize, far: bool| {
                let point = [0, 1, 2].map(|i| frame.near[i] + (0..3).map(|j| {
                    let t = if j != axis { 0.5 } else if far { 1.0 } else { 0.0 };
                    frame.edge[j][i] * t
                }).sum::<f64>());
                cu.uv(point, frame.edge[axis]).unwrap()
            };
            let rear = centre(front, true);
            let wood = centre(other, false);
            assert!((rear[0] - wood[0]).abs() < 1e-6 && (rear[1] - wood[1]).abs() < 1e-6);
            assert!((rear[0] - centre(front, false)[0]).abs() > 0.05);
        }
    }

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
        // the header line names the mapping the file actually carries, crate rule included
        assert_eq!(l.describe("7.png", false), "texture: 7.png 32x32 RGBA = sprite pixels x2, planar from the front, nearest; atlas 28x6 in the top left (left half front and back, right half sides)");
        assert_eq!(l.describe("7.png", true), "texture: 7.png 32x32 RGBA = sprite pixels x2, crate faces to their drawn sectors, the rest planar from the front, nearest; atlas 28x6 in the top left (left half front and back, right half sides)");
        assert_eq!(bare.describe("7.png", false), "texture: 7.png = sprite pixels, planar from the front, nearest");
        assert_eq!(bare.describe("7.png", true), "texture: 7.png = sprite pixels, crate faces to their drawn sectors, the rest planar from the front, nearest");
    }

    #[test]
    fn uv_maps_the_picture_corners() {
        assert_eq!(planar_uv([0.0, 5.0, 0.0], 64.0, 32.0), [0.0, 0.0]);
        assert_eq!(planar_uv([64.0, -3.0, 32.0], 64.0, 32.0), [1.0, 1.0]);
        assert_eq!(planar_uv([16.0, 0.0, 8.0], 64.0, 32.0), [0.25, 0.25]);
        assert_eq!(planar_uv([-0.01, 0.0, 32.5], 64.0, 32.0), [0.0, 1.0]);
    }

    #[test]
    fn crate_uv_maps_each_face_to_its_drawn_sector() {
        let (s, _, _) = crate::stage0::test_crate_sprite();
        let r = crate::recipe::parse_recipe(
            r#"{"voximesh_recipe":1,"scale":1,"parts":[{"name":"p","rest":true,"recipe":"crate"}]}"#,
        )
        .unwrap();
        let so = crate::stage0::build(&s, &r).unwrap();
        let cu = CrateUV::new(&so, None);
        let cr = &so.crates[0];
        // the mesh-space image of a drawn edge (to_vox: x right, y depth, z up)
        let ve = |a: usize| [cr.edge[a][0], cr.edge[a][2], cr.edge[a][1]];
        // a point at edge coordinates s, in the space uv() expects (scale 1)
        let pt = |s: [f64; 3]| {
            let p = cr.point(s);
            [p[0], p[2] + so.y_mid, p[1]]
        };
        // the drawn corner a face corner at edge coordinates (sj, sk) on pair a maps to, as
        // fractions of the picture: the drawn near corner plus those times the drawn edges.
        // The hidden face mirrors its more horizontal other edge, so the mirror axis stays
        // vertical and the picture reads the same way from outside either face of the pair.
        let expect = |a: usize, sj: f64, sk: f64, hidden: bool| {
            let (j, k) = Crate::others(a);
            let mirror_j = cr.edge[j][1].abs() <= cr.edge[k][1].abs();
            let sj = if hidden && mirror_j { 1.0 - sj } else { sj };
            let sk = if hidden && !mirror_j { 1.0 - sk } else { sk };
            let (u, v) = (
                cr.near[0] + sj * cr.edge[j][0] + sk * cr.edge[k][0],
                cr.near[1] + sj * cr.edge[j][1] + sk * cr.edge[k][1],
            );
            [(u / so.w as f64).clamp(0.0, 1.0), (v / so.h as f64).clamp(0.0, 1.0)]
        };
        let close = |a: Option<[f64; 2]>, b: [f64; 2]| {
            a.map_or(false, |q| (q[0] - b[0]).abs() < 1e-9 && (q[1] - b[1]).abs() < 1e-9)
        };
        // the corner of the face of pair a: coordinate 0 on a (1 when hidden), 0.3 and 0.7 on
        // the pair's two other edges
        let corner = |a: usize, hi: bool| {
            let (j, k) = Crate::others(a);
            let mut s = [0.0; 3];
            s[a] = if hi { 1.0 } else { 0.0 };
            s[j] = 0.3;
            s[k] = 0.7;
            s
        };
        for a in 0..3 {
            // visible face: pair coordinate 0, normal -edge; the drawn sector as it is
            assert!(close(cu.uv(pt(corner(a, false)), ve(a).map(|x| -x)), expect(a, 0.3, 0.7, false)));
            // hidden face: pair coordinate 1, normal +edge; the more horizontal other edge mirrored
            assert!(close(cu.uv(pt(corner(a, true)), ve(a)), expect(a, 0.3, 0.7, true)));
            // a corner off the sector is not on the face: the caller falls back
            let mut off = corner(a, false);
            let (j, _) = Crate::others(a);
            off[j] = -0.2;
            assert_eq!(cu.uv(pt(off), ve(a).map(|x| -x)), None);
        }
        // the stand-up turn: the frame follows the mesh, so a posed corner gives the same UV
        let turn = crate::convert::stand_up_turn(&so).expect("a lone crate turns");
        let cu2 = CrateUV::new(&so, Some(turn));
        let (rot, shift) = &turn;
        let pose = |p: [f64; 3]| {
            let q = [0, 1, 2].map(|i| (0..3).map(|c| rot[i][c] * p[c]).sum::<f64>());
            [q[0] + shift[0], q[1] + shift[1], q[2] + shift[2]]
        };
        let spin = |v: [f64; 3]| [0, 1, 2].map(|i| (0..3).map(|c| rot[i][c] * v[c]).sum::<f64>());
        for a in 0..3 {
            let n = ve(a).map(|x| -x);
            let s = corner(a, false);
            let uv = cu.uv(pt(s), n);
            assert!(close(cu2.uv(pose(pt(s)), spin(n)), uv.expect("the same corner")));
        }
    }

    #[test]
    fn crate_uv_fractions_are_the_picture_size_at_every_scale() {
        // so.w/so.h are the voxel grid (the drawing times the scale) while the drawn sector
        // coordinates are sprite pixels: at scale > 1 the fractions must divide by the
        // picture's own size, or every face samples a shrunken box in the atlas's bottom left
        // (the 132 box at 32 px, recipe scale 2)
        let (s, _, _) = crate::stage0::test_crate_sprite();
        let recipe = |scale: usize| {
            crate::recipe::parse_recipe(&format!(
                r#"{{"voximesh_recipe":1,"scale":{scale},"parts":[{{"name":"p","rest":true,"recipe":"crate"}}]}}"#
            ))
            .unwrap()
        };
        let so1 = crate::stage0::build(&s, &recipe(1)).unwrap();
        let so2 = crate::stage0::build(&s, &recipe(2)).unwrap();
        assert_eq!((so2.w, so2.h), (s.w * 2, s.h * 2));
        let cu1 = CrateUV::new(&so1, None);
        let cu2 = CrateUV::new(&so2, None);
        let cr = &so2.crates[0];
        // the mesh-space image of a drawn edge (to_vox: x right, y depth, z up)
        let ve = |a: usize| [cr.edge[a][0], cr.edge[a][2], cr.edge[a][1]];
        // a point at edge coordinates s, in the space uv() expects at the solid's scale
        let pt = |so: &Solid, p: [f64; 3]| {
            let k = so.scale as f64;
            [p[0] * k, p[2] * k + so.y_mid, p[1] * k]
        };
        let corner = |a: usize, hi: bool| {
            let (j, k) = Crate::others(a);
            let mut s = [0.0; 3];
            s[a] = if hi { 1.0 } else { 0.0 };
            s[j] = 0.3;
            s[k] = 0.7;
            s
        };
        let close = |a: Option<[f64; 2]>, b: Option<[f64; 2]>| match (a, b) {
            (Some(p), Some(q)) => (p[0] - q[0]).abs() < 1e-9 && (p[1] - q[1]).abs() < 1e-9,
            _ => false,
        };
        for a in 0..3 {
            for hi in [false, true] {
                let c = corner(a, hi);
                let n = if hi { ve(a) } else { ve(a).map(|x| -x) };
                // the same drawn corner gives the same fractions of the picture at either scale
                let uv1 = cu1.uv(pt(&so1, cr.point(c)), n);
                let uv2 = cu2.uv(pt(&so2, cr.point(c)), n);
                assert!(close(uv2, uv1), "pair {a}, hidden {hi}: {uv2:?} vs {uv1:?}");
            }
        }
        // and the fractions are of the picture, not the grid: the drawn near corner maps onto
        // its own pixel over the drawing's size
        let uv = cu2
            .uv(pt(&so2, cr.point([0.0, 0.0, 0.0])), ve(0).map(|x| -x))
            .expect("on a face");
        assert!(close(Some(uv), Some([cr.near[0] / s.w as f64, cr.near[1] / s.h as f64])));
    }

    #[test]
    fn hidden_face_mirrors_the_more_horizontal_drawn_edge() {
        // a pose that turns the width edge near-vertical and the depth edge near-horizontal in
        // the drawing (yaw 80, pitch 60): for the pair spanning both, the old fixed "lower
        // index" rule mirrored the near-vertical edge, flipping across a near-horizontal axis
        // and turning the picture upside down on the bottom face (the 128 px lock). The mirror
        // must keep its axis vertical: the hidden face always mirrors the more horizontal of
        // its two other drawn edges.
        let (s, _, _) = crate::stage0::test_crate_drawing(80, [18.0, 12.0, 10.0], 80.0, 60.0, (40.0, 44.0));
        let r = crate::recipe::parse_recipe(
            r#"{"voximesh_recipe":1,"scale":1,"parts":[{"name":"p","rest":true,"recipe":"crate"}]}"#,
        )
        .unwrap();
        let so = crate::stage0::build(&s, &r).unwrap();
        let cu = CrateUV::new(&so, None);
        let cr = &so.crates[0];
        // the drawn (2D) edges of the fitted crate, in sprite pixels
        let d2: [[f64; 2]; 3] = [0, 1, 2].map(|i| [cr.edge[i][0], cr.edge[i][1]]);
        let degenerate = |e: [f64; 2]| e[0] * e[0] + e[1] * e[1] < 1e-12;
        let ve = |a: usize| [cr.edge[a][0], cr.edge[a][2], cr.edge[a][1]];
        let pt = |p: [f64; 3]| [p[0], p[2] + so.y_mid, p[1]];
        // the drawn corner a face corner at edge coordinates (sj, sk) on pair a maps to, as
        // fractions of the picture: the drawn near corner plus those times the drawn edges
        let drawn = |sj: f64, sk: f64, jm: usize, km: usize| {
            [
                (cr.near[0] + sj * d2[jm][0] + sk * d2[km][0]) / so.w as f64,
                (cr.near[1] + sj * d2[jm][1] + sk * d2[km][1]) / so.h as f64,
            ]
        };
        for a in 0..3 {
            let (j, k) = Crate::others(a);
            if degenerate(d2[j]) && degenerate(d2[k]) {
                continue; // nothing drawn along either edge: the mirror is a no-op
            }
            // the more horizontal of the face's two other drawn edges takes the mirror
            let (jm, km) = if degenerate(d2[k]) || d2[j][1].abs() <= d2[k][1].abs() {
                (j, k)
            } else {
                (k, j)
            };
            let mut sc = [0.0; 3];
            sc[a] = 1.0; // the hidden face of the pair
            sc[jm] = 0.3;
            sc[km] = 0.7;
            let uv = cu.uv(pt(cr.point(sc)), ve(a)).expect("on a face");
            // the horizontal coordinate mirrored (1 - 0.3), the vertical one as it is
            let want = drawn(0.7, 0.7, jm, km);
            assert!(
                (uv[0] - want[0]).abs() < 1e-9 && (uv[1] - want[1]).abs() < 1e-9,
                "pair {a}: hidden face {uv:?} != {want:?}"
            );
            // and the other choice -- mirroring the vertical edge instead -- lands elsewhere,
            // so the test pins the choice, not just that some mirror happened
            let spread = (d2[jm][0] + d2[km][0]).abs().max((d2[jm][1] + d2[km][1]).abs());
            if spread > 1e-6 {
                let alt = drawn(0.3, 0.3, jm, km);
                assert!(
                    (uv[0] - alt[0]).abs() > 1e-6 || (uv[1] - alt[1]).abs() > 1e-6,
                    "pair {a}: the two mirror choices are indistinguishable"
                );
            }
        }
    }
}
