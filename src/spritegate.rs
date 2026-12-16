//! Sprite gate: the mesh (uwr space) seen from the sprite camera against the sprite's silhouette
//! and colours. Mirrors uwr's sprite_match.py (flat face colours, no lighting): every black sprite
//! pixel (opaque, r+g+b == 0) is left out of the silhouette both ways and out of the sprite's colour
//! mean (`care = ~blk`, `body = body & care`: outline, interior and separator lines alike), while the
//! model's colour mean takes every covered pixel, also those over black sprite pixels
//! (sprite_match.py averages `rgb[block][m1]` with `m1 = cov`).
//! A sprite taller than 32 px is scored on the same 32-row grid with the model's coverage rule: a cell is body when
//! at least half of its 4 x 4 sub-samples (the model's own points) fall on body pixels, not cared about when it
//! reaches half only with black (outline, ignored) pixels, else empty; its colour is the mean of its body samples.

use crate::mesh::Mesh;
use crate::sprite::Sprite;
use std::path::Path;

pub const SIL_MIN: f64 = 0.95;
pub const COL_MAX: f64 = 90.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpriteScore {
    pub silhouette: f64,
    pub colour: f64,
}

const SUB: usize = 4;

/// Scores `m` (uwr space: 1 unit = 1 pixel of the 32-row picture, x - 16, z up) against `s`, with the flat
/// face colours.
pub fn sprite_match(m: &Mesh, s: &Sprite) -> SpriteScore {
    score(m, s, None)
}

/// A texture as the textured files use it: `uv(position, face normal)` gives a face corner's UV (v up, as
/// the OBJ writer takes it, for positions in `m`'s own space), `px` is the `w` x `h` picture from the top row.
pub struct Textured<'a> {
    pub uv: &'a dyn Fn([f64; 3], [f64; 3]) -> [f64; 2],
    pub w: usize,
    pub h: usize,
    pub px: &'a [[u8; 3]],
}

/// Like `sprite_match`, but every point of the model has the colour of the texel its face shows there
/// (corner UVs interpolated across the triangle, sampled nearest): what a textured reader draws, unlit.
/// The silhouette is that of `sprite_match` (same shape); the colour tells how well the texture lies on it.
pub fn sprite_match_textured(m: &Mesh, s: &Sprite, t: &Textured) -> SpriteScore {
    score(m, s, Some(t))
}

/// The gate's reference grid over the picture (32 rows over the sprite): per picture cell, whether
/// the sprite is body there, whether the cell is cared about, and the mean colour of its body
/// pixels (the rules in the module docs). The crate fit polishes its outline on these very cells.
pub fn cells(s: &Sprite) -> (usize, usize, Vec<bool>, Vec<bool>, Vec<[f64; 3]>) {
    let sx = 32.0 / s.h as f64;
    let cols = ((sx * s.w as f64).round() as usize).max(1);
    let rows = 32usize;
    let mut body = vec![false; cols * rows];
    let mut care = vec![true; cols * rows];
    let mut sprite_rgb = vec![[0.0f64; 3]; cols * rows];
    if s.h <= rows {
        // the sprite is the picture or smaller: every picture pixel reads its one sprite pixel
        for r in 0..rows {
            for x in 0..cols {
                let sxp = (((x as f64 + 0.5) / sx).floor() as usize).min(s.w - 1);
                let syp = (((r as f64 + 0.5) / sx).floor() as usize).min(s.h - 1);
                let p = s.px[sxp + syp * s.w];
                let opaque = p[3] > 0;
                let black = opaque && p[0] as u32 + p[1] as u32 + p[2] as u32 == 0;
                let i = x + r * cols;
                care[i] = !black; // sprite_match.py: care = ~blk
                body[i] = opaque && !black;
                sprite_rgb[i] = [p[0] as f64, p[1] as f64, p[2] as f64];
            }
        }
    } else {
        // a larger sprite: a picture pixel is a cell of several sprite pixels, judged with the model's own
        // coverage rule at the model's own sub-sample points: each of the cell's 4 x 4 sub-samples reads the
        // sprite pixel under it, and the cell is body when at least half of them are body pixels. Black
        // (outline, ignored) pixels count neither way, so a cell that reaches half only with them is not cared
        // about; everything else is empty. Its colour is the mean of its body samples. At 128 px every sprite
        // pixel is one sub-sample (the cell's pixel count by area); where a cell is not a whole number of
        // sprite pixels (80 px: 2.5) the same points as the model's keep a straight edge from being judged by
        // one rule on the model and another on the sprite. One sampled pixel per cell (the rule above) calls a
        // cell of a thin part body or outline by the luck of its middle pixel.
        let at = |c: usize, k: usize, n: usize| (((c as f64 + (k as f64 + 0.5) / SUB as f64) / sx).floor() as usize).min(n - 1);
        for r in 0..rows {
            for x in 0..cols {
                let (mut nb, mut nk) = (0usize, 0usize);
                let i = x + r * cols;
                for j in 0..SUB {
                    let syp = at(r, j, s.h);
                    for k in 0..SUB {
                        let p = s.px[at(x, k, s.w) + syp * s.w];
                        if p[3] == 0 {
                            continue;
                        }
                        if p[0] as u32 + p[1] as u32 + p[2] as u32 == 0 {
                            nk += 1;
                        } else {
                            nb += 1;
                            for c in 0..3 {
                                sprite_rgb[i][c] += p[c] as f64;
                            }
                        }
                    }
                }
                body[i] = nb > 0 && nb * 2 >= SUB * SUB;
                care[i] = body[i] || (nb + nk) * 2 < SUB * SUB;
                if nb > 0 {
                    for c in 0..3 {
                        sprite_rgb[i][c] /= nb as f64;
                    }
                }
            }
        }
    }
    (cols, rows, body, care, sprite_rgb)
}

fn score(m: &Mesh, s: &Sprite, tex: Option<&Textured>) -> SpriteScore {
    if s.w == 0 || s.h == 0 {
        return SpriteScore { silhouette: 0.0, colour: 999.0 };
    }
    let (cols, rows, body, care, sprite_rgb) = cells(s);
    // model: nearest (smallest y) triangle per sub-sample, both facings
    let (nx, nz) = (cols * SUB, rows * SUB);
    let mut depth = vec![f64::MAX; nx * nz];
    let mut col = vec![[0u8; 3]; nx * nz];
    let (ox, oz) = (1e-4 * 1.41421356, 1e-4 * 1.7320508);
    let t = m.triangulated();
    for f in &t.faces {
        let p: Vec<[f64; 3]> = f.v.iter().map(|&i| t.verts[i as usize]).collect();
        let det = (p[1][0] - p[0][0]) * (p[2][2] - p[0][2]) - (p[2][0] - p[0][0]) * (p[1][2] - p[0][2]);
        if det.abs() < 1e-12 {
            continue;
        }
        // the face's corner UVs, as the writers make them (per corner, from the face normal)
        let corner_uv: Option<[[f64; 2]; 3]> = match tex {
            Some(tx) if tx.w > 0 && tx.h > 0 && tx.px.len() == tx.w * tx.h => {
                let n = t.newell(&f.v);
                Some([(tx.uv)(p[0], n), (tx.uv)(p[1], n), (tx.uv)(p[2], n)])
            }
            _ => None,
        };
        let lo = |k: usize| p.iter().map(|q| q[k]).fold(f64::MAX, f64::min);
        let hi = |k: usize| p.iter().map(|q| q[k]).fold(f64::MIN, f64::max);
        // sub-sample index I has x = (I + 0.5)/4 - 16 + ox, J has z = (J + 0.5)/4 + oz
        let i0 = ((lo(0) + 16.0 - ox) * SUB as f64 - 0.5).ceil().max(0.0) as i64;
        let i1 = (((hi(0) + 16.0 - ox) * SUB as f64 - 0.5).floor() as i64).min(nx as i64 - 1);
        let j0 = ((lo(2) - oz) * SUB as f64 - 0.5).ceil().max(0.0) as i64;
        let j1 = (((hi(2) - oz) * SUB as f64 - 0.5).floor() as i64).min(nz as i64 - 1);
        for j in j0..=j1 {
            let z = (j as f64 + 0.5) / SUB as f64 + oz;
            for i in i0..=i1 {
                let x = (i as f64 + 0.5) / SUB as f64 - 16.0 + ox;
                let side = |a: &[f64; 3], b: &[f64; 3]| (b[0] - a[0]) * (z - a[2]) - (b[2] - a[2]) * (x - a[0]);
                let (s0, s1, s2) = (side(&p[0], &p[1]), side(&p[1], &p[2]), side(&p[2], &p[0]));
                let inside = (s0 > 0.0 && s1 > 0.0 && s2 > 0.0) || (s0 < 0.0 && s1 < 0.0 && s2 < 0.0);
                if !inside {
                    continue;
                }
                // barycentric weights: s1 opposite vertex 0, s2 opposite vertex 1, s0 opposite vertex 2
                let sum = s0 + s1 + s2;
                let y = (s1 * p[0][1] + s2 * p[1][1] + s0 * p[2][1]) / sum;
                let k = i as usize + j as usize * nx;
                if y < depth[k] {
                    depth[k] = y;
                    col[k] = match (&corner_uv, tex) {
                        (Some(q), Some(tx)) => {
                            let u = (s1 * q[0][0] + s2 * q[1][0] + s0 * q[2][0]) / sum;
                            let v = (s1 * q[0][1] + s2 * q[1][1] + s0 * q[2][1]) / sum;
                            let tx_x = ((u * tx.w as f64).floor().max(0.0) as usize).min(tx.w - 1);
                            let tx_y = (((1.0 - v) * tx.h as f64).floor().max(0.0) as usize).min(tx.h - 1);
                            tx.px[tx_x + tx_y * tx.w]
                        }
                        _ => f.colour,
                    };
                }
            }
        }
    }
    // per picture pixel: covered when >= half of the sub-samples are hit; mean colour of the hits
    let mut cov = vec![false; cols * rows];
    let mut rgb = vec![[0.0f64; 3]; cols * rows];
    for r in 0..rows {
        let zi = rows - 1 - r;
        for x in 0..cols {
            let (mut n, mut sum) = (0usize, [0.0f64; 3]);
            for j in 0..SUB {
                for i in 0..SUB {
                    let k = (x * SUB + i) + (zi * SUB + j) * nx;
                    if depth[k] != f64::MAX {
                        n += 1;
                        for c in 0..3 {
                            sum[c] += col[k][c] as f64;
                        }
                    }
                }
            }
            if n * 2 >= SUB * SUB {
                let k = x + r * cols;
                cov[k] = true;
                rgb[k] = [sum[0] / n as f64, sum[1] / n as f64, sum[2] / n as f64];
            }
        }
    }
    let (mut inter, mut uni) = (0usize, 0usize);
    for k in 0..cols * rows {
        if care[k] && (cov[k] || body[k]) {
            uni += 1;
            if cov[k] && body[k] {
                inter += 1;
            }
        }
    }
    if std::env::var("VXDBG").is_ok() {
        for r in 0..rows {
            let line: String = (0..cols)
                .map(|x| {
                    let k = x + r * cols;
                    match (care[k], cov[k], body[k]) {
                        (false, true, _) => 'k',
                        (false, false, _) => ',',
                        (true, true, true) => '#',
                        (true, true, false) => '+',
                        (true, false, true) => '-',
                        (true, false, false) => '.',
                    }
                })
                .collect();
            eprintln!("DBG {line}");
        }
    }
    let silhouette = inter as f64 / uni.max(1) as f64;
    let (mut total, mut blocks) = (0.0f64, 0usize);
    for by in (0..rows).step_by(8) {
        for bx in (0..cols).step_by(8) {
            let (mut ncov, mut nbody) = (0usize, 0usize);
            let (mut msum, mut ssum) = ([0.0f64; 3], [0.0f64; 3]);
            for r in by..(by + 8).min(rows) {
                for x in bx..(bx + 8).min(cols) {
                    let k = x + r * cols;
                    if cov[k] {
                        ncov += 1;
                        for c in 0..3 {
                            msum[c] += rgb[k][c];
                        }
                    }
                    if body[k] {
                        nbody += 1;
                        for c in 0..3 {
                            ssum[c] += sprite_rgb[k][c];
                        }
                    }
                }
            }
            if (ncov < 8 && nbody < 8) || ncov == 0 || nbody == 0 {
                continue;
            }
            let d: f64 = (0..3).map(|c| (msum[c] / ncov as f64 - ssum[c] / nbody as f64).abs()).sum();
            total += d;
            blocks += 1;
        }
    }
    let colour = if blocks == 0 { 999.0 } else { total / blocks as f64 };
    SpriteScore { silhouette, colour }
}

/// `s` with the `ignore`d pixels (row-major, as `s.px`) made pure black, so the gate counts them
/// neither way (recipe `drop` regions).
pub fn with_ignored(s: &Sprite, ignore: &[bool]) -> Sprite {
    let px = s.px.iter().zip(ignore).map(|(&p, &i)| if i { [0, 0, 0, 255] } else { p }).collect();
    Sprite { w: s.w, h: s.h, px }
}

/// `ignore` (a `w` x `h` mask, row-major) on a `pw` x `ph` picture: each ignored pixel becomes its k x k cells,
/// k = pw / w. `None` when something is ignored and the picture is not the mask scaled by one whole k both ways
/// (then the caller scores without the mask); with nothing ignored it is always an all-false mask.
pub fn ignore_scaled(ignore: &[bool], w: usize, h: usize, pw: usize, ph: usize) -> Option<Vec<bool>> {
    if !ignore.iter().any(|&i| i) {
        return Some(vec![false; pw * ph]);
    }
    if w == 0 || h == 0 || ignore.len() != w * h || pw % w != 0 || pw / w == 0 || pw / w * h != ph {
        return None;
    }
    let k = pw / w;
    Some((0..pw * ph).map(|i| ignore[(i % pw) / k + (i / pw) / k * w]).collect())
}

/// Err texts `silhouette 0.912 < 0.95` and `colour 97 > 90`, joined by `; `.
pub fn gate(sc: &SpriteScore) -> Result<(), String> {
    let mut bad: Vec<String> = Vec::new();
    if sc.silhouette < SIL_MIN {
        bad.push(format!("silhouette {:.3} < {}", sc.silhouette, SIL_MIN));
    }
    if sc.colour > COL_MAX {
        bad.push(format!("colour {:.0} > {}", sc.colour, COL_MAX));
    }
    if bad.is_empty() { Ok(()) } else { Err(bad.join("; ")) }
}

/// uwr's in-game picture for an item: `<dir>/<id>.png`. `Ok(None)` when there is no such file, `Err` with
/// the note `unreadable` or `not 32x32` when it exists but cannot be used. Scored with `sprite_match` like
/// any sprite (a 32 px picture is the 1:1 case: no upsample, 8x8 blocks on the 32 grid).
pub fn ingame_reference(dir: &Path, id: &str) -> Result<Option<Sprite>, &'static str> {
    let p = dir.join(format!("{id}.png"));
    if !p.exists() {
        return Ok(None);
    }
    let img = crate::png::png_read(&p).map_err(|_| "unreadable")?;
    if img.w == 32 && img.h == 32 { Ok(Some(Sprite::from_image(img))) } else { Err("not 32x32") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flat::{detect, slab};
    use crate::out_obj::to_uwr_space;
    use crate::sprite::{flat_grid, outline_mask};

    const K: [u8; 4] = [0, 0, 0, 255];
    const R: [u8; 4] = [255, 0, 0, 255];
    const C: [u8; 4] = [0, 0, 0, 0];

    fn square() -> Sprite {
        let mut px = vec![C; 256];
        for y in 3..13 {
            for x in 3..13 {
                px[x + y * 16] = if (4..12).contains(&x) && (4..12).contains(&y) { R } else { K };
            }
        }
        Sprite { w: 16, h: 16, px }
    }

    fn uwr_slab(s: &Sprite) -> Mesh {
        let g = flat_grid(s).unwrap();
        let f = detect(&g).unwrap();
        to_uwr_space(&slab(&g, &f), g.w, g.h, (f.y0 + f.y1 + 1) as f64 / 2.0)
    }

    #[test]
    fn ignore_scaled_maps_each_pixel_to_its_cells() {
        // 2x2 mask, pixel (1, 0) ignored, on a 4x4 picture: cells x 2..4, y 0..2
        let m = ignore_scaled(&[false, true, false, false], 2, 2, 4, 4).unwrap();
        let want: Vec<bool> = (0..16).map(|i| (2..4).contains(&(i % 4)) && i / 4 < 2).collect();
        assert_eq!(m, want);
        // 16 -> 32: k = 2
        let mut ig = vec![false; 256];
        ig[5 + 6 * 16] = true;
        let m = ignore_scaled(&ig, 16, 16, 32, 32).unwrap();
        assert_eq!(m.iter().filter(|&&b| b).count(), 4);
        assert!(m[10 + 12 * 32] && m[11 + 12 * 32] && m[10 + 13 * 32] && m[11 + 13 * 32]);
        // sizes that do not scale by one whole factor both ways
        assert_eq!(ignore_scaled(&[true; 12 * 12], 12, 12, 32, 32), None);
        assert_eq!(ignore_scaled(&[true; 16 * 8], 16, 8, 32, 32), None);
        // nothing ignored: always an all-false mask
        assert_eq!(ignore_scaled(&[false; 12 * 12], 12, 12, 32, 32), Some(vec![false; 1024]));
    }

    #[test]
    fn slab_scores_perfect() {
        let s = square();
        let sc = sprite_match(&uwr_slab(&s), &s);
        assert_eq!(sc, SpriteScore { silhouette: 1.0, colour: 0.0 });
        assert!(gate(&sc).is_ok());
    }

    #[test]
    fn outline_ignored() {
        let s = square();
        let om = outline_mask(&s);
        let mut bare = Sprite { w: s.w, h: s.h, px: s.px.clone() };
        for (i, &o) in om.iter().enumerate() {
            if o {
                bare.px[i] = C;
            }
        }
        assert!(om.iter().any(|&o| o));
        let sc = sprite_match(&uwr_slab(&bare), &s);
        assert_eq!(sc.silhouette, 1.0);
        assert_eq!(sc.colour, 0.0);
    }

    #[test]
    fn shift_fails() {
        let s = square();
        let m = uwr_slab(&s).map_verts(|p| [p[0] + 4.0, p[1], p[2]]);
        let sc = sprite_match(&m, &s);
        assert!(sc.silhouette < 0.95, "{sc:?}");
        assert!(gate(&sc).unwrap_err().contains("silhouette"));
    }

    #[test]
    fn wrong_colour_fails() {
        let s = square();
        let mut m = uwr_slab(&s);
        for f in m.faces.iter_mut() {
            f.colour = [255, 255, 255];
        }
        let sc = sprite_match(&m, &s);
        assert_eq!(sc.silhouette, 1.0);
        assert!(sc.colour > 90.0, "{sc:?}");
        assert!(gate(&sc).unwrap_err().contains("colour"));
    }

    fn merged(a: &Mesh, b: &Mesh) -> Mesh {
        let mut m = a.clone();
        let off = m.verts.len() as u32;
        m.verts.extend(b.verts.iter().copied());
        for f in &b.faces {
            m.faces.push(crate::mesh::Face { v: f.v.iter().map(|i| i + off).collect(), colour: f.colour });
        }
        m
    }

    fn interior_sprite() -> Sprite {
        let mut s = square();
        for (x, y) in [(7, 7), (8, 7), (7, 8), (8, 8)] {
            s.px[x + y * 16] = K;
        }
        s
    }

    #[test]
    fn interior_black_ignored() {
        let s = interior_sprite();
        let with = sprite_match(&uwr_slab(&s), &s);
        assert_eq!(with.silhouette, 1.0);
        // M3 parity with sprite_match.py (`rgb[block][m1].mean(0)`, m1 = cov): the covered black
        // pixels count in the model's mean. The 2x2 black square is 4x4 picture pixels centred on
        // the 8x8 block corner (16, 16), so each of the 4 scored blocks has 64 covered pixels, 4 of
        // them black: model R = 255 * 60 / 64, sprite R = 255 (black is not body), |dR| = 15.9375.
        assert_eq!(with.colour, 255.0 * 4.0 / 64.0);
        let mut hole = Sprite { w: s.w, h: s.h, px: s.px.clone() };
        for (x, y) in [(7, 7), (8, 7), (7, 8), (8, 8)] {
            hole.px[x + y * 16] = C;
        }
        let without = sprite_match(&uwr_slab(&hole), &s);
        assert_eq!(without.silhouette, 1.0, "{without:?}");
    }

    fn l_sprite() -> Sprite {
        let mut px = vec![C; 256];
        for y in 2..13 {
            for x in 3..6 {
                px[x + y * 16] = R;
            }
        }
        for y in 10..13 {
            for x in 6..13 {
                px[x + y * 16] = [0, 255, 0, 255];
            }
        }
        Sprite { w: 16, h: 16, px }
    }

    #[test]
    fn asymmetric_l_and_flips() {
        let s = l_sprite();
        let m = uwr_slab(&s);
        let sc = sprite_match(&m, &s);
        assert_eq!(sc, SpriteScore { silhouette: 1.0, colour: 0.0 });
        let zf = m.map_verts(|p| [p[0], p[1], 32.0 - p[2]]);
        assert!(gate(&sprite_match(&zf, &s)).is_err());
        let xm = m.map_verts(|p| [-p[0], p[1], p[2]]);
        assert!(gate(&sprite_match(&xm, &s)).is_err());
    }

    #[test]
    fn front_colour_wins_over_back() {
        let s = square();
        let front = uwr_slab(&s);
        let mut back = front.map_verts(|p| [p[0], p[1] + 5.0, p[2]]);
        for f in back.faces.iter_mut() {
            f.colour = [0, 0, 255];
        }
        let sc = sprite_match(&merged(&front, &back), &s);
        assert_eq!(sc, SpriteScore { silhouette: 1.0, colour: 0.0 });
    }

    #[test]
    fn zero_size_sprite() {
        let s = Sprite { w: 0, h: 0, px: vec![] };
        assert!(gate(&sprite_match(&Mesh::default(), &s)).is_err());
    }

    #[test]
    fn ignored_pixels_count_neither_way() {
        let s = square();
        let mut spark = Sprite { w: s.w, h: s.h, px: s.px.clone() };
        spark.px[1 + 16] = R; // a stray pixel the model leaves out
        let m = uwr_slab(&s);
        assert!(sprite_match(&m, &spark).silhouette < 1.0);
        let mut ignore = vec![false; 256];
        ignore[1 + 16] = true;
        assert_eq!(sprite_match(&m, &with_ignored(&spark, &ignore)), SpriteScore { silhouette: 1.0, colour: 0.0 });
    }

    /// 128 px: a 32 x 32 block (2 px black outline) and six 1 px lines (1 px black each side, 8 px apart)
    /// that sit on the middle column of their 4 x 4 cells.
    fn big_sprite() -> Sprite {
        let mut px = vec![C; 128 * 128];
        for y in 14..50 {
            for x in 14..50 {
                px[x + y * 128] = if (16..48).contains(&x) && (16..48).contains(&y) { R } else { K };
            }
        }
        for l in 0..6 {
            let x = 66 + 8 * l;
            for y in 16..112 {
                px[x - 1 + y * 128] = K;
                px[x + y * 128] = R;
                px[x + 1 + y * 128] = K;
            }
        }
        Sprite { w: 128, h: 128, px }
    }

    /// The slab of `s`'s pixels that are not pure black (the body as the builder makes it).
    fn body_slab(s: &Sprite) -> Mesh {
        let px = s.px.iter().map(|&p| if p == K { C } else { p }).collect();
        uwr_slab(&Sprite { w: s.w, h: s.h, px })
    }

    #[test]
    fn large_sprite_exact_body_scores_1() {
        // One sampled pixel per cell called every line cell body (its middle pixel) while the model covers a
        // quarter of it: silhouette 64 / (64 + 6 * 24) = 0.308 for the exact shape. By area the line cells
        // are mostly outline, so they count neither way.
        let s = big_sprite();
        let sc = sprite_match(&body_slab(&s), &s);
        assert_eq!(sc, SpriteScore { silhouette: 1.0, colour: 0.0 });
        // a dark outline made black by `with_ignored` is the same picture: same score
        let mut dark = big_sprite();
        let mut ignore = vec![false; dark.px.len()];
        for (i, p) in dark.px.iter_mut().enumerate() {
            if *p == K {
                *p = [30, 28, 25, 255];
                ignore[i] = true;
            }
        }
        assert!(sprite_match(&body_slab(&s), &dark).silhouette < 0.95);
        assert_eq!(sprite_match(&body_slab(&s), &with_ignored(&dark, &ignore)), sc);
    }

    #[test]
    fn large_sprite_wrong_shapes_still_fail() {
        let s = big_sprite();
        let exact = body_slab(&s);
        // one picture pixel (4 sprite pixels) to the right
        let sc = sprite_match(&exact.map_verts(|p| [p[0] + 1.0, p[1], p[2]]), &s);
        assert_eq!(sc.silhouette, 56.0 / 64.0);
        assert!(gate(&sc).is_err());
        let rect = |x0: usize, x1: usize, y0: usize, y1: usize| {
            let mut px = vec![C; 128 * 128];
            for y in y0..y1 {
                for x in x0..x1 {
                    px[x + y * 128] = R;
                }
            }
            uwr_slab(&Sprite { w: 128, h: 128, px })
        };
        // the block 8 px fatter all round: past the outline, over empty cells
        let sc = sprite_match(&rect(8, 56, 8, 56), &s);
        assert_eq!(sc.silhouette, 64.0 / 112.0); // 144 cells less the 32 outline cells (its 4 corner cells are a quarter outline: empty)
        assert!(gate(&sc).is_err());
        // half the block missing
        let sc = sprite_match(&rect(16, 32, 16, 48), &s);
        assert_eq!(sc.silhouette, 0.5);
        // the block right, plus one plate over the lines and the gaps between them
        let sc = sprite_match(&merged(&rect(16, 48, 16, 48), &rect(64, 108, 16, 112)), &s);
        assert_eq!(sc.silhouette, 64.0 / (64.0 + 5.0 * 24.0));
        assert!(gate(&sc).is_err());
        // nothing at all
        assert_eq!(sprite_match(&Mesh::default(), &s).silhouette, 0.0);
    }

    #[test]
    fn large_sprite_colour_is_the_cell_mean() {
        // a 2 x 2 checker of red and blue: every cell's colour is their mean, whatever its middle pixel is
        let px = (0..128 * 128).map(|i| if (i % 128 / 2 + i / 128 / 2) % 2 == 0 { R } else { [0, 0, 255, 255] }).collect();
        let s = Sprite { w: 128, h: 128, px };
        let mut m = uwr_slab(&s);
        for f in m.faces.iter_mut() {
            f.colour = [128, 0, 128];
        }
        let sc = sprite_match(&m, &s);
        assert_eq!(sc.silhouette, 1.0);
        assert_eq!(sc.colour, 1.0); // |128 - 127.5| on red and on blue
    }

    #[test]
    fn textured_score_reads_the_texture() {
        // sprite: left half red, right half green; the model is all white (flat colour far off)
        let mut px = vec![C; 256];
        for y in 4..12 {
            for x in 4..12 {
                px[x + y * 16] = if x < 8 { R } else { [0, 255, 0, 255] };
            }
        }
        let s = Sprite { w: 16, h: 16, px };
        let mut m = uwr_slab(&s);
        for f in m.faces.iter_mut() {
            f.colour = [255, 255, 255];
        }
        let flat = sprite_match(&m, &s);
        assert_eq!(flat.silhouette, 1.0);
        assert!(flat.colour > 90.0, "{flat:?}");
        // the texture is the sprite, planar from the front (uwr space: x = px * 2 - 16, z = 32 - py * 2)
        let tex: Vec<[u8; 3]> = s.px.iter().map(|p| [p[0], p[1], p[2]]).collect();
        let uv = |p: [f64; 3], _: [f64; 3]| [(p[0] + 16.0) / 32.0, p[2] / 32.0];
        let good = sprite_match_textured(&m, &s, &Textured { uv: &uv, w: 16, h: 16, px: &tex });
        assert_eq!(good, SpriteScore { silhouette: 1.0, colour: 0.0 });
        // a texture laid on mirrored is a wrong picture: same shape, colours off
        let flip = |p: [f64; 3], _: [f64; 3]| [1.0 - (p[0] + 16.0) / 32.0, p[2] / 32.0];
        let bad = sprite_match_textured(&m, &s, &Textured { uv: &flip, w: 16, h: 16, px: &tex });
        assert_eq!(bad.silhouette, 1.0);
        assert!(bad.colour > 90.0, "{bad:?}");
        // v up: upside down is wrong too on a picture with a red top and a green foot
        let mut px = vec![C; 256];
        for y in 4..12 {
            for x in 4..12 {
                px[x + y * 16] = if y < 8 { R } else { [0, 255, 0, 255] };
            }
        }
        let s2 = Sprite { w: 16, h: 16, px };
        let tex2: Vec<[u8; 3]> = s2.px.iter().map(|p| [p[0], p[1], p[2]]).collect();
        assert_eq!(sprite_match_textured(&m, &s2, &Textured { uv: &uv, w: 16, h: 16, px: &tex2 }).colour, 0.0);
        let down = |p: [f64; 3], _: [f64; 3]| [(p[0] + 16.0) / 32.0, 1.0 - p[2] / 32.0];
        assert!(sprite_match_textured(&m, &s2, &Textured { uv: &down, w: 16, h: 16, px: &tex2 }).colour > 90.0);
        // a texture whose size does not match its pixels is not read: the flat score
        assert_eq!(sprite_match_textured(&m, &s, &Textured { uv: &uv, w: 16, h: 15, px: &tex }), flat);
    }

    #[test]
    fn gate_texts() {
        let e = gate(&SpriteScore { silhouette: 0.912, colour: 97.0 }).unwrap_err();
        assert_eq!(e, "silhouette 0.912 < 0.95; colour 97 > 90");
    }
}
