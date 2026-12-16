//! Dual contouring of a labelled voxel grid with crease-aware normals: flat runs stay sharp,
//! one-voxel stairs become smooth slopes. Voxel v spans [v, v+1] on each axis.

use crate::mesh::LabeledMesh;

/// Labelled occupancy, index `x + w*(y + d*z)`; label 0 = empty.
pub struct Occ {
    pub w: usize,
    pub d: usize,
    pub h: usize,
    pub label: Vec<u16>,
}

impl Occ {
    /// Label at (x, y, z); out of range = 0.
    pub fn get(&self, x: i32, y: i32, z: i32) -> u16 {
        if x < 0 || y < 0 || z < 0 || x >= self.w as i32 || y >= self.d as i32 || z >= self.h as i32 {
            return 0;
        }
        self.label[x as usize + self.w * (y as usize + self.d * z as usize)]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SmoothParams {
    pub crease_run: usize,
    pub normal_radius: usize,
    pub band: f64,
}

impl SmoothParams {
    pub fn for_scale(scale: usize, band_px: f64) -> SmoothParams {
        SmoothParams { crease_run: 2 * scale, normal_radius: 2 * scale, band: band_px * scale as f64 }
    }
}

/// Inclusive range of the voxels the open cube (q - band, q + band) overlaps with positive volume.
fn band_window(q: [f64; 3], band: f64) -> ([i32; 3], [i32; 3]) {
    let mut lo = [0i32; 3];
    let mut hi = [0i32; 3];
    for k in 0..3 {
        // voxel v overlaps (q-band, q+band) strictly when v < q+band and v+1 > q-band
        lo[k] = (q[k] - band).floor() as i32;
        if (lo[k] + 1) as f64 <= q[k] - band {
            lo[k] += 1;
        }
        hi[k] = (q[k] + band).ceil() as i32 - 1;
        if (hi[k] as f64) >= q[k] + band {
            hi[k] -= 1;
        }
    }
    (lo, hi)
}

/// True when the cube `[q - band, q + band]` overlaps (with positive volume) at least one filled
/// and one empty voxel; outside the grid counts as empty. Reference scan; `BandField` gives the
/// same answers in O(1) per call.
#[cfg(test)]
pub fn in_band(o: &Occ, q: [f64; 3], band: f64) -> bool {
    let (lo, hi) = band_window(q, band);
    let (mut filled, mut empty) = (false, false);
    for z in lo[2]..=hi[2] {
        for y in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                if o.get(x, y, z) != 0 {
                    filled = true;
                } else {
                    empty = true;
                }
                if filled && empty {
                    return true;
                }
            }
        }
    }
    false
}

/// A summed-volume table entry. `u32` adds and subtracts modulo 2^32: inclusion-exclusion then
/// still gives every window sum exactly as long as the true (non-negative) window sum is below
/// 2^32, at half the memory of `i64`.
trait Cell: Copy + Default {
    fn add(self, o: Self) -> Self;
    fn sub(self, o: Self) -> Self;
    fn from_i64(v: i64) -> Self;
    fn to_i64(self) -> i64;
}

impl Cell for u32 {
    fn add(self, o: Self) -> Self {
        self.wrapping_add(o)
    }
    fn sub(self, o: Self) -> Self {
        self.wrapping_sub(o)
    }
    fn from_i64(v: i64) -> Self {
        v as u32
    }
    fn to_i64(self) -> i64 {
        self as i64
    }
}

impl Cell for i64 {
    fn add(self, o: Self) -> Self {
        self + o
    }
    fn sub(self, o: Self) -> Self {
        self - o
    }
    fn from_i64(v: i64) -> Self {
        v
    }
    fn to_i64(self) -> i64 {
        self
    }
}

/// 3D prefix sums over a grid: per corner (x, y, z) the sums of `f` over voxels below it.
struct SummedVolume<const N: usize, T: Cell> {
    dims: [usize; 3],
    table: Vec<[T; N]>,
}

impl<const N: usize, T: Cell> SummedVolume<N, T> {
    fn new(o: &Occ, f: impl Fn(usize, usize, usize, u16) -> [i64; N]) -> Self {
        let (w, d, h) = (o.w, o.d, o.h);
        let at = |x: usize, y: usize, z: usize| x + (w + 1) * (y + (d + 1) * z);
        let mut table = vec![[T::default(); N]; (w + 1) * (d + 1) * (h + 1)];
        for z in 1..=h {
            for y in 1..=d {
                for x in 1..=w {
                    let own = f(x - 1, y - 1, z - 1, o.label[(x - 1) + w * ((y - 1) + d * (z - 1))]);
                    let mut v = [T::default(); N];
                    for k in 0..N {
                        v[k] = T::from_i64(own[k])
                            .add(table[at(x - 1, y, z)][k])
                            .add(table[at(x, y - 1, z)][k])
                            .add(table[at(x, y, z - 1)][k])
                            .sub(table[at(x - 1, y - 1, z)][k])
                            .sub(table[at(x - 1, y, z - 1)][k])
                            .sub(table[at(x, y - 1, z - 1)][k])
                            .add(table[at(x - 1, y - 1, z - 1)][k]);
                    }
                    table[at(x, y, z)] = v;
                }
            }
        }
        SummedVolume { dims: [w, d, h], table }
    }

    /// Sums over the inclusive voxel range lo..=hi clipped to the grid (outside adds nothing).
    fn sum(&self, lo: [i32; 3], hi: [i32; 3]) -> [i64; N] {
        let mut a = [0usize; 3];
        let mut b = [0usize; 3];
        for k in 0..3 {
            let dim = self.dims[k] as i64;
            a[k] = (lo[k] as i64).clamp(0, dim) as usize;
            b[k] = (hi[k] as i64 + 1).clamp(0, dim) as usize;
            if a[k] >= b[k] {
                return [0; N];
            }
        }
        let (w, d) = (self.dims[0], self.dims[1]);
        let t = |x: usize, y: usize, z: usize| self.table[x + (w + 1) * (y + (d + 1) * z)];
        let mut v = [T::default(); N];
        for (corner, plus) in [
            ([b[0], b[1], b[2]], true),
            ([a[0], b[1], b[2]], false),
            ([b[0], a[1], b[2]], false),
            ([b[0], b[1], a[2]], false),
            ([a[0], a[1], b[2]], true),
            ([a[0], b[1], a[2]], true),
            ([b[0], a[1], a[2]], true),
            ([a[0], a[1], a[2]], false),
        ] {
            let c = t(corner[0], corner[1], corner[2]);
            for k in 0..N {
                v[k] = if plus { v[k].add(c[k]) } else { v[k].sub(c[k]) };
            }
        }
        v.map(T::to_i64)
    }
}

/// `in_band` for one grid and band from a summed-volume table: O(1) per call, identical
/// answers (in band = the window holds some filled voxels but is not all filled).
/// The table is `u32` (4 B per grid corner): a window never holds more voxels than the grid,
/// so its count stays below 2^32.
pub struct BandField {
    band: f64,
    sv: SummedVolume<1, u32>,
}

impl BandField {
    pub fn new(o: &Occ, band: f64) -> BandField {
        assert!(((o.w * o.d * o.h) as u64) < 1 << 32, "grid too large for the band table");
        BandField { band, sv: SummedVolume::new(o, |_, _, _, l| [(l != 0) as i64]) }
    }

    pub fn get(&self, q: [f64; 3]) -> bool {
        let (lo, hi) = band_window(q, self.band);
        if (0..3).any(|k| lo[k] > hi[k]) {
            return false;
        }
        let volume: i64 = (0..3).map(|k| (hi[k] - lo[k] + 1) as i64).product();
        let filled = self.sv.sum(lo, hi)[0];
        filled > 0 && filled < volume
    }
}

/// Inclusive voxel window of `outward`: voxels whose centres lie within radius + 0.5 of q on
/// every axis.
fn outward_window(q: [f64; 3], radius: usize) -> ([i32; 3], [i32; 3]) {
    let r = radius as f64 + 0.5;
    let mut lo = [0i32; 3];
    let mut hi = [0i32; 3];
    for k in 0..3 {
        // centre v + 0.5 within [q - r, q + r]
        lo[k] = (q[k] - r - 0.5).ceil() as i32;
        hi[k] = (q[k] + r - 0.5).floor() as i32;
    }
    (lo, hi)
}

/// Direction from the filled voxel count n and the sums s of their integer coordinates in the
/// window: minus the sum of (voxel centre - q), normalised; None when ~0.
fn outward_from_sums(n: i64, s: [i64; 3], q: [f64; 3]) -> Option<[f64; 3]> {
    let nf = n as f64;
    let g = [0, 1, 2].map(|k| s[k] as f64 + 0.5 * nf - q[k] * nf);
    let l = dot(g, g).sqrt();
    if l < 1e-6 { None } else { Some([-g[0] / l, -g[1] / l, -g[2] / l]) }
}

/// Outward direction of the solid near `q`: minus the sum of (voxel centre - q) over the filled
/// voxels whose centres lie within radius + 0.5 of q on every axis (a (2*radius+1)^3-ish window,
/// symmetric about q), normalised. None where that sum is ~0 (no direction). Reference scan;
/// `OutwardField` gives the same values in O(1) per call.
#[cfg(test)]
pub fn outward(o: &Occ, q: [f64; 3], radius: usize) -> Option<[f64; 3]> {
    let (lo, hi) = outward_window(q, radius);
    let (mut n, mut s) = (0i64, [0i64; 3]);
    for z in lo[2]..=hi[2] {
        for y in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                if o.get(x, y, z) != 0 {
                    n += 1;
                    s[0] += x as i64;
                    s[1] += y as i64;
                    s[2] += z as i64;
                }
            }
        }
    }
    outward_from_sums(n, s, q)
}

/// `outward` for one grid and radius from a summed-volume table (3D prefix sums of the filled
/// count and of x, y, z over filled voxels): O(1) per call, identical results (integer sums).
/// The table is `u32` (16 B per grid corner) when every window sum stays below 2^32, else `i64`.
pub struct OutwardField {
    radius: usize,
    sv: OutwardSums,
}

enum OutwardSums {
    Narrow(SummedVolume<4, u32>),
    Wide(SummedVolume<4, i64>),
}

fn outward_cell(x: usize, y: usize, z: usize, l: u16) -> [i64; 4] {
    let f = (l != 0) as i64;
    [f, f * x as i64, f * y as i64, f * z as i64]
}

impl OutwardField {
    pub fn new(o: &Occ, radius: usize) -> OutwardField {
        // a window holds at most min(grid, (2r+2)^3) voxels, each coordinate below the longest side
        let side = 2 * radius as u128 + 2;
        let count = (side * side * side).min((o.w * o.d * o.h) as u128);
        let narrow = count * (o.w.max(o.d).max(o.h) as u128 + 1) < 1 << 32;
        OutwardField::with_table(o, radius, narrow)
    }

    fn with_table(o: &Occ, radius: usize, narrow: bool) -> OutwardField {
        let sv = if narrow {
            OutwardSums::Narrow(SummedVolume::new(o, outward_cell))
        } else {
            OutwardSums::Wide(SummedVolume::new(o, outward_cell))
        };
        OutwardField { radius, sv }
    }

    pub fn get(&self, q: [f64; 3]) -> Option<[f64; 3]> {
        let (lo, hi) = outward_window(q, self.radius);
        let v = match &self.sv {
            OutwardSums::Narrow(sv) => sv.sum(lo, hi),
            OutwardSums::Wide(sv) => sv.sum(lo, hi),
        };
        outward_from_sums(v[0], [v[1], v[2], v[3]], q)
    }
}

/// The vertex clamp box is shrunk by this much (1/512) so neighbouring cells' boxes never touch.
const SEP_CLAMP: f64 = 1.0 / 512.0;
/// Vertices of a multi-vertex cell move this far (1/64) toward their own patch.
const SEP_PATCH: f64 = 1.0 / 64.0;

/// Direction d: axis d / 2, sign + for even d.
const DIRS: [[i32; 3]; 6] = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];

#[derive(Clone, Copy)]
struct Crossing {
    a: [i32; 3],
    dir: usize,
    label: u16,
}

impl Crossing {
    fn axis(&self) -> usize {
        self.dir / 2
    }
    fn n0(&self) -> [f64; 3] {
        let d = DIRS[self.dir];
        [d[0] as f64, d[1] as f64, d[2] as f64]
    }
    /// Face centre: midpoint of the centres of a and b.
    fn p(&self) -> [f64; 3] {
        let d = DIRS[self.dir];
        let mut p = [0.0; 3];
        for k in 0..3 {
            p[k] = self.a[k] as f64 + 0.5 + 0.5 * d[k] as f64;
        }
        p
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Component id (lowest corner index in it) of every filled corner of a cell, 6-connected
/// along the cube's edges; 255 for empty corners. Corner c = dx + 2*dy + 4*dz.
fn cell_components(filled: [bool; 8]) -> [u8; 8] {
    let mut comp = [255u8; 8];
    for c in 0..8 {
        if !filled[c] || comp[c] != 255 {
            continue;
        }
        comp[c] = c as u8;
        // every corner is pushed at most once
        let mut stack = [c; 8];
        let mut n = 1;
        while n > 0 {
            n -= 1;
            let x = stack[n];
            for bit in [1usize, 2, 4] {
                let y = x ^ bit;
                if filled[y] && comp[y] == 255 {
                    comp[y] = c as u8;
                    stack[n] = y;
                    n += 1;
                }
            }
        }
    }
    comp
}

/// Filled flags of the 8 corners (voxels) of cell `cell`; corner c = dx + 2*dy + 4*dz.
fn cell_filled(o: &Occ, cell: [i32; 3]) -> [bool; 8] {
    let mut filled = [false; 8];
    for (corner, f) in filled.iter_mut().enumerate() {
        let off = [(corner & 1) as i32, ((corner >> 1) & 1) as i32, ((corner >> 2) & 1) as i32];
        *f = o.get(cell[0] + off[0], cell[1] + off[1], cell[2] + off[2]) != 0;
    }
    filled
}

/// A used cell: its surface patches (`cell_patches`) and the vertex of each patch met so far.
struct CellVerts {
    patches: [u8; 64],
    count: usize,
    patch: [u8; 4],
    vert: [u32; 4],
}

fn uf_find(p: &mut [u8; 64], mut x: u8) -> u8 {
    while p[x as usize] != x {
        p[x as usize] = p[p[x as usize] as usize];
        x = p[x as usize];
    }
    x
}

/// Surface patches of a cell: for every cell edge (key min*8 + max of its corner indices) whose
/// corners differ, the id of the patch it belongs to; 255 for the other keys. Patches are the
/// crossings joined by the surface arcs on the cell's six faces (as in marching cubes). A face
/// with one or three filled corners, or two adjacent, has one arc. An ambiguous face (filled
/// corners diagonal) has two arcs: around its filled corners, except when BOTH cells sharing the
/// face connect that filled pair inside themselves (6-connected): then around its empty corners.
/// Both cells see the same face decision, so each arc maps to one mesh edge used by exactly two
/// quads. For faces without that double connection this equals the brief's "one vertex per
/// 6-connected component of the filled corners" whenever the filled corners of a component
/// bound one patch; it differs only where a filled pair is linked from both sides of a face
/// (the diagonal-layer case), which would otherwise give an edge shared by four quads.
fn cell_patches(o: &Occ, cell: [i32; 3]) -> [u8; 64] {
    let filled = cell_filled(o, cell);
    let comp = cell_components(filled);
    let mut parent = [0u8; 64];
    for (i, p) in parent.iter_mut().enumerate() {
        *p = i as u8;
    }
    let key = |a: usize, b: usize| (a.min(b) * 8 + a.max(b)) as u8;
    for k in 0..3 {
        let (u, v) = ((k + 1) % 3, (k + 2) % 3);
        for t in 0..2usize {
            let base = t << k;
            let cyc = [base, base | 1 << u, base | 1 << u | 1 << v, base | 1 << v];
            let edge = |i: usize| key(cyc[i % 4], cyc[(i + 1) % 4]);
            let mut cut = [0usize; 4];
            let mut cuts = 0;
            for i in 0..4 {
                if filled[cyc[i]] != filled[cyc[(i + 1) % 4]] {
                    cut[cuts] = i;
                    cuts += 1;
                }
            }
            match cuts {
                2 => {
                    let (a, b) = (uf_find(&mut parent, edge(cut[0])), uf_find(&mut parent, edge(cut[1])));
                    parent[a.max(b) as usize] = a.min(b);
                }
                4 => {
                    let (fa, fb) = if filled[cyc[0]] { (cyc[0], cyc[2]) } else { (cyc[1], cyc[3]) };
                    let mut nb = cell;
                    nb[k] += 2 * t as i32 - 1;
                    let ncomp = cell_components(cell_filled(o, nb));
                    let bit = 1 << k;
                    let flip = comp[fa] == comp[fb] && ncomp[fa ^ bit] == ncomp[fb ^ bit];
                    // arcs around the corners at cycle positions s and s + 2
                    let s = if filled[cyc[0]] != flip { 0 } else { 1 };
                    for i in [s, s + 2] {
                        // corner cyc[i] lies between edges i - 1 and i
                        let (a, b) = (uf_find(&mut parent, edge(i + 3)), uf_find(&mut parent, edge(i)));
                        parent[a.max(b) as usize] = a.min(b);
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = [255u8; 64];
    for a in 0..8 {
        for bitn in 0..3 {
            let b = a ^ (1 << bitn);
            if a < b && filled[a] != filled[b] {
                out[key(a, b) as usize] = uf_find(&mut parent, key(a, b));
            }
        }
    }
    out
}

/// Smallest-eigenvalue eigenvector of a symmetric 3x3 matrix (cyclic Jacobi, 32 sweeps).
fn smallest_eigvec(m: [[f64; 3]; 3]) -> [f64; 3] {
    let mut a = m;
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..32 {
        for (p, q) in [(0usize, 1usize), (0, 2), (1, 2)] {
            if a[p][q].abs() < 1e-300 {
                continue;
            }
            let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
            let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
            let t = if theta == 0.0 { 1.0 } else { t };
            let c = 1.0 / (t * t + 1.0).sqrt();
            let s = t * c;
            // A' = J^T A J with J the rotation in plane (p, q)
            for k in 0..3 {
                let (akp, akq) = (a[k][p], a[k][q]);
                a[k][p] = c * akp - s * akq;
                a[k][q] = s * akp + c * akq;
            }
            for k in 0..3 {
                let (apk, aqk) = (a[p][k], a[q][k]);
                a[p][k] = c * apk - s * aqk;
                a[q][k] = s * apk + c * aqk;
            }
            for k in 0..3 {
                let (vkp, vkq) = (v[k][p], v[k][q]);
                v[k][p] = c * vkp - s * vkq;
                v[k][q] = s * vkp + c * vkq;
            }
        }
    }
    let mut best = 0;
    for k in 1..3 {
        if a[k][k] < a[best][best] {
            best = k;
        }
    }
    let e = [v[0][best], v[1][best], v[2][best]];
    let l = dot(e, e).sqrt();
    [e[0] / l, e[1] / l, e[2] / l]
}

/// Solves A x = b by Gaussian elimination with partial pivoting.
fn solve3(mut a: [[f64; 3]; 3], mut b: [f64; 3]) -> [f64; 3] {
    for col in 0..3 {
        let mut piv = col;
        for r in col + 1..3 {
            if a[r][col].abs() > a[piv][col].abs() {
                piv = r;
            }
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for r in col + 1..3 {
            let f = a[r][col] / a[col][col];
            for c in col..3 {
                a[r][c] -= f * a[col][c];
            }
            b[r] -= f * b[col];
        }
    }
    let mut x = [0.0; 3];
    for r in (0..3).rev() {
        let mut s = b[r];
        for c in r + 1..3 {
            s -= a[r][c] * x[c];
        }
        x[r] = s / a[r][r];
    }
    x
}

/// Triangles of a quad along its shorter diagonal (tie: v0-v2).
fn split_quad(q: [u32; 4], verts: &[[f64; 3]]) -> [[u32; 3]; 2] {
    let p = |i: u32| verts[i as usize];
    let d02 = sub(p(q[2]), p(q[0]));
    let d13 = sub(p(q[3]), p(q[1]));
    if dot(d02, d02) <= dot(d13, d13) {
        [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]
    } else {
        [[q[0], q[1], q[3]], [q[1], q[2], q[3]]]
    }
}

fn tri_normal(t: [u32; 3], verts: &[[f64; 3]]) -> [f64; 3] {
    let p = |i: u32| verts[i as usize];
    cross(sub(p(t[1]), p(t[0])), sub(p(t[2]), p(t[0])))
}

/// Smallest per-axis gap kept between distinct vertices: twice Mesh's 1/1024 weld step.
const MIN_SEP: f64 = 1.0 / 512.0;
/// How far a too-close vertex moves toward its cell point.
const NEAR_STEP: f64 = 1.0 / 128.0;

/// Moves one vertex of every pair closer than MIN_SEP on every axis NEAR_STEP toward its own cell
/// point (the one farther from its point). Pairs are found by a sweep in x order (ties by index),
/// so the result is deterministic. Returns whether anything moved.
fn separate_close(verts: &mut [[f64; 3]], vert_cell: &[[i32; 3]]) -> bool {
    let mut order: Vec<usize> = (0..verts.len()).collect();
    order.sort_by(|&a, &b| verts[a][0].total_cmp(&verts[b][0]).then(a.cmp(&b)));
    let mut pairs = Vec::new();
    for (n, &i) in order.iter().enumerate() {
        for &j in &order[n + 1..] {
            if verts[j][0] - verts[i][0] >= MIN_SEP {
                break;
            }
            if (0..3).all(|k| (verts[i][k] - verts[j][k]).abs() < MIN_SEP) {
                pairs.push((i.min(j), i.max(j)));
            }
        }
    }
    pairs.sort_unstable();
    let mut moved = false;
    for (i, j) in pairs {
        if !(0..3).all(|k| (verts[i][k] - verts[j][k]).abs() < MIN_SEP) {
            continue;
        }
        let to_p = |v: usize, verts: &[[f64; 3]]| -> [f64; 3] {
            let c = vert_cell[v];
            sub([(c[0] + 1) as f64, (c[1] + 1) as f64, (c[2] + 1) as f64], verts[v])
        };
        let (di, dj) = (to_p(i, verts), to_p(j, verts));
        let (v, d) = if dot(dj, dj) >= dot(di, di) { (j, dj) } else { (i, di) };
        let l = dot(d, d).sqrt();
        if l <= NEAR_STEP {
            continue; // both already at their cell points: only same-cell pinch vertices
        }
        for k in 0..3 {
            verts[v][k] += NEAR_STEP * d[k] / l;
        }
        moved = true;
    }
    moved
}

struct Dc {
    mesh: LabeledMesh,
    /// Per triangle: index of the crossing it came from.
    #[cfg(test)]
    tri_crossing: Vec<usize>,
    #[cfg(test)]
    crossings: Vec<Crossing>,
}

fn run_dc(o: &Occ, sp: &SmoothParams) -> Dc {
    // crossings, in voxel order (z, y, x) then direction
    let mut crossings: Vec<Crossing> = Vec::new();
    // per voxel: index of its first crossing (its crossings follow in direction order)
    let mut first_cross: Vec<u32> = vec![0; o.label.len()];
    crate::perf!("dc-cross", for z in 0..o.h as i32 {
        for y in 0..o.d as i32 {
            for x in 0..o.w as i32 {
                let l = o.get(x, y, z);
                if l == 0 {
                    continue;
                }
                first_cross[x as usize + o.w * (y as usize + o.d * z as usize)] = crossings.len() as u32;
                for (dir, d) in DIRS.iter().enumerate() {
                    if o.get(x + d[0], y + d[1], z + d[2]) == 0 {
                        crossings.push(Crossing { a: [x, y, z], dir, label: l });
                    }
                }
            }
        }
    });

    assert!(crossings.len() < u32::MAX as usize / 4, "grid surface too large");
    let is_crossing = |a: [i32; 3], dir: usize| -> bool {
        let d = DIRS[dir];
        o.get(a[0], a[1], a[2]) != 0 && o.get(a[0] + d[0], a[1] + d[1], a[2] + d[2]) == 0
    };
    // index of the crossing of voxel a in direction dir
    let cross_at = |a: [i32; 3], dir: usize| -> Option<usize> {
        if !is_crossing(a, dir) {
            return None;
        }
        let before = (0..dir).filter(|&e| is_crossing(a, e)).count();
        Some(first_cross[a[0] as usize + o.w * (a[1] as usize + o.d * a[2] as usize)] as usize + before)
    };

    // quads: one vertex per (cell, surface patch holding the crossing). Cells run from -1 to
    // the grid size - 1 on every axis; `cell_slot` gives a used cell's index in `cells`.
    let cell_dims = [o.w + 1, o.d + 1, o.h + 1];
    let cell_at = |c: [i32; 3]| (c[0] + 1) as usize + cell_dims[0] * ((c[1] + 1) as usize + cell_dims[1] * (c[2] + 1) as usize);
    let mut cell_slot: Vec<u32> = vec![u32::MAX; cell_dims[0] * cell_dims[1] * cell_dims[2]];
    let mut cells: Vec<CellVerts> = Vec::new();
    let mut vert_cell: Vec<[i32; 3]> = Vec::new();
    let mut vert_slot: Vec<u32> = Vec::new();
    let mut vert_cross: Vec<Vec<usize>> = Vec::new();
    let mut quads: Vec<[u32; 4]> = Vec::with_capacity(crossings.len());
    crate::perf!("dc-quads", for (ci, c) in crossings.iter().enumerate() {
        let k = c.axis();
        let (u, v) = ((k + 1) % 3, (k + 2) % 3);
        let d = DIRS[c.dir];
        let base_k = c.a[k].min(c.a[k] + d[k]);
        // cyclic order in the (u, v) plane gives normal +k
        let offs = [(-1, -1), (0, -1), (0, 0), (-1, 0)];
        let mut q = [0u32; 4];
        for (n, &(du, dv)) in offs.iter().enumerate() {
            let mut cell = [0i32; 3];
            cell[k] = base_k;
            cell[u] = c.a[u] + du;
            cell[v] = c.a[v] + dv;
            let ac = ((c.a[0] - cell[0]) + 2 * (c.a[1] - cell[1]) + 4 * (c.a[2] - cell[2])) as usize;
            let bc = ac ^ (1 << k);
            let at = cell_at(cell);
            if cell_slot[at] == u32::MAX {
                cell_slot[at] = cells.len() as u32;
                cells.push(CellVerts { patches: cell_patches(o, cell), count: 0, patch: [0; 4], vert: [0; 4] });
            }
            let slot = cell_slot[at];
            let cv = &mut cells[slot as usize];
            let patch = cv.patches[ac.min(bc) * 8 + ac.max(bc)];
            debug_assert!(patch != 255);
            let vi = match (0..cv.count).find(|&i| cv.patch[i] == patch) {
                Some(i) => cv.vert[i],
                None => {
                    let i = vert_cell.len() as u32;
                    // a patch is a loop of 3 or more of the cell's 12 edges
                    assert!(cv.count < 4, "more than 4 surface patches in a cell");
                    cv.patch[cv.count] = patch;
                    cv.vert[cv.count] = i;
                    cv.count += 1;
                    vert_cell.push(cell);
                    vert_slot.push(slot);
                    vert_cross.push(Vec::new());
                    i
                }
            };
            vert_cross[vi as usize].push(ci);
            q[n] = vi;
        }
        if d[k] < 0 {
            q.reverse();
        }
        quads.push(q);
    });

    // adjacency: crossings whose quads share an edge
    let mut pairs: Vec<(u32, u32)> = Vec::with_capacity(4 * quads.len());
    let mut adj_from: Vec<usize>;
    crate::perf!("dc-adj", {
        let mut edge_quads: Vec<((u32, u32), u32)> = Vec::with_capacity(4 * quads.len());
        for (ci, q) in quads.iter().enumerate() {
            for n in 0..4 {
                let (a, b) = (q[n], q[(n + 1) % 4]);
                edge_quads.push(((a.min(b), a.max(b)), ci as u32));
            }
        }
        edge_quads.sort_unstable();
        // (crossing, neighbour) pairs, sorted; adj_from[f]..adj_from[f + 1] are f's neighbours
        let mut from = 0;
        while from < edge_quads.len() {
            let to = from + edge_quads[from..].iter().take_while(|e| e.0 == edge_quads[from].0).count();
            let list = &edge_quads[from..to];
            for x in list {
                for y in list {
                    if x.1 != y.1 {
                        pairs.push((x.1, y.1));
                    }
                }
            }
            from = to;
        }
        drop(edge_quads);
        pairs.sort_unstable();
        pairs.dedup();
        adj_from = vec![0; crossings.len() + 1];
        for &(f, _) in &pairs {
            adj_from[f as usize + 1] += 1;
        }
        for f in 0..crossings.len() {
            adj_from[f + 1] += adj_from[f];
        }
    });
    let adj = |f: usize| pairs[adj_from[f]..adj_from[f + 1]].iter().map(|p| p.1 as usize);

    // runs and creases; runs[f][t] = length of the line of same-direction crossings through f
    // along axis t, found once per line from its first crossing
    let mut runs: Vec<[usize; 3]> = vec![[0; 3]; crossings.len()];
    crate::perf!("dc-runs", {
    let mut line: Vec<usize> = Vec::new();
    for t in 0..3 {
        for f in 0..crossings.len() {
            let c = crossings[f];
            if t == c.axis() {
                continue;
            }
            let mut prev = c.a;
            prev[t] -= 1;
            if is_crossing(prev, c.dir) {
                continue;
            }
            line.clear();
            line.push(f);
            let mut a = c.a;
            loop {
                a[t] += 1;
                match cross_at(a, c.dir) {
                    Some(g) => line.push(g),
                    None => break,
                }
            }
            for &g in &line {
                runs[g][t] = line.len();
            }
        }
    }
    });
    let crease = |f: usize, g: usize| -> bool {
        let (kf, kg) = (crossings[f].axis(), crossings[g].axis());
        kf != kg && runs[f][kg] >= sp.crease_run && runs[g][kf] >= sp.crease_run
    };

    // normals
    let mut normals: Vec<[f64; 3]> = Vec::with_capacity(crossings.len());
    crate::perf!("dc-normals", {
        // One flood per crossing; each flood writes only its own slot and reads shared state, so
        // the crossings split across worker threads and the normals are identical for any thread
        // count. A flood can reach crossings outside the chunk it started from, so every worker
        // keeps a full-size stamp buffer (marked with the global crossing index); the reached
        // list is private to the worker. Workers are spawned only when there is enough flood to
        // amortise the spawn; note the dc-eig timer sums across workers, so it over-counts here.
        let body = |lo: usize, hi: usize, stamp: &mut Vec<usize>, reached: &mut Vec<usize>| -> Vec<[f64; 3]> {
            let mut out = vec![[0.0; 3]; hi - lo];
            for f in lo..hi {
                // breadth first; reached[frontier..] is the last ring found
                reached.clear();
                reached.push(f);
                stamp[f] = f;
                let mut frontier = 0;
                // mixed tracks, during the flood, whether any reached crossing has a different dir: the
                // same answer as the old post-flood scan of reached, without rescanning it afterwards
                let dir_f = crossings[f].dir;
                let mut mixed = false;
                for _ in 0..sp.normal_radius {
                    let end = reached.len();
                    for i in frontier..end {
                        let x = reached[i];
                        for y in adj(x) {
                            if stamp[y] != f && !crease(x, y) {
                                stamp[y] = f;
                                if crossings[y].dir != dir_f {
                                    mixed = true;
                                }
                                reached.push(y);
                            }
                        }
                    }
                    if reached.len() == end {
                        break;
                    }
                    frontier = end;
                }
                let n0 = crossings[f].n0();
                if !mixed {
                    out[f - lo] = n0;
                    continue;
                }
                crate::perf!("dc-eig", {
                let cnt = reached.len() as f64;
                let mut mean = [0.0; 3];
                for &g in reached.iter() {
                    let p = crossings[g].p();
                    for k in 0..3 {
                        mean[k] += p[k] / cnt;
                    }
                }
                let mut cov = [[0.0; 3]; 3];
                for &g in reached.iter() {
                    let p = sub(crossings[g].p(), mean);
                    // symmetric outer product: six multiplies instead of nine, the same value
                    // accumulated in the same order per cell, so the bits are unchanged
                    for r in 0..3 {
                        cov[r][r] += p[r] * p[r];
                        for c in (r + 1)..3 {
                            let x = p[r] * p[c];
                            cov[r][c] += x;
                            cov[c][r] += x;
                        }
                    }
                }
                let mut n = smallest_eigvec(cov);
                if dot(n, n0) < 0.0 {
                    n = [-n[0], -n[1], -n[2]];
                }
                out[f - lo] = if dot(n, n0) < 0.3 { n0 } else { n };
                });
            }
            out
        };
        let n_cross = crossings.len();
        let workers = if n_cross >= 1024 { 3 } else { 1 };
        if workers == 1 {
            let mut stamp = vec![usize::MAX; n_cross];
            let mut reached: Vec<usize> = Vec::new();
            normals = body(0, n_cross, &mut stamp, &mut reached);
        } else {
            let chunk = (n_cross + workers - 1) / workers;
            std::thread::scope(|s| {
                let mut handles = Vec::new();
                for t in 1..workers {
                    let (lo, hi) = (t * chunk, ((t + 1) * chunk).min(n_cross));
                    let b = &body;
                    handles.push(s.spawn(move || {
                        let mut stamp = vec![usize::MAX; n_cross];
                        let mut reached: Vec<usize> = Vec::new();
                        b(lo, hi, &mut stamp, &mut reached)
                    }));
                }
                let mut stamp = vec![usize::MAX; n_cross];
                let mut reached: Vec<usize> = Vec::new();
                let first = body(0, chunk.min(n_cross), &mut stamp, &mut reached);
                let mut parts = vec![first];
                for h in handles {
                    parts.push(h.join().expect("dc normals worker panicked"));
                }
                let mut all = Vec::with_capacity(n_cross);
                for p in parts {
                    all.extend_from_slice(&p);
                }
                normals = all;
            });
        }
    });

    // vertices
    let verts = crate::perf!("dc-solve", {
    // Cells holding more than one vertex (pinch splits, flipped faces).
    let shared: Vec<bool> = vert_slot.iter().map(|&s| cells[s as usize].count > 1).collect();
    // Separation direction of a vertex in a multi-vertex cell: its patch mean (mean of its
    // crossings' face centres) minus the mean of all that cell's patch means. The vertices of
    // one cell are pushed apart along these, so even symmetric pinches separate (two patches
    // get exactly opposite directions).
    let patch_mean: Vec<[f64; 3]> = vert_cross
        .iter()
        .map(|list| {
            let mut c = [0.0; 3];
            for &g in list {
                let p = crossings[g].p();
                for k in 0..3 {
                    c[k] += p[k] / list.len() as f64;
                }
            }
            c
        })
        .collect();
    let mut cell_sum: Vec<[f64; 3]> = vec![[0.0; 3]; cells.len()];
    for (vi, &slot) in vert_slot.iter().enumerate() {
        let e = &mut cell_sum[slot as usize];
        for k in 0..3 {
            e[k] += patch_mean[vi][k];
        }
    }
    let sep_dir: Vec<[f64; 3]> = (0..vert_cell.len())
        .map(|vi| {
            if !shared[vi] {
                return [0.0; 3];
            }
            let slot = vert_slot[vi] as usize;
            let n = cells[slot].count as f64;
            let cm = cell_sum[slot];
            let mut d = [0.0; 3];
            for k in 0..3 {
                d[k] = patch_mean[vi][k] - cm[k] / n;
            }
            let l = dot(d, d).sqrt();
            if l > 1e-12 { [d[0] / l, d[1] / l, d[2] / l] } else { [0.0; 3] }
        })
        .collect();
    let solve_vertex = |vi: usize, clamp: f64| -> [f64; 3] {
        let list = &vert_cross[vi];
        let cell = vert_cell[vi];
        // Deliberate deviation from the brief (controller ruling 2026-12-12): the 0.05
        // regulariser pulls toward the cell point P = cell + 1, not the mean m of the face
        // centres. With m, edge and corner vertices of flat runs sink ~0.016 into the solid
        // (m mixes in face centres of the other axes); P lies exactly on a box's face, edge or
        // corner, so flat runs stay sharp (box_is_sharp needs 1e-9).
        let m = [(cell[0] + 1) as f64, (cell[1] + 1) as f64, (cell[2] + 1) as f64];
        let mut a = [[0.0; 3]; 3];
        let mut b = [0.0; 3];
        for &g in list {
            let n = normals[g];
            let np = dot(n, crossings[g].p());
            for r in 0..3 {
                for c in 0..3 {
                    a[r][c] += n[r] * n[c];
                }
                b[r] += n[r] * np;
            }
        }
        for k in 0..3 {
            a[k][k] += 0.05;
            b[k] += 0.05 * m[k];
        }
        let x = solve3(a, b);
        // Beyond the brief (fix round 1): keep distinct vertices apart so nothing coincides
        // within the 1/1024 weld step and no triangle has zero area.
        // * The clamp box is P +- (clamp - SEP_CLAMP): at band 0.5 the boxes of neighbouring
        //   cells no longer touch, so two vertices can't both land on their shared corner.
        // * A vertex of a cell that holds several vertices (pinch split) is clamped SEP_PATCH
        //   tighter and then moved SEP_PATCH along its `sep_dir` (fix round 2: away from the
        //   cell's other patches), so the cell's vertices separate instead of all sitting at
        //   the pinch.
        // P itself is never moved for a single-vertex cell, so the box corners stay exact.
        let tight = if shared[vi] { SEP_CLAMP + SEP_PATCH } else { SEP_CLAMP };
        let mut out = [0.0; 3];
        for k in 0..3 {
            let pk = (cell[k] + 1) as f64;
            out[k] = x[k].clamp(pk - (clamp - tight), pk + (clamp - tight));
        }
        for k in 0..3 {
            out[k] += SEP_PATCH * sep_dir[vi][k];
        }
        out
    };
    // Fallback position: the cell point P (plus the same pinch separation). A quad whose four
    // vertices all sit there is the flat unit square of its voxel face, facing n0.
    let fallback = |vi: usize| -> [f64; 3] {
        let cell = vert_cell[vi];
        let mut out = [0.0; 3];
        for k in 0..3 {
            out[k] = (cell[k] + 1) as f64 + SEP_PATCH * sep_dir[vi][k];
        }
        out
    };
    let folded = |verts: &[[f64; 3]]| -> Vec<usize> {
        let mut bad = Vec::new();
        for (ci, q) in quads.iter().enumerate() {
            let n0 = crossings[ci].n0();
            let tris = split_quad(*q, verts);
            if tris.iter().any(|&t| dot(tri_normal(t, verts), n0) <= 0.0) {
                bad.push(ci);
            }
        }
        bad
    };
    let mut verts: Vec<[f64; 3]> = (0..vert_cell.len()).map(|vi| solve_vertex(vi, sp.band)).collect();

    // fold guard, twice (the brief's): re-solve the vertices of folded quads with clamp 0.5
    for _ in 0..2 {
        let bad = folded(&verts);
        if bad.is_empty() {
            break;
        }
        let mut redo = vec![false; verts.len()];
        for ci in bad {
            for &vi in &quads[ci] {
                redo[vi as usize] = true;
            }
        }
        for vi in 0..verts.len() {
            if redo[vi] {
                verts[vi] = solve_vertex(vi, 0.5);
            }
        }
    }
    // Beyond the brief (fix round 2): quads still folded after the guard move their vertices to
    // the fallback point, repeated until none is folded. A quad with all four vertices at their
    // fallback points is never folded, and every round moves at least one more vertex there, so
    // this ends within verts.len() rounds.
    let mut at_fallback = vec![false; verts.len()];
    let unfold = |verts: &mut Vec<[f64; 3]>, at_fallback: &mut Vec<bool>| {
        for _ in 0..=verts.len() {
            let bad = folded(verts);
            if bad.is_empty() {
                break;
            }
            for ci in bad {
                for &vi in &quads[ci] {
                    if !at_fallback[vi as usize] {
                        at_fallback[vi as usize] = true;
                        verts[vi as usize] = fallback(vi as usize);
                    }
                }
            }
        }
    };
    unfold(&mut verts, &mut at_fallback);
    // Beyond the brief (fix round 2): when band > 0.5 the clamp boxes of neighbouring cells
    // overlap, so two vertices can still land within the weld step. Of each pair closer than
    // MIN_SEP on every axis, the one farther from its own cell point P moves NEAR_STEP toward
    // it (P is inside its clamp box, so it stays there); then folds are fixed again.
    for _ in 0..3 {
        if !separate_close(&mut verts, &vert_cell) {
            break;
        }
        unfold(&mut verts, &mut at_fallback);
    }
    verts
    });

    let mut mesh = LabeledMesh { verts, tris: Vec::new(), label: Vec::new() };
    #[cfg(test)]
    let mut tri_crossing = Vec::new();
    crate::perf!("dc-extract", for (ci, q) in quads.iter().enumerate() {
        for t in split_quad(*q, &mesh.verts) {
            mesh.tris.push(t);
            mesh.label.push(crossings[ci].label);
            #[cfg(test)]
            tri_crossing.push(ci);
        }
    });
    Dc {
        mesh,
        #[cfg(test)]
        tri_crossing,
        #[cfg(test)]
        crossings,
    }
}

/// Dual contouring in voxel units; triangles CCW from outside, one label per triangle.
pub fn dual_contour(o: &Occ, p: &SmoothParams) -> LabeledMesh {
    run_dc(o, p).mesh
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::meshcheck;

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

    fn check(m: &LabeledMesh) -> crate::check::CheckReport {
        meshcheck(&m.to_mesh(|_, _| [128, 128, 128]))
    }

    fn unit(n: [f64; 3]) -> [f64; 3] {
        let l = dot(n, n).sqrt();
        [n[0] / l, n[1] / l, n[2] / l]
    }

    fn axis_aligned(n: [f64; 3]) -> bool {
        let n = unit(n);
        (0..3).any(|k| (n[k].abs() - 1.0).abs() <= 1e-6)
    }

    fn sphere() -> Occ {
        occ(16, 16, 16, |x, y, z| {
            let c = |v: i32| v as f64 + 0.5 - 8.0;
            (c(x) * c(x) + c(y) * c(y) + c(z) * c(z) <= 36.0) as u16
        })
    }

    #[test]
    fn outward_tables_agree() {
        // a long grid, so the u32 prefix sums themselves wrap (x sums reach ~2^33)
        let o = occ(4096, 64, 33, |x, y, z| ((x * 7 + y * 3 + z) % 5 != 0) as u16);
        let (n, w) = (OutwardField::with_table(&o, 3, true), OutwardField::with_table(&o, 3, false));
        assert!(matches!(OutwardField::new(&o, 3).sv, OutwardSums::Narrow(_)));
        let mut s: u64 = 5;
        for _ in 0..2000 {
            let mut q = [0.0; 3];
            for (k, dim) in [o.w, o.d, o.h].into_iter().enumerate() {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                q[k] = ((s >> 33) % 100_000) as f64 / 100_000.0 * (dim as f64 + 4.0) - 2.0;
            }
            assert_eq!(n.get(q), w.get(q), "at {q:?}");
            assert_eq!(n.get(q), outward(&o, q, 3), "at {q:?}");
        }
    }

    #[test]
    fn box_is_sharp() {
        let o = occ(12, 12, 12, |x, y, z| ((1..11).contains(&x) && (1..11).contains(&y) && (1..11).contains(&z)) as u16);
        let m = dual_contour(&o, &SmoothParams::for_scale(1, 0.5));
        let r = check(&m);
        assert_eq!((r.open_edges, r.nonmanifold_edges, r.pieces), (0, 0, 1), "{r:?}");
        for v in &m.verts {
            assert!(v.iter().all(|&c| (1.0 - 1e-9..=11.0 + 1e-9).contains(&c)), "{v:?} outside");
            assert!(
                v.iter().any(|&c| (c - 1.0).abs() <= 1e-9 || (c - 11.0).abs() <= 1e-9),
                "{v:?} off the surface"
            );
        }
        for corner in 0..8 {
            let want = [1.0 + 10.0 * (corner & 1) as f64, 1.0 + 10.0 * ((corner >> 1) & 1) as f64, 1.0 + 10.0 * ((corner >> 2) & 1) as f64];
            assert!(
                m.verts.iter().any(|v| (0..3).all(|k| (v[k] - want[k]).abs() <= 1e-9)),
                "corner {want:?} missing"
            );
        }
    }

    #[test]
    fn single_voxel() {
        let o = occ(1, 1, 1, |_, _, _| 1);
        let r = check(&dual_contour(&o, &SmoothParams::for_scale(1, 0.5)));
        assert_eq!((r.open_edges, r.nonmanifold_edges, r.pieces), (0, 0, 1), "{r:?}");
    }

    #[test]
    fn sphere_is_smooth() {
        let o = sphere();
        let m = dual_contour(&o, &SmoothParams::for_scale(1, 0.5));
        let r = check(&m);
        assert_eq!((r.open_edges, r.nonmanifold_edges), (0, 0), "{r:?}");
        for v in &m.verts {
            assert!(in_band(&o, *v, 0.5), "{v:?} out of band");
            let d = dot(sub(*v, [8.0; 3]), sub(*v, [8.0; 3])).sqrt();
            assert!((5.0..=7.0).contains(&d), "{v:?} at distance {d}");
        }
        let flat = m.tris.iter().filter(|t| axis_aligned(tri_normal(**t, &m.verts))).count();
        assert!(flat * 5 < m.tris.len(), "{flat} of {} axis-aligned", m.tris.len());
    }

    #[test]
    fn stair_is_smoothed() {
        let o = occ(8, 8, 8, |x, _, z| (z <= x) as u16);
        let dc = run_dc(&o, &SmoothParams::for_scale(1, 0.5));
        let m = &dc.mesh;
        let r = check(m);
        assert_eq!((r.open_edges, r.nonmanifold_edges), (0, 0), "{r:?}");
        let (mut slope, mut flat) = (0, 0);
        for (ti, t) in m.tris.iter().enumerate() {
            let c = dc.crossings[dc.tri_crossing[ti]];
            let n = tri_normal(*t, &m.verts);
            assert!(dot(n, c.n0()) > 0.0, "triangle {ti} faces against its crossing");
            // sloped part: step tops (+z) and risers (-x) away from the ends and the sides
            let on_slope = (c.dir == 4 || c.dir == 1) && (2..6).contains(&c.a[0]) && (2..6).contains(&c.a[1]);
            if on_slope {
                slope += 1;
                if axis_aligned(n) {
                    flat += 1;
                }
            }
        }
        assert!(slope > 0);
        assert!(flat * 5 < slope, "{flat} of {slope} slope triangles axis-aligned");
    }

    #[test]
    fn pinches_stay_manifold() {
        let p = SmoothParams::for_scale(1, 0.5);
        let edge = occ(2, 2, 1, |x, y, _| (x == y) as u16);
        let corner = occ(2, 2, 2, |x, y, z| ((x, y, z) == (0, 0, 0) || (x, y, z) == (1, 1, 1)) as u16);
        for o in [edge, corner] {
            let r = check(&dual_contour(&o, &p));
            assert_eq!((r.open_edges, r.nonmanifold_edges, r.pieces), (0, 0, 2), "{r:?}");
        }
    }

    #[test]
    fn labels_follow_parts() {
        let o = occ(4, 2, 2, |x, _, _| if x < 2 { 1 } else { 2 });
        let m = dual_contour(&o, &SmoothParams::for_scale(1, 0.5));
        assert!(m.label.contains(&1) && m.label.contains(&2));
        for (t, &l) in m.tris.iter().zip(&m.label) {
            let cx = t.iter().map(|&i| m.verts[i as usize][0]).sum::<f64>() / 3.0;
            if cx < 1.99 {
                assert_eq!(l, 1, "centroid x {cx}");
            }
            if cx > 2.01 {
                assert_eq!(l, 2, "centroid x {cx}");
            }
        }
    }

    #[test]
    fn dc_deterministic() {
        let p = SmoothParams::for_scale(1, 0.5);
        let a = dual_contour(&sphere(), &p);
        let b = dual_contour(&sphere(), &p);
        assert_eq!(a.verts, b.verts);
        assert_eq!(a.tris, b.tris);
    }

    #[test]
    fn hole_diagonal_layer_manifold() {
        // full layers at z = 0 and z = 2, the middle layer only a diagonal pair (both diagonals)
        let p = SmoothParams::for_scale(1, 0.5);
        for diag in [0, 1] {
            let o = occ(2, 2, 3, |x, y, z| (z != 1 || (x == y) == (diag == 0)) as u16);
            let r = check(&dual_contour(&o, &p));
            assert_eq!((r.open_edges, r.nonmanifold_edges), (0, 0), "diag {diag}: {r:?}");
        }
    }

    fn assert_manifold(o: &Occ, what: &str) {
        let r = check(&dual_contour(o, &SmoothParams::for_scale(1, 0.5)));
        assert_eq!((r.open_edges, r.nonmanifold_edges), (0, 0), "{what}: {r:?}");
    }

    /// Every 2x2x2 occupancy in a 4x4x4 grid and every 2x2x3 occupancy in a 4x4x5 grid (offset 1).
    fn small_configs() -> Vec<(String, Occ)> {
        let mut out = Vec::new();
        for (h, n) in [(2i32, 256u32), (3, 4096)] {
            for bits in 0..n {
                let o = occ(4, 4, h as usize + 2, |x, y, z| {
                    let inside = (1..3).contains(&x) && (1..3).contains(&y) && (1..h + 1).contains(&z);
                    (inside && bits >> ((x - 1) + 2 * (y - 1) + 4 * (z - 1)) & 1 == 1) as u16
                });
                out.push((format!("2x2x{h} {bits:#014b}"), o));
            }
        }
        out
    }

    /// Seeded noise grids (beyond the brief): they mix every cell and face configuration.
    fn random_grids() -> Vec<(String, Occ)> {
        let mut s: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut out = Vec::new();
        for seed in 0..300 {
            let mut label = vec![0u16; 7 * 7 * 7];
            for l in label.iter_mut() {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                *l = ((s >> 33) % 100 < 45 + (seed % 3) * 5) as u16;
            }
            out.push((format!("seed {seed}"), Occ { w: 7, d: 7, h: 7, label }));
        }
        out
    }

    #[test]
    fn all_small_configs_manifold() {
        for (what, o) in small_configs() {
            assert_manifold(&o, &what);
        }
    }

    #[test]
    fn random_grids_manifold() {
        for (what, o) in random_grids() {
            assert_manifold(&o, &what);
        }
    }

    /// Problems a position weld (step 1/1024, as Mesh's weld key) or shading would hit:
    /// two distinct vertices closer than 1/512 on every axis, or a triangle with area < 1e-9.
    fn degenerate(m: &LabeledMesh) -> Vec<String> {
        let mut bad = Vec::new();
        for (ti, t) in m.tris.iter().enumerate() {
            let n = tri_normal(*t, &m.verts);
            let area = 0.5 * dot(n, n).sqrt();
            if area < 1e-9 {
                bad.push(format!("triangle {ti} {t:?} area {area:e}"));
            }
        }
        let mut order: Vec<usize> = (0..m.verts.len()).collect();
        order.sort_by(|&a, &b| m.verts[a][0].total_cmp(&m.verts[b][0]));
        let step = 1.0 / 512.0;
        for (n, &i) in order.iter().enumerate() {
            for &j in &order[n + 1..] {
                if m.verts[j][0] - m.verts[i][0] >= step {
                    break;
                }
                if (0..3).all(|k| (m.verts[i][k] - m.verts[j][k]).abs() < step) {
                    bad.push(format!("vertices {i} {:?} and {j} {:?} coincide", m.verts[i], m.verts[j]));
                }
            }
        }
        bad
    }

    /// Cases at one scale (beyond the brief's scale-1 shapes): the r = 6*scale sphere, the stair
    /// and a 2-voxel-thick diagonal blade upscaled into scale^3 blocks, and 7^3 noise grids both
    /// raw and upscaled (sprite-like blocks).
    fn scaled_cases(scale: usize, seeds: u64) -> Vec<(String, Occ)> {
        let sc = scale as i32;
        let r = 6.0 * scale as f64;
        let n = (2.0 * r) as usize + 4;
        let c0 = n as f64 / 2.0;
        let mut out: Vec<(String, Occ)> = vec![
            (
                format!("sphere x{scale}"),
                occ(n, n, n, |x, y, z| {
                    let c = |v: i32| v as f64 + 0.5 - c0;
                    (c(x) * c(x) + c(y) * c(y) + c(z) * c(z) <= r * r) as u16
                }),
            ),
            (format!("stair x{scale}"), occ(8 * scale, 8 * scale, 8 * scale, |x, _, z| (z / sc <= x / sc) as u16)),
            (
                format!("blade x{scale}"),
                occ(20 * scale, 4 * scale, 20 * scale, |x, y, z| {
                    let (x, y, z) = (x / sc, y / sc, z / sc);
                    ((1..3).contains(&y) && (x - z).abs() <= 2 && x > 0 && x < 19 && z > 0) as u16
                }),
            ),
        ];
        let mut s: u64 = 0x1234_5678_9abc_def1;
        for seed in 0..seeds {
            let mut label = vec![0u16; 7 * 7 * 7];
            for l in label.iter_mut() {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                *l = ((s >> 33) % 100 < 30 + (seed % 5) * 10) as u16;
            }
            let small = Occ { w: 7, d: 7, h: 7, label };
            let up = occ(7 * scale, 7 * scale, 7 * scale, |x, y, z| small.get(x / sc, y / sc, z / sc));
            out.push((format!("rand {seed} x{scale}"), small));
            out.push((format!("randup {seed} x{scale}"), up));
        }
        out
    }

    /// (scale, cases) for the scale 1, 2, 4 checks.
    fn all_scales() -> Vec<(usize, Vec<(String, Occ)>)> {
        vec![(1, scaled_cases(1, 40)), (2, scaled_cases(2, 40)), (4, scaled_cases(4, 40))]
    }

    #[test]
    fn no_degenerate_or_coincident() {
        let mut runs: Vec<(usize, Vec<(String, Occ)>)> = all_scales();
        let mut s1: Vec<(String, Occ)> = vec![
            (
                "box".into(),
                occ(12, 12, 12, |x, y, z| ((1..11).contains(&x) && (1..11).contains(&y) && (1..11).contains(&z)) as u16),
            ),
        ];
        s1.extend(small_configs());
        s1.extend(random_grids());
        runs.push((1, s1));
        let (mut failed, mut total) = (Vec::new(), 0);
        for (scale, cases) in &runs {
            let p = SmoothParams::for_scale(*scale, 0.5);
            for (what, o) in cases {
                total += 1;
                let bad = degenerate(&dual_contour(o, &p));
                if !bad.is_empty() {
                    failed.push(format!("scale {scale} {what}: {} problems, first {}", bad.len(), bad[0]));
                }
            }
        }
        assert!(failed.is_empty(), "{} of {total} cases fail:\n{}", failed.len(), failed[..failed.len().min(20)].join("\n"));
    }

    #[test]
    fn no_folded_triangles() {
        let (mut failed, mut total) = (Vec::new(), 0);
        for (scale, cases) in all_scales() {
            let p = SmoothParams::for_scale(scale, 0.5);
            for (what, o) in &cases {
                total += 1;
                let dc = run_dc(o, &p);
                let m = &dc.mesh;
                let flips = (0..m.tris.len())
                    .filter(|&ti| dot(tri_normal(m.tris[ti], &m.verts), dc.crossings[dc.tri_crossing[ti]].n0()) <= 0.0)
                    .count();
                let r = check(m);
                if flips > 0 || r.open_edges + r.nonmanifold_edges > 0 {
                    failed.push(format!("scale {scale} {what}: {flips} folded, {r:?}"));
                }
            }
        }
        assert!(failed.is_empty(), "{} of {total} cases fail:\n{}", failed.len(), failed[..failed.len().min(20)].join("\n"));
    }
}
