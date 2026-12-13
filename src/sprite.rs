//! Sprites (flat RGBA pictures): reading, the black outline network, the region map and the
//! no-recipe flat voxel grid.

use crate::flat::{self, Flat};
use crate::grid::Grid;
use crate::png::{png_read, Image};
use crate::vox;
use std::collections::BTreeSet;
use std::path::Path;

/// Row-major, row 0 = top, straight RGBA.
pub struct Sprite {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[u8; 4]>,
}

impl Sprite {
    pub fn from_image(i: Image) -> Sprite {
        Sprite { w: i.w, h: i.h, px: i.px }
    }

    /// Front layer of a flat model; `py = h - 1 - z`, alpha 255 where filled, 0 elsewhere.
    pub fn from_flat(g: &Grid, f: &Flat) -> Sprite {
        let (w, h) = (g.w, g.h);
        let mut px = vec![[0u8; 4]; w * h];
        for z in 0..h {
            for x in 0..w {
                let ci = f.px[x + z * w];
                if ci != 0 {
                    let c = g.colour(ci);
                    px[x + (h - 1 - z) * w] = [c[0], c[1], c[2], 255];
                }
            }
        }
        Sprite { w, h, px }
    }

    /// `.vox` via the flat detector (not flat is an error), anything else as a PNG.
    pub fn read(path: &Path) -> Result<Sprite, String> {
        let is_vox = path.extension().map(|e| e.eq_ignore_ascii_case("vox")).unwrap_or(false);
        if is_vox {
            let m = vox::read(path)?;
            let g = Grid::from_model(&m);
            let f = flat::detect(&g).ok_or_else(|| "recipe needs a flat model".to_string())?;
            Ok(Sprite::from_flat(&g, &f))
        } else {
            Ok(Sprite::from_image(png_read(path)?))
        }
    }

    /// Pixel at (x, y); out of range is transparent.
    pub fn at(&self, x: i32, y: i32) -> [u8; 4] {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h {
            return [0, 0, 0, 0];
        }
        self.px[x as usize + y as usize * self.w]
    }

    /// Alpha > 0 and r + g + b == 0.
    pub fn is_black(&self, x: i32, y: i32) -> bool {
        let p = self.at(x, y);
        p[3] > 0 && p[0] as u32 + p[1] as u32 + p[2] as u32 == 0
    }

    fn opaque(&self, x: i32, y: i32) -> bool {
        self.at(x, y)[3] > 0
    }
}

/// The black network: black pixels 4-connected through black to a black pixel with a transparent
/// or off-image 4-neighbour, minus separator runs (a run of opaque black pixels lying between two
/// non-black opaque pixels in one row or one column).
pub fn outline_mask(s: &Sprite) -> Vec<bool> {
    let (w, h) = (s.w as i32, s.h as i32);
    let idx = |x: i32, y: i32| (x + y * w) as usize;
    let dirs = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    let mut net = vec![false; s.w * s.h];
    let mut stack = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if s.is_black(x, y) && dirs.iter().any(|&(dx, dy)| !s.opaque(x + dx, y + dy)) {
                net[idx(x, y)] = true;
                stack.push((x, y));
            }
        }
    }
    while let Some((x, y)) = stack.pop() {
        for (dx, dy) in dirs {
            let (nx, ny) = (x + dx, y + dy);
            if s.is_black(nx, ny) && !net[idx(nx, ny)] {
                net[idx(nx, ny)] = true;
                stack.push((nx, ny));
            }
        }
    }
    // separator runs, per row and per column
    let mut sep = vec![false; s.w * s.h];
    let non_black = |x: i32, y: i32| s.opaque(x, y) && !s.is_black(x, y);
    for y in 0..h {
        let mut x = 0;
        while x < w {
            if !s.is_black(x, y) {
                x += 1;
                continue;
            }
            let start = x;
            while x < w && s.is_black(x, y) {
                x += 1;
            }
            if non_black(start - 1, y) && non_black(x, y) {
                for xx in start..x {
                    sep[idx(xx, y)] = true;
                }
            }
        }
    }
    for x in 0..w {
        let mut y = 0;
        while y < h {
            if !s.is_black(x, y) {
                y += 1;
                continue;
            }
            let start = y;
            while y < h && s.is_black(x, y) {
                y += 1;
            }
            if non_black(x, start - 1) && non_black(x, y) {
                for yy in start..y {
                    sep[idx(x, yy)] = true;
                }
            }
        }
    }
    for (n, p) in net.iter_mut().zip(&sep) {
        if *p {
            *n = false;
        }
    }
    net
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outline {
    Drop,
    Keep,
}

pub struct Region {
    pub colour: [u8; 3],
    pub pixels: usize,
    /// (x, y) of the first pixel in row-major order.
    pub first: (usize, usize),
}

pub struct RegionMap {
    pub w: usize,
    pub h: usize,
    /// 0 = transparent or dropped outline, else region number (1-based).
    pub id: Vec<u16>,
    pub outline: Vec<bool>,
    /// `regions[k - 1]` is id k.
    pub regions: Vec<Region>,
}

/// Most regions a sprite may have: region ids are u16 and 0 means "no region".
pub const MAX_REGIONS: usize = u16::MAX as usize;

/// Body = opaque and (not outline, or `o == Keep`); regions = 4-connected components of equal RGB
/// among body pixels, numbered from 1 in row-major order of their first pixel.
/// Err `sprite: too many regions (N > 65535)` when the ids do not fit in u16.
pub fn region_map(s: &Sprite, o: Outline) -> Result<RegionMap, String> {
    let (w, h) = (s.w as i32, s.h as i32);
    let outline = outline_mask(s);
    let body = |x: i32, y: i32| -> bool {
        s.opaque(x, y) && (o == Outline::Keep || !outline[(x + y * w) as usize])
    };
    // u32 while flooding, so a picture with more regions than u16 holds still ends (then Err)
    let mut id = vec![0u32; s.w * s.h];
    let mut regions: Vec<Region> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if !body(x, y) || id[(x + y * w) as usize] != 0 {
                continue;
            }
            let p = s.at(x, y);
            let col = [p[0], p[1], p[2]];
            let n = (regions.len() + 1) as u32;
            let mut pixels = 0;
            let mut stack = vec![(x, y)];
            id[(x + y * w) as usize] = n;
            while let Some((cx, cy)) = stack.pop() {
                pixels += 1;
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let (nx, ny) = (cx + dx, cy + dy);
                    if body(nx, ny) && id[(nx + ny * w) as usize] == 0 {
                        let q = s.at(nx, ny);
                        if [q[0], q[1], q[2]] == col {
                            id[(nx + ny * w) as usize] = n;
                            stack.push((nx, ny));
                        }
                    }
                }
            }
            regions.push(Region { colour: col, pixels, first: (x as usize, y as usize) });
        }
    }
    if regions.len() > MAX_REGIONS {
        return Err(format!("sprite: too many regions ({} > {MAX_REGIONS})", regions.len()));
    }
    let id = id.into_iter().map(|k| k as u16).collect();
    Ok(RegionMap { w: s.w, h: s.h, id, outline, regions })
}

impl RegionMap {
    /// `regions N`, then one line per row of 3-char right-aligned space-separated tokens (`.`
    /// transparent, `#` dropped outline, else the id), then `N rrggbb pixels P first x,y` per region.
    pub fn to_text(&self) -> String {
        let mut t = format!("regions {}\n", self.regions.len());
        for y in 0..self.h {
            let row: Vec<String> = (0..self.w)
                .map(|x| {
                    let i = x + y * self.w;
                    match self.id[i] {
                        0 if self.outline[i] => format!("{:>3}", "#"),
                        0 => format!("{:>3}", "."),
                        n => format!("{:>3}", n),
                    }
                })
                .collect();
            t.push_str(&row.join(" "));
            t.push('\n');
        }
        for (k, r) in self.regions.iter().enumerate() {
            t.push_str(&format!(
                "{} {:02x}{:02x}{:02x} pixels {} first {},{}\n",
                k + 1,
                r.colour[0],
                r.colour[1],
                r.colour[2],
                r.pixels,
                r.first.0,
                r.first.1
            ));
        }
        t
    }
}

/// The no-recipe slab input: every opaque pixel (outline kept) is one voxel at `(x, 0, h-1-py)` in
/// a `w x 1 x h` grid; palette = distinct RGB ascending from index 1.
pub fn flat_grid(s: &Sprite) -> Result<Grid, String> {
    let cols: BTreeSet<[u8; 3]> = s.px.iter().filter(|p| p[3] > 0).map(|p| [p[0], p[1], p[2]]).collect();
    if cols.len() > 255 {
        return Err(format!("sprite has {} colours (max 255)", cols.len()));
    }
    let list: Vec<[u8; 3]> = cols.into_iter().collect();
    let mut palette = [[0u8; 4]; 256];
    for (i, c) in list.iter().enumerate() {
        palette[i] = [c[0], c[1], c[2], 255];
    }
    let mut g = Grid::new(s.w, 1, s.h, palette);
    for py in 0..s.h {
        for x in 0..s.w {
            let p = s.px[x + py * s.w];
            if p[3] > 0 {
                let ci = list.binary_search(&[p[0], p[1], p[2]]).unwrap() + 1;
                g.set(x, 0, s.h - 1 - py, ci as u8);
            }
        }
    }
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::meshcheck;
    use crate::testutil::{data, data_sprites};

    const K: [u8; 4] = [0, 0, 0, 255];
    const R: [u8; 4] = [255, 0, 0, 255];
    const G: [u8; 4] = [0, 255, 0, 255];
    const B: [u8; 4] = [0, 0, 255, 255];
    const C: [u8; 4] = [0, 0, 0, 0];

    fn sp(w: usize, h: usize, px: &[[u8; 4]]) -> Sprite {
        assert_eq!(px.len(), w * h);
        Sprite { w, h, px: px.to_vec() }
    }

    #[test]
    fn outline_and_separator() {
        #[rustfmt::skip]
        let s = sp(7, 3, &[
            K, K, K, K, K, K, C,
            K, R, K, K, G, K, C,
            K, K, K, K, K, K, C,
        ]);
        let m = outline_mask(&s);
        let at = |x: usize, y: usize| m[x + y * 7];
        assert!(!at(2, 1) && !at(3, 1), "separator pair is not outline");
        assert!(at(0, 1) && at(5, 1), "outer blacks are outline");
        assert!(at(0, 0) && at(3, 0) && at(2, 2));
        assert!(!at(1, 1) && !at(4, 1) && !at(6, 1));
    }

    #[test]
    fn region_numbering() {
        let s = sp(4, 2, &[R, R, G, C, B, R, G, C]);
        let m = region_map(&s, Outline::Keep).unwrap();
        assert_eq!(&m.id[0..4], &[1, 1, 2, 0]);
        assert_eq!(&m.id[4..8], &[3, 1, 2, 0]);
        assert_eq!(m.regions[0].pixels, 3);
        assert_eq!(m.regions[0].first, (0, 0));
        assert_eq!(m.regions[2].first, (0, 1));
    }

    #[test]
    fn drop_vs_keep() {
        #[rustfmt::skip]
        let s = sp(3, 3, &[
            K, K, K,
            K, R, K,
            K, K, K,
        ]);
        let d = region_map(&s, Outline::Drop).unwrap();
        assert_eq!(d.regions.len(), 1);
        assert_eq!(d.regions[0].colour, [255, 0, 0]);
        assert_eq!(d.id.iter().filter(|&&i| i == 0).count(), 8);
        assert_eq!(d.outline.iter().filter(|&&o| o).count(), 8);
        assert_eq!(region_map(&s, Outline::Keep).unwrap().regions.len(), 2);
    }

    #[test]
    fn text_is_stable() {
        let s = sp(4, 2, &[R, R, G, C, B, R, G, C]);
        let want = "regions 3\n  1   1   2   .\n  3   1   2   .\n\
                    1 ff0000 pixels 3 first 0,0\n2 00ff00 pixels 2 first 2,0\n3 0000ff pixels 1 first 0,1\n";
        assert_eq!(region_map(&s, Outline::Keep).unwrap().to_text(), want);
        // dropped outline shows as #
        let ring = sp(3, 1, &[K, R, C]);
        assert_eq!(region_map(&ring, Outline::Drop).unwrap().to_text(), "regions 1\n  #   1   .\n1 ff0000 pixels 1 first 1,0\n");
    }

    #[test]
    fn flat_grid_matches_slab_path() {
        let s = sp(3, 2, &[R, R, G, R, G, G]);
        let g = flat_grid(&s).unwrap();
        assert_eq!((g.w, g.d, g.h), (3, 1, 2));
        let f = flat::detect(&g).expect("flat");
        let m = flat::slab(&g, &f);
        let r = meshcheck(&m);
        assert_eq!((r.open_edges, r.nonmanifold_edges), (0, 0), "{r:?}");
        // the back-converted sprite equals the source
        let back = Sprite::from_flat(&g, &f);
        assert_eq!(back.px, s.px);

        let many: Vec<[u8; 4]> = (0..16 * 17).map(|i| [i as u8, (i / 256) as u8, 1, 255]).collect();
        let e = flat_grid(&sp(16, 17, &many)).err().expect("too many colours");
        assert!(e.contains("max 255"), "{e}");
    }

    #[test]
    fn sprite_from_vox_equals_png() {
        let (Some(v), Some(p)) = (data("uwr-items"), data_sprites()) else { return };
        let a = Sprite::read(&v.join("003-dagger.vox")).unwrap();
        let b = Sprite::read(&p.join("003-dagger.png")).unwrap();
        assert_eq!((a.w, a.h), (b.w, b.h));
        for (i, (x, y)) in a.px.iter().zip(&b.px).enumerate() {
            assert_eq!(x[3] > 0, y[3] > 0, "mask differs at {i}");
            if x[3] > 0 {
                assert_eq!(x[..3], y[..3], "rgb differs at {i}");
            }
        }
    }

    #[test]
    fn real_sword_separator() {
        let Some(p) = data_sprites() else { return };
        let s = Sprite::read(&p.join("004-shortsword.png")).unwrap();
        let m = region_map(&s, Outline::Drop).unwrap();
        let id = |x: usize, y: usize| m.id[x + y * m.w];
        assert_ne!(id(10, 8), 0);
        assert_ne!(id(11, 8), 0);
        assert_eq!(id(1, 1), 0);
        assert_eq!(id(0, 0), 0);
    }
}
