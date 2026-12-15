//! Sprites (flat RGBA pictures): reading, the black outline network, the region map and the
//! no-recipe flat voxel grid.

use crate::flat::{self, Flat};
use crate::grid::Grid;
use crate::png::{png_read, Image};
use crate::vox;
use std::collections::{BTreeMap, BTreeSet};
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

/// The outline for a dark threshold `t`. `t == 0` is `outline_mask` (only pure black). Above 0: the
/// pixels with max(r, g, b) <= t that are 8-connected through such pixels to a transparent pixel or the
/// picture edge (a dark outline that is not pure black, as in 128 px pixel art).
pub fn outline_mask_dark(s: &Sprite, t: u8) -> Vec<bool> {
    if t == 0 {
        return outline_mask(s);
    }
    let (w, h) = (s.w as i32, s.h as i32);
    let idx = |x: i32, y: i32| (x + y * w) as usize;
    let dark = |x: i32, y: i32| {
        let p = s.at(x, y);
        p[3] > 0 && p[0].max(p[1]).max(p[2]) <= t
    };
    let mut net = vec![false; s.w * s.h];
    let mut stack = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let open = (-1..=1).any(|dy| (-1..=1).any(|dx| !s.opaque(x + dx, y + dy)));
            if dark(x, y) && open {
                net[idx(x, y)] = true;
                stack.push((x, y));
            }
        }
    }
    while let Some((x, y)) = stack.pop() {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (nx, ny) = (x + dx, y + dy);
                if nx >= 0 && ny >= 0 && nx < w && ny < h && dark(nx, ny) && !net[idx(nx, ny)] {
                    net[idx(nx, ny)] = true;
                    stack.push((nx, ny));
                }
            }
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
#[cfg(test)]
pub fn region_map(s: &Sprite, o: Outline) -> Result<RegionMap, String> {
    region_map_with(s, o, 0, 0)
}

/// Colour distance of the sprite gate: |dr| + |dg| + |db|.
pub fn colour_dist(a: [u8; 3], b: [u8; 3]) -> u32 {
    (0..3).map(|k| (a[k] as i32 - b[k] as i32).unsigned_abs()).sum()
}

/// `region_map` with the outline of `outline_mask_dark(s, dark)` and, for `merge > 0`, neighbouring
/// regions joined: regions are taken as anchors largest first (ties: first pixel in row-major
/// order); an anchor takes every region reachable through 4-neighbouring regions whose colour is
/// within `merge` of the anchor's own colour (`colour_dist`; no chaining away from the anchor). A merged
/// region keeps the anchor's colour. Then specks (merged regions under w*h/512 px) join their
/// nearest-colour neighbour. Regions are numbered by first pixel as before.
pub fn region_map_with(s: &Sprite, o: Outline, dark: u8, merge: u32) -> Result<RegionMap, String> {
    let m = base_regions(s, o, dark)?;
    if merge == 0 || m.regions.len() < 2 {
        return Ok(m);
    }
    Ok(merge_regions(m, s.w, merge))
}

fn merge_regions(m: RegionMap, w: usize, merge: u32) -> RegionMap {
    let n = m.regions.len();
    let h = m.h;
    let mut adj: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
    for y in 0..h {
        for x in 0..w {
            let a = m.id[x + y * w] as usize;
            if a == 0 {
                continue;
            }
            for (nx, ny) in [(x + 1, y), (x, y + 1)] {
                if nx < w && ny < h {
                    let b = m.id[nx + ny * w] as usize;
                    if b != 0 && b != a {
                        adj[a - 1].insert(b - 1);
                        adj[b - 1].insert(a - 1);
                    }
                }
            }
        }
    }
    let mut order: Vec<usize> = (0..n).collect();
    // ids are already in row-major order of first pixel, so the index breaks ties
    order.sort_by_key(|&k| (std::cmp::Reverse(m.regions[k].pixels), k));
    let mut group = vec![usize::MAX; n];
    let mut anchors: Vec<usize> = Vec::new();
    for &a in &order {
        if group[a] != usize::MAX {
            continue;
        }
        let g = anchors.len();
        anchors.push(a);
        group[a] = g;
        let mut stack = vec![a];
        while let Some(r) = stack.pop() {
            for &b in &adj[r] {
                if group[b] == usize::MAX && colour_dist(m.regions[b].colour, m.regions[a].colour) <= merge {
                    group[b] = g;
                    stack.push(b);
                }
            }
        }
    }
    let mut first_old = vec![usize::MAX; anchors.len()];
    for k in 0..n {
        first_old[group[k]] = first_old[group[k]].min(k);
    }
    // Specks: a group under w*h/512 px (32 px on a 128 px picture, 1 px on a 32 px one) is detail, not a
    // region: it joins the neighbouring group of the nearest colour (ties: the larger, then the first),
    // smallest groups first, until none is left that has a neighbour.
    let min_px = w * h / 512;
    if min_px > 0 {
        let ng = anchors.len();
        let mut size = vec![0usize; ng];
        for k in 0..n {
            size[group[k]] += m.regions[k].pixels;
        }
        let mut gadj: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); ng];
        for k in 0..n {
            for &b in &adj[k] {
                if group[b] != group[k] {
                    gadj[group[k]].insert(group[b]);
                }
            }
        }
        let col = |g: usize| m.regions[anchors[g]].colour;
        let mut into: Vec<usize> = (0..ng).collect();
        let root = |into: &Vec<usize>, mut g: usize| {
            while into[g] != g {
                g = into[g];
            }
            g
        };
        loop {
            let mut live: Vec<usize> = (0..ng).filter(|&g| into[g] == g && size[g] < min_px).collect();
            live.sort_by_key(|&g| (size[g], first_old[g]));
            let mut changed = false;
            for g in live {
                if into[g] != g || size[g] >= min_px {
                    continue;
                }
                let nb: BTreeSet<usize> = gadj[g].iter().map(|&o| root(&into, o)).filter(|&o| o != g).collect();
                let Some(&t) = nb.iter().min_by_key(|&&o| (colour_dist(col(g), col(o)), std::cmp::Reverse(size[o]), first_old[o]))
                else {
                    continue;
                };
                into[g] = t;
                size[t] += size[g];
                let moved = std::mem::take(&mut gadj[g]);
                gadj[t].extend(moved);
                first_old[t] = first_old[t].min(first_old[g]);
                changed = true;
            }
            if !changed {
                break;
            }
        }
        let roots: Vec<usize> = (0..ng).map(|g| root(&into, g)).collect();
        for g in group.iter_mut() {
            *g = roots[*g];
        }
        // only root groups remain: renumber them densely, keeping their anchors
        let keep: Vec<usize> = (0..ng).filter(|&g| roots[g] == g).collect();
        let mut dense = vec![usize::MAX; ng];
        for (i, &g) in keep.iter().enumerate() {
            dense[g] = i;
        }
        for g in group.iter_mut() {
            *g = dense[*g];
        }
        anchors = keep.iter().map(|&g| anchors[g]).collect();
        first_old = keep.iter().map(|&g| first_old[g]).collect();
    }
    // new numbers: groups by their first pixel (the lowest old id in the group)
    let mut gorder: Vec<usize> = (0..anchors.len()).collect();
    gorder.sort_by_key(|&g| first_old[g]);
    let mut gpixels = vec![0usize; anchors.len()];
    for k in 0..n {
        gpixels[group[k]] += m.regions[k].pixels;
    }
    let mut new_id = vec![0u16; anchors.len()];
    let mut regions = Vec::with_capacity(anchors.len());
    for (i, &g) in gorder.iter().enumerate() {
        new_id[g] = i as u16 + 1;
        regions.push(Region { colour: m.regions[anchors[g]].colour, pixels: gpixels[g], first: m.regions[first_old[g]].first });
    }
    let id = m.id.iter().map(|&k| if k == 0 { 0 } else { new_id[group[k as usize - 1]] }).collect();
    RegionMap { w: m.w, h: m.h, id, outline: m.outline, regions }
}

fn base_regions(s: &Sprite, o: Outline, dark: u8) -> Result<RegionMap, String> {
    let (w, h) = (s.w as i32, s.h as i32);
    let outline = outline_mask_dark(s, dark);
    let body = |x: i32, y: i32| -> bool {
        s.opaque(x, y) && (o == Outline::Keep || !outline[(x + y * w) as usize])
    };
    // u32 while flooding, so a picture with more regions than u16 holds still ends (then Err); past
    // MAX_REGIONS the regions are only counted, so a hostile picture (a 4096 px checkerboard has 16.7
    // million) does not keep a list of millions
    let mut id = vec![0u32; s.w * s.h];
    let mut regions: Vec<Region> = Vec::new();
    let mut count = 0usize;
    let mut stack = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if !body(x, y) || id[(x + y * w) as usize] != 0 {
                continue;
            }
            let p = s.at(x, y);
            let col = [p[0], p[1], p[2]];
            count += 1;
            let n = count as u32;
            let mut pixels = 0;
            stack.push((x, y));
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
            if count <= MAX_REGIONS {
                regions.push(Region { colour: col, pixels, first: (x as usize, y as usize) });
            }
        }
    }
    if count > MAX_REGIONS {
        return Err(format!("sprite: too many regions ({count} > {MAX_REGIONS})"));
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
        self.push_list(&mut t);
        t
    }

    /// `to_text` for pictures up to 32 px per side; larger ones print a map of b x b px cells
    /// (b = ceil(max side / 32)), each cell showing its most common token (ties: a region before
    /// `#` before `.`, then the lower id), and the same region list.
    pub fn to_text_compact(&self) -> String {
        let side = self.w.max(self.h);
        if side <= 32 {
            return self.to_text();
        }
        let b = side.div_ceil(32);
        let (cw, ch) = (self.w.div_ceil(b), self.h.div_ceil(b));
        let mut t = format!("regions {} (map {cw}x{ch}, one cell = {b}x{b} px, most common region)\n", self.regions.len());
        for cy in 0..ch {
            let row: Vec<String> = (0..cw)
                .map(|cx| {
                    // key: 0.. region id, then u32::MAX - 1 for '#', u32::MAX for '.'
                    let mut count: BTreeMap<u32, usize> = BTreeMap::new();
                    for y in cy * b..((cy + 1) * b).min(self.h) {
                        for x in cx * b..((cx + 1) * b).min(self.w) {
                            let i = x + y * self.w;
                            let key = match self.id[i] {
                                0 if self.outline[i] => u32::MAX - 1,
                                0 => u32::MAX,
                                n => n as u32,
                            };
                            *count.entry(key).or_insert(0) += 1;
                        }
                    }
                    let mut best = (0usize, u32::MAX);
                    for (&k, &c) in &count {
                        if c > best.0 {
                            best = (c, k);
                        }
                    }
                    match best.1 {
                        u32::MAX => format!("{:>3}", "."),
                        k if k == u32::MAX - 1 => format!("{:>3}", "#"),
                        k => format!("{:>3}", k),
                    }
                })
                .collect();
            t.push_str(&row.join(" "));
            t.push('\n');
        }
        self.push_list(&mut t);
        t
    }

    fn push_list(&self, t: &mut String) {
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
    fn dark_outline_rule() {
        const D: [u8; 4] = [20, 10, 5, 255]; // max 20
        const E: [u8; 4] = [21, 0, 0, 255]; // max 21, too light for 20
        #[rustfmt::skip]
        let s = sp(6, 5, &[
            C, D, D, D, D, C,
            D, R, R, R, R, D,
            D, R, D, R, E, D,
            C, R, R, R, R, D,
            C, C, D, D, D, C,
        ]);
        // threshold 0 is today's rule: only pure black, so nothing here
        assert_eq!(outline_mask_dark(&s, 0), outline_mask(&s));
        assert!(outline_mask_dark(&s, 0).iter().all(|&o| !o));
        let m = outline_mask_dark(&s, 20);
        let at = |x: usize, y: usize| m[x + y * 6];
        for (x, y) in [(1, 0), (4, 0), (0, 1), (0, 2), (5, 1), (5, 3), (2, 4), (4, 4)] {
            assert!(at(x, y), "ring pixel ({x},{y})");
        }
        // an inner dark pixel not reaching the ring through dark pixels stays body; E is too light
        assert!(!at(2, 2), "inner dark pixel");
        assert!(!at(4, 2), "max 21 > 20");
        assert!(!at(1, 1));
        assert_eq!(m.iter().filter(|&&o| o).count(), 12);
        // 8-connected: a dark pixel touching the ring only at a corner joins it
        #[rustfmt::skip]
        let s = sp(4, 4, &[
            D, D, D, D,
            D, R, R, D,
            D, R, D, R,
            D, D, R, R,
        ]);
        let m = outline_mask_dark(&s, 20);
        assert!(m[2 + 2 * 4], "corner-touching dark pixel joins the outline");
        // a kept outline: dark ring pixels are body; dropped: they are not
        let d = region_map_with(&s, Outline::Drop, 20, 0).unwrap();
        assert_eq!(d.id.iter().filter(|&&i| i != 0).count(), 6);
        let k = region_map_with(&s, Outline::Keep, 20, 0).unwrap();
        assert_eq!(k.id.iter().filter(|&&i| i != 0).count(), 16);
        assert_eq!(k.outline, m);
    }

    #[test]
    fn merge_joins_near_colours() {
        const R2: [u8; 4] = [235, 10, 10, 255]; // 40 from R
        const R3: [u8; 4] = [215, 20, 20, 255]; // 40 from R2, 80 from R
        #[rustfmt::skip]
        let s = sp(5, 2, &[
            R, R2, R3, G, G,
            R, R2, R3, B, B,
        ]);
        // merge 0 is today: one region per colour patch
        let m0 = region_map_with(&s, Outline::Keep, 0, 0).unwrap();
        assert_eq!(m0.regions.len(), 5);
        assert_eq!(m0.to_text(), region_map(&s, Outline::Keep).unwrap().to_text());
        // merge 40: the anchor is the largest region (ties: first in row-major order), R; R2 is within 40
        // of R and joins, R3 is 80 from R and does not (no chaining through R2)
        let m = region_map_with(&s, Outline::Keep, 0, 40).unwrap();
        assert_eq!(m.regions.len(), 4);
        assert_eq!(&m.id[0..5], &[1, 1, 2, 3, 3]);
        assert_eq!(&m.id[5..10], &[1, 1, 2, 4, 4]);
        assert_eq!(m.regions[0].colour, [255, 0, 0]);
        assert_eq!(m.regions[0].pixels, 4);
        assert_eq!(m.regions[0].first, (0, 0));
        // the larger region anchors: a 3-px R2 patch takes the 1-px R beside it, and keeps its colour
        let s = sp(4, 1, &[R, R2, R2, R2]);
        let m = region_map_with(&s, Outline::Keep, 0, 40).unwrap();
        assert_eq!(m.regions.len(), 1);
        assert_eq!(m.regions[0].colour, [235, 10, 10]);
        assert_eq!(m.regions[0].first, (0, 0));
        // regions that are not neighbours never merge
        let s = sp(3, 1, &[R, C, R2]);
        assert_eq!(region_map_with(&s, Outline::Keep, 0, 40).unwrap().regions.len(), 2);
    }

    #[test]
    fn merge_absorbs_specks() {
        // 32 x 32: specks are regions under 2 px; a 1-px G speck in R joins R, a 2-px B patch stays
        let mut px = vec![R; 32 * 32];
        px[5 + 5 * 32] = G;
        px[20 + 20 * 32] = B;
        px[21 + 20 * 32] = B;
        let s = sp(32, 32, &px);
        assert_eq!(region_map_with(&s, Outline::Keep, 0, 0).unwrap().regions.len(), 3);
        let m = region_map_with(&s, Outline::Keep, 0, 1).unwrap();
        assert_eq!(m.regions.len(), 2);
        assert_eq!(m.regions[0].colour, [255, 0, 0]);
        assert_eq!(m.regions[0].pixels, 32 * 32 - 2);
        assert_eq!(m.id[5 + 5 * 32], 1);
        assert_eq!(m.id[20 + 20 * 32], 2);
        // a speck takes the neighbour of the nearest colour: G (0,255,0) next to R and to a near-green
        let mut px = vec![R; 32 * 32];
        for y in 0..32 {
            for x in 16..32 {
                px[x + y * 32] = [0, 200, 0, 255];
            }
        }
        px[16 + 3 * 32] = G;
        let m = region_map_with(&sp(32, 32, &px), Outline::Keep, 0, 1).unwrap();
        assert_eq!(m.regions.len(), 2);
        assert_eq!(m.id[16 + 3 * 32], m.id[17 + 3 * 32]);
    }

    #[test]
    fn region_limit_is_exact() {
        // 65535 one-pixel dots fit (ids 1..=65535 in row-major order); one more is an Err with the count
        let dots = |n: usize| {
            let mut px = vec![C; 512 * 512];
            for k in 0..n {
                px[2 * (k % 256) + 2 * (k / 256) * 512] = R;
            }
            sp(512, 512, &px)
        };
        let s = dots(MAX_REGIONS);
        let m = region_map(&s, Outline::Keep).unwrap();
        assert_eq!(m.regions.len(), MAX_REGIONS);
        assert_eq!(m.id[2], 2);
        assert_eq!(m.id[2 * 255 + 2 * 255 * 512], 0);
        assert_eq!(m.regions[MAX_REGIONS - 1].first, (2 * 254, 2 * 255));
        // merging keeps every lone dot (no neighbours, so not even a speck can join anything)
        for merge in [1, 40] {
            let g = region_map_with(&s, Outline::Keep, 0, merge).unwrap();
            assert_eq!(g.id, m.id);
            assert!(g.regions.iter().all(|r| r.pixels == 1));
        }
        let e = region_map(&dots(MAX_REGIONS + 1), Outline::Keep).err().expect("too many");
        assert_eq!(e, "sprite: too many regions (65536 > 65535)");
        // a checkerboard: every pixel its own region; the count stays exact past the limit
        let px: Vec<[u8; 4]> = (0..300 * 300).map(|i| if (i % 300 + i / 300) % 2 == 0 { R } else { B }).collect();
        let e = region_map(&sp(300, 300, &px), Outline::Keep).err().expect("too many");
        assert_eq!(e, "sprite: too many regions (90000 > 65535)");
    }

    #[test]
    fn big_map_is_compact() {
        // up to 32 px per side the full map (unchanged); larger pictures print one cell per block
        let s = sp(4, 2, &[R, R, G, C, B, R, G, C]);
        let m = region_map(&s, Outline::Keep).unwrap();
        assert_eq!(m.to_text(), m.to_text_compact());
        let mut px = vec![C; 128 * 128];
        for y in 0..64 {
            for x in 0..128 {
                px[x + y * 128] = if x < 64 { R } else { G };
            }
        }
        let s = sp(128, 128, &px);
        let t = region_map(&s, Outline::Keep).unwrap().to_text_compact();
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines[0], "regions 2 (map 32x32, one cell = 4x4 px, most common region)");
        assert_eq!(lines.len(), 1 + 32 + 2);
        assert_eq!(lines[1], format!("{}{}", "  1 ".repeat(16), "  2 ".repeat(16)).trim_end());
        assert_eq!(lines[32], vec!["  ."; 32].join(" "));
        assert_eq!(lines[33], "1 ff0000 pixels 4096 first 0,0");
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
