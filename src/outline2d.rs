//! Smooth part outlines: boundary loops of a pixel mask in front units, and a smoothed version
//! that keeps real corners, turns 1-px stair steps into straight lines and curves, and never
//! takes a pixel's majority away (a loop that would falls back to its pixel path).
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

/// Smoothed version of one unit loop (rules 1-3; the check of rule 4 is done by the caller).
fn smooth_one(lp: &UnitLoop) -> Loop {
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
    // Vertex at the start of run j is a corner when runs j-1 and j are both >= 2 px.
    let corners: Vec<usize> = (0..k).filter(|&j| runs[j].1 >= 2 && runs[(j + k - 1) % k].1 >= 2).map(|j| runs[j].0).collect();
    let mid = |i: usize| {
        let (a, b) = (verts[i], verts[(i + 1) % n]);
        (0.5 * (a.0 + b.0), 0.5 * (a.1 + b.1))
    };
    if corners.is_empty() {
        let mut p: Vec<(f64, f64)> = (0..n).map(mid).collect();
        for _ in 0..2 {
            p = chaikin_closed(&p);
        }
        return simplify(&p);
    }
    let mut out: Vec<(f64, f64)> = Vec::new();
    for c in 0..corners.len() {
        let (a, b) = (corners[c], corners[(c + 1) % corners.len()]);
        let len = if b > a { b - a } else { b + n - a };
        let mut p = vec![verts[a]];
        p.extend((0..len).map(|t| mid((a + t) % n)));
        p.push(verts[b]);
        for _ in 0..2 {
            p = chaikin_open(&p);
        }
        p.pop();
        out.extend(p);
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
    let (u0, v0) = (px as f64, (h - 1 - py) as f64);
    // Only segments reaching the pixel's row band and not wholly left of it can touch a sample
    // (on an edge, or crossing the ray to +u); the rest change nothing.
    let near: Vec<Seg> = segments(loops)
        .filter(|(a, b)| a.1.max(b.1) >= v0 - 1e-9 && a.1.min(b.1) <= v0 + 1.0 + 1e-9 && a.0.max(b.0) >= u0 - 1e-9)
        .collect();
    let mut hits = 0usize;
    for j in 0..n {
        for i in 0..n {
            let (u, v) = (u0 + (i as f64 + 0.5) / n as f64, v0 + (j as f64 + 0.5) / n as f64);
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

/// Majority check (rule 4) for the given pixels: on-mask coverage > 0.5, off-mask 8-neighbours <= 0.5.
fn majority_ok(loops: &[Loop], mask: &Mask, pixels: &[(usize, usize)]) -> bool {
    for &(px, py) in pixels {
        let (x, y) = (px as i64, py as i64);
        if mask.on(x, y) {
            // Strict: a pixel the outline keeps must stay more than half inside.
            if coverage(loops, px, py, mask.h, CHECK_N) <= 0.5 {
                return false;
            }
        } else {
            let near = (-1..=1).any(|dy| (-1..=1).any(|dx| mask.on(x + dx, y + dy)));
            if near && coverage(loops, px, py, mask.h, CHECK_N) > 0.5 {
                return false;
            }
        }
    }
    true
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
pub fn smooth_loops(mask: &[bool], w: usize, h: usize) -> Vec<Loop> {
    let units = unit_loops(mask, w, h);
    let mk = Mask { m: mask, w, h };
    let mut loops: Vec<Loop> = units.iter().map(|lp| simplify(&to_f(lp))).collect();
    for (i, lp) in units.iter().enumerate() {
        let path = [loops[i].clone()];
        let cand = smooth_one(lp);
        if too_far(&cand, &path) {
            continue;
        }
        let old = std::mem::replace(&mut loops[i], cand);
        if !majority_ok(&loops, &mk, &pixels_near(lp, w, h)) {
            loops[i] = old;
        }
    }
    loops
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn deterministic() {
        let (m, w, h) = disc();
        let (a, b) = (smooth_loops(&m, w, h), smooth_loops(&m, w, h));
        let bits = |l: &Vec<Loop>| l.iter().flat_map(|lp| lp.iter().flat_map(|p| [p.0.to_bits(), p.1.to_bits()])).collect::<Vec<u64>>();
        assert_eq!(bits(&a), bits(&b));
    }
}

