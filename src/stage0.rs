//! Stage 0: a sprite plus a recipe become 3D voxels (slab, box, roll, blade, dome, ball, rim).

use crate::recipe::{assign, Axis, ColourMode, PartSpec, Pieces, Recipe, Shape};
use crate::sprite::{region_map, RegionMap, Sprite};
use crate::vox::VoxModel;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    pub lo: [u8; 3],
    pub hi: [u8; 3],
    /// t = a + b*u + c*v over front units (u = px + 0.5, v = h_px - py - 0.5).
    pub plane: [f64; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct PartInfo {
    pub name: String,
    pub colour: [u8; 3],
    pub gradient: Option<Gradient>,
}

pub struct Solid {
    pub w: usize,
    pub d: usize,
    pub h: usize,
    pub scale: usize,
    /// The sprite plane, `d / 2` (d is even).
    pub y_mid: f64,
    /// Index `x + w*(y + d*z)`; 0 empty, k = `parts[k-1]`.
    pub part: Vec<u16>,
    /// 0 empty, k = body k-1 (always 1 when pieces = one).
    pub body: Vec<u16>,
    pub parts: Vec<PartInfo>,
    pub bodies: usize,
    /// Per sprite pixel (row-major, row 0 top): part + 1 or 0.
    pub px_part: Vec<u16>,
    /// Per sprite pixel: in a region the recipe drops (not modelled, background for the gates).
    pub dropped: Vec<bool>,
    /// Per body (index = body - 1), `pieces: separate` only: front footprint in sprite pixels and
    /// the region ids in it (ascending). Empty for `pieces: one`.
    pub body_px: Vec<(usize, Vec<u16>)>,
}

const NB: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

fn luma(c: [u8; 3]) -> f64 {
    0.299 * c[0] as f64 + 0.587 * c[1] as f64 + 0.114 * c[2] as f64
}

/// 4-connected components of the pixels where `px_part != 0`, numbered from 1 by first pixel
/// (row-major). Returns (label per pixel, count).
fn front_components(w: usize, h: usize, px_part: &[u16]) -> (Vec<u32>, usize) {
    let mut lab = vec![0u32; w * h];
    let mut n = 0u32;
    for i in 0..w * h {
        if px_part[i] == 0 || lab[i] != 0 {
            continue;
        }
        n += 1;
        lab[i] = n;
        let mut stack = vec![i];
        while let Some(k) = stack.pop() {
            let (x, y) = ((k % w) as i32, (k / w) as i32);
            for (dx, dy) in NB {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                    continue;
                }
                let j = nx as usize + ny as usize * w;
                if px_part[j] != 0 && lab[j] == 0 {
                    lab[j] = n;
                    stack.push(j);
                }
            }
        }
    }
    (lab, n as usize)
}

/// Joins separate front pieces through outline pixels (not dropped ones); adds the part "bridge" when needed.
fn bridge(
    m: &RegionMap,
    dropped: &[bool],
    px_part: &mut [u16],
    specs: &mut Vec<PartSpec>,
    n_recipe: usize,
) -> Result<(), String> {
    let (w, h) = (m.w, m.h);
    loop {
        let (lab, n) = front_components(w, h, px_part);
        if n <= 1 {
            return Ok(());
        }
        let mut visited = vec![false; w * h];
        let mut parent = vec![usize::MAX; w * h];
        let mut q = VecDeque::new();
        for i in 0..w * h {
            if lab[i] == 1 {
                visited[i] = true;
                q.push_back(i);
            }
        }
        let mut found = None;
        'bfs: while let Some(i) = q.pop_front() {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            for (dx, dy) in NB {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                    continue;
                }
                let j = nx as usize + ny as usize * w;
                if px_part[j] != 0 {
                    if lab[j] != 1 {
                        found = Some(i);
                        break 'bfs;
                    }
                    continue;
                }
                if !m.outline[j] || dropped[j] || visited[j] {
                    continue;
                }
                visited[j] = true;
                parent[j] = i;
                q.push_back(j);
            }
        }
        let Some(mut at) = found else {
            return Err(format!(
                "parts are not connected: {n} pieces (use \"pieces\": \"separate\" or \"outline\": \"keep\")"
            ));
        };
        if specs.len() == n_recipe {
            specs.push(PartSpec {
                name: "bridge".to_string(),
                regions: vec![],
                colours: vec![],
                rest: false,
                shape: Shape::Slab { thickness: 1.0 },
                shift: 0.0,
            });
        }
        let bi = specs.len() as u16;
        while px_part[at] == 0 {
            px_part[at] = bi;
            at = parent[at];
        }
    }
}

/// Pixel (px, py) of the front point (u, v) when it lies inside part `pi1` (part index + 1).
fn in_part(px_part: &[u16], w: usize, h: usize, pi1: u16, u: f64, v: f64) -> bool {
    let (fu, fv) = (u.floor(), v.floor());
    if fu < 0.0 || fv < 0.0 || fu >= w as f64 || fv >= h as f64 {
        return false;
    }
    let (px, py) = (fu as usize, h - 1 - fv as usize);
    px_part[px + py * w] == pi1
}

fn seg_dist(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) };
    let (cx, cy) = (a.0 + t * dx, a.1 + t * dy);
    ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt()
}

fn principal_axis(pts: &[(f64, f64)]) -> (f64, f64) {
    let n = pts.len() as f64;
    let (mu, mv) = (pts.iter().map(|p| p.0).sum::<f64>() / n, pts.iter().map(|p| p.1).sum::<f64>() / n);
    let (mut a, mut b, mut c) = (0.0, 0.0, 0.0);
    for p in pts {
        let (du, dv) = (p.0 - mu, p.1 - mv);
        a += du * du;
        b += du * dv;
        c += dv * dv;
    }
    if (a - c).abs() < 1e-9 && b.abs() < 1e-9 {
        return (1.0, 0.0);
    }
    let th = 0.5 * (2.0 * b).atan2(a - c);
    let (mut x, mut y) = (th.cos(), th.sin());
    let flip = if x.abs() > 1e-9 { x < 0.0 } else { y < 0.0 };
    if flip {
        x = -x;
        y = -y;
    }
    (x, y)
}

/// Half-thickness (px) of every column of part `pi1`, written into `hh` (columns `x + cw*z`).
fn part_geometry(px_part: &[u16], w: usize, h: usize, scale: usize, pi1: u16, spec: &PartSpec, hh: &mut [f64]) {
    let cw = w * scale;
    let sc = scale as f64;
    let mut pixels: Vec<(usize, usize)> = Vec::new();
    for py in 0..h {
        for px in 0..w {
            if px_part[px + py * w] == pi1 {
                pixels.push((px, py));
            }
        }
    }
    let centres: Vec<(f64, f64)> = pixels.iter().map(|&(px, py)| (px as f64 + 0.5, (h - py) as f64 - 0.5)).collect();
    let mut cols: Vec<(usize, usize)> = Vec::new();
    for z in 0..h * scale {
        for x in 0..cw {
            if px_part[x / scale + (h - 1 - z / scale) * w] == pi1 {
                cols.push((x, z));
            }
        }
    }
    let at = |&(x, z): &(usize, usize)| ((x as f64 + 0.5) / sc, (z as f64 + 0.5) / sc);

    // boundary distance, only when the shape needs it
    let need_e = matches!(spec.shape, Shape::Dome { .. } | Shape::Rim { .. });
    let mut e = Vec::new();
    if need_e {
        let mut edges: Vec<((f64, f64), (f64, f64))> = Vec::new();
        for &(px, py) in &pixels {
            let (u0, v0) = (px as f64, (h - py - 1) as f64);
            let out = |dx: i32, dy: i32| -> bool {
                let (nx, ny) = (px as i32 + dx, py as i32 + dy);
                nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 || px_part[nx as usize + ny as usize * w] != pi1
            };
            if out(1, 0) {
                edges.push(((u0 + 1.0, v0), (u0 + 1.0, v0 + 1.0)));
            }
            if out(-1, 0) {
                edges.push(((u0, v0), (u0, v0 + 1.0)));
            }
            if out(0, -1) {
                edges.push(((u0, v0 + 1.0), (u0 + 1.0, v0 + 1.0)));
            }
            if out(0, 1) {
                edges.push(((u0, v0), (u0 + 1.0, v0)));
            }
        }
        for c in &cols {
            let p = at(c);
            e.push(edges.iter().map(|&(a, b)| seg_dist(p, a, b)).fold(f64::INFINITY, f64::min));
        }
    }
    let emax = e.iter().cloned().fold(0.0, f64::max);

    // axis and slice
    let axis = match &spec.shape {
        Shape::Roll { axis, .. } | Shape::Blade { axis, .. } => Some(*axis),
        _ => None,
    };
    let n_dir = axis.map(|a| {
        let ax = match a {
            Axis::X => (1.0, 0.0),
            Axis::Z => (0.0, 1.0),
            Axis::Auto => principal_axis(&centres),
        };
        (-ax.1, ax.0)
    });
    let step = 1.0 / (4.0 * sc);
    let cap = (w + h) * 4 * scale + 4;
    // (offset of the slice centre from p, half length) along n
    let slice = |p: (f64, f64)| -> (f64, f64) {
        let n = n_dir.unwrap();
        let run = |sign: f64| -> f64 {
            let mut k = 0usize;
            while k < cap && in_part(px_part, w, h, pi1, p.0 + sign * (k + 1) as f64 * step * n.0, p.1 + sign * (k + 1) as f64 * step * n.1) {
                k += 1;
            }
            k as f64 * step + step / 2.0
        };
        let (t1, t0) = (run(1.0), -run(-1.0));
        (-(t0 + t1) / 2.0, (t1 - t0) / 2.0)
    };

    // ball
    let (cen, ball_r) = {
        let n = centres.len() as f64;
        let c = (centres.iter().map(|p| p.0).sum::<f64>() / n, centres.iter().map(|p| p.1).sum::<f64>() / n);
        let mut far: f64 = 0.0;
        for p in &centres {
            for (dx, dy) in [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)] {
                far = far.max(((p.0 + dx - c.0).powi(2) + (p.1 + dy - c.1).powi(2)).sqrt());
            }
        }
        (c, far)
    };

    for (k, c) in cols.iter().enumerate() {
        let p = at(c);
        let v = match &spec.shape {
            Shape::Slab { thickness } => thickness / 2.0,
            Shape::Box { depth } => depth / 2.0,
            Shape::Roll { radius, .. } => {
                let (dv, r) = slice(p);
                let rr = radius.unwrap_or(r);
                (rr * rr - dv * dv).max(0.0).sqrt()
            }
            Shape::Blade { spine, edge, .. } => {
                let (dv, r) = slice(p);
                (edge + (spine - edge) * (1.0 - dv.abs() / r)) / 2.0
            }
            Shape::Dome { centre, rim, falloff } => {
                let t = if emax > 0.0 { e[k] / emax } else { 0.0 };
                (rim + (centre - rim) * (1.0 - (1.0 - t).powf(*falloff))) / 2.0
            }
            Shape::Ball { radius } => {
                let rr = radius.unwrap_or(ball_r);
                (rr * rr - (p.0 - cen.0).powi(2) - (p.1 - cen.1).powi(2)).max(0.0).sqrt()
            }
            Shape::Rim { width, rim, inner } => (if e[k] <= *width { *rim } else { *inner }) / 2.0,
        };
        hh[c.0 + cw * c.1] = v.max(0.5 / sc);
    }
}

fn part_info(s: &Sprite, px_part: &[u16], pi1: u16, name: &str, mode: ColourMode, bridge: bool) -> PartInfo {
    let (w, h) = (s.w, s.h);
    let mut count: BTreeMap<[u8; 3], usize> = BTreeMap::new();
    let mut tones: Vec<([u8; 3], f64, f64)> = Vec::new(); // (rgb, u, v) of every part pixel
    for py in 0..h {
        for px in 0..w {
            if px_part[px + py * w] != pi1 {
                continue;
            }
            let p = s.px[px + py * w];
            let c = [p[0], p[1], p[2]];
            if c != [0, 0, 0] {
                *count.entry(c).or_insert(0) += 1;
            }
            tones.push((c, px as f64 + 0.5, (h - py) as f64 - 0.5));
        }
    }
    let colour = if bridge {
        [0, 0, 0]
    } else {
        let mut best: Option<([u8; 3], usize)> = None;
        for (&c, &n) in &count {
            let better = match best {
                None => true,
                Some((b, bn)) => n > bn || (n == bn && (luma(c), c) < (luma(b), b)),
            };
            if better {
                best = Some((c, n));
            }
        }
        best.map(|b| b.0).unwrap_or([0, 0, 0])
    };
    let mut gradient = None;
    if mode == ColourMode::Gradient && count.len() >= 2 {
        let total: usize = count.values().sum();
        let mean = count.iter().map(|(&c, &n)| luma(c) * n as f64).sum::<f64>() / total as f64;
        // most frequent, ties toward the extreme (lo: lower L, hi: higher L)
        let mut lo: Option<([u8; 3], usize)> = None;
        let mut hi: Option<([u8; 3], usize)> = None;
        for (&c, &n) in &count {
            let l = luma(c);
            if l < mean {
                if lo.map_or(true, |(b, bn)| n > bn || (n == bn && l < luma(b))) {
                    lo = Some((c, n));
                }
            } else if hi.map_or(true, |(b, bn)| n > bn || (n == bn && l > luma(b))) {
                hi = Some((c, n));
            }
        }
        if let (Some((lo, _)), Some((hi, _))) = (lo, hi) {
            let (ll, lh) = (luma(lo), luma(hi));
            let ts: Vec<f64> = tones.iter().map(|t| ((luma(t.0) - ll) / (lh - ll)).clamp(0.0, 1.0)).collect();
            gradient = Some(Gradient { lo, hi, plane: fit_plane(&tones, &ts) });
        }
    }
    PartInfo { name: name.to_string(), colour, gradient }
}

/// Least squares t = a + b*u + c*v.
fn fit_plane(pts: &[([u8; 3], f64, f64)], t: &[f64]) -> [f64; 3] {
    let n = pts.len() as f64;
    let mu = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let mv = pts.iter().map(|p| p.2).sum::<f64>() / n;
    let mt = t.iter().sum::<f64>() / n;
    let (mut suu, mut suv, mut svv, mut stu, mut stv) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (p, &tt) in pts.iter().zip(t) {
        let (du, dv, dt) = (p.1 - mu, p.2 - mv, tt - mt);
        suu += du * du;
        suv += du * dv;
        svv += dv * dv;
        stu += dt * du;
        stv += dt * dv;
    }
    let det = suu * svv - suv * suv;
    let (b, c) = if det.abs() > 1e-9 * (suu * svv).max(1e-12) {
        ((stu * svv - stv * suv) / det, (stv * suu - stu * suv) / det)
    } else if suu > 1e-9 {
        (stu / suu, 0.0)
    } else if svv > 1e-9 {
        (0.0, stv / svv)
    } else {
        (0.0, 0.0)
    };
    [mt - b * mu - c * mv, b, c]
}

pub fn build(s: &Sprite, r: &Recipe) -> Result<Solid, String> {
    if s.w == 0 || s.h == 0 {
        return Err("sprite is empty".to_string());
    }
    let (w, h, scale) = (s.w, s.h, r.scale);
    let m = region_map(s, r.outline)?;
    let reg_part = assign(r, &m)?;
    let mut px_part: Vec<u16> = m.id.iter().map(|&k| if k == 0 { 0 } else { reg_part[k as usize - 1] }).collect();
    let dropped: Vec<bool> = m.id.iter().map(|&k| k != 0 && reg_part[k as usize - 1] == 0).collect();
    let mut specs = r.parts.clone();
    if r.pieces == Pieces::One {
        bridge(&m, &dropped, &mut px_part, &mut specs, r.parts.len())?;
    }
    let (cw, ch) = (w * scale, h * scale);
    let mut hh = vec![0.0f64; cw * ch];
    for (pi, spec) in specs.iter().enumerate() {
        part_geometry(&px_part, w, h, scale, pi as u16 + 1, spec, &mut hh);
    }
    let max_shift = specs.iter().map(|p| p.shift.abs()).fold(0.0, f64::max);
    let hmax = hh.iter().cloned().fold(0.0, f64::max) + max_shift;
    let d = 2 * (hmax * scale as f64).ceil() as usize + 2;
    let y_mid = (d / 2) as f64;
    let mut part = vec![0u16; cw * d * ch];
    for z in 0..ch {
        for x in 0..cw {
            let pi1 = px_part[x / scale + (h - 1 - z / scale) * w];
            if pi1 == 0 {
                continue;
            }
            let (hv, shift) = (hh[x + cw * z], specs[pi1 as usize - 1].shift);
            for y in 0..d {
                let c = ((y as f64 + 0.5) - y_mid) / scale as f64 - shift;
                if c.abs() <= hv + 1e-9 {
                    part[x + cw * (y + d * z)] = pi1;
                }
            }
        }
    }
    // bodies
    let mut body = vec![0u16; part.len()];
    let mut body_px: Vec<(usize, Vec<u16>)> = Vec::new();
    let bodies;
    if r.pieces == Pieces::One {
        for (b, p) in body.iter_mut().zip(&part) {
            if *p != 0 {
                *b = 1;
            }
        }
        bodies = 1;
    } else {
        let (lab, n) = front_components(w, h, &px_part);
        bodies = n;
        let mut px_regions: Vec<(usize, BTreeSet<u16>)> = vec![(0, BTreeSet::new()); n];
        for (i, &l) in lab.iter().enumerate() {
            if l != 0 {
                let e = &mut px_regions[l as usize - 1];
                e.0 += 1;
                if m.id[i] != 0 {
                    e.1.insert(m.id[i]);
                }
            }
        }
        body_px = px_regions.into_iter().map(|(c, ids)| (c, ids.into_iter().collect())).collect();
        for z in 0..ch {
            for x in 0..cw {
                let l = lab[x / scale + (h - 1 - z / scale) * w] as u16;
                if l == 0 {
                    continue;
                }
                for y in 0..d {
                    let i = x + cw * (y + d * z);
                    if part[i] != 0 {
                        body[i] = l;
                    }
                }
            }
        }
    }
    let parts: Vec<PartInfo> = specs
        .iter()
        .enumerate()
        .map(|(pi, sp)| part_info(s, &px_part, pi as u16 + 1, &sp.name, r.colour, pi >= r.parts.len()))
        .collect();
    let so = Solid { w: cw, d, h: ch, scale, y_mid, part, body, parts, bodies, px_part, dropped, body_px };
    if r.pieces == Pieces::One && components(&so) != 1 {
        return Err("parts do not touch in depth (check shift)".to_string());
    }
    Ok(so)
}

/// The voxel columns over every sprite pixel are filled exactly where the pixel is a body pixel
/// (or a bridge pixel), and the voxels belong to that pixel's part.
pub fn front_ok(so: &Solid, s: &Sprite, m: &RegionMap) -> Result<(), String> {
    let (w, h, sc) = (s.w, s.h, so.scale);
    if (so.w, so.h) != (w * sc, h * sc) || so.px_part.len() != w * h || so.dropped.len() != w * h || m.id.len() != w * h {
        return Err("front: solid and sprite sizes differ".to_string());
    }
    for py in 0..h {
        for px in 0..w {
            let i = px + py * w;
            let p = so.px_part[i];
            if m.id[i] != 0 && p == 0 && !so.dropped[i] {
                return Err(format!("front: body pixel ({px},{py}) has no part"));
            }
            if m.id[i] == 0 && p != 0 && !(m.outline[i] && s.px[i][3] > 0) {
                return Err(format!("front: pixel ({px},{py}) is not body or outline but has a part"));
            }
            for dz in 0..sc {
                for dx in 0..sc {
                    let (x, z) = (px * sc + dx, (h - 1 - py) * sc + dz);
                    let mut filled = 0;
                    for y in 0..so.d {
                        let k = so.part[x + so.w * (y + so.d * z)];
                        if k != 0 {
                            filled += 1;
                            if k != p {
                                return Err(format!("front: voxel ({x},{y},{z}) is in the wrong part"));
                            }
                        }
                    }
                    if (p != 0) != (filled > 0) {
                        return Err(format!("front: column ({x},{z}) of pixel ({px},{py}) has {filled} voxels, part {p}"));
                    }
                }
            }
        }
    }
    Ok(())
}

/// 6-connected components over all filled voxels.
pub fn components(so: &Solid) -> usize {
    let (w, d, h) = (so.w, so.d, so.h);
    let mut seen = vec![false; so.part.len()];
    let mut n = 0;
    for start in 0..so.part.len() {
        if so.part[start] == 0 || seen[start] {
            continue;
        }
        n += 1;
        seen[start] = true;
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            let (x, y, z) = (i % w, (i / w) % d, i / (w * d));
            let mut push = |j: usize| {
                if so.part[j] != 0 && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                push(i - 1);
            }
            if x + 1 < w {
                push(i + 1);
            }
            if y > 0 {
                push(i - w);
            }
            if y + 1 < d {
                push(i + w);
            }
            if z > 0 {
                push(i - w * d);
            }
            if z + 1 < h {
                push(i + w * d);
            }
        }
    }
    n
}

/// Every voxel in the exact colour of the sprite pixel in front of it.
pub fn to_vox(so: &Solid, s: &Sprite) -> Result<VoxModel, String> {
    if so.w > 256 || so.d > 256 || so.h > 256 {
        return Err(format!("model size {}x{}x{} exceeds 256 per axis", so.w, so.d, so.h));
    }
    let (w, sc) = (s.w, so.scale);
    let colour_at = |x: usize, z: usize| -> [u8; 3] {
        let p = s.px[x / sc + (s.h - 1 - z / sc) * w];
        [p[0], p[1], p[2]]
    };
    let mut cols: BTreeSet<[u8; 3]> = BTreeSet::new();
    for z in 0..so.h {
        for x in 0..so.w {
            if so.px_part[x / sc + (s.h - 1 - z / sc) * w] != 0 {
                cols.insert(colour_at(x, z));
            }
        }
    }
    if cols.len() > 255 {
        return Err(format!("sprite has {} colours (max 255)", cols.len()));
    }
    let list: Vec<[u8; 3]> = cols.into_iter().collect();
    let mut palette = [[0u8; 4]; 256];
    for (i, c) in list.iter().enumerate() {
        palette[i] = [c[0], c[1], c[2], 255];
    }
    let mut voxels = Vec::new();
    for z in 0..so.h {
        for y in 0..so.d {
            for x in 0..so.w {
                if so.part[x + so.w * (y + so.d * z)] != 0 {
                    let ci = list.binary_search(&colour_at(x, z)).unwrap() + 1;
                    voxels.push([x as u8, y as u8, z as u8, ci as u8]);
                }
            }
        }
    }
    Ok(VoxModel { size: [so.w as u32, so.d as u32, so.h as u32], voxels, palette, warnings: Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe::parse_recipe;
    use crate::testutil::data_sprites;
    use crate::vox;

    /// Rows of chars: `.` transparent, `r g b` colours, `k` black, `a` dark red, `c` light red.
    fn sp(rows: &[&str]) -> Sprite {
        let h = rows.len();
        let w = rows[0].len();
        let mut px = Vec::new();
        for r in rows {
            assert_eq!(r.len(), w);
            for ch in r.chars() {
                px.push(match ch {
                    '.' => [0, 0, 0, 0],
                    'r' => [255, 0, 0, 255],
                    'g' => [0, 255, 0, 255],
                    'b' => [0, 0, 255, 255],
                    'k' => [0, 0, 0, 255],
                    'a' => [100, 0, 0, 255],
                    'c' => [200, 0, 0, 255],
                    o => panic!("bad char {o}"),
                });
            }
        }
        Sprite { w, h, px }
    }

    fn rc(scale: usize, extra: &str, parts: &str) -> Recipe {
        parse_recipe(&format!(r#"{{"voximesh_recipe":1,"scale":{scale}{extra},"parts":[{parts}]}}"#)).unwrap()
    }

    fn rest(shape: &str) -> String {
        format!(r#"{{"name":"p","rest":true,"recipe":{shape}}}"#)
    }

    fn rect(w: usize, h: usize) -> Sprite {
        let row = "r".repeat(w);
        sp(&vec![row.as_str(); h])
    }

    /// Filled voxels in column (x, z).
    fn depth(so: &Solid, x: usize, z: usize) -> usize {
        (0..so.d).filter(|&y| so.part[x + so.w * (y + so.d * z)] != 0).count()
    }

    fn checks(so: &Solid, s: &Sprite, r: &Recipe) {
        let m = region_map(s, r.outline).unwrap();
        front_ok(so, s, &m).unwrap();
        let v = to_vox(so, s).unwrap();
        let sprite_cols: BTreeSet<[u8; 3]> = s.px.iter().filter(|p| p[3] > 0).map(|p| [p[0], p[1], p[2]]).collect();
        let used: BTreeSet<usize> = v.voxels.iter().map(|x| x[3] as usize).collect();
        for u in used {
            let c = v.palette[u - 1];
            assert!(sprite_cols.contains(&[c[0], c[1], c[2]]), "palette colour not in sprite");
        }
    }

    #[test]
    fn slab_depth() {
        let s = rect(4, 2);
        for (t, want) in [(1, 2), (2, 4)] {
            let r = rc(2, "", &rest(&format!(r#""slab","thickness":{t}"#)));
            let so = build(&s, &r).unwrap();
            for z in 0..so.h {
                for x in 0..so.w {
                    assert_eq!(depth(&so, x, z), want, "thickness {t} at {x},{z}");
                }
            }
        }
    }

    #[test]
    fn roll_is_round() {
        let s = rect(12, 5);
        let r = rc(4, "", &rest(r#""roll""#));
        let so = build(&s, &r).unwrap();
        let mut worst: f64 = 0.0;
        for z in 0..so.h {
            let v = (z as f64 + 0.5) / 4.0;
            let want = (2.5f64 * 2.5 - (v - 2.5).powi(2)).max(0.0).sqrt() * 4.0;
            for x in 0..so.w {
                let got = depth(&so, x, z) as f64 / 2.0;
                worst = worst.max((got - want).abs());
                assert!((got - want).abs() <= 1.0, "column {x},{z}: depth/2 {got} want {want}");
            }
        }
        println!("roll worst error {worst}");
        let mid = depth(&so, 20, 10);
        assert!((mid as i32 - 20).abs() <= 1, "middle depth {mid}");
        checks(&so, &s, &r);
    }

    #[test]
    fn blade_diamond() {
        let s = rect(12, 4);
        let r = rc(4, "", &rest(r#""blade","spine":1.0,"edge":0.2"#));
        let so = build(&s, &r).unwrap();
        for x in 0..so.w {
            for z in [7, 8] {
                let dp = depth(&so, x, z) as i32;
                assert!((dp - 4).abs() <= 1, "centre depth {dp}");
            }
            for z in [0, so.h - 1] {
                assert!(depth(&so, x, z) <= 2, "edge depth {}", depth(&so, x, z));
            }
        }
        checks(&so, &s, &r);
    }

    #[test]
    fn dome_profile() {
        let s = rect(9, 9);
        let r = rc(2, "", &rest(r#""dome","centre":3,"rim":0.5"#));
        let so = build(&s, &r).unwrap();
        let dp = depth(&so, 8, 8) as i32;
        assert!((dp - 6).abs() <= 1, "centre depth {dp}");
        for i in 0..so.w {
            for (x, z) in [(i, 0), (i, so.h - 1), (0, i), (so.w - 1, i)] {
                assert!(depth(&so, x, z) <= 2, "border depth at {x},{z}");
            }
        }
        let mid = so.h / 2;
        let mut prev = 0;
        for x in 0..=so.w / 2 {
            let dp = depth(&so, x, mid);
            assert!(dp >= prev, "middle row decreases toward the centre at x {x}");
            prev = dp;
        }
        checks(&so, &s, &r);
    }

    #[test]
    fn ball_and_rim() {
        let mut rows = Vec::new();
        for y in 0..7 {
            let row: String = (0..7)
                .map(|x| {
                    let (dx, dy) = (x as f64 - 3.0, y as f64 - 3.0);
                    if (dx * dx + dy * dy).sqrt() <= 3.5 { 'r' } else { '.' }
                })
                .collect();
            rows.push(row);
        }
        let refs: Vec<&str> = rows.iter().map(|s| s.as_str()).collect();
        let s = sp(&refs);
        let r = rc(2, "", &rest(r#""ball""#));
        let so = build(&s, &r).unwrap();
        assert!(depth(&so, 6, 6) >= 10 && depth(&so, 7, 7) >= 10, "ball centre {}", depth(&so, 6, 6));
        checks(&so, &s, &r);

        let s = rect(8, 8);
        let r = rc(2, "", &rest(r#""rim","width":1,"rim":2.0,"inner":1.0"#));
        let so = build(&s, &r).unwrap();
        for z in 0..so.h {
            for x in 0..so.w {
                let ring = x < 2 || z < 2 || x >= so.w - 2 || z >= so.h - 2;
                assert_eq!(depth(&so, x, z), if ring { 4 } else { 2 }, "at {x},{z}");
            }
        }
        checks(&so, &s, &r);
    }

    #[test]
    fn thin_part_keeps_voxels() {
        let s = rect(8, 1);
        for shape in [r#""roll""#, r#""dome","centre":2,"rim":0.4"#] {
            let r = rc(4, "", &rest(shape));
            let so = build(&s, &r).unwrap();
            for z in 0..so.h {
                for x in 0..so.w {
                    assert!(depth(&so, x, z) >= 2, "{shape} at {x},{z}");
                }
            }
            checks(&so, &s, &r);
        }
    }

    #[test]
    fn front_equals_sprite() {
        let s = sp(&["rrr...", "rrrggg", ".rrggg"]);
        let parts = r#"{"name":"l","colours":["ff0000"],"recipe":"blade","spine":1.0,"edge":0.3},
                       {"name":"r","colours":["00ff00"],"recipe":"box","depth":1.5}"#;
        let r = rc(3, "", parts);
        let so = build(&s, &r).unwrap();
        assert_eq!(so.parts.len(), 2);
        assert_eq!(components(&so), 1);
        checks(&so, &s, &r);
        // every shape on a plain sprite is also a single front-exact solid
        let s = rect(6, 5);
        for shape in [
            r#""slab","thickness":1"#,
            r#""box","depth":2"#,
            r#""roll","axis":"z""#,
            r#""blade","spine":1,"edge":0.5,"axis":"x""#,
            r#""dome","centre":2,"rim":1,"falloff":3"#,
            r#""ball","radius":2"#,
            r#""rim","width":1,"rim":1,"inner":2"#,
        ] {
            let r = rc(2, "", &rest(shape));
            let so = build(&s, &r).unwrap();
            assert_eq!(components(&so), 1, "{shape}");
            checks(&so, &s, &r);
        }
    }

    #[test]
    fn join_through_outline() {
        let s = sp(&["rrr.ggg", "rrr.ggg", "kkkkkkk"]);
        let r = rc(2, "", &rest(r#""slab","thickness":1"#));
        let so = build(&s, &r).unwrap();
        assert_eq!(components(&so), 1);
        assert_eq!(so.parts.len(), 2);
        assert_eq!(so.parts[1].name, "bridge");
        assert_eq!(so.parts[1].colour, [0, 0, 0]);
        let bridged: Vec<(usize, usize)> =
            (0..21).filter(|&i| so.px_part[i] == 2).map(|i| (i % 7, i / 7)).collect();
        assert_eq!(bridged, vec![(2, 2), (3, 2), (4, 2)]);
        checks(&so, &s, &r);

        let s = sp(&["rrr.ggg", "rrr.ggg", "......."]);
        let e = build(&s, &r).err().expect("not connected");
        assert!(e.contains("not connected"), "{e}");
    }

    #[test]
    fn separate_bodies() {
        let s = sp(&["kkk.kkk.kkk", "krk.krk.krk", "kkk.kkk.kkk"]);
        let r = rc(2, r#","pieces":"separate""#, &rest(r#""slab","thickness":1"#));
        let so = build(&s, &r).unwrap();
        assert_eq!(so.bodies, 3);
        assert_eq!(so.parts.len(), 1);
        assert_eq!(*so.body.iter().max().unwrap(), 3);
    }

    #[test]
    fn part_colour_rule() {
        let s = sp(&["aaacccrrr"]);
        let parts = r#"{"name":"x","colours":["640000","c80000"],"recipe":"slab","thickness":1},
                       {"name":"y","rest":true,"recipe":"slab","thickness":1}"#;
        let so = build(&s, &rc(1, "", parts)).unwrap();
        assert_eq!(so.parts[0].colour, [100, 0, 0]);
        assert_eq!(so.parts[1].colour, [255, 0, 0]);

        let s = sp(&["kkkk", "krrk", "kkkk"]);
        let parts = r#"{"name":"k","colours":["000000"],"recipe":"slab","thickness":1},
                       {"name":"y","rest":true,"recipe":"slab","thickness":1}"#;
        let so = build(&s, &rc(1, r#","outline":"keep""#, parts)).unwrap();
        assert_eq!(so.parts[0].colour, [0, 0, 0]);
        assert_eq!(so.parts[1].colour, [255, 0, 0]);
    }

    #[test]
    fn gradient_part() {
        let s = sp(&["aaacccrrr"]);
        let so = build(&s, &rc(1, r#","colour":"gradient""#, &rest(r#""slab","thickness":1"#))).unwrap();
        let g = so.parts[0].gradient.as_ref().expect("gradient");
        assert_eq!(g.lo, [100, 0, 0]);
        assert_eq!(g.hi, [255, 0, 0]);
        // t grows with u
        assert!(g.plane[1] > 0.0 && g.plane[2].abs() < 1e-9, "{:?}", g.plane);
    }

    #[test]
    fn stage0_deterministic() {
        let s = sp(&["rrr...", "rrrggg", ".rrggg"]);
        let parts = r#"{"name":"l","colours":["ff0000"],"recipe":"dome","centre":2,"rim":0.5},
                       {"name":"r","colours":["00ff00"],"recipe":"roll"}"#;
        let r = rc(3, "", parts);
        let a = vox::to_bytes(&to_vox(&build(&s, &r).unwrap(), &s).unwrap()).unwrap();
        let b = vox::to_bytes(&to_vox(&build(&s, &r).unwrap(), &s).unwrap()).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn real_items_build() {
        let Some(p) = data_sprites() else { return };
        let s = Sprite::read(&p.join("060-wooden-shield.png")).unwrap();
        let r = rc(4, "", &rest(r#""dome","centre":3,"rim":0.75"#));
        let so = build(&s, &r).unwrap();
        let m = region_map(&s, r.outline).unwrap();
        front_ok(&so, &s, &m).unwrap();
        assert_eq!(components(&so), 1);
    }
}
