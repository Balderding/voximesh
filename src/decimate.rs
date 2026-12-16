//! QEM edge-collapse decimation down to a triangle budget. Label borders are held by extra
//! plane quadrics, every vertex stays where `in_band` allows, and every collapse keeps the mesh
//! closed, edge-manifold and unfolded.

use crate::mesh::LabeledMesh;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap};

/// Phase 1 collapses everything at or below this cost, whatever the budget.
const FREE_COST: f64 = 1e-9;
/// Smallest area a triangle around a collapse may keep. The brief says 1e-12; raised to 1e-9
/// (controller ruling 2026-12-12, fix round 1) so no output triangle has area < 1e-9.
const MIN_AREA: f64 = 1e-9;
/// Beyond the brief (controller ruling, fix round 1): an edge whose two triangles' unit normals
/// have a dot product below this is a fold (sharper than 120 degrees).
const FOLD_DOT: f64 = -0.5;
/// Beyond the brief (controller ruling, fix round 1): smallest dot of a new triangle's unit
/// normal with the voxels' outward direction at its centroid.
const MIN_OUTWARD: f64 = 0.2;
/// Smallest cosine between a triangle's normal before and after a collapse.
const MIN_COS: f64 = 0.2;
/// Label-border planes weigh this times the edge length squared.
const BORDER_WEIGHT: f64 = 10.0;
/// Smallest |det| for which the quadric's own minimum is tried.
const MIN_DET: f64 = 1e-12;
/// Beyond the brief: a collapse may not put its vertex within this distance on every axis of
/// another vertex (twice Mesh's 1/1024 weld step, as DC keeps).
const MIN_SEP: f64 = 1.0 / 512.0;
/// Smallest triangle count a connected piece keeps.
const MIN_PIECE: usize = 4;

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let l = dot(a, a).sqrt();
    if l > 0.0 { Some([a[0] / l, a[1] / l, a[2] / l]) } else { None }
}

/// Symmetric quadric: Q(x) = x^T A x + 2 b^T x + c.
#[derive(Clone, Copy, Default)]
struct Quadric {
    a: [[f64; 3]; 3],
    b: [f64; 3],
    c: f64,
}

impl Quadric {
    /// w * (n . x - n . p)^2 for the plane through p with unit normal n.
    fn plane(n: [f64; 3], p: [f64; 3], w: f64) -> Quadric {
        let d = -dot(n, p);
        let mut q = Quadric::default();
        for r in 0..3 {
            for c in 0..3 {
                q.a[r][c] = w * n[r] * n[c];
            }
            q.b[r] = w * d * n[r];
        }
        q.c = w * d * d;
        q
    }
    fn add(&self, o: &Quadric) -> Quadric {
        let mut q = *self;
        for r in 0..3 {
            for c in 0..3 {
                q.a[r][c] += o.a[r][c];
            }
            q.b[r] += o.b[r];
        }
        q.c += o.c;
        q
    }
    fn eval(&self, x: [f64; 3]) -> f64 {
        let mut s = self.c;
        for r in 0..3 {
            s += 2.0 * self.b[r] * x[r];
            for c in 0..3 {
                s += x[r] * self.a[r][c] * x[c];
            }
        }
        s
    }
    /// Solution of A x = -b by Cramer's rule when |det A| > MIN_DET.
    fn argmin(&self) -> Option<[f64; 3]> {
        let m = self.a;
        let det3 = |m: [[f64; 3]; 3]| {
            m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
                + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
        };
        let det = det3(m);
        if !(det.abs() > MIN_DET) {
            return None;
        }
        let rhs = [-self.b[0], -self.b[1], -self.b[2]];
        let mut x = [0.0; 3];
        for (k, xk) in x.iter_mut().enumerate() {
            let mut mk = m;
            for r in 0..3 {
                mk[r][k] = rhs[r];
            }
            *xk = det3(mk) / det;
        }
        if x.iter().all(|v| v.is_finite()) { Some(x) } else { None }
    }
}

/// Non-negative cost; negatives (and NaN) become +0.0 so `to_bits` orders like the value.
fn clamp_cost(c: f64) -> f64 {
    if c > 0.0 { c } else { 0.0 }
}

/// Side of the cells of the coincidence index (voxel units).
const CELL: f64 = 1.0;

fn cell_of(p: [f64; 3]) -> [i64; 3] {
    [(p[0] / CELL).floor() as i64, (p[1] / CELL).floor() as i64, (p[2] / CELL).floor() as i64]
}

fn mid(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5, (a[2] + b[2]) * 0.5]
}

/// Fast accumulation for the small integer cell coordinates of the coincidence index. The
/// index is only looked up by key and never iterated, so the map's iteration order is free.
#[derive(Default)]
struct CellHasher(u64);

impl std::hash::Hasher for CellHasher {
    #[inline]
    fn finish(&self) -> u64 {
        // splitmix64-style final mix so the low bits (the bucket index) are well spread
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1e0e_079a);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.0 = (self.0.rotate_left(20) ^ i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
    #[inline]
    fn write_i64(&mut self, i: i64) {
        self.0 = (self.0.rotate_left(20) ^ i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

type CellMap = HashMap<[i64; 3], Vec<u32>, std::hash::BuildHasherDefault<CellHasher>>;

/// The triangle across one edge of a fan triangle after the collapse.
#[derive(Clone, Copy)]
enum Across {
    /// Index (in the fan) of another triangle around the new vertex.
    Fan(usize),
    /// Unit normal of a triangle outside the fan (None: it has no normal); it does not move.
    Outside(Option<[f64; 3]>),
}

/// Buffers of `best_valid`, kept between calls so the inner loop does not allocate.
#[derive(Default)]
struct Scratch {
    na: Vec<u32>,
    nb: Vec<u32>,
    /// Sorted ids of the triangles around a and b, and those triangles.
    fan: Vec<u32>,
    tri: Vec<[u32; 3]>,
    /// Per fan triangle: it survives the collapse (it does not hold both a and b).
    keep: Vec<bool>,
    /// Per surviving fan triangle: its unit normal now (None for the others).
    old_n: Vec<Option<[f64; 3]>>,
    /// Per surviving fan triangle: its unit normal and centroid for the target being tried.
    new_n: Vec<[f64; 3]>,
    centroid: Vec<[f64; 3]>,
    /// (surviving fan triangle, the triangle across one of its edges after the collapse).
    across: Vec<(usize, Across)>,
    across_ready: bool,
    /// Sorted (edge, surviving fan triangle) after the collapse.
    edges: Vec<((u32, u32), usize)>,
}

struct State<'a, FI, FO> {
    verts: Vec<[f64; 3]>,
    alive_v: Vec<bool>,
    version: Vec<u32>,
    quad: Vec<Quadric>,
    tris: Vec<[u32; 3]>,
    alive_t: Vec<bool>,
    /// Alive triangles around each vertex, ascending.
    vtris: Vec<Vec<u32>>,
    tri_piece: Vec<usize>,
    piece_tris: Vec<usize>,
    /// Vertices by cell of side CELL (coincidence lookups only; never iterated).
    cells: CellMap,
    in_band: &'a FI,
    outward: &'a FO,
    /// Per vertex: the other ends of its edges whose last pop found the cheapest target invalid
    /// (dropped or queued at a higher cost); they are queued again at their plain cost when the
    /// vertex's surroundings change.
    demoted: Vec<Vec<u32>>,
    scratch: Scratch,
}

impl<FI, FO> State<'_, FI, FO>
where
    FI: Fn([f64; 3]) -> bool,
    FO: Fn([f64; 3]) -> Option<[f64; 3]>,
{
    /// Sorted neighbours of v, into `n`.
    fn neighbours_into(&self, v: u32, n: &mut Vec<u32>) {
        n.clear();
        for &t in &self.vtris[v as usize] {
            for &u in &self.tris[t as usize] {
                if u != v {
                    n.push(u);
                }
            }
        }
        n.sort_unstable();
        n.dedup();
    }

    /// The four candidate targets of edge (a, b) in the brief's order (the quadric's own minimum
    /// when it has one, the midpoint, a, b) with their costs.
    fn candidates(&self, a: u32, b: u32) -> ([([f64; 3], f64); 4], usize) {
        let q = self.quad[a as usize].add(&self.quad[b as usize]);
        let (pa, pb) = (self.verts[a as usize], self.verts[b as usize]);
        let mut list = [([0.0; 3], 0.0); 4];
        let mut n = 0;
        if let Some(x) = q.argmin() {
            list[n] = (x, clamp_cost(q.eval(x)));
            n += 1;
        }
        for x in [mid(pa, pb), pa, pb] {
            list[n] = (x, clamp_cost(q.eval(x)));
            n += 1;
        }
        (list, n)
    }

    /// Cheapest in-band cost, ignoring validity (the queue key): `in_band` is only asked for
    /// targets in cost order (ties: the brief's order) until one is in band.
    fn cost(&self, a: u32, b: u32) -> Option<f64> {
        let (mut list, n) = self.candidates(a, b);
        list[..n].sort_by(|x, y| x.1.total_cmp(&y.1));
        list[..n].iter().find(|&&(x, _)| (self.in_band)(x)).map(|t| t.1)
    }

    /// Smallest-id live triangle outside the (sorted) fan that holds both u and w.
    fn outside_tri(&self, fan: &[u32], u: u32, w: u32) -> Option<[u32; 3]> {
        let (x, y) = if self.vtris[u as usize].len() <= self.vtris[w as usize].len() { (u, w) } else { (w, u) };
        self.vtris[x as usize].iter().filter(|t| fan.binary_search(t).is_err()).map(|&t| self.tris[t as usize]).find(|o| o.contains(&y))
    }

    fn unit_normal(&self, t: [u32; 3]) -> Option<[f64; 3]> {
        let p = |i: u32| self.verts[i as usize];
        unit(cross(sub(p(t[1]), p(t[0])), sub(p(t[2]), p(t[0]))))
    }

    /// True when some edge of the triangles around a and b is folded now: the unit normals of
    /// its two triangles have a dot product below FOLD_DOT (a triangle without a normal counts
    /// as folded). The triangle across an edge is the lowest other one in the fan, else the
    /// lowest one outside it.
    fn fan_folded(&self, sc: &Scratch) -> bool {
        // old_n holds the unit normal prepare measured for every surviving triangle before any
        // vertex moved, and nothing moves until after this check, so surviving triangles need no
        // new normal here; only the non-surviving ones (old_n is None for them) and triangles
        // found outside the fan are measured fresh.
        let normal = |i: usize, t: [u32; 3]| {
            if sc.keep[i] { sc.old_n[i] } else { self.unit_normal(t) }
        };
        for (i, &t) in sc.tri.iter().enumerate() {
            let Some(n) = normal(i, t) else { return true };
            for k in 0..3 {
                let (u, w) = (t[k], t[(k + 1) % 3]);
                let other = sc
                    .tri
                    .iter()
                    .enumerate()
                    .find(|&(j, o)| j != i && o.contains(&u) && o.contains(&w))
                    .map(|(j, _)| normal(j, sc.tri[j]))
                    .or_else(|| self.outside_tri(&sc.fan, u, w).map(|o| self.unit_normal(o)));
                if let Some(m) = other {
                    if m.map_or(-1.0, |m| dot(n, m)) < FOLD_DOT {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Lowest normal . outward(centroid) among the triangles around a and b now (those without
    /// an outward direction do not count, one without a normal counts as -1).
    fn fan_lowest_outward(&self, sc: &Scratch) -> f64 {
        let mut lowest = f64::INFINITY;
        for (i, &t) in sc.tri.iter().enumerate() {
            let p = |v: u32| self.verts[v as usize];
            let (p0, p1, p2) = (p(t[0]), p(t[1]), p(t[2]));
            let c = [0, 1, 2].map(|k| (p0[k] + p1[k] + p2[k]) / 3.0);
            if let Some(o) = (self.outward)(c) {
                // prepare already measured every surviving triangle's normal from these same
                // vertex positions (nothing has moved yet), so only the non-surviving ones are
                // measured fresh here.
                let n = if sc.keep[i] { sc.old_n[i] } else { unit(cross(sub(p1, p0), sub(p2, p0))) };
                lowest = lowest.min(n.map_or(-1.0, |n| dot(n, o)));
            }
        }
        lowest
    }

    /// Cheapest valid target (ties: the brief's order) and its cost. A target is valid when it
    /// is in band and the collapse onto it
    /// * keeps the mesh closed and edge-manifold (link condition: exactly two triangles on the
    ///   edge, their two opposite vertices the only common neighbours) and every piece at
    ///   MIN_PIECE triangles or more;
    /// * leaves every surviving triangle around a and b with area >= MIN_AREA, its normal
    ///   within MIN_COS of the old one, and its centroid and 3 edge midpoints in band
    ///   (deliberate addition to the brief, controller ruling 2026-12-12: the band holds on the
    ///   faces too, not just the vertices; without it a sphere collapses to a tetrahedron whose
    ///   vertices are all in band);
    /// * folds no edge (beyond the brief, controller ruling 2026-12-12, fix round 1: no edge of
    ///   the triangles around the new vertex may have normals with a dot < FOLD_DOT, unless one
    ///   of the edges the collapse replaces was already folded: thin DC blades keep their sharp
    ///   edges);
    /// * keeps the triangles outward (beyond the brief, controller rulings 2026-12-12, fix
    ///   rounds 1-2, "loose": orientation comes from the voxels, not the mesh history. A
    ///   triangle around the new vertex passes when d = normal . outward(centroid) >=
    ///   MIN_OUTWARD, or when d is no lower than the lowest d among the triangles the collapse
    ///   replaces (all triangles around a and b before): an area never gets worse than it was,
    ///   but DC's steep risers and thin noisy parts (where the outward field disagrees with DC
    ///   itself) can still simplify, so blocky items reach the uwr 4096 gate. Undefined outward
    ///   passes);
    /// * puts the vertex within MIN_SEP on every axis of no other vertex (beyond the brief).
    fn best_valid(&mut self, a: u32, b: u32) -> Option<([f64; 3], f64)> {
        let mut sc = std::mem::take(&mut self.scratch);
        let best = self.best_valid_with(a, b, &mut sc);
        self.scratch = sc;
        best
    }

    fn best_valid_with(&self, a: u32, b: u32, sc: &mut Scratch) -> Option<([f64; 3], f64)> {
        if crate::perf::on() { crate::perf::add("dec-best-n", 1_000_000); }
        let (mut list, n) = crate::perf!("dec-cand", self.candidates(a, b));
        // Cheapest first, ties in the brief's order (the sort is stable): the first valid target
        // met is then exactly the one the old scan's strict `<` kept, with far fewer `valid` calls.
        list[..n].sort_by(|x, y| x.1.total_cmp(&y.1));
        // what does not depend on the target is worked out once, when the first target needs it
        let mut ready = false;
        let mut folded: Option<bool> = None;
        let mut lowest: Option<f64> = None;
        for &(to, c) in &list[..n] {
            if !(self.in_band)(to) {
                continue;
            }
            if !ready {
                if !crate::perf!("dec-prep", self.prepare(a, b, sc)) {
                    return None;
                }
                ready = true;
            }
            if crate::perf!("dec-valid", self.valid(a, b, to, sc, &mut folded, &mut lowest)) {
                return Some((to, c));
            }
        }
        None
    }

    /// The target-independent part of `best_valid`: false when no collapse of (a, b) keeps the
    /// mesh manifold or its piece large enough; else fills `sc` for `valid`.
    fn prepare(&self, a: u32, b: u32, sc: &mut Scratch) -> bool {
        let mut on_edge = self.vtris[a as usize].iter().copied().filter(|&t| self.tris[t as usize].contains(&b));
        let Some(first) = on_edge.next() else { return false };
        if on_edge.count() != 1 {
            return false;
        }
        self.neighbours_into(a, &mut sc.na);
        self.neighbours_into(b, &mut sc.nb);
        if sc.na.iter().filter(|u| sc.nb.binary_search(u).is_ok()).count() != 2 {
            return false;
        }
        if self.piece_tris[self.tri_piece[first as usize]] < MIN_PIECE + 2 {
            return false;
        }
        sc.fan.clear();
        sc.fan.extend(self.vtris[a as usize].iter().chain(&self.vtris[b as usize]));
        sc.fan.sort_unstable();
        sc.fan.dedup();
        sc.tri.clear();
        sc.keep.clear();
        sc.old_n.clear();
        for &t in &sc.fan {
            let tri = self.tris[t as usize];
            let keep = !(tri.contains(&a) && tri.contains(&b));
            sc.tri.push(tri);
            sc.keep.push(keep);
            sc.old_n.push(if keep { self.unit_normal(tri) } else { None });
        }
        sc.new_n.clear();
        sc.new_n.resize(sc.fan.len(), [0.0; 3]);
        sc.centroid.clear();
        sc.centroid.resize(sc.fan.len(), [0.0; 3]);
        sc.across_ready = false;
        true
    }

    /// Fills `sc.across`: the triangle across every edge of the surviving triangles, with b
    /// renamed to a: the lowest other surviving one, else the lowest one outside the fan.
    fn find_across(&self, a: u32, b: u32, sc: &mut Scratch) {
        sc.across.clear();
        sc.edges.clear();
        let renamed = |t: [u32; 3]| t.map(|v| if v == b { a } else { v });
        for i in (0..sc.tri.len()).filter(|&i| sc.keep[i]) {
            let t = renamed(sc.tri[i]);
            for k in 0..3 {
                let (u, w) = (t[k], t[(k + 1) % 3]);
                sc.edges.push(((u.min(w), u.max(w)), i));
            }
        }
        sc.edges.sort_unstable();
        // One walk over the sorted list instead of a binary search per edge: entries sharing a
        // key are consecutive and ascending by triangle index, so a member's partner is the
        // first member that is not itself and a lone member falls back to outside the fan.
        // Only the fold check's `.any` reads sc.across, and its verdict does not depend on the
        // order the entries are pushed in, so the edge-major order below is equivalent.
        let mut from = 0;
        while from < sc.edges.len() {
            let key = sc.edges[from].0;
            let mut to = from + 1;
            while to < sc.edges.len() && sc.edges[to].0 == key {
                to += 1;
            }
            let lone = to - from == 1;
            for &(_, ix) in &sc.edges[from..to] {
                let partner = if lone {
                    None
                } else if sc.edges[from].1 != ix {
                    Some(sc.edges[from].1)
                } else {
                    Some(sc.edges[from + 1].1)
                };
                match partner {
                    Some(j) => sc.across.push((ix, Across::Fan(j))),
                    None => {
                        // outside_tri cares about the raw (u, w) order, so recover it from the
                        // member's own triangle
                        let t = renamed(sc.tri[ix]);
                        if let Some((u, w)) = (0..3)
                            .map(|k| (t[k], t[(k + 1) % 3]))
                            .find(|&(u, w)| (u == key.0 && w == key.1) || (u == key.1 && w == key.0))
                        {
                            if let Some(o) = self.outside_tri(&sc.fan, u, w) {
                                sc.across.push((ix, Across::Outside(self.unit_normal(o))));
                            }
                        }
                    }
                }
            }
            from = to;
        }
        sc.across_ready = true;
    }

    /// Whether the collapse of (a, b) onto the in-band `to` is valid (see `best_valid`), after
    /// `prepare` passed. `folded` and `lowest` cache `fan_folded` and `fan_lowest_outward`.
    fn valid(&self, a: u32, b: u32, to: [f64; 3], sc: &mut Scratch, folded: &mut Option<bool>, lowest: &mut Option<f64>) -> bool {
        if crate::perf::on() { crate::perf::add("dec-valid-n", 1_000_000); }
        // no other vertex within MIN_SEP on every axis
        let (lo, hi) = (cell_of(to.map(|x| x - MIN_SEP)), cell_of(to.map(|x| x + MIN_SEP)));
        crate::perf!("dec-sep", for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    if let Some(list) = self.cells.get(&[x, y, z]) {
                        for &u in list {
                            if u == a || u == b {
                                continue;
                            }
                            let p = self.verts[u as usize];
                            if (0..3).all(|k| (p[k] - to[k]).abs() < MIN_SEP) {
                                return false;
                            }
                        }
                    }
                }
            }
        });
        // surviving triangles keep area, orientation and the band: one pass, because both
        // checks rebuild the same three vertices. The checks are pure predicates of the
        // target, so testing them here in this order gives the same verdict as testing the
        // band after the fold check below.
        crate::perf!("dec-fan", for i in 0..sc.tri.len() {
            if !sc.keep[i] {
                continue;
            }
            let tri = sc.tri[i];
            let p = |v: u32| if v == a || v == b { to } else { self.verts[v as usize] };
            let (p0, p1, p2) = (p(tri[0]), p(tri[1]), p(tri[2]));
            let new = cross(sub(p1, p0), sub(p2, p0));
            let l = dot(new, new).sqrt();
            if 0.5 * l < MIN_AREA {
                return false;
            }
            // unit(new) would recompute this very sqrt from the very same bits, so dividing by
            // l once gives bit-identical normals.
            let n = if l > 0.0 { Some([new[0] / l, new[1] / l, new[2] / l]) } else { None };
            match (sc.old_n[i], n) {
                (Some(o), Some(n)) if dot(o, n) >= MIN_COS => sc.new_n[i] = n,
                _ => return false,
            }
            sc.centroid[i] = [(p0[0] + p1[0] + p2[0]) / 3.0, (p0[1] + p1[1] + p2[1]) / 3.0, (p0[2] + p1[2] + p2[2]) / 3.0];
            // && in the same order as the old array scan, so the verdict is unchanged, but the
            // edge midpoints are only rebuilt while the points before them still pass.
            if !((self.in_band)(sc.centroid[i])
                && (self.in_band)(mid(p0, p1))
                && (self.in_band)(mid(p1, p2))
                && (self.in_band)(mid(p2, p0)))
            {
                return false;
            }
        });
        // no new fold
        if !sc.across_ready {
            crate::perf!("dec-across", self.find_across(a, b, sc));
        }
        let new_fold = crate::perf!("dec-fold", sc.across.iter().any(|&(i, other)| {
            let d = match other {
                Across::Fan(j) => dot(sc.new_n[i], sc.new_n[j]),
                Across::Outside(m) => m.map_or(-1.0, |m| dot(sc.new_n[i], m)),
            };
            d < FOLD_DOT
        }));
        if new_fold && !*folded.get_or_insert_with(|| self.fan_folded(sc)) {
            return false;
        }
        // the triangles stay outward
        crate::perf!("dec-out", for i in 0..sc.tri.len() {
            if !sc.keep[i] {
                continue;
            }
            if let Some(o) = (self.outward)(sc.centroid[i]) {
                let d = dot(sc.new_n[i], o);
                if !(d >= MIN_OUTWARD || d >= *lowest.get_or_insert_with(|| self.fan_lowest_outward(sc))) {
                    return false;
                }
            }
        });
        true
    }

    fn cell_remove(&mut self, v: u32) {
        let c = cell_of(self.verts[v as usize]);
        if let Some(list) = self.cells.get_mut(&c) {
            list.retain(|&u| u != v);
            if list.is_empty() {
                self.cells.remove(&c);
            }
        }
    }

    /// Collapses b into a at `to`; returns the triangles removed.
    fn collapse(&mut self, a: u32, b: u32, to: [f64; 3]) -> usize {
        self.cell_remove(a);
        self.cell_remove(b);
        self.verts[a as usize] = to;
        self.cells.entry(cell_of(to)).or_default().push(a);
        self.quad[a as usize] = self.quad[a as usize].add(&self.quad[b as usize]);
        self.alive_v[b as usize] = false;
        let mut removed = 0;
        for t in std::mem::take(&mut self.vtris[b as usize]) {
            let tri = &mut self.tris[t as usize];
            if tri.contains(&a) {
                self.alive_t[t as usize] = false;
                removed += 1;
                let tri = *tri;
                for &u in &tri {
                    if u != b {
                        self.vtris[u as usize].retain(|&x| x != t);
                    }
                }
                self.piece_tris[self.tri_piece[t as usize]] -= 1;
            } else {
                for u in tri.iter_mut() {
                    if *u == b {
                        *u = a;
                    }
                }
                self.vtris[a as usize].push(t);
            }
        }
        self.vtris[a as usize].sort_unstable();
        removed
    }
}

/// (cost bits, squared edge length bits, a, b, version a, version b). Ties in cost go to the
/// shorter edge first (controller ruling, fix round 1: spreads zero-cost collapses instead of
/// growing one fan over a flat face), then to the smaller (a, b).
type Entry = Reverse<(u64, u64, u32, u32, u32, u32)>;

fn entry<FI, FO>(s: &State<FI, FO>, cost: f64, a: u32, b: u32) -> Entry {
    let d = sub(s.verts[a as usize], s.verts[b as usize]);
    Reverse((cost.to_bits(), dot(d, d).to_bits(), a, b, s.version[a as usize], s.version[b as usize]))
}

fn push_edges<FI, FO>(s: &State<FI, FO>, heap: &mut BinaryHeap<Entry>, v: u32, ring: &[u32])
where
    FI: Fn([f64; 3]) -> bool,
    FO: Fn([f64; 3]) -> Option<[f64; 3]>,
{
    for &u in ring {
        let (a, b) = (v.min(u), v.max(u));
        if let Some(c) = s.cost(a, b) {
            heap.push(entry(s, c, a, b));
        }
    }
}

/// Decimates `m` toward `budget` triangles (see the module doc); returns the triangle count
/// reached. Unused vertices are removed and indices compacted in ascending old order.
/// `outward` gives the voxels' outward direction near a point (`dc::outward`), None where it is
/// undefined.
#[cfg(test)]
pub fn decimate<FI, FO>(
    m: &mut LabeledMesh,
    budget: usize,
    in_band: &FI,
    outward: &FO,
) -> usize
where
    FI: Fn([f64; 3]) -> bool,
    FO: Fn([f64; 3]) -> Option<[f64; 3]>,
{
    let (lm, _) = decimate_each(m, &[budget], in_band, outward).pop().expect("one budget");
    *m = lm;
    m.tris.len()
}

/// `decimate` of a copy of `m` for each of `budgets` (any order), in one run: a bigger budget
/// stops at an earlier point of the same collapse sequence, so its mesh is taken there. Per
/// budget: the mesh, exactly as `decimate` gives it, and the number of collapses before it
/// (equal counts: equal meshes).
pub fn decimate_each<FI, FO>(
    m: &LabeledMesh,
    budgets: &[usize],
    in_band: &FI,
    outward: &FO,
) -> Vec<(LabeledMesh, usize)>
where
    FI: Fn([f64; 3]) -> bool,
    FO: Fn([f64; 3]) -> Option<[f64; 3]>,
{
    let nv = m.verts.len();
    let nt = m.tris.len();
    let mut vtris: Vec<Vec<u32>> = vec![Vec::new(); nv];
    for (ti, t) in m.tris.iter().enumerate() {
        for &v in t {
            vtris[v as usize].push(ti as u32);
        }
    }

    // quadrics: area-weighted face planes, plus label-border planes
    let mut quad = vec![Quadric::default(); nv];
    let normal = |t: [u32; 3]| -> [f64; 3] {
        let p = |i: u32| m.verts[i as usize];
        cross(sub(p(t[1]), p(t[0])), sub(p(t[2]), p(t[0])))
    };
    for t in &m.tris {
        let n = normal(*t);
        let area = 0.5 * dot(n, n).sqrt();
        if let Some(n) = unit(n) {
            let q = Quadric::plane(n, m.verts[t[0] as usize], area);
            for &v in t {
                quad[v as usize] = quad[v as usize].add(&q);
            }
        }
    }
    let mut edge_tris: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    for (ti, t) in m.tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            edge_tris.entry((a.min(b), a.max(b))).or_default().push(ti);
        }
    }
    for (&(a, b), list) in &edge_tris {
        if list.iter().all(|&t| m.label[t] == m.label[list[0]]) {
            continue;
        }
        let (pa, pb) = (m.verts[a as usize], m.verts[b as usize]);
        let e = sub(pb, pa);
        let w = BORDER_WEIGHT * dot(e, e);
        for &t in list {
            if let Some(n) = unit(normal(m.tris[t])).and_then(|n| unit(cross(e, n))) {
                let q = Quadric::plane(n, pa, w);
                quad[a as usize] = quad[a as usize].add(&q);
                quad[b as usize] = quad[b as usize].add(&q);
            }
        }
    }

    // connected pieces (by shared edges)
    let mut parent: Vec<usize> = (0..nt).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    for list in edge_tris.values() {
        for &t in &list[1..] {
            let (r0, r1) = (find(&mut parent, list[0]), find(&mut parent, t));
            if r0 != r1 {
                parent[r0.max(r1)] = r0.min(r1);
            }
        }
    }
    let tri_piece: Vec<usize> = (0..nt).map(|t| find(&mut parent, t)).collect();
    let mut piece_tris = vec![0usize; nt];
    for &p in &tri_piece {
        piece_tris[p] += 1;
    }

    let mut cells: CellMap = CellMap::default();
    for (v, p) in m.verts.iter().enumerate() {
        if !vtris[v].is_empty() {
            cells.entry(cell_of(*p)).or_default().push(v as u32);
        }
    }

    let mut s = State {
        verts: m.verts.clone(),
        alive_v: vtris.iter().map(|l| !l.is_empty()).collect(),
        version: vec![0; nv],
        quad,
        tris: m.tris.clone(),
        alive_t: vec![true; nt],
        vtris,
        tri_piece,
        piece_tris,
        cells,
        in_band,
        outward,
        demoted: vec![Vec::new(); nv],
        scratch: Scratch::default(),
    };

    let mut heap: BinaryHeap<Entry> = BinaryHeap::new();
    crate::perf!("dec-heap-init", for &(a, b) in edge_tris.keys() {
        if let Some(c) = s.cost(a, b) {
            heap.push(entry(&s, c, a, b));
        }
    });

    let mut tris = nt;
    let mut steps = 0;
    let mut out: Vec<Option<(LabeledMesh, usize)>> = vec![None; budgets.len()];
    let lowest = budgets.iter().copied().min().unwrap_or(0);
    // a's ring, reused for every collapse (see the dec-loop tail)
    let mut ring: Vec<u32> = Vec::new();
    crate::perf!("dec-loop", while let Some(Reverse((bits, len_bits, a, b, va, vb))) = heap.pop() {
        if !s.alive_v[a as usize] || !s.alive_v[b as usize] || s.version[a as usize] != va || s.version[b as usize] != vb {
            continue;
        }
        let Some((to, cost)) = crate::perf!("dec-best", s.best_valid(a, b)) else {
            s.demoted[a as usize].push(b);
            s.demoted[b as usize].push(a);
            continue;
        };
        if cost.to_bits() != bits {
            // the cheapest target is not valid now: queue the edge at its valid cost
            heap.push(Reverse((cost.to_bits(), len_bits, a, b, va, vb)));
            s.demoted[a as usize].push(b);
            s.demoted[b as usize].push(a);
            continue;
        }
        if cost > FREE_COST {
            // every budget not yet served that this count meets stops here
            for (k, &budget) in budgets.iter().enumerate() {
                if out[k].is_none() && tris <= budget {
                    out[k] = Some((crate::perf!("dec-compact", compact(&s, &m.label)), steps));
                }
            }
            if tris <= lowest {
                break;
            }
        }
        tris -= crate::perf!("dec-collapse", s.collapse(a, b, to));
        steps += 1;
        // Only a moved and only a's quadric changed, so only a's edges get new costs. The ring
        // vertices' triangles changed too, which only matters for validity (checked on pop):
        // their edges that were found invalid are queued again at their plain cost.
        s.version[a as usize] += 1;
        s.demoted[a as usize].clear();
        s.demoted[b as usize].clear();
        // a's ring is needed twice (edge costs, then the demote re-queue): scan it once
        crate::perf!("dec-ring", s.neighbours_into(a, &mut ring));
        crate::perf!("dec-push", push_edges(&s, &mut heap, a, &ring));
        crate::perf!("dec-requeue", for &u in &ring {
            for w in std::mem::take(&mut s.demoted[u as usize]) {
                s.demoted[w as usize].retain(|&x| x != u);
                let exists = s.vtris[u as usize].iter().any(|&t| s.tris[t as usize].contains(&w));
                if w == a || !s.alive_v[w as usize] || !exists {
                    continue;
                }
                let (e0, e1) = (u.min(w), u.max(w));
                if let Some(c) = s.cost(e0, e1) {
                    heap.push(entry(&s, c, e0, e1));
                }
            }
        })
    });

    for o in &mut out {
        if o.is_none() {
            *o = Some((crate::perf!("dec-compact", compact(&s, &m.label)), steps));
        }
    }
    out.into_iter().map(|o| o.expect("every budget served")).collect()
}

/// The alive part of `s`: surviving triangles in order (labels from `label`), used vertices in
/// ascending old order.
fn compact<FI, FO>(s: &State<FI, FO>, label: &[u16]) -> LabeledMesh {
    let (nv, nt) = (s.verts.len(), s.tris.len());
    let mut remap = vec![u32::MAX; nv];
    let mut verts = Vec::new();
    let mut out_tris = Vec::new();
    let mut out_label = Vec::new();
    for t in 0..nt {
        if s.alive_t[t] {
            for &v in &s.tris[t] {
                remap[v as usize] = 0;
            }
        }
    }
    for v in 0..nv {
        if remap[v] == 0 {
            remap[v] = verts.len() as u32;
            verts.push(s.verts[v]);
        }
    }
    for t in 0..nt {
        if s.alive_t[t] {
            let tri = s.tris[t];
            out_tris.push([remap[tri[0] as usize], remap[tri[1] as usize], remap[tri[2] as usize]]);
            out_label.push(label[t]);
        }
    }
    let mut m = LabeledMesh { verts, tris: out_tris, label: out_label };
    flip_slivers(&mut m);
    m
}

/// The corner of `t` within MIN_SEP of the line of its longest side (index in `t`), if any: a
/// sliver, which a 4-decimal OBJ or a float32 mesh can round to zero area.
fn sliver_corner(verts: &[[f64; 3]], t: [u32; 3]) -> Option<usize> {
    let p = |k: usize| verts[t[k] as usize];
    let n = cross(sub(p(1), p(0)), sub(p(2), p(0)));
    // side k is opposite corner k
    let side = |k: usize| {
        let e = sub(p((k + 2) % 3), p((k + 1) % 3));
        dot(e, e)
    };
    let k = (0..3).fold(0, |best, k| if side(k) > side(best) { k } else { best });
    (dot(n, n).sqrt() < MIN_SEP * side(k).sqrt()).then_some(k)
}

/// Collapses can leave a sliver: a triangle (c, u, w) whose corner c lies on its longest side
/// (u, w). Each one is flipped with the triangle (w, u, d) across that side into (c, u, d) and
/// (c, d, w), which cover the same surface (both take the label of (w, u, d), the sliver has no
/// area to colour). A flip is made only when it adds no edge that exists, the new triangles are
/// no slivers and keep the normal of (w, u, d) within MIN_COS. Meshes without slivers are not
/// touched; the triangle count does not change.
fn flip_slivers(m: &mut LabeledMesh) {
    if !m.tris.iter().any(|&t| sliver_corner(&m.verts, t).is_some()) {
        return;
    }
    let key = |a: u32, b: u32| (a.min(b), a.max(b));
    let mut edge_tris: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    for (ti, t) in m.tris.iter().enumerate() {
        for k in 0..3 {
            edge_tris.entry(key(t[k], t[(k + 1) % 3])).or_default().push(ti);
        }
    }
    let normal = |m: &LabeledMesh, t: [u32; 3]| {
        let p = |i: u32| m.verts[i as usize];
        cross(sub(p(t[1]), p(t[0])), sub(p(t[2]), p(t[0])))
    };
    // each flip removes a sliver and makes none, so this ends; the bound is a guard
    for _ in 0..m.tris.len() {
        let mut flipped = false;
        for i in 0..m.tris.len() {
            let t = m.tris[i];
            let Some(k) = sliver_corner(&m.verts, t) else { continue };
            let (c, u, w) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
            let list = &edge_tris[&key(u, w)];
            if list.len() != 2 {
                continue;
            }
            let j = if list[0] == i { list[1] } else { list[0] };
            let tj = m.tris[j];
            // tj runs w -> u: rotate it to (w, u, d)
            let Some(r) = (0..3).find(|&r| tj[r] == w && tj[(r + 1) % 3] == u) else { continue };
            let d = tj[(r + 2) % 3];
            if d == c || edge_tris.contains_key(&key(c, d)) {
                continue;
            }
            let (n1, n2) = ([c, u, d], [c, d, w]);
            if sliver_corner(&m.verts, n1).is_some() || sliver_corner(&m.verts, n2).is_some() {
                continue;
            }
            let Some(nj) = unit(normal(m, tj)) else { continue };
            let ok = |t: [u32; 3]| {
                let n = normal(m, t);
                0.5 * dot(n, n).sqrt() >= MIN_AREA && unit(n).is_some_and(|n| dot(n, nj) >= MIN_COS)
            };
            if !ok(n1) || !ok(n2) {
                continue;
            }
            m.tris[i] = n1;
            m.tris[j] = n2;
            m.label[i] = m.label[j];
            edge_tris.remove(&key(u, w));
            edge_tris.insert(key(c, d), vec![i, j]);
            for (e, from, to) in [(key(w, c), i, j), (key(u, d), j, i)] {
                for x in edge_tris.get_mut(&e).expect("edge of a triangle") {
                    if *x == from {
                        *x = to;
                    }
                }
            }
            flipped = true;
        }
        if !flipped {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::meshcheck;
    use crate::dc::{dual_contour, in_band, outward, BandField, Occ, OutwardField, SmoothParams};

    fn occ(w: usize, d: usize, h: usize, f: impl Fn(i32, i32, i32) -> u16) -> Occ {
        let mut label = vec![0u16; w * d * h];
        for z in 0..h {
            for y in 0..d {
                for x in 0..w {
                    label[x + w * (y + d * z)] = f(x as i32, y as i32, z as i32);
                }
            }
        }
        Occ { w, d, h, label }
    }

    fn box10() -> Occ {
        occ(12, 12, 12, |x, y, z| ((1..11).contains(&x) && (1..11).contains(&y) && (1..11).contains(&z)) as u16)
    }

    fn sphere() -> Occ {
        occ(16, 16, 16, |x, y, z| {
            let c = |v: i32| v as f64 + 0.5 - 8.0;
            (c(x) * c(x) + c(y) * c(y) + c(z) * c(z) <= 36.0) as u16
        })
    }

    fn two_label() -> Occ {
        occ(4, 2, 2, |x, _, _| if x < 2 { 1 } else { 2 })
    }

    fn check(m: &LabeledMesh) -> crate::check::CheckReport {
        meshcheck(&m.to_mesh(|_, _| [128, 128, 128]))
    }

    /// Decimates the DC mesh of `o` with the band-0.5 limit.
    fn run(o: &Occ, budget: usize) -> (LabeledMesh, usize) {
        let mut m = dual_contour(o, &SmoothParams::for_scale(1, 0.5));
        let f = OutwardField::new(o, 1);
        let n = decimate(&mut m, budget, &|v| in_band(o, v, 0.5), &|v| f.get(v));
        (m, n)
    }

    #[test]
    fn each_budget_as_its_own_run() {
        for o in [sphere(), box10(), two_label()] {
            let m0 = dual_contour(&o, &SmoothParams::for_scale(1, 0.5));
            let f = OutwardField::new(&o, 1);
            let budgets = [100_000, 60, 1000, 300, 12, 50_000];
            let each = decimate_each(&m0, &budgets, &|v| in_band(&o, v, 0.5), &|v| f.get(v));
            assert_eq!(each.len(), budgets.len());
            for (&b, (lm, _)) in budgets.iter().zip(&each) {
                let (m, n) = run(&o, b);
                assert_eq!((&lm.verts, &lm.tris, &lm.label), (&m.verts, &m.tris, &m.label), "budget {b}");
                assert_eq!(lm.tris.len(), n);
            }
            // above the free phase's count the budget changes nothing
            assert_eq!(each[0].1, each[5].1);
            assert!(each[1].1 >= each[3].1 && each[3].1 >= each[2].1 && each[2].1 >= each[0].1);
        }
    }

    /// Triangles with area < 1e-9 or height < 1/512 over their longest side, and distinct vertices
    /// within 1/512 on every axis.
    fn degenerate(m: &LabeledMesh) -> Vec<String> {
        let mut bad = Vec::new();
        for (ti, t) in m.tris.iter().enumerate() {
            let p = |i: u32| m.verts[i as usize];
            let n = cross(sub(p(t[1]), p(t[0])), sub(p(t[2]), p(t[0])));
            let area = 0.5 * dot(n, n).sqrt();
            if area < 1e-9 {
                bad.push(format!("triangle {ti} {t:?} area {area:e}"));
            }
            // a corner within MIN_SEP of the opposite side's line: a sliver that a 4-decimal OBJ
            // or a float32 mesh rounds to zero area
            let longest = [(0, 1), (1, 2), (2, 0)].map(|(i, j)| dot(sub(p(t[j]), p(t[i])), sub(p(t[j]), p(t[i]))).sqrt()).into_iter().fold(0.0, f64::max);
            if 2.0 * area < MIN_SEP * longest {
                bad.push(format!("triangle {ti} {t:?} height {:e} over its longest side {longest}", 2.0 * area / longest));
            }
        }
        for i in 0..m.verts.len() {
            for j in i + 1..m.verts.len() {
                if (0..3).all(|k| (m.verts[i][k] - m.verts[j][k]).abs() < MIN_SEP) {
                    bad.push(format!("vertices {i} {:?} and {j} {:?} coincide", m.verts[i], m.verts[j]));
                }
            }
        }
        bad
    }

    fn assert_clean(m: &LabeledMesh, n: usize) {
        assert_eq!(n, m.tris.len());
        assert_eq!(m.label.len(), m.tris.len());
        let r = check(m);
        assert_eq!((r.open_edges, r.nonmanifold_edges), (0, 0), "{r:?}");
        let bad = degenerate(m);
        assert!(bad.is_empty(), "{} problems, first {}", bad.len(), bad[0]);
        // every vertex is used
        let mut used = vec![false; m.verts.len()];
        for t in &m.tris {
            for &v in t {
                used[v as usize] = true;
            }
        }
        assert!(used.iter().all(|&u| u), "unused vertex left");
    }

    #[test]
    fn box_to_12() {
        let o = box10();
        for budget in [122, 1000] {
            let (m, n) = run(&o, budget);
            assert_eq!(n, 12, "budget {budget}");
            assert_clean(&m, n);
            assert_eq!(check(&m).pieces, 1);
            assert_eq!(m.verts.len(), 8);
            for corner in 0..8 {
                let want = [
                    1.0 + 10.0 * (corner & 1) as f64,
                    1.0 + 10.0 * ((corner >> 1) & 1) as f64,
                    1.0 + 10.0 * ((corner >> 2) & 1) as f64,
                ];
                assert!(
                    m.verts.iter().any(|v| (0..3).all(|k| (v[k] - want[k]).abs() <= 1e-9)),
                    "budget {budget}: corner {want:?} missing in {:?}",
                    m.verts
                );
            }
        }
    }

    #[test]
    fn sphere_to_budget() {
        let o = sphere();
        let (m, n) = run(&o, 200);
        assert!(n <= 200, "{n} triangles");
        assert_clean(&m, n);
        for v in &m.verts {
            assert!(in_band(&o, *v, 0.5), "{v:?} out of band");
        }
        for t in &m.tris {
            let p = |k: usize| m.verts[t[k] as usize];
            let avg = |q: &[[f64; 3]]| {
                let mut c = [0.0; 3];
                for x in q {
                    for k in 0..3 {
                        c[k] += x[k] / q.len() as f64;
                    }
                }
                c
            };
            for q in [avg(&[p(0), p(1), p(2)]), avg(&[p(0), p(1)]), avg(&[p(1), p(2)]), avg(&[p(2), p(0)])] {
                assert!(in_band(&o, q, 0.5), "triangle {t:?} point {q:?} out of band");
            }
        }
        println!("SPHERE-200 {n} triangles");
    }

    #[test]
    fn labels_survive() {
        let o = two_label();
        let (m, n) = run(&o, 1000);
        assert_clean(&m, n);
        assert!(m.label.contains(&1) && m.label.contains(&2), "{:?}", m.label);
        for v in &m.verts {
            assert!(v.iter().all(|&c| c >= -1e-9), "{v:?} outside");
            assert!(v[0] <= 4.0 + 1e-9 && v[1] <= 2.0 + 1e-9 && v[2] <= 2.0 + 1e-9, "{v:?} outside");
            let on = v[0].abs() <= 1e-9
                || (v[0] - 4.0).abs() <= 1e-9
                || v[1].abs() <= 1e-9
                || (v[1] - 2.0).abs() <= 1e-9
                || v[2].abs() <= 1e-9
                || (v[2] - 2.0).abs() <= 1e-9;
            assert!(on, "{v:?} off the surface");
        }
    }

    #[test]
    fn unreachable_budget() {
        let o = sphere();
        let (m, n) = run(&o, 4);
        assert!(n > 4, "{n} triangles");
        assert_clean(&m, n);
        println!("SPHERE-4 {n} triangles");
    }

    /// The scale-4 sphere (r = 24, centre 26) and stair of dc's scaled cases.
    fn scale4_cases() -> Vec<(&'static str, Occ, Option<f64>)> {
        let sphere = occ(52, 52, 52, |x, y, z| {
            let c = |v: i32| v as f64 + 0.5 - 26.0;
            (c(x) * c(x) + c(y) * c(y) + c(z) * c(z) <= 576.0) as u16
        });
        let stair = occ(32, 32, 32, |x, _, z| (z / 4 <= x / 4) as u16);
        vec![("sphere x4", sphere, Some(26.0)), ("stair x4", stair, None)]
    }

    /// Edges whose two triangles' unit normals have a dot product < -0.5.
    fn folded_edges(m: &LabeledMesh) -> usize {
        let n = |t: [u32; 3]| {
            let p = |i: u32| m.verts[i as usize];
            unit(cross(sub(p(t[1]), p(t[0])), sub(p(t[2]), p(t[0])))).unwrap_or([0.0; 3])
        };
        let mut e: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
        for (ti, t) in m.tris.iter().enumerate() {
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                e.entry((a.min(b), a.max(b))).or_default().push(ti);
            }
        }
        e.values().filter(|l| l.len() == 2 && dot(n(m.tris[l[0]]), n(m.tris[l[1]])) < -0.5).count()
    }

    /// Triangles whose normal . outward(centroid) <= 0 (outward from the voxels).
    fn against_voxels(f: &OutwardField, m: &LabeledMesh) -> usize {
        m.tris
            .iter()
            .filter(|t| {
                let q = |i: u32| m.verts[i as usize];
                let nn = cross(sub(q(t[1]), q(t[0])), sub(q(t[2]), q(t[0])));
                let c = [0, 1, 2].map(|k| (q(t[0])[k] + q(t[1])[k] + q(t[2])[k]) / 3.0);
                f.get(c).is_some_and(|d| dot(nn, d) <= 0.0)
            })
            .count()
    }

    #[test]
    fn no_new_folds() {
        let p = SmoothParams::for_scale(4, 0.5);
        let mut cases: Vec<(&str, Occ, Option<f64>, Vec<usize>)> =
            scale4_cases().into_iter().map(|(w, o, c)| (w, o, c, vec![4096, 2000, 200])).collect();
        cases.push(("noisy slab", noisy_slab(), None, vec![4096]));
        for (what, o, centre, budgets) in cases {
            let dc = dual_contour(&o, &p);
            let f = OutwardField::new(&o, 4);
            let band = BandField::new(&o, p.band);
            let dc_against = against_voxels(&f, &dc);
            println!("NO-NEW-FOLDS {what} DC: {} triangles, {} folded edges, {dc_against} against the voxels", dc.tris.len(), folded_edges(&dc));
            for budget in budgets {
                let mut m = dc.clone();
                let n = decimate(&mut m, budget, &|v| band.get(v), &|v| f.get(v));
                assert_clean(&m, n);
                let against = against_voxels(&f, &m);
                let mut line = format!("budget {budget} -> {n}: {} folded edges, {against} against the voxels", folded_edges(&m));
                if let Some(c0) = centre {
                    let inward = m
                        .tris
                        .iter()
                        .filter(|t| {
                            let q = |i: u32| m.verts[i as usize];
                            let nn = cross(sub(q(t[1]), q(t[0])), sub(q(t[2]), q(t[0])));
                            let c = [0, 1, 2].map(|k| (q(t[0])[k] + q(t[1])[k] + q(t[2])[k]) / 3.0 - c0);
                            dot(nn, c) <= 0.0
                        })
                        .count();
                    line += &format!(", {inward} facing the centre");
                    assert_eq!(folded_edges(&m), 0, "{what} {line}");
                    // Known limit (controller ruling, recorded in the ledger): the "no worse than
                    // the replaced triangles" branch of the orientation guard leaves up to 24
                    // crinkled triangles facing the centre at 4096; reaching the uwr gate on blocky
                    // items wins over perfect orientation.
                    let limit = if budget == 4096 { 24 } else { 0 };
                    assert!(inward <= limit, "{what} {line}");
                }
                println!("NO-NEW-FOLDS {what} {line}");
                assert!(against <= dc_against, "{what} {line} (DC {dc_against})");
            }
        }
    }

    /// Seeded 7^3 noise grids upscaled x4 (dc's scaled-case generator, the review's "randup").
    fn noise_x4(seeds: u64) -> Vec<(String, Occ)> {
        let mut s: u64 = 0x1234_5678_9abc_def1;
        let mut out = Vec::new();
        for seed in 0..seeds {
            let mut label = vec![0u16; 7 * 7 * 7];
            for l in label.iter_mut() {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                *l = ((s >> 33) % 100 < 30 + (seed % 5) * 10) as u16;
            }
            let small = Occ { w: 7, d: 7, h: 7, label };
            out.push((format!("noise {seed} x4"), occ(28, 28, 28, |x, y, z| small.get(x / 4, y / 4, z / 4))));
        }
        out
    }

    /// The review's sprite-like noisy slab: a 32x6x32 px noisy diamond, 4 labels, upscaled x4.
    fn noisy_slab() -> Occ {
        let mut s: u64 = 7;
        let mut small = vec![0u16; 32 * 6 * 32];
        for (i, l) in small.iter_mut().enumerate() {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let (x, y, z) = (i % 32, (i / 32) % 6, i / (32 * 6));
            let inside = (x as i32 - 16).abs() + (z as i32 - 16).abs() < 14 && (1..5).contains(&y);
            *l = (inside && (s >> 33) % 100 < 85) as u16 * (1 + (x / 8) as u16);
        }
        let so = Occ { w: 32, d: 6, h: 32, label: small };
        occ(128, 24, 128, |x, y, z| so.get(x / 4, y / 4, z / 4))
    }

    /// The review's 32 px round shield, 2 px thick, upscaled x4.
    fn round_shield() -> Occ {
        occ(144, 16, 144, |x, y, z| {
            let (x, y, z) = (x / 4, y / 4, z / 4);
            let c = |v: i32| v as f64 + 0.5 - 18.0;
            ((1..3).contains(&y) && c(x) * c(x) + c(z) * c(z) <= 196.0) as u16
        })
    }

    /// Decimates at scale 4 (band 2, outward radius 4); returns the mesh, count and seconds.
    fn run4(o: &Occ, budget: usize) -> (LabeledMesh, usize, f64) {
        let p = SmoothParams::for_scale(4, 0.5);
        let mut m = dual_contour(o, &p);
        let t0 = std::time::Instant::now();
        let f = OutwardField::new(o, 4);
        let band = BandField::new(o, p.band);
        let n = decimate(&mut m, budget, &|v| band.get(v), &|v| f.get(v));
        (m, n, t0.elapsed().as_secs_f64())
    }

    #[test]
    fn blocky_reaches_budget() {
        let mut cases = noise_x4(20);
        cases.push(("noisy slab".into(), noisy_slab()));
        for (what, o) in cases {
            let (m, n, _) = run4(&o, 4096);
            assert!(n <= 4096, "{what}: {n} triangles");
            assert_clean(&m, n);
        }
    }

    #[test]
    fn outward_field_matches_scan() {
        let mut cases = noise_x4(2);
        cases.push(("sphere".into(), sphere()));
        let mut s: u64 = 99;
        for (what, o) in &cases {
            for radius in [1, 4] {
                let f = OutwardField::new(o, radius);
                for _ in 0..400 {
                    let mut q = [0.0; 3];
                    for (k, dim) in [o.w, o.d, o.h].into_iter().enumerate() {
                        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                        // points inside and a little outside the grid, some on voxel corners
                        let r = (s >> 33) % 1000;
                        q[k] = if r < 200 { (r % (dim as u64 + 3)) as f64 - 1.0 } else { (r as f64 / 1000.0) * (dim as f64 + 4.0) - 2.0 };
                    }
                    assert_eq!(f.get(q), outward(o, q, radius), "{what} r {radius} at {q:?}");
                }
            }
        }
    }

    #[test]
    fn band_field_matches_scan() {
        let mut cases = noise_x4(2);
        cases.push(("sphere".into(), sphere()));
        cases.push(("box".into(), box10()));
        let mut s: u64 = 7;
        for (what, o) in &cases {
            for band in [0.5, 2.0, 1.0 / 3.0] {
                let f = BandField::new(o, band);
                for i in 0..600 {
                    let mut q = [0.0; 3];
                    for (k, dim) in [o.w, o.d, o.h].into_iter().enumerate() {
                        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                        // points inside and a little outside the grid; every third on the
                        // half-voxel lattice, where the window edges fall on voxel borders
                        let r = (s >> 33) % 1000;
                        let x = (r as f64 / 1000.0) * (dim as f64 + 4.0) - 2.0;
                        q[k] = if i % 3 == 0 { (x * 2.0).round() / 2.0 } else { x };
                    }
                    assert_eq!(f.get(q), in_band(o, q, band), "{what} band {band} at {q:?}");
                }
            }
        }
    }

    /// Timing probe (fix rounds 1-2): the review's noisy slab, round shield and a 120x16x120
    /// solid slab at scale 4, budget 4096. Run with --ignored.
    #[test]
    #[ignore]
    fn slab_timing() {
        let solid = occ(128, 24, 128, |x, y, z| ((4..124).contains(&x) && (4..20).contains(&y) && (4..124).contains(&z)) as u16);
        for (what, o) in [("solid slab", solid), ("noisy slab", noisy_slab()), ("round shield", round_shield())] {
            let (m, n, dt) = run4(&o, 4096);
            println!("TIMING {what}: decimate -> {n} in {dt:.2}s");
            assert_clean(&m, n);
        }
    }

    /// A drawn box as a 128 px sprite gives it (scale 1): a 2:1 pixel-stair hexagon, extruded.
    fn stair_prism() -> Occ {
        occ(68, 30, 68, |x, y, z| {
            let (u, v) = ((x - 34).abs(), (z - 34).abs());
            ((2..28).contains(&y) && u <= 30 && v <= 30 && u + 2 * v <= 76) as u16
        })
    }

    #[test]
    fn sliver_is_flipped() {
        // c sits 1e-4 above the side u-w of the triangle (w, u, d) below it
        let (c, u, w, d) = (0u32, 1u32, 2u32, 3u32);
        let verts = vec![[1.0, 1e-4, 0.0], [0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [1.0, -1.0, 0.0]];
        let mut m = LabeledMesh { verts: verts.clone(), tris: vec![[u, w, c], [w, u, d]], label: vec![7, 3] };
        flip_slivers(&mut m);
        assert_eq!(m.tris, vec![[c, u, d], [c, d, w]]);
        assert_eq!(m.label, vec![3, 3]);
        // a mesh without slivers is left alone
        let mut m = LabeledMesh { verts, tris: vec![[u, w, d]], label: vec![1] };
        m.verts[0][1] = 0.5;
        let before = m.clone();
        flip_slivers(&mut m);
        assert_eq!((m.tris, m.label), (before.tris, before.label));
    }

    #[test]
    fn no_slivers_on_flat_faces() {
        let o = stair_prism();
        for budget in [4096, 2000, 1000, 500, 200] {
            let (m, n) = run(&o, budget);
            println!("STAIR-PRISM budget {budget} -> {n}");
            assert_clean(&m, n);
        }
    }

    #[test]
    fn decimate_deterministic() {
        let o = sphere();
        let (a, na) = run(&o, 200);
        let (b, nb) = run(&o, 200);
        assert_eq!(na, nb);
        assert_eq!(a.verts, b.verts);
        assert_eq!(a.tris, b.tris);
        assert_eq!(a.label, b.label);
    }
}
