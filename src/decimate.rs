//! QEM edge-collapse decimation down to a triangle budget. Label borders are held by extra
//! plane quadrics, every vertex stays where `in_band` allows, and every collapse keeps the mesh
//! closed, edge-manifold and unfolded.

use crate::mesh::LabeledMesh;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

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

struct State<'a> {
    verts: Vec<[f64; 3]>,
    alive_v: Vec<bool>,
    version: Vec<u32>,
    quad: Vec<Quadric>,
    tris: Vec<[u32; 3]>,
    alive_t: Vec<bool>,
    /// Alive triangles around each vertex.
    vtris: Vec<Vec<u32>>,
    tri_piece: Vec<usize>,
    piece_tris: Vec<usize>,
    /// Vertices by cell of size MIN_SEP (coincidence lookups only).
    cells: BTreeMap<[i64; 3], Vec<u32>>,
    in_band: &'a dyn Fn([f64; 3]) -> bool,
    outward: &'a dyn Fn([f64; 3]) -> Option<[f64; 3]>,
    /// Per vertex: the other ends of its edges whose last pop found the cheapest target invalid
    /// (dropped or queued at a higher cost); they are queued again at their plain cost when the
    /// vertex's surroundings change.
    demoted: Vec<Vec<u32>>,
}

fn cell_of(p: [f64; 3]) -> [i64; 3] {
    [(p[0] / MIN_SEP).floor() as i64, (p[1] / MIN_SEP).floor() as i64, (p[2] / MIN_SEP).floor() as i64]
}

impl State<'_> {
    fn tri_cross(&self, t: [u32; 3], moved: u32, to: [f64; 3]) -> [f64; 3] {
        let p = |i: u32| if i == moved { to } else { self.verts[i as usize] };
        cross(sub(p(t[1]), p(t[0])), sub(p(t[2]), p(t[0])))
    }

    /// Sorted neighbours of v.
    fn neighbours(&self, v: u32) -> Vec<u32> {
        let mut n: Vec<u32> = Vec::new();
        for &t in &self.vtris[v as usize] {
            for &u in &self.tris[t as usize] {
                if u != v {
                    n.push(u);
                }
            }
        }
        n.sort_unstable();
        n.dedup();
        n
    }

    /// Candidate targets of edge (a, b) in the brief's order, those in band, with their costs.
    fn targets(&self, a: u32, b: u32) -> Vec<([f64; 3], f64)> {
        let q = self.quad[a as usize].add(&self.quad[b as usize]);
        let (pa, pb) = (self.verts[a as usize], self.verts[b as usize]);
        let mid = [(pa[0] + pb[0]) * 0.5, (pa[1] + pb[1]) * 0.5, (pa[2] + pb[2]) * 0.5];
        let mut list: Vec<[f64; 3]> = Vec::with_capacity(4);
        if let Some(x) = q.argmin() {
            list.push(x);
        }
        list.extend([mid, pa, pb]);
        list.into_iter().filter(|&x| (self.in_band)(x)).map(|x| (x, clamp_cost(q.eval(x)))).collect()
    }

    /// Cheapest in-band cost, ignoring validity (the queue key). Same value as the minimum over
    /// `targets`, but `in_band` is only asked for targets in cost order until one is in band.
    fn cost(&self, a: u32, b: u32) -> Option<f64> {
        let q = self.quad[a as usize].add(&self.quad[b as usize]);
        let (pa, pb) = (self.verts[a as usize], self.verts[b as usize]);
        let mid = [(pa[0] + pb[0]) * 0.5, (pa[1] + pb[1]) * 0.5, (pa[2] + pb[2]) * 0.5];
        let mut list: Vec<([f64; 3], f64)> = Vec::with_capacity(4);
        if let Some(x) = q.argmin() {
            list.push((x, clamp_cost(q.eval(x))));
        }
        for x in [mid, pa, pb] {
            list.push((x, clamp_cost(q.eval(x))));
        }
        list.sort_by(|x, y| x.1.total_cmp(&y.1));
        list.into_iter().find(|&(x, _)| (self.in_band)(x)).map(|t| t.1)
    }

    fn valid(&self, a: u32, b: u32, to: [f64; 3]) -> bool {
        // link condition: exactly two triangles on the edge and their two opposite vertices are
        // the only common neighbours
        let edge_tris: Vec<u32> =
            self.vtris[a as usize].iter().copied().filter(|&t| self.tris[t as usize].contains(&b)).collect();
        if edge_tris.len() != 2 {
            return false;
        }
        let (na, nb) = (self.neighbours(a), self.neighbours(b));
        let common: Vec<u32> = na.iter().copied().filter(|u| nb.binary_search(u).is_ok()).collect();
        if common.len() != 2 {
            return false;
        }
        for &t in &edge_tris {
            if !self.tris[t as usize].iter().any(|u| common.contains(u)) {
                return false;
            }
        }
        // each piece keeps at least MIN_PIECE triangles
        if self.piece_tris[self.tri_piece[edge_tris[0] as usize]] < MIN_PIECE + 2 {
            return false;
        }
        // surviving triangles keep area and orientation
        for (v, other) in [(a, b), (b, a)] {
            for &t in &self.vtris[v as usize] {
                let tri = self.tris[t as usize];
                if tri.contains(&other) {
                    continue;
                }
                let old = self.tri_cross(tri, v, self.verts[v as usize]);
                let new = self.tri_cross(tri, v, to);
                if 0.5 * dot(new, new).sqrt() < MIN_AREA {
                    return false;
                }
                match (unit(old), unit(new)) {
                    (Some(o), Some(n)) if dot(o, n) >= MIN_COS => {}
                    _ => return false,
                }
                // Deliberate addition to the brief (controller ruling 2026-12-12): the band holds
                // on the faces too, not just the vertices: the new triangle's centroid and its 3
                // edge midpoints must be in band. Without it a sphere collapses to a tetrahedron
                // whose vertices are all in band.
                let p = |i: u32| if i == v { to } else { self.verts[i as usize] };
                let (p0, p1, p2) = (p(tri[0]), p(tri[1]), p(tri[2]));
                let centroid = [(p0[0] + p1[0] + p2[0]) / 3.0, (p0[1] + p1[1] + p2[1]) / 3.0, (p0[2] + p1[2] + p2[2]) / 3.0];
                let mid = |a: [f64; 3], b: [f64; 3]| [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5, (a[2] + b[2]) * 0.5];
                if ![centroid, mid(p0, p1), mid(p1, p2), mid(p2, p0)].iter().all(|&q| (self.in_band)(q)) {
                    return false;
                }
            }
        }
        if !self.no_new_folds(a, b, to) || !self.keeps_outward(a, b, to) {
            return false;
        }
        // beyond the brief: no other vertex within MIN_SEP on every axis
        let c = cell_of(to);
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    if let Some(list) = self.cells.get(&[c[0] + dx, c[1] + dy, c[2] + dz]) {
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
        }
        true
    }

    /// Smallest dot of the unit normals of `others[own]` and the other triangle on each of its
    /// edges. That triangle is looked up in `others` first (`edges`: sorted (edge, index) of
    /// `others`), then among the live triangles around the edge's ends that are not in `skip`
    /// (sorted); `pos` gives the vertex positions.
    fn min_edge_dot(
        &self,
        own: usize,
        others: &[[u32; 3]],
        edges: &[((u32, u32), usize)],
        skip: &[u32],
        pos: &dyn Fn(u32) -> [f64; 3],
    ) -> f64 {
        let t = others[own];
        let n_of = |t: [u32; 3]| unit(cross(sub(pos(t[1]), pos(t[0])), sub(pos(t[2]), pos(t[0]))));
        let Some(n) = n_of(t) else { return -1.0 };
        let mut worst = f64::INFINITY;
        for k in 0..3 {
            let (u, w) = (t[k], t[(k + 1) % 3]);
            let key = (u.min(w), u.max(w));
            let from = edges.partition_point(|e| e.0 < key);
            let mut other = edges[from..].iter().take_while(|e| e.0 == key).find(|e| e.1 != own).map(|e| others[e.1]);
            if other.is_none() {
                let (x, y) = if self.vtris[u as usize].len() <= self.vtris[w as usize].len() { (u, w) } else { (w, u) };
                other = self.vtris[x as usize]
                    .iter()
                    .filter(|t| skip.binary_search(t).is_err())
                    .map(|&t| self.tris[t as usize])
                    .find(|o| o.contains(&y));
            }
            if let Some(o) = other {
                worst = worst.min(n_of(o).map_or(-1.0, |m| dot(n, m)));
            }
        }
        worst
    }

    /// Beyond the brief (controller ruling 2026-12-12, fix round 1): a collapse may not leave an
    /// edge of the triangles around the new vertex folded (normals' dot < FOLD_DOT), unless one
    /// of the edges it replaces was already folded (thin DC blades keep their sharp edges).
    fn no_new_folds(&self, a: u32, b: u32, to: [f64; 3]) -> bool {
        let mut fan: Vec<u32> = self.vtris[a as usize].iter().chain(&self.vtris[b as usize]).copied().collect();
        fan.sort_unstable();
        fan.dedup();
        let edges_of = |list: &[[u32; 3]]| {
            let mut e: Vec<((u32, u32), usize)> = Vec::with_capacity(3 * list.len());
            for (i, t) in list.iter().enumerate() {
                for k in 0..3 {
                    let (u, w) = (t[k], t[(k + 1) % 3]);
                    e.push(((u.min(w), u.max(w)), i));
                }
            }
            e.sort_unstable();
            e
        };
        let old: Vec<[u32; 3]> = fan.iter().map(|&t| self.tris[t as usize]).collect();
        let old_edges = edges_of(&old);
        let cur = |i: u32| self.verts[i as usize];
        if (0..old.len()).any(|i| self.min_edge_dot(i, &old, &old_edges, &fan, &cur) < FOLD_DOT) {
            return true;
        }
        let new: Vec<[u32; 3]> = old
            .iter()
            .filter(|t| !(t.contains(&a) && t.contains(&b)))
            .map(|t| t.map(|v| if v == b { a } else { v }))
            .collect();
        let moved = |i: u32| if i == a { to } else { self.verts[i as usize] };
        let new_edges = edges_of(&new);
        (0..new.len()).all(|i| self.min_edge_dot(i, &new, &new_edges, &fan, &moved) >= FOLD_DOT)
    }

    /// Unit normal of `t` . the voxels' outward direction at its centroid; None where that
    /// direction is undefined, -1 for a triangle without a normal.
    fn out_dot(&self, t: [u32; 3], pos: &dyn Fn(u32) -> [f64; 3]) -> Option<f64> {
        let (p0, p1, p2) = (pos(t[0]), pos(t[1]), pos(t[2]));
        let c = [0, 1, 2].map(|k| (p0[k] + p1[k] + p2[k]) / 3.0);
        let o = (self.outward)(c)?;
        Some(unit(cross(sub(p1, p0), sub(p2, p0))).map_or(-1.0, |n| dot(n, o)))
    }

    /// Beyond the brief (controller rulings 2026-12-12, fix rounds 1-2, "loose"): orientation
    /// comes from the voxels, not the mesh history. A triangle around the new vertex passes when
    /// d = normal . outward(centroid) >= MIN_OUTWARD, or when d is no lower than the lowest d
    /// among the triangles the collapse replaces (all triangles around a and b before): an area
    /// never gets worse than it was, but DC's steep risers and thin noisy parts (where the
    /// outward field disagrees with DC itself) can still simplify, so blocky items reach the
    /// uwr 4096 gate. Undefined outward passes.
    fn keeps_outward(&self, a: u32, b: u32, to: [f64; 3]) -> bool {
        let fan = || self.vtris[a as usize].iter().chain(&self.vtris[b as usize]).map(|&t| self.tris[t as usize]);
        let cur = |i: u32| self.verts[i as usize];
        let lowest = fan().filter_map(|t| self.out_dot(t, &cur)).fold(f64::INFINITY, f64::min);
        let moved = |i: u32| if i == a || i == b { to } else { self.verts[i as usize] };
        fan()
            .filter(|t| !(t.contains(&a) && t.contains(&b)))
            .all(|t| self.out_dot(t, &moved).map_or(true, |d| d >= MIN_OUTWARD || d >= lowest))
    }

    /// Cheapest valid target (ties: the brief's order) and its cost.
    fn best_valid(&self, a: u32, b: u32) -> Option<([f64; 3], f64)> {
        let mut best: Option<([f64; 3], f64)> = None;
        for (x, c) in self.targets(a, b) {
            if best.map_or(true, |(_, bc)| c < bc) && self.valid(a, b, x) {
                best = Some((x, c));
            }
        }
        best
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

fn entry(s: &State, cost: f64, a: u32, b: u32) -> Entry {
    let d = sub(s.verts[a as usize], s.verts[b as usize]);
    Reverse((cost.to_bits(), dot(d, d).to_bits(), a, b, s.version[a as usize], s.version[b as usize]))
}

fn push_edges(s: &State, heap: &mut BinaryHeap<Entry>, v: u32) {
    for u in s.neighbours(v) {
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
pub fn decimate(
    m: &mut LabeledMesh,
    budget: usize,
    in_band: &dyn Fn([f64; 3]) -> bool,
    outward: &dyn Fn([f64; 3]) -> Option<[f64; 3]>,
) -> usize {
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

    let mut cells: BTreeMap<[i64; 3], Vec<u32>> = BTreeMap::new();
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
    };

    let mut heap: BinaryHeap<Entry> = BinaryHeap::new();
    for &(a, b) in edge_tris.keys() {
        if let Some(c) = s.cost(a, b) {
            heap.push(entry(&s, c, a, b));
        }
    }

    let mut tris = nt;
    while let Some(Reverse((bits, len_bits, a, b, va, vb))) = heap.pop() {
        if !s.alive_v[a as usize] || !s.alive_v[b as usize] || s.version[a as usize] != va || s.version[b as usize] != vb {
            continue;
        }
        let Some((to, cost)) = s.best_valid(a, b) else {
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
        if cost > FREE_COST && tris <= budget {
            break;
        }
        tris -= s.collapse(a, b, to);
        // Only a moved and only a's quadric changed, so only a's edges get new costs. The ring
        // vertices' triangles changed too, which only matters for validity (checked on pop):
        // their edges that were found invalid are queued again at their plain cost.
        s.version[a as usize] += 1;
        s.demoted[a as usize].clear();
        s.demoted[b as usize].clear();
        push_edges(&s, &mut heap, a);
        for u in s.neighbours(a) {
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
        }
    }

    // compact: surviving triangles in order, used vertices in ascending old order
    let mut remap = vec![u32::MAX; nv];
    let mut verts = Vec::new();
    let mut out_tris = Vec::new();
    let mut label = Vec::new();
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
            label.push(m.label[t]);
        }
    }
    *m = LabeledMesh { verts, tris: out_tris, label };
    debug_assert_eq!(m.tris.len(), tris);
    m.tris.len()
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

    /// Triangles with area < 1e-9, and distinct vertices within 1/512 on every axis.
    fn degenerate(m: &LabeledMesh) -> Vec<String> {
        let mut bad = Vec::new();
        for (ti, t) in m.tris.iter().enumerate() {
            let p = |i: u32| m.verts[i as usize];
            let n = cross(sub(p(t[1]), p(t[0])), sub(p(t[2]), p(t[0])));
            let area = 0.5 * dot(n, n).sqrt();
            if area < 1e-9 {
                bad.push(format!("triangle {ti} {t:?} area {area:e}"));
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
