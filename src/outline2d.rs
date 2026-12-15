//! Smooth part outlines: boundary loops of a pixel mask in front units, and a smoothed version
//! that keeps real corners, turns 1-px stair steps into straight lines and curves, and never
//! takes a pixel's majority away: where a check fails, the nearest vertices step back toward the
//! pixel path (chamfer 3/8, chamfer 1/4, kept), down to the loop's whole pixel path. Optionally
//! the sprite gate's picture cells are checked the same way (`smooth_loops_cells`).
//!
//! Front units: u right, v up; pixel (px, py) spans u in [px, px+1], v in [h-1-py, h-py].
//! Outer loops run counter-clockwise, hole loops clockwise (inside always on the left).

/// One closed loop of points in front units (the last point joins the first).
pub type Loop = Vec<(f64, f64)>;

/// Sub-grid size used by the majority check.
const CHECK_N: usize = 8;
/// Largest distance (px) a smoothed point may sit from the pixel-edge path.
const MAX_SHIFT: f64 = 0.5;

/// A loop along pixel edges as integer grid vertices, one per unit edge (vertex i starts edge i).
type UnitLoop = Vec<(i64, i64)>;

/// Direction of a unit edge: 0 = +u, 1 = +v, 2 = -u, 3 = -v.
fn dir_of(a: (i64, i64), b: (i64, i64)) -> usize {
    match (b.0 - a.0, b.1 - a.1) {
        (1, 0) => 0,
        (0, 1) => 1,
        (-1, 0) => 2,
        _ => 3,
    }
}

/// Trace every boundary of the mask along unit pixel edges, inside on the left.
/// At a corner pinch the trace turns left first, so inside pixels count as 4-connected.
fn unit_loops(mask: &[bool], w: usize, h: usize) -> Vec<UnitLoop> {
    let on = |px: i64, py: i64| px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h && mask[px as usize + py as usize * w];
    let vid = |u: i64, v: i64| u as usize + v as usize * (w + 1);
    let mut edges: Vec<((i64, i64), usize)> = Vec::new();
    for py in 0..h as i64 {
        for px in 0..w as i64 {
            if !on(px, py) {
                continue;
            }
            let (u0, v0) = (px, h as i64 - 1 - py);
            if !on(px, py + 1) {
                edges.push(((u0, v0), 0));
            }
            if !on(px + 1, py) {
                edges.push(((u0 + 1, v0), 1));
            }
            if !on(px, py - 1) {
                edges.push(((u0 + 1, v0 + 1), 2));
            }
            if !on(px - 1, py) {
                edges.push(((u0, v0 + 1), 3));
            }
        }
    }
    let mut out_of: Vec<Vec<usize>> = vec![Vec::new(); (w + 1) * (h + 1)];
    for (i, e) in edges.iter().enumerate() {
        out_of[vid(e.0 .0, e.0 .1)].push(i);
    }
    let step = |d: usize| -> (i64, i64) { [(1, 0), (0, 1), (-1, 0), (0, -1)][d] };
    let mut used = vec![false; edges.len()];
    let mut loops = Vec::new();
    for start in 0..edges.len() {
        if used[start] {
            continue;
        }
        let mut lp: UnitLoop = Vec::new();
        let mut e = start;
        loop {
            used[e] = true;
            let (p, d) = edges[e];
            lp.push(p);
            let s = step(d);
            let q = (p.0 + s.0, p.1 + s.1);
            let cands = &out_of[vid(q.0, q.1)];
            let mut next = None;
            for pref in [(d + 1) % 4, d, (d + 3) % 4] {
                if let Some(&c) = cands.iter().find(|&&c| edges[c].1 == pref) {
                    next = Some(c);
                    break;
                }
            }
            let n = next.expect("pixel boundary is closed");
            if n == start {
                break;
            }
            e = n;
        }
        loops.push(lp);
    }
    loops
}

/// Drop repeated points and points lying on the straight line through their neighbours.
fn simplify(pts: &[(f64, f64)]) -> Loop {
    let mut p: Loop = Vec::with_capacity(pts.len());
    for &q in pts {
        if p.last() != Some(&q) {
            p.push(q);
        }
    }
    while p.len() > 1 && p.first() == p.last() {
        p.pop();
    }
    loop {
        let n = p.len();
        if n <= 3 {
            return p;
        }
        let mut keep = vec![true; n];
        let mut any = false;
        for i in 0..n {
            let (a, b, c) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
            let cross = (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0);
            let dot = (b.0 - a.0) * (c.0 - b.0) + (b.1 - a.1) * (c.1 - b.1);
            if cross.abs() < 1e-12 && dot > 0.0 {
                keep[i] = false;
                any = true;
                break;
            }
        }
        if !any {
            return p;
        }
        p = p.iter().zip(&keep).filter(|(_, &k)| k).map(|(&q, _)| q).collect();
    }
}

fn to_f(lp: &UnitLoop) -> Vec<(f64, f64)> {
    lp.iter().map(|&(u, v)| (u as f64, v as f64)).collect()
}

/// Boundary loops along pixel edges with collinear points removed.
pub fn pixel_loops(mask: &[bool], w: usize, h: usize) -> Vec<Loop> {
    unit_loops(mask, w, h).iter().map(|lp| simplify(&to_f(lp))).collect()
}

fn chaikin_open(p: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let n = p.len();
    if n < 3 {
        return p.to_vec();
    }
    let mut out = vec![p[0]];
    for i in 0..n - 1 {
        let (a, b) = (p[i], p[i + 1]);
        if i > 0 {
            out.push((0.75 * a.0 + 0.25 * b.0, 0.75 * a.1 + 0.25 * b.1));
        }
        if i < n - 2 {
            out.push((0.25 * a.0 + 0.75 * b.0, 0.25 * a.1 + 0.75 * b.1));
        }
    }
    out.push(p[n - 1]);
    out
}

fn chaikin_closed(p: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let n = p.len();
    let mut out = Vec::with_capacity(2 * n);
    for i in 0..n {
        let (a, b) = (p[i], p[(i + 1) % n]);
        out.push((0.75 * a.0 + 0.25 * b.0, 0.75 * a.1 + 0.25 * b.1));
        out.push((0.25 * a.0 + 0.75 * b.0, 0.25 * a.1 + 0.75 * b.1));
    }
    out
}

/// How far the outline is smoothed at a unit vertex: 0 = smooth (edge midpoints + 2 rounds of
/// Chaikin, rule 3), 1 and 2 = the vertex chamfered at 3/8 and 1/4 px, 3 = the vertex kept.
const LEVELS: u8 = 3;

fn chamfer_of(level: u8) -> f64 {
    match level {
        1 => 0.375,
        2 => 0.25,
        _ => 0.0,
    }
}

/// One unit loop ready for smoothing: its vertices rotated so edge 0 starts a run, and which of
/// them are kept corners (between two runs both >= 2 px, rule 2).
struct Plan {
    verts: Vec<(f64, f64)>,
    corner: Vec<bool>,
}

fn plan(lp: &UnitLoop) -> Plan {
    let n = lp.len();
    let dirs: Vec<usize> = (0..n).map(|i| dir_of(lp[i], lp[(i + 1) % n])).collect();
    // Rotate so edge 0 starts a run (every closed loop turns somewhere).
    let r0 = (0..n).find(|&i| dirs[i] != dirs[(i + n - 1) % n]).unwrap_or(0);
    let verts: Vec<(f64, f64)> = (0..n).map(|i| lp[(i + r0) % n]).map(|(u, v)| (u as f64, v as f64)).collect();
    let dirs: Vec<usize> = (0..n).map(|i| dirs[(i + r0) % n]).collect();
    // Runs as (first edge, length).
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for i in 0..n {
        if i == 0 || dirs[i] != dirs[i - 1] {
            runs.push((i, 1));
        } else {
            runs.last_mut().expect("run").1 += 1;
        }
    }
    let k = runs.len();
    let mut corner = vec![false; n];
    for j in 0..k {
        if runs[j].1 >= 2 && runs[(j + k - 1) % k].1 >= 2 {
            corner[runs[j].0] = true;
        }
    }
    Plan { verts, corner }
}

/// The loop smoothed with a level per vertex (`levels[i]` for `verts[i]`; corners are always
/// kept). Vertices at level 0 between two pinned ones (corner or level >= 1) form a smooth stretch:
/// [anchor, edge midpoints.., anchor] with 2 rounds of open Chaikin; a pinned vertex is cut at its
/// chamfer (the two anchors), or kept at level 3.
fn build_loop(pl: &Plan, levels: &[u8]) -> Loop {
    let (v, n) = (&pl.verts, pl.verts.len());
    let pinned = |i: usize| pl.corner[i] || levels[i] > 0;
    let mid = |i: usize| {
        let (a, b) = (v[i], v[(i + 1) % n]);
        (0.5 * (a.0 + b.0), 0.5 * (a.1 + b.1))
    };
    let Some(p0) = (0..n).find(|&i| pinned(i)) else {
        let mut q: Vec<(f64, f64)> = (0..n).map(mid).collect();
        for _ in 0..2 {
            q = chaikin_closed(&q);
        }
        return simplify(&q);
    };
    let c_of = |i: usize| if pl.corner[i] { 0.0 } else { chamfer_of(levels[i]) };
    let towards = |i: usize, j: usize, c: f64| (v[i].0 + c * (v[j].0 - v[i].0), v[i].1 + c * (v[j].1 - v[i].1));
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut i = p0;
    loop {
        // anchors of pinned vertex i
        let c = c_of(i);
        let (prev, next) = ((i + n - 1) % n, (i + 1) % n);
        if c == 0.0 {
            out.push(v[i]);
        } else {
            out.push(towards(i, prev, c));
            out.push(towards(i, next, c));
        }
        let b_i = if c == 0.0 { v[i] } else { towards(i, next, c) };
        // the next pinned vertex
        let mut j = next;
        while !pinned(j) {
            j = (j + 1) % n;
        }
        if j != next {
            let cj = c_of(j);
            let a_j = if cj == 0.0 { v[j] } else { towards(j, (j + n - 1) % n, cj) };
            let mut q = vec![b_i];
            // edges i..j; with a single pinned vertex j == i and the stretch goes all the way round
            let mut k = i;
            loop {
                q.push(mid(k));
                k = (k + 1) % n;
                if k == j {
                    break;
                }
            }
            q.push(a_j);
            for _ in 0..2 {
                q = chaikin_open(&q);
            }
            out.extend(&q[1..q.len() - 1]);
        }
        if j == p0 {
            break;
        }
        i = j;
    }
    simplify(&out)
}

fn seg_dist(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) };
    let (cx, cy) = (a.0 + t * dx, a.1 + t * dy);
    ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt()
}

/// Distance from (u, v) to the nearest segment of any loop (infinity when there are none).
pub fn edge_dist(loops: &[Loop], u: f64, v: f64) -> f64 {
    let mut best = f64::INFINITY;
    for lp in loops {
        let n = lp.len();
        for i in 0..n {
            best = best.min(seg_dist((u, v), lp[i], lp[(i + 1) % n]));
        }
    }
    best
}

type Seg = ((f64, f64), (f64, f64));

fn segments(loops: &[Loop]) -> impl Iterator<Item = Seg> + '_ {
    loops.iter().flat_map(|lp| (0..lp.len()).map(move |i| (lp[i], lp[(i + 1) % lp.len()])))
}

/// Even-odd test over segments; a point exactly on a segment counts as inside.
fn inside_segs(segs: impl Iterator<Item = Seg>, u: f64, v: f64) -> bool {
    let mut odd = false;
    for (a, b) in segs {
        if u >= a.0.min(b.0) - 1e-12
            && u <= a.0.max(b.0) + 1e-12
            && v >= a.1.min(b.1) - 1e-12
            && v <= a.1.max(b.1) + 1e-12
            && seg_dist((u, v), a, b) < 1e-12
        {
            return true;
        }
        if (a.1 > v) != (b.1 > v) {
            let x = a.0 + (v - a.1) * (b.0 - a.0) / (b.1 - a.1);
            if x > u {
                odd = !odd;
            }
        }
    }
    odd
}

/// Even-odd inside test; a point exactly on an edge counts as inside.
pub fn inside(loops: &[Loop], u: f64, v: f64) -> bool {
    inside_segs(segments(loops), u, v)
}

/// Fraction of the n x n sub-grid centres of pixel (px, py) that lie inside the loops.
pub fn coverage(loops: &[Loop], px: usize, py: usize, h: usize, n: usize) -> f64 {
    rect_coverage(loops, px as f64, (h - 1 - py) as f64, 1.0, n)
}

/// Fraction of the n x n sub-grid centres of the square [u0, u0+size] x [v0, v0+size] inside.
fn rect_coverage(loops: &[Loop], u0: f64, v0: f64, size: f64, n: usize) -> f64 {
    // Only segments reaching the square's row band and not wholly left of it can touch a sample
    // (on an edge, or crossing the ray to +u); the rest change nothing.
    let near: Vec<Seg> = segments(loops)
        .filter(|(a, b)| a.1.max(b.1) >= v0 - 1e-9 && a.1.min(b.1) <= v0 + size + 1e-9 && a.0.max(b.0) >= u0 - 1e-9)
        .collect();
    let mut hits = 0usize;
    for j in 0..n {
        for i in 0..n {
            let (u, v) = (u0 + size * (i as f64 + 0.5) / n as f64, v0 + size * (j as f64 + 0.5) / n as f64);
            if inside_segs(near.iter().copied(), u, v) {
                hits += 1;
            }
        }
    }
    hits as f64 / (n * n) as f64
}

/// True when any point along the candidate loop (8 samples per segment) lies more than
/// MAX_SHIFT from the pixel path.
fn too_far(cand: &Loop, path: &[Loop]) -> bool {
    segments(std::slice::from_ref(cand)).any(|(a, b)| {
        (0..8).any(|s| {
            let f = s as f64 / 8.0;
            edge_dist(path, a.0 + f * (b.0 - a.0), a.1 + f * (b.1 - a.1)) > MAX_SHIFT + 1e-9
        })
    })
}

/// A pixel mask with its size.
struct Mask<'a> {
    m: &'a [bool],
    w: usize,
    h: usize,
}

impl Mask<'_> {
    fn on(&self, px: i64, py: i64) -> bool {
        px >= 0 && py >= 0 && (px as usize) < self.w && (py as usize) < self.h && self.m[px as usize + py as usize * self.w]
    }
}

/// The sprite gate's picture grid: square cells of `size` px from the top-left corner (32 rows
/// over the sprite height); a cell is body when the pixel under its centre is on the mask, and
/// is not scored when that pixel is not `care` (black pixels).
pub struct Cells<'a> {
    pub size: f64,
    pub care: &'a [bool],
}

/// A square that breaks the checks: (u0, v0, size) in front units.
type Bad = (f64, f64, f64);

/// Rule 4 on the given pixels (on-mask coverage > 0.5, off-mask 8-neighbours <= 0.5) and, with
/// `cells`, the gate check on the cells over them (body cells > 0.5, other cells < 0.5, or no
/// worse than with the pixel path `base`). Returns the squares that fail.
fn failures(loops: &[Loop], base: &[Loop], mask: &Mask, pixels: &[(usize, usize)], cells: Option<&Cells>) -> Vec<Bad> {
    let mut bad = Vec::new();
    for &(px, py) in pixels {
        let (x, y) = (px as i64, py as i64);
        let sq = (px as f64, (mask.h - 1 - py) as f64, 1.0);
        if mask.on(x, y) {
            // Strict: a pixel the outline keeps must stay more than half inside.
            if coverage(loops, px, py, mask.h, CHECK_N) <= 0.5 {
                bad.push(sq);
            }
        } else {
            let near = (-1..=1).any(|dy| (-1..=1).any(|dx| mask.on(x + dx, y + dy)));
            if near && coverage(loops, px, py, mask.h, CHECK_N) > 0.5 {
                bad.push(sq);
            }
        }
    }
    let Some(c) = cells else { return bad };
    let (w, h, cs) = (mask.w, mask.h, c.size);
    let (ncol, nrow) = ((w as f64 / cs).round() as usize, (h as f64 / cs).round() as usize);
    let mut set: std::collections::BTreeSet<(usize, usize)> = std::collections::BTreeSet::new();
    for &(px, py) in pixels {
        let (c0, c1) = ((px as f64 / cs).floor() as usize, ((px + 1) as f64 / cs).ceil() as usize);
        let (r0, r1) = ((py as f64 / cs).floor() as usize, ((py + 1) as f64 / cs).ceil() as usize);
        for r in r0..r1.min(nrow) {
            for col in c0..c1.min(ncol) {
                set.insert((r, col));
            }
        }
    }
    for (r, col) in set {
        let px = (((col as f64 + 0.5) * cs).floor() as usize).min(w - 1);
        let py = (((r as f64 + 0.5) * cs).floor() as usize).min(h - 1);
        if !c.care[px + py * w] {
            continue;
        }
        let (u0, v0) = (col as f64 * cs, h as f64 - (r + 1) as f64 * cs);
        let cov = rect_coverage(loops, u0, v0, cs, CHECK_N);
        let on = mask.m[px + py * w];
        let ok = if on { cov > 0.5 } else { cov < 0.5 };
        if !ok {
            let was = rect_coverage(base, u0, v0, cs, CHECK_N);
            if (on && cov < was) || (!on && cov > was) {
                bad.push((u0, v0, cs));
            }
        }
    }
    bad
}

/// Pixels (sorted by row, then column) within 1.5 px of a vertex of the unit loop: every pixel a
/// change of this loop can touch, since the smoothed loop stays within 0.5 px of the pixel path.
fn pixels_near(lp: &UnitLoop, w: usize, h: usize) -> Vec<(usize, usize)> {
    let mut mark = vec![false; w * h];
    for &(u, v) in lp {
        for px in (u - 2).max(0)..=(u + 1).min(w as i64 - 1) {
            // Cell rows vy in [v-2, v+1], py = h-1-vy.
            for vy in (v - 2).max(0)..=(v + 1).min(h as i64 - 1) {
                mark[px as usize + (h - 1 - vy as usize) * w] = true;
            }
        }
    }
    (0..w * h).filter(|&i| mark[i]).map(|i| (i % w, i / w)).collect()
}

/// Smoothed boundary loops (see the module notes). Loops come in the same order as `pixel_loops`.
#[cfg(test)]
pub fn smooth_loops(mask: &[bool], w: usize, h: usize) -> Vec<Loop> {
    smooth_loops_cells(mask, w, h, None)
}

/// `smooth_loops`, also keeping the sprite gate's cells (see `Cells`) on the right side of half.
/// Every vertex within 1 px of a failing pixel or cell steps to its next level (chamfer 3/8,
/// chamfer 1/4, kept) until the loop passes; all vertices kept is the loop's pixel path.
pub fn smooth_loops_cells(mask: &[bool], w: usize, h: usize, cells: Option<&Cells>) -> Vec<Loop> {
    let units = unit_loops(mask, w, h);
    let mk = Mask { m: mask, w, h };
    let mut loops: Vec<Loop> = units.iter().map(|lp| simplify(&to_f(lp))).collect();
    for (i, lp) in units.iter().enumerate() {
        let path = [loops[i].clone()];
        let base = loops.clone();
        let pixels = pixels_near(lp, w, h);
        let pl = plan(lp);
        // a lone pixel keeps its square (ruling: it must not shrink to a blob)
        let start = if lp.len() == 4 { LEVELS } else { 0 };
        let mut levels = vec![start; pl.verts.len()];
        loop {
            if levels.iter().all(|&l| l == LEVELS) {
                loops[i] = path[0].clone();
                break;
            }
            let cand = build_loop(&pl, &levels);
            if too_far(&cand, &path) {
                levels.iter_mut().for_each(|l| *l = (*l + 1).min(LEVELS));
                continue;
            }
            loops[i] = cand;
            let bad = failures(&loops, &base, &mk, &pixels, cells);
            if bad.is_empty() {
                break;
            }
            // per failing square, step up the nearest vertices that can still move (within 1 px)
            let mut bump = vec![false; levels.len()];
            for &(u0, v0, sz) in &bad {
                let d = |&(u, v): &(f64, f64)| {
                    let du = (u0 - u).max(u - (u0 + sz)).max(0.0);
                    let dv = (v0 - v).max(v - (v0 + sz)).max(0.0);
                    (du * du + dv * dv).sqrt()
                };
                // kept corners never move, so stepping them up would only waste a round
                let movable = |k: usize| levels[k] < LEVELS && !pl.corner[k];
                let dmin = (0..levels.len()).filter(|&k| movable(k)).map(|k| d(&pl.verts[k])).fold(f64::INFINITY, f64::min);
                if dmin > 1.0 {
                    continue;
                }
                for k in 0..levels.len() {
                    if movable(k) && d(&pl.verts[k]) <= dmin + 1e-9 {
                        bump[k] = true;
                    }
                }
            }
            let mut any = false;
            for k in 0..levels.len() {
                if bump[k] {
                    levels[k] += 1;
                    any = true;
                }
            }
            if !any {
                levels.iter_mut().for_each(|l| *l = (*l + 1).min(LEVELS));
            }
        }
    }
    loops
}

/// Shortest side (px) the 1x picture must keep for a block factor to count: a plain rectangle
/// is uniform at any k, but a 12 x 4 bar is not 3 x 1 pixel art.
const MIN_BLOCK_SIDE: usize = 8;

/// Block factor k of a picture: the biggest k >= 1 dividing w and h, with w/k and h/k at least
/// `MIN_BLOCK_SIDE`, such that every aligned k x k block holds one value (`same(i, j)` compares
/// two pixel indices).
pub fn block_factor(w: usize, h: usize, same: impl Fn(usize, usize) -> bool) -> usize {
    (2..=w.min(h) / MIN_BLOCK_SIDE)
        .rev()
        .find(|&k| {
            w % k == 0 && h % k == 0 && (0..w * h).all(|i| {
                let (x, y) = (i % w, i / w);
                same(i, x - x % k + (y - y % k) * w)
            })
        })
        .unwrap_or(1)
}

/// The block size smoothing works in: the largest divisor d of `k` such that the mask (and the
/// cells' care flags) are uniform over aligned d x d blocks.
fn block_units(mask: &[bool], w: usize, h: usize, cells: Option<&Cells>, k: usize) -> usize {
    (1..=k.max(1))
        .rev()
        .find(|&d| {
            k % d == 0
                && w % d == 0
                && h % d == 0
                && (0..w * h).all(|i| {
                    let j = i % w - (i % w) % d + (i / w - (i / w) % d) * w;
                    mask[i] == mask[j] && cells.map_or(true, |c| c.care[i] == c.care[j])
                })
        })
        .unwrap_or(1)
}

fn down(m: &[bool], w: usize, h: usize, d: usize) -> Vec<bool> {
    (0..(w / d) * (h / d)).map(|i| m[(i % (w / d)) * d + (i / (w / d)) * d * w]).collect()
}

fn scaled(loops: Vec<Loop>, d: usize) -> Vec<Loop> {
    let f = d as f64;
    loops.into_iter().map(|lp| lp.into_iter().map(|(u, v)| (u * f, v * f)).collect()).collect()
}

/// `smooth_loops_cells` on a picture made of k x k blocks (k = the sprite's `block_factor`): the
/// mask is smoothed in block units (runs, the 0.5 band and the majority checks count blocks), so
/// a k-times upscale gives the 1x loops scaled by k. Masks that are not block-uniform (or k = 1)
/// fall back to the largest block size that fits, down to plain pixels.
/// Returns (smoothed loops, pixel-path loops) in the same order.
pub fn smooth_loops_k(mask: &[bool], w: usize, h: usize, cells: Option<&Cells>, k: usize) -> (Vec<Loop>, Vec<Loop>) {
    let d = block_units(mask, w, h, cells, k);
    if d == 1 {
        return (smooth_loops_cells(mask, w, h, cells), pixel_loops(mask, w, h));
    }
    let (m, wd, hd) = (down(mask, w, h, d), w / d, h / d);
    let care = cells.map(|c| down(c.care, w, h, d));
    let cd = cells.zip(care.as_ref()).map(|(c, care)| Cells { size: c.size / d as f64, care });
    (scaled(smooth_loops_cells(&m, wd, hd, cd.as_ref()), d), scaled(pixel_loops(&m, wd, hd), d))
}

/// One pixel-path loop (corners only, every edge a run along an axis) straightened over its stair
/// steps. A run is a step when it is at most `n` px long and the outline turns one way at its start
/// and the other way at its end (a stair, not the end of a bar or a bump): a step gives only its
/// midpoint, so a stair becomes the line through its step midpoints. Every other run keeps its two
/// ends, pulled in by half the step next to it. Points that are not a corner between two kept runs
/// are then rounded by two rounds of corner cutting. A loop without steps is returned as it is.
fn soften_one(p: &Loop, n: f64) -> Loop {
    let m = p.len();
    if m < 4 {
        return p.clone();
    }
    let at = |i: usize| p[i % m];
    let len: Vec<f64> = (0..m).map(|i| (at(i + 1).0 - at(i).0).abs() + (at(i + 1).1 - at(i).1).abs()).collect();
    // turn at vertex i: left (> 0) or right (< 0)
    let turn: Vec<bool> = (0..m)
        .map(|i| {
            let (a, b, c) = (at(i + m - 1), at(i), at(i + 1));
            (b.0 - a.0) * (c.1 - b.1) - (b.1 - a.1) * (c.0 - b.0) > 0.0
        })
        .collect();
    let step: Vec<bool> = (0..m).map(|i| len[i] <= n + 1e-9 && turn[i] != turn[(i + 1) % m]).collect();
    if !step.iter().any(|&b| b) {
        return p.clone();
    }
    let mut pts: Vec<((f64, f64), bool)> = Vec::new();
    let mut push = |q: (f64, f64), pin: bool| match pts.last_mut() {
        Some(l) if l.0 == q => l.1 |= pin,
        _ => pts.push((q, pin)),
    };
    for i in 0..m {
        let (a, b) = (at(i), at(i + 1));
        if step[i] {
            push((0.5 * (a.0 + b.0), 0.5 * (a.1 + b.1)), false);
            continue;
        }
        let dir = ((b.0 - a.0) / len[i], (b.1 - a.1) / len[i]);
        let (prev, next) = ((i + m - 1) % m, (i + 1) % m);
        let ca = if step[prev] { (len[prev] / 2.0).min(len[i] / 3.0) } else { 0.0 };
        let cb = if step[next] { (len[next] / 2.0).min(len[i] / 3.0) } else { 0.0 };
        push((a.0 + dir.0 * ca, a.1 + dir.1 * ca), ca == 0.0);
        push((b.0 - dir.0 * cb, b.1 - dir.1 * cb), cb == 0.0);
    }
    if pts.len() > 1 && pts[0].0 == pts[pts.len() - 1].0 {
        let last = pts.pop().expect("point");
        pts[0].1 |= last.1;
    }
    for _ in 0..2 {
        let k = pts.len();
        let mut out = Vec::with_capacity(2 * k);
        for i in 0..k {
            let (q, pin) = pts[i];
            if pin {
                out.push((q, true));
                continue;
            }
            let (a, b) = (pts[(i + k - 1) % k].0, pts[(i + 1) % k].0);
            out.push(((0.75 * q.0 + 0.25 * a.0, 0.75 * q.1 + 0.25 * a.1), false));
            out.push(((0.75 * q.0 + 0.25 * b.0, 0.75 * q.1 + 0.25 * b.1), false));
        }
        pts = out;
    }
    let out = simplify(&pts.iter().map(|q| q.0).collect::<Vec<_>>());
    if out.len() < 3 { p.clone() } else { out }
}

/// Boundary loops straightened over stair steps up to `n` px long (recipe `soften`), for pictures
/// whose outlines step by several pixels where `smooth_loops` (half a pixel at most) keeps every
/// step. Nothing holds a pixel's majority here: the sprite gate is the check.
/// Returns (softened loops, pixel-path loops) in the same order.
pub fn soften_loops(mask: &[bool], w: usize, h: usize, n: f64) -> (Vec<Loop>, Vec<Loop>) {
    let paths = pixel_loops(mask, w, h);
    (paths.iter().map(|p| soften_one(p, n)).collect(), paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soften_straightens_big_steps() {
        // a right triangle drawn in 4 x 4 blocks: `smooth_loops` keeps its 4-px steps, soften 4 turns
        // the stair side into one line (u + v the same all along it)
        let (w, h) = (40, 40);
        let px: Vec<(usize, usize)> =
            (4..36).flat_map(|y| (4..36).map(move |x| (x, y))).filter(|&(x, y)| x / 4 >= y / 4).collect();
        let m = mask_of(w, h, &px);
        let off = |loops: &[Loop]| {
            let (mut lo, mut hi, mut seen) = (f64::INFINITY, f64::NEG_INFINITY, 0);
            for lp in loops {
                for i in 0..lp.len() {
                    let (a, b) = (lp[i], lp[(i + 1) % lp.len()]);
                    for s in 0..=8 {
                        let f = s as f64 / 8.0;
                        let (u, v) = (a.0 + f * (b.0 - a.0), a.1 + f * (b.1 - a.1));
                        if (10.0..30.0).contains(&u) && (10.0..30.0).contains(&v) {
                            (lo, hi) = (lo.min(u + v), hi.max(u + v));
                            seen += 1;
                        }
                    }
                }
            }
            assert!(seen >= 4, "{seen} points on the stair side");
            hi - lo
        };
        assert!(off(&smooth_loops(&m, w, h)) > 2.0);
        let (soft, paths) = soften_loops(&m, w, h, 4.0);
        assert_eq!((soft.len(), paths), (1, pixel_loops(&m, w, h)));
        assert!(off(&soft) < 0.05, "stair side is off the line by {}", off(&soft));
        // the two long sides and their corner stay
        assert!(soft[0].contains(&(36.0, 4.0)), "{:?}", soft[0]);
        // a square has no stair: unchanged, as is every loop when the steps are longer than n
        let sq = mask_of(8, 8, &(1..5).flat_map(|y| (1..5).map(move |x| (x, y))).collect::<Vec<_>>());
        assert_eq!(soften_loops(&sq, 8, 8, 8.0).0, pixel_loops(&sq, 8, 8));
        assert_eq!(soften_loops(&m, w, h, 3.0).0, pixel_loops(&m, w, h));
    }

    fn up2(m: &[bool], w: usize, h: usize) -> Vec<bool> {
        (0..4 * w * h).map(|i| m[(i % (2 * w)) / 2 + ((i / (2 * w)) / 2) * w]).collect()
    }

    #[test]
    fn one_corner_loop_smooths() {
        // a right triangle has one kept corner; its 45-degree stair side must still become the
        // line u + v = 32.5 (a loop with a single pinned vertex used to lose its smooth stretch)
        let (w, h) = (32, 32);
        let px: Vec<(usize, usize)> = (2..30).flat_map(|y| (2..30).map(move |x| (x, y))).filter(|&(x, y)| x > y).collect();
        let m = mask_of(w, h, &px);
        let loops = smooth_loops(&m, w, h);
        let (lo, hi) = majority(&loops, &m, w, h);
        assert!(lo > 0.5 && hi <= 0.5, "on-mask min {lo}, off-mask max {hi}");
        // collinear points are dropped: sample along every segment
        let (lp, mut checked) = (&loops[0], 0);
        for i in 0..lp.len() {
            let (a, b) = (lp[i], lp[(i + 1) % lp.len()]);
            for s in 0..=16 {
                let f = s as f64 / 16.0;
                let (u, v) = (a.0 + f * (b.0 - a.0), a.1 + f * (b.1 - a.1));
                if (6.0..26.0).contains(&u) && (u + v - 32.5).abs() < 1.0 {
                    assert!((u + v - 32.5).abs() < 0.1, "({u}, {v}) is off the stair line");
                    checked += 1;
                }
            }
        }
        assert!(checked >= 10, "only {checked} points on the stair side: {:?}", loops[0]);
    }

    #[test]
    fn upscale_smooths_like_1x() {
        let sq = {
            let (w, h) = (8, 8);
            (mask_of(w, h, &(1..5).flat_map(|y| (1..5).map(move |x| (x, y))).collect::<Vec<_>>()), w, h)
        };
        for (name, (m, w, h)) in [("stair", stair()), ("disc", disc()), ("square", sq)] {
            let m2 = up2(&m, w, h);
            assert_eq!(block_factor(2 * w, 2 * h, |i, j| m2[i] == m2[j]), 2, "{name}");
            for cells in [false, true] {
                let care1 = vec![true; w * h];
                let care2 = vec![true; 4 * w * h];
                let c1 = Cells { size: 0.5, care: &care1 };
                let c2 = Cells { size: 1.0, care: &care2 };
                let one = smooth_loops_cells(&m, w, h, cells.then_some(&c1));
                let (two, path2) = smooth_loops_k(&m2, 2 * w, 2 * h, cells.then_some(&c2), 2);
                let want: Vec<Loop> = one.iter().map(|lp| lp.iter().map(|&(u, v)| (2.0 * u, 2.0 * v)).collect()).collect();
                assert_eq!(two, want, "{name} cells {cells}: 2x loops are not the 1x loops x 2");
                let p1: Vec<Loop> = pixel_loops(&m, w, h).iter().map(|lp| lp.iter().map(|&(u, v)| (2.0 * u, 2.0 * v)).collect()).collect();
                assert_eq!(path2, p1, "{name}: paths");
                // k = 1 is the plain call
                let (k1, _) = smooth_loops_k(&m, w, h, cells.then_some(&c1), 1);
                assert_eq!(k1, one);
            }
            // a mask that is not block-uniform falls back to pixels
            let mut m3 = m2.clone();
            m3[0] = !m3[0];
            assert_eq!(smooth_loops_k(&m3, 2 * w, 2 * h, None, 2).0, smooth_loops(&m3, 2 * w, 2 * h), "{name}");
        }
    }

    fn area(lp: &Loop) -> f64 {
        let n = lp.len();
        (0..n).map(|i| lp[i].0 * lp[(i + 1) % n].1 - lp[(i + 1) % n].0 * lp[i].1).sum::<f64>() * 0.5
    }

    fn mask_of(w: usize, h: usize, px: &[(usize, usize)]) -> Vec<bool> {
        let mut m = vec![false; w * h];
        for &(x, y) in px {
            m[x + y * w] = true;
        }
        m
    }

    /// Returns (worst on-mask coverage, worst off-mask 8-neighbour coverage).
    fn majority(loops: &[Loop], mask: &[bool], w: usize, h: usize) -> (f64, f64) {
        let (mut lo, mut hi) = (1.0f64, 0.0f64);
        for py in 0..h {
            for px in 0..w {
                let c = coverage(loops, px, py, h, 8);
                if mask[px + py * w] {
                    lo = lo.min(c);
                } else {
                    let near = (-1i64..=1).any(|dy| {
                        (-1i64..=1).any(|dx| {
                            let (x, y) = (px as i64 + dx, py as i64 + dy);
                            x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && mask[x as usize + y as usize * w]
                        })
                    });
                    if near {
                        hi = hi.max(c);
                    }
                }
            }
        }
        (lo, hi)
    }

    fn stair() -> (Vec<bool>, usize, usize) {
        let (w, h) = (11, 10);
        let mut px = Vec::new();
        for i in 0..8 {
            px.push((i + 1, i + 1));
            px.push((i + 2, i + 1));
        }
        (mask_of(w, h, &px), w, h)
    }

    fn disc() -> (Vec<bool>, usize, usize) {
        let (w, h) = (9, 9);
        let mut px = Vec::new();
        for y in 0..7i64 {
            for x in 0..7i64 {
                if (x - 3).pow(2) + (y - 3).pow(2) <= 12 {
                    px.push((x as usize + 1, y as usize + 1));
                }
            }
        }
        (mask_of(w, h, &px), w, h)
    }

    #[test]
    fn square_keeps_corners() {
        let (w, h) = (6, 6);
        let px: Vec<(usize, usize)> = (1..5).flat_map(|y| (1..5).map(move |x| (x, y))).collect();
        let m = mask_of(w, h, &px);
        let loops = smooth_loops(&m, w, h);
        assert_eq!(loops.len(), 1);
        assert!((area(&loops[0]) - 16.0).abs() < 1e-9, "area {}", area(&loops[0]));
        for c in [(1.0, 1.0), (5.0, 1.0), (5.0, 5.0), (1.0, 5.0)] {
            assert!(loops[0].contains(&c), "corner {c:?} missing: {:?}", loops[0]);
        }
    }

    #[test]
    fn stair_becomes_line() {
        let (m, w, h) = stair();
        let loops = smooth_loops(&m, w, h);
        let paths = pixel_loops(&m, w, h);
        assert_eq!(loops.len(), 1);
        // Side lines through the edge midpoints: u + v = 9.5 (lower-left) and 11.5 (upper-right).
        // Collinear points are dropped, so sample along every segment, not only at its ends.
        let lp = &loops[0];
        let mut checked = 0;
        for i in 0..lp.len() {
            let (a, b) = (lp[i], lp[(i + 1) % lp.len()]);
            for s in 0..=16 {
                let f = s as f64 / 16.0;
                let (u, v) = (a.0 + f * (b.0 - a.0), a.1 + f * (b.1 - a.1));
                if s == 0 {
                    assert!(edge_dist(&paths, u, v) <= 0.5 + 1e-9, "({u}, {v}) too far from the pixel path");
                }
                let t = u - v;
                if !(-4.0..=5.0).contains(&t) {
                    continue; // end caps
                }
                let d = ((u + v - 9.5).abs()).min((u + v - 11.5).abs()) / 2f64.sqrt();
                assert!(d <= 0.1, "({u}, {v}) is {d} px off the stair line");
                checked += 1;
            }
        }
        assert!(checked >= 20, "only {checked} side points checked");
    }

    #[test]
    fn majority_holds() {
        for (name, (m, w, h)) in [("stair", stair()), ("disc", disc())] {
            let loops = smooth_loops(&m, w, h);
            let (lo, hi) = majority(&loops, &m, w, h);
            assert!(lo > 0.5 && hi <= 0.5, "{name}: on-mask min {lo}, off-mask max {hi}");
            // The disc must really be smoothed, not fall back to its pixel path.
            assert_ne!(loops, pixel_loops(&m, w, h), "{name} fell back to its pixel path");
        }
    }

    #[test]
    fn one_pixel_features() {
        let single = (mask_of(3, 3, &[(1, 1)]), 3, 3);
        let mut px: Vec<(usize, usize)> = (6..11).flat_map(|y| (1..6).map(move |x| (x, y))).collect();
        px.extend((1..6).map(|y| (3, y)));
        let spike = (mask_of(7, 12, &px), 7, 12);
        for (name, (m, w, h)) in [("single", single), ("spike", spike)] {
            let loops = smooth_loops(&m, w, h);
            if name == "single" {
                // Smoothed it would keep exactly half its samples (0.42 of its area): falls back.
                assert_eq!(loops, pixel_loops(&m, w, h), "lone pixel must stay square");
            }
            let (lo, hi) = majority(&loops, &m, w, h);
            assert!(lo > 0.5 && hi <= 0.5, "{name}: on-mask min {lo}, off-mask max {hi}");
        }
    }

    #[test]
    fn ring_hole() {
        let (w, h) = (9, 9);
        let px: Vec<(usize, usize)> =
            (1..8).flat_map(|y| (1..8).map(move |x| (x, y))).filter(|&(x, y)| !((3..6).contains(&x) && (3..6).contains(&y))).collect();
        let m = mask_of(w, h, &px);
        let loops = smooth_loops(&m, w, h);
        assert_eq!(loops.len(), 2);
        let mut signs: Vec<bool> = loops.iter().map(|l| area(l) > 0.0).collect();
        signs.sort();
        assert_eq!(signs, vec![false, true], "need one CCW and one CW loop");
        assert!(!inside(&loops, 4.5, 4.5), "hole centre is inside");
        for (u, v) in [(1.5, 4.5), (4.5, 1.5), (7.5, 4.5), (4.5, 7.5), (2.5, 2.5)] {
            assert!(inside(&loops, u, v), "ring point ({u}, {v}) not inside");
        }
    }

    fn cross(a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> f64 {
        (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
    }

    #[test]
    fn pinch() {
        let (w, h) = (4, 4);
        let m = mask_of(w, h, &[(1, 1), (2, 2)]);
        for loops in [pixel_loops(&m, w, h), smooth_loops(&m, w, h)] {
            assert_eq!(loops.len(), 2);
            let (a, b) = (&loops[0], &loops[1]);
            for i in 0..a.len() {
                let (p, q) = (a[i], a[(i + 1) % a.len()]);
                for j in 0..b.len() {
                    let (r, s) = (b[j], b[(j + 1) % b.len()]);
                    let proper = cross(p, q, r) * cross(p, q, s) < 0.0 && cross(r, s, p) * cross(r, s, q) < 0.0;
                    assert!(!proper, "segments {p:?}-{q:?} and {r:?}-{s:?} cross");
                }
            }
            // Neither loop has a point strictly inside the other.
            for (x, y) in [(a, b), (b, a)] {
                for &(u, v) in x.iter() {
                    let other = [y.clone()];
                    assert!(!inside(&other, u, v) || edge_dist(&other, u, v) < 1e-12, "({u}, {v}) inside the other loop");
                }
            }
        }
    }

    #[test]
    fn big_disc_is_fast() {
        let (w, h) = (128, 128);
        let m: Vec<bool> = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f64 - 63.5, (i / w) as f64 - 63.5);
                x * x + y * y <= 60.0 * 60.0
            })
            .collect();
        let t = std::time::Instant::now();
        let loops = smooth_loops(&m, w, h);
        let secs = t.elapsed().as_secs_f64();
        assert_eq!(loops.len(), 1);
        assert_ne!(loops, pixel_loops(&m, w, h), "big disc fell back to its pixel path");
        assert!(secs < 1.0, "128x128 disc took {secs} s");
    }

    #[test]
    fn gate_cells_hold() {
        // the stair and the disc on a 2-cells-per-pixel gate grid (a 16-row sprite)
        for (name, (m, w, h)) in [("stair", stair()), ("disc", disc())] {
            let care = vec![true; w * h];
            let cells = Cells { size: 0.5, care: &care };
            let loops = smooth_loops_cells(&m, w, h, Some(&cells));
            let paths = pixel_loops(&m, w, h);
            assert_ne!(loops, paths, "{name} fell back to its pixel path");
            let (lo, hi) = majority(&loops, &m, w, h);
            assert!(lo > 0.5 && hi <= 0.5, "{name}: on-mask min {lo}, off-mask max {hi}");
            for r in 0..2 * h {
                for c in 0..2 * w {
                    let on = m[c / 2 + (r / 2) * w];
                    let cov = rect_coverage(&loops, c as f64 * 0.5, h as f64 - (r + 1) as f64 * 0.5, 0.5, 8);
                    assert!(if on { cov > 0.5 } else { cov < 0.5 }, "{name}: cell ({c}, {r}) on {on} coverage {cov}");
                }
            }
            for lp in &loops {
                for &(u, v) in lp {
                    assert!(edge_dist(&paths, u, v) <= 0.5 + 1e-9);
                }
            }
        }
    }

    #[test]
    fn deterministic() {
        let (m, w, h) = disc();
        let (a, b) = (smooth_loops(&m, w, h), smooth_loops(&m, w, h));
        let bits = |l: &Vec<Loop>| l.iter().flat_map(|lp| lp.iter().flat_map(|p| [p.0.to_bits(), p.1.to_bits()])).collect::<Vec<u64>>();
        assert_eq!(bits(&a), bits(&b));
    }
}

