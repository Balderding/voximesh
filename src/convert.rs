//! Convert: a stage 0 solid becomes one coloured mesh. Each body is smoothed on its own (dual
//! contouring), all bodies are decimated together, faces get their part colour (or a 16-step
//! gradient of the part's own tones), and separate bodies rest on the floor.

use crate::dc::{dual_contour, BandField, Occ, OutwardField, SmoothParams};
use crate::decimate::decimate_each;
use crate::mesh::{LabeledMesh, Mesh};
use crate::out_obj::to_uwr_space;
use crate::recipe::{ColourMode, Pieces, Recipe};
use crate::stage0::{Crate, PartInfo, Solid};
use std::collections::BTreeMap;

pub struct Converted {
    /// Voxel units.
    pub mesh: Mesh,
    pub bodies: usize,
    #[cfg(test)]
    pub triangles_before: usize,
    pub reached: usize,
    pub rest_ok: Result<(), String>,
}

/// The decimated bodies before colours and resting, for each budget of a ladder: contouring and
/// the fields do not depend on the budget, and one decimation run serves every budget.
/// Triangle labels index `pairs`.
pub struct Prepared {
    /// (budget, mesh, collapses before it) per budget; equal collapse counts: equal meshes.
    meshes: Vec<(usize, LabeledMesh, usize)>,
    /// (body id, part id) per triangle label, both from 1, ascending.
    pairs: Vec<(u16, u16)>,
    #[cfg(test)]
    triangles_before: usize,
}

/// Per body (ascending id): DC of that body's voxels, cropped to its bounds plus one empty voxel.
/// Triangle labels become (body, part) pairs so the body of every triangle survives decimation;
/// bodies share no edges, so this adds no label-border planes and decimates exactly as part labels.
pub fn prepare(so: &Solid, r: &Recipe, budgets: &[usize]) -> Prepared {
    let p = SmoothParams::for_scale(r.scale, r.band);
    let (w, d) = (so.w, so.d);
    // bounds per body: lo, hi (inclusive) voxel coordinates
    let mut bounds: BTreeMap<u16, ([usize; 3], [usize; 3])> = BTreeMap::new();
    let mut pair_set: BTreeMap<(u16, u16), u16> = BTreeMap::new();
    crate::perf!("bounds", {
        for (i, (&b, &pt)) in so.body.iter().zip(&so.part).enumerate() {
            if b == 0 || pt == 0 {
                continue;
            }
            let c = [i % w, (i / w) % d, i / (w * d)];
            let e = bounds.entry(b).or_insert((c, c));
            for k in 0..3 {
                e.0[k] = e.0[k].min(c[k]);
                e.1[k] = e.1[k].max(c[k]);
            }
            pair_set.insert((b, pt), 0);
        }
    });
    // a crate body is written as its exact cuboid (below), not contoured from its voxels
    for c in &so.crates {
        bounds.remove(&c.body);
        for &pt in &c.parts {
            pair_set.insert((c.body, pt), 0);
        }
    }
    assert!(pair_set.len() <= u16::MAX as usize + 1, "{} (body, part) pairs exceed the label range", pair_set.len());
    let pairs: Vec<(u16, u16)> = pair_set.keys().copied().collect();
    for (k, v) in pair_set.values_mut().enumerate() {
        *v = k as u16;
    }

    let mut lm = LabeledMesh::default();
    crate::perf!("dc", for (&b, &(lo, hi)) in &bounds {
        // origin = lo - 1, size = extent + 2 (one empty voxel on every side)
        let dims = [hi[0] - lo[0] + 3, hi[1] - lo[1] + 3, hi[2] - lo[2] + 3];
        let mut label = vec![0u16; dims[0] * dims[1] * dims[2]];
        for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    let i = x + w * (y + d * z);
                    if so.body[i] == b && so.part[i] != 0 {
                        label[(x + 1 - lo[0]) + dims[0] * ((y + 1 - lo[1]) + dims[1] * (z + 1 - lo[2]))] = pair_set[&(b, so.part[i])] + 1;
                    }
                }
            }
        }
        let o = Occ { w: dims[0], d: dims[1], h: dims[2], label };
        let m = dual_contour(&o, &p);
        let base = lm.verts.len() as u32;
        let off = [lo[0] as f64 - 1.0, lo[1] as f64 - 1.0, lo[2] as f64 - 1.0];
        lm.verts.extend(m.verts.iter().map(|v| [v[0] + off[0], v[1] + off[1], v[2] + off[2]]));
        lm.tris.extend(m.tris.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
        lm.label.extend(m.label.iter().map(|&l| l - 1));
    });
    #[cfg(test)]
    let triangles_before = lm.tris.len();

    // One band and outward field over the whole solid. Bodies are mostly apart by empty voxels,
    // but two bodies can touch at a pixel corner (bodies are 4-connected front pieces); there and
    // across narrow gaps the fields also see the other body. Contact is reported by `touching`.
    let all = Occ { w: so.w, d: so.d, h: so.h, label: so.part.clone() };
    // a crate's cuboid is exact and kept whole: the contoured bodies get the budget less its triangles
    let crate_tris: usize = so.crates.iter().map(crate_triangles).sum();
    let each = if lm.tris.is_empty() {
        budgets.iter().map(|_| (lm.clone(), 0)).collect()
    } else {
        let band = crate::perf!("fields", BandField::new(&all, p.band));
        let out = crate::perf!("fields", OutwardField::new(&all, r.scale));
        drop(all);
        let left: Vec<usize> = budgets.iter().map(|b| b.saturating_sub(crate_tris)).collect();
        crate::perf!("decimate", decimate_each(&lm, &left, &|v| band.get(v), &|v| out.get(v)))
    };
    let meshes = budgets
        .iter()
        .zip(each)
        .map(|(&b, (mut m, steps))| {
            crate::perf!("crates", for c in &so.crates {
                add_crate(&mut m, c, so.scale as f64, so.y_mid, [0, 1, 2].map(|a| pair_set[&(c.body, c.parts[a])]));
            });
            (b, m, steps)
        })
        .collect();
    Prepared {
        meshes,
        pairs,
        #[cfg(test)]
        triangles_before,
    }
}

/// Triangles of a crate's cuboid: two per colour cell, on six faces.
fn crate_triangles(c: &Crate) -> usize {
    let n = c.cells;
    4 * (n[0] * n[1] + n[0] * n[2] + n[1] * n[2])
}

/// Appends the exact cuboid of a crate (voxel units), split into its colour cells so neighbouring
/// faces share their edge vertices. `label[a]` is the triangle label of face pair a.
fn add_crate(lm: &mut LabeledMesh, c: &Crate, scale: f64, y_mid: f64, label: [u16; 3]) {
    let n = c.cells;
    let mut index: BTreeMap<[usize; 3], u32> = BTreeMap::new();
    // (u, v, t) in pixels -> voxel space (x, y, z)
    let to_vox = |p: [f64; 3]| [p[0] * scale, p[2] * scale + y_mid, p[1] * scale];
    let mut vert = |lm: &mut LabeledMesh, ijk: [usize; 3]| -> u32 {
        *index.entry(ijk).or_insert_with(|| {
            lm.verts.push(to_vox(c.point([0, 1, 2].map(|i| ijk[i] as f64 / n[i] as f64))));
            lm.verts.len() as u32 - 1
        })
    };
    for a in 0..3 {
        let (j, k) = Crate::others(a);
        for (side, sign) in [(0, -1.0), (n[a], 1.0)] {
            // outward: along edge a on the far face, against it on the near one
            let out = [c.edge[a][0] * sign, c.edge[a][2] * sign, c.edge[a][1] * sign];
            for ck in 0..n[k] {
                for cj in 0..n[j] {
                    let corner = |dj: usize, dk: usize| {
                        let mut ijk = [0; 3];
                        ijk[a] = side;
                        ijk[j] = cj + dj;
                        ijk[k] = ck + dk;
                        ijk
                    };
                    let q = [corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1)].map(|ijk| vert(lm, ijk));
                    let p = q.map(|i| lm.verts[i as usize]);
                    let (e1, e2) = (sub3(p[1], p[0]), sub3(p[2], p[0]));
                    let nrm = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                    let tris = if dot3(nrm, out) > 0.0 { [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] } else { [[q[0], q[2], q[1]], [q[0], q[3], q[2]]] };
                    for t in tris {
                        lm.tris.push(t);
                        lm.label.push(label[a]);
                    }
                }
            }
        }
    }
}

/// Body id per vertex of `lm` (from its triangles' labels).
fn vertex_bodies(lm: &LabeledMesh, pairs: &[(u16, u16)]) -> Vec<u16> {
    let mut vb = vec![0u16; lm.verts.len()];
    for (t, &l) in lm.tris.iter().zip(&lm.label) {
        for &v in t {
            vb[v as usize] = pairs[l as usize].0;
        }
    }
    vb
}

/// Floor height of p seen at `alpha` (radians): (z - z0)*cos - (y - y_mid)*sin.
fn floor_w(p: [f64; 3], z0: f64, y_mid: f64, alpha: f64) -> f64 {
    (p[2] - z0) * alpha.cos() - (p[1] - y_mid) * alpha.sin()
}

/// Min floor height per body id (index = body id; bodies without vertices stay +inf).
fn body_min_w(verts: &[[f64; 3]], vb: &[u16], bodies: usize, z0: f64, y_mid: f64, alpha: f64) -> Vec<f64> {
    let mut mw = vec![f64::INFINITY; bodies + 1];
    for (p, &b) in verts.iter().zip(vb) {
        mw[b as usize] = mw[b as usize].min(floor_w(*p, z0, y_mid, alpha));
    }
    mw
}

/// Shifts every body along y so its lowest floor height is 0 (higher in the picture = further back).
/// Whether a body then really has something under it is `supported`'s job.
fn rest(m: &mut Mesh, vb: &[u16], bodies: usize, y_mid: f64, floor_deg: f64) {
    if m.verts.is_empty() {
        return;
    }
    let alpha = floor_deg.to_radians();
    let z0 = m.verts.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    let mw = body_min_w(&m.verts, vb, bodies, z0, y_mid, alpha);
    for (p, &b) in m.verts.iter_mut().zip(vb) {
        p[1] += mw[b as usize] / alpha.sin();
    }
}

/// Rest plane tolerance (voxels): a body whose lowest floor height is this close to 0 lies on the
/// rest plane.
const ON_PLANE: f64 = 0.5;

/// After resting: a body is supported when it lies on the 58 degree rest plane (`floor_w` within
/// `ON_PLANE` of 0, as `rest` places it; the uwr food3d convention), or when one of its vertices lies
/// within 1 px (`scale` voxels) of the surface of another supported body. Iterated to a fixed point
/// over the bodies in index order. Err names the first unsupported body and its height over the
/// rest plane in pixels.
fn supported(m: &Mesh, vb: &[u16], bodies: usize, scale: usize, y_mid: f64, floor_deg: f64) -> Result<(), String> {
    if m.verts.is_empty() {
        return Ok(());
    }
    let alpha = floor_deg.to_radians();
    let z0 = m.verts.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    let mw = body_min_w(&m.verts, vb, bodies, z0, y_mid, alpha);
    let mut verts: Vec<Vec<[f64; 3]>> = vec![Vec::new(); bodies + 1];
    for (&p, &b) in m.verts.iter().zip(vb) {
        verts[b as usize].push(p);
    }
    let mut tris: Vec<Vec<[[f64; 3]; 3]>> = vec![Vec::new(); bodies + 1];
    for f in &m.faces {
        tris[vb[f.v[0] as usize] as usize].push([0, 1, 2].map(|k| m.verts[f.v[k] as usize]));
    }
    let reach = scale as f64;
    let near = |p: [f64; 3], c: &[[f64; 3]; 3]| {
        (0..3).all(|k| {
            let (lo, hi) = (c[0][k].min(c[1][k]).min(c[2][k]), c[0][k].max(c[1][k]).max(c[2][k]));
            p[k] >= lo - reach && p[k] <= hi + reach
        }) && point_tri_dist2(p, c[0], c[1], c[2]) <= reach * reach
    };
    let mut sup: Vec<bool> = mw.iter().map(|&w| !w.is_finite() || w.abs() <= ON_PLANE).collect();
    loop {
        let mut changed = false;
        for k in 1..=bodies {
            if sup[k] {
                continue;
            }
            let on = (1..=bodies).any(|j| j != k && sup[j] && verts[k].iter().any(|&p| tris[j].iter().any(|c| near(p, c))));
            if on {
                sup[k] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    match (1..=bodies).find(|&k| !sup[k]) {
        Some(k) => Err(format!(
            "body {k} floats: nothing under it ({:.1} px above the rest plane)",
            mw[k] / scale as f64
        )),
        None => Ok(()),
    }
}

/// A body (`pieces: separate`) is a stray piece when its front footprint is under this many sprite
/// pixels AND under 1/4 of the largest body's footprint: equal small pieces (popcorn kernels) are real,
/// a 1-px spark beside a fire is not.
const STRAY_PX: usize = 4;

/// `body K is a stray N-px piece: drop its region with "drop": [R]` for each stray body.
fn strays(so: &Solid) -> Vec<String> {
    let largest = so.body_px.iter().map(|(n, _)| *n).max().unwrap_or(0);
    so.body_px
        .iter()
        .enumerate()
        .filter(|(_, (n, _))| *n < STRAY_PX && *n * 4 < largest)
        .map(|(k, (n, ids))| {
            let r: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
            format!("body {} is a stray {n}-px piece: drop its region with \"drop\": [{}]", k + 1, r.join(", "))
        })
        .collect()
}

/// Contact distance: a vertex this close to another body's surface counts as touching it.
const TOUCH: f64 = 1.0 / 512.0;

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Squared distance from p to triangle abc (closest point by Voronoi regions).
fn point_tri_dist2(p: [f64; 3], a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> f64 {
    let (ab, ac, ap) = (sub3(b, a), sub3(c, a), sub3(p, a));
    let at = |s: f64, t: f64| {
        let q = [0, 1, 2].map(|k| a[k] + ab[k] * s + ac[k] * t);
        let d = sub3(p, q);
        dot3(d, d)
    };
    let (d1, d2) = (dot3(ab, ap), dot3(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return dot3(ap, ap);
    }
    let bp = sub3(p, b);
    let (d3, d4) = (dot3(ab, bp), dot3(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return dot3(bp, bp);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return at(d1 / (d1 - d3), 0.0);
    }
    let cp = sub3(p, c);
    let (d5, d6) = (dot3(ab, cp), dot3(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return dot3(cp, cp);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return at(0.0, d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return at(1.0 - w, w);
    }
    let den = 1.0 / (va + vb + vc);
    at(vb * den, vc * den)
}

/// The first pair of bodies (K < J, ascending) where a vertex of one lies within `TOUCH` of the
/// other's surface. Bounding boxes (grown by `TOUCH`) prefilter body pairs, vertices and triangles.
fn touching(m: &Mesh, vb: &[u16], bodies: usize) -> Option<(usize, usize)> {
    type Bx = ([f64; 3], [f64; 3]);
    let grow = |p: [f64; 3], bx: &mut Bx| {
        for k in 0..3 {
            bx.0[k] = bx.0[k].min(p[k]);
            bx.1[k] = bx.1[k].max(p[k]);
        }
    };
    let near = |p: [f64; 3], bx: &Bx| (0..3).all(|k| p[k] >= bx.0[k] - TOUCH && p[k] <= bx.1[k] + TOUCH);
    let empty: Bx = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let mut bbox = vec![empty; bodies + 1];
    let mut verts: Vec<Vec<usize>> = vec![Vec::new(); bodies + 1];
    for (i, (&p, &b)) in m.verts.iter().zip(vb).enumerate() {
        grow(p, &mut bbox[b as usize]);
        verts[b as usize].push(i);
    }
    // per body: (triangle corners, triangle box)
    let mut tris: Vec<Vec<([[f64; 3]; 3], Bx)>> = vec![Vec::new(); bodies + 1];
    for f in &m.faces {
        let c = [0, 1, 2].map(|k| m.verts[f.v[k] as usize]);
        let mut bx = empty;
        for &p in &c {
            grow(p, &mut bx);
        }
        tris[vb[f.v[0] as usize] as usize].push((c, bx));
    }
    let overlap = |a: &Bx, b: &Bx| (0..3).all(|k| a.0[k] <= b.1[k] + TOUCH && b.0[k] <= a.1[k] + TOUCH);
    let hits = |from: usize, to: usize| {
        verts[from].iter().any(|&i| {
            let p = m.verts[i];
            near(p, &bbox[to])
                && tris[to].iter().any(|(c, bx)| near(p, bx) && point_tri_dist2(p, c[0], c[1], c[2]) < TOUCH * TOUCH)
        })
    };
    for k in 1..=bodies {
        for j in k + 1..=bodies {
            if overlap(&bbox[k], &bbox[j]) && (hits(k, j) || hits(j, k)) {
                return Some((k, j));
            }
        }
    }
    None
}

#[cfg(test)]
pub fn convert(so: &Solid, r: &Recipe, tri_budget: usize) -> Converted {
    prepare(so, r, &[tri_budget]).convert(so, r, tri_budget)
}

impl Prepared {
    fn get(&self, budget: usize) -> &(usize, LabeledMesh, usize) {
        self.meshes.iter().find(|m| m.0 == budget).expect("budget was prepared")
    }

    /// True when every prepared budget above `budget` gives the same mesh as `budget` and that
    /// mesh is within `budget`: climbing further cannot change the result.
    pub fn final_at(&self, budget: usize) -> bool {
        let (_, lm, steps) = self.get(budget);
        lm.tris.len() <= budget && self.meshes.iter().all(|m| m.0 <= budget || m.2 == *steps)
    }

    /// `convert` for one of the prepared budgets (same result).
    pub fn convert(&self, so: &Solid, r: &Recipe, tri_budget: usize) -> Converted {
        let lm = &self.get(tri_budget).1;
        convert_mesh(so, r, lm, &self.pairs, #[cfg(test)] self.triangles_before)
    }
}

fn convert_mesh(so: &Solid, r: &Recipe, lm: &LabeledMesh, pairs: &[(u16, u16)], #[cfg(test)] triangles_before: usize) -> Converted {
    let mut mesh = lm.to_mesh(|l, c| {
        let part = pairs[l as usize].1;
        // a crate with colour cells: the colour of the cell the triangle lies in
        if let Some((cr, a)) = Crate::of_part(&so.crates, part).filter(|(cr, a)| !cr.cell_colour[*a].is_empty()) {
            let sc = so.scale as f64;
            return cr.cell_colour[a][cr.cell(a, cr.coords([c[0] / sc, c[2] / sc, (c[1] - so.y_mid) / sc]))];
        }
        face_colour(&so.parts[part as usize - 1], r.colour, c, so.scale)
    });
    let rest_ok = if r.pieces == Pieces::Separate {
        let vb = vertex_bodies(lm, pairs);
        rest(&mut mesh, &vb, so.bodies, so.y_mid, r.floor_deg);
        let mut bad = strays(so);
        if let Some((k, j)) = touching(&mesh, &vb, so.bodies) {
            bad.push(format!(
                "bodies {k} and {j} touch (corner contact): use \"outline\": \"keep\" or \"pieces\": \"one\""
            ));
        }
        if let Err(e) = supported(&mesh, &vb, so.bodies, so.scale, so.y_mid, r.floor_deg) {
            bad.push(e);
        }
        if bad.is_empty() { Ok(()) } else { Err(bad.join("; ")) }
    } else {
        Ok(())
    };
    Converted {
        mesh,
        bodies: so.bodies,
        #[cfg(test)]
        triangles_before,
        reached: lm.tris.len(),
        rest_ok,
    }
}

/// Part colour, or the part's gradient at the face centroid (voxel units) in 16 steps.
pub fn face_colour(info: &PartInfo, mode: ColourMode, centroid: [f64; 3], scale: usize) -> [u8; 3] {
    let g = match (mode, &info.gradient) {
        (ColourMode::Gradient, Some(g)) => g,
        _ => return info.colour,
    };
    let (u, v) = (centroid[0] / scale as f64, centroid[2] / scale as f64);
    let t = (g.plane[0] + g.plane[1] * u + g.plane[2] * v).clamp(0.0, 1.0);
    let t = (t * 15.0).round() / 15.0;
    [0, 1, 2].map(|k| (g.lo[k] as f64 + (g.hi[k] as f64 - g.lo[k] as f64) * t).round() as u8)
}

/// The converted mesh in uwr space (scale 32 / so.h, as Plan 1).
pub fn uwr_mesh(c: &Converted, so: &Solid) -> Mesh {
    to_uwr_space(&c.mesh, so.w, so.h, so.y_mid)
}

/// A crate is gated as drawn: posed so the sprite camera sees the picture (lid tilted toward the
/// camera). Once gated, `stand_up` turns it rigidly (a rotation, no other change) so its lid is level
/// and its front face (the drawn side face turned most toward the camera) faces -y, the camera
/// side; its x centre, depth centre and lowest point stay where the posed crate had them. Only a
/// solid that is one crate and nothing else is turned; any other solid is returned as it is.
pub fn stand_up(mut c: Converted, so: &Solid) -> Converted {
    let [cr] = so.crates.as_slice() else { return c };
    if so.parts.len() != 3 || c.mesh.verts.is_empty() {
        return c;
    }
    // edges in voxel axes (x, y = depth, z = up), unit length
    let unit = |e: [f64; 3]| {
        let v = [e[0], e[2], e[1]];
        let l = dot3(v, v).sqrt();
        v.map(|x| x / l)
    };
    let (j, k) = Crate::others(cr.lid);
    // the side face more turned to the camera: its near face's outward normal is -edge, t toward +
    let tilt = |a: usize| cr.edge[a][2] / dot3(cr.edge[a], cr.edge[a]).sqrt();
    let front = cr.front.unwrap_or_else(|| if tilt(j) >= tilt(k) { j } else { k });
    let third = 3 - cr.lid - front;
    let b = [unit(cr.edge[front]), unit(cr.edge[cr.lid]), unit(cr.edge[third])];
    // targets: front edge leads away from the camera (+y), the lid's edge down (-z), the third
    // edge along +-x, whichever keeps the turn a rotation (no mirror)
    let det = |m: [[f64; 3]; 3]| dot3(m[0], [m[1][1] * m[2][2] - m[1][2] * m[2][1], m[1][2] * m[2][0] - m[1][0] * m[2][2], m[1][0] * m[2][1] - m[1][1] * m[2][0]]);
    let sx = if det(b) > 0.0 { 1.0 } else { -1.0 };
    let t = [[0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [sx * det([[0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]]), 0.0, 0.0]];
    // R = sum_i t_i b_i^T
    let rot = |p: [f64; 3]| -> [f64; 3] {
        let s = [dot3(b[0], p), dot3(b[1], p), dot3(b[2], p)];
        [0, 1, 2].map(|r| (0..3).map(|i| t[i][r] * s[i]).sum::<f64>())
    };
    let (lo, hi) = crate::out_obj::bounds(&c.mesh);
    let turned: Vec<[f64; 3]> = c.mesh.verts.iter().map(|&p| rot(p)).collect();
    let (mut tlo, mut thi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in &turned {
        for a in 0..3 {
            tlo[a] = tlo[a].min(p[a]);
            thi[a] = thi[a].max(p[a]);
        }
    }
    let shift = [(lo[0] + hi[0] - tlo[0] - thi[0]) / 2.0, (lo[1] + hi[1] - tlo[1] - thi[1]) / 2.0, lo[2] - tlo[2]];
    c.mesh = c.mesh.map_verts(|p| {
        let q = rot(p);
        [q[0] + shift[0], q[1] + shift[1], q[2] + shift[2]]
    });
    c
}

/// The rigid turn `stand_up` applies to a solid that is exactly one crate and nothing else, as
/// (rotation rows, shift): a posed point q becomes R q + shift. None when `stand_up` would leave
/// the mesh alone (any other solid). Recomputes the turn from the crate itself: for that solid
/// the mesh vertices are the cuboid's corners and the cell vertices on their faces (all within
/// the corners' bounds), so the bounds `stand_up` centres on are the corners' bounds, and the
/// rotation is built from the crate's edges exactly as `stand_up` does. The crate texture maps
/// written positions back through it; keep it in step with `stand_up`.
pub fn stand_up_turn(so: &Solid) -> Option<([[f64; 3]; 3], [f64; 3])> {
    let [cr] = so.crates.as_slice() else { return None };
    if so.parts.len() != 3 { return None; }
    // edges in voxel axes (x, y = depth, z = up), unit length
    let unit = |e: [f64; 3]| { let v = [e[0], e[2], e[1]]; let l = dot3(v, v).sqrt(); v.map(|x| x / l) };
    let (j, k) = Crate::others(cr.lid);
    // the side face more turned to the camera: its near face's outward normal is -edge, t toward +
    let tilt = |a: usize| cr.edge[a][2] / dot3(cr.edge[a], cr.edge[a]).sqrt();
    let front = cr.front.unwrap_or_else(|| if tilt(j) >= tilt(k) { j } else { k });
    let third = 3 - cr.lid - front;
    let b = [unit(cr.edge[front]), unit(cr.edge[cr.lid]), unit(cr.edge[third])];
    // targets: front edge leads away from the camera (+y), the lid's edge down (-z), the third
    // edge along +-x, whichever keeps the turn a rotation (no mirror)
    let det = |m: [[f64; 3]; 3]| dot3(m[0], [m[1][1]*m[2][2] - m[1][2]*m[2][1], m[1][2]*m[2][0] - m[1][0]*m[2][2], m[1][0]*m[2][1] - m[1][1]*m[2][0]]);
    let sx = if det(b) > 0.0 { 1.0 } else { -1.0 };
    let t = [[0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [sx * det([[0.0, 1.0, 0.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]]), 0.0, 0.0]];
    // R = sum_i t_i b_i^T, kept as rows so a caller can apply it to a point
    let mut r = [[0.0; 3]; 3];
    for (row, rv) in r.iter_mut().enumerate() {
        for (col, v) in rv.iter_mut().enumerate() {
            *v = (0..3).map(|i| t[i][row] * b[i][col]).sum();
        }
    }
    // the cuboid's corners in voxel units, as add_crate builds them (x = u * scale,
    // y = t * scale + y_mid, z = v * scale); stand_up's bounds are these corners' bounds
    let scale = so.scale as f64;
    let to_vox = |p: [f64; 3]| [p[0] * scale, p[2] * scale + so.y_mid, p[1] * scale];
    let mut lo = [f64::MAX; 3];
    let mut hi = [f64::MIN; 3];
    let mut tlo = [f64::MAX; 3];
    let mut thi = [f64::MIN; 3];
    for i in 0..2 { for j2 in 0..2 { for k2 in 0..2 {
        let q = to_vox(cr.point([i as f64, j2 as f64, k2 as f64]));
        for a in 0..3 {
            lo[a] = lo[a].min(q[a]);
            hi[a] = hi[a].max(q[a]);
        }
        let p = [0, 1, 2].map(|a| (0..3).map(|c| r[a][c] * q[c]).sum::<f64>());
        for a in 0..3 {
            tlo[a] = tlo[a].min(p[a]);
            thi[a] = thi[a].max(p[a]);
        }
    } } }
    let shift = [(lo[0] + hi[0] - tlo[0] - thi[0]) / 2.0, (lo[1] + hi[1] - tlo[1] - thi[1]) / 2.0, lo[2] - tlo[2]];
    Some((r, shift))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::meshcheck;
    use crate::dc::in_band;
    use crate::recipe::parse_recipe;
    use crate::sprite::Sprite;
    use crate::stage0::build;
    use std::collections::BTreeSet;

    /// Rows of chars: `.` transparent, `k` black, `r` red, `a` dark red, `c` light red,
    /// `g` green, `h` dark green.
    fn sp(rows: &[&str]) -> Sprite {
        let (h, w) = (rows.len(), rows[0].len());
        let mut px = Vec::new();
        for r in rows {
            assert_eq!(r.len(), w);
            for ch in r.chars() {
                px.push(match ch {
                    '.' => [0, 0, 0, 0],
                    'k' => [0, 0, 0, 255],
                    'r' => [255, 0, 0, 255],
                    'a' => [100, 0, 0, 255],
                    'c' => [200, 0, 0, 255],
                    'g' => [0, 255, 0, 255],
                    'h' => [0, 160, 0, 255],
                    o => panic!("bad char {o}"),
                });
            }
        }
        Sprite { w, h, px }
    }

    fn rc(scale: usize, extra: &str, parts: &str) -> Recipe {
        parse_recipe(&format!(r#"{{"voximesh_recipe":1,"scale":{scale}{extra},"parts":[{parts}]}}"#)).unwrap()
    }

    const SLAB2: &str = r#"{"name":"p","rest":true,"recipe":"slab","thickness":2}"#;

    fn plank() -> (Solid, Recipe) {
        let s = sp(&["rrrrrrrr", "rrrrrrrr", "rrrrrrrr"]);
        let r = rc(4, "", SLAB2);
        (build(&s, &r).unwrap(), r)
    }

    /// Closed, edge-manifold, no triangle area < 1e-9, no distinct vertices within 1/512 on
    /// every axis.
    fn assert_clean(m: &Mesh) {
        let c = meshcheck(m);
        assert_eq!((c.open_edges, c.nonmanifold_edges), (0, 0), "{c:?}");
        for f in &m.faces {
            assert_eq!(f.v.len(), 3);
            let p = |i: usize| m.verts[f.v[i] as usize];
            let (a, b) = ([0, 1, 2].map(|k| p(1)[k] - p(0)[k]), [0, 1, 2].map(|k| p(2)[k] - p(0)[k]));
            let n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
            let area = 0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            assert!(area >= 1e-9, "triangle {:?} area {area:e}", f.v);
        }
        let mut order: Vec<usize> = (0..m.verts.len()).collect();
        order.sort_by(|&i, &j| m.verts[i][0].total_cmp(&m.verts[j][0]));
        for (n, &i) in order.iter().enumerate() {
            for &j in &order[n + 1..] {
                if m.verts[j][0] - m.verts[i][0] >= 1.0 / 512.0 {
                    break;
                }
                let close = (0..3).all(|k| (m.verts[i][k] - m.verts[j][k]).abs() < 1.0 / 512.0);
                assert!(!close, "vertices {i} {:?} and {j} {:?} coincide", m.verts[i], m.verts[j]);
            }
        }
    }

    fn colours(m: &Mesh) -> BTreeSet<[u8; 3]> {
        m.faces.iter().map(|f| f.colour).collect()
    }

    #[test]
    fn plank_converts() {
        let (so, r) = plank();
        let c = convert(&so, &r, 200);
        assert_clean(&c.mesh);
        assert_eq!(meshcheck(&c.mesh).pieces, 1);
        assert_eq!(c.bodies, 1);
        assert!(c.reached <= 200, "reached {}", c.reached);
        assert_eq!(c.reached, c.mesh.faces.len());
        assert!(c.triangles_before > c.reached);
        assert!(c.rest_ok.is_ok());
        let o = Occ { w: so.w, d: so.d, h: so.h, label: so.part.clone() };
        let band = SmoothParams::for_scale(r.scale, r.band).band;
        assert_eq!(band, 2.0);
        for v in &c.mesh.verts {
            assert!(in_band(&o, *v, band), "{v:?} out of band");
        }
        assert_eq!(colours(&c.mesh), BTreeSet::from([[255, 0, 0]]));
        let u = uwr_mesh(&c, &so);
        assert_eq!(u.verts.len(), c.mesh.verts.len());
        assert!(u.verts.iter().all(|p| p[2] >= -1e-9 && p[2] <= 32.0 + 1e-9));
    }

    #[test]
    fn crate_is_twelve_triangles_posed_as_drawn() {
        let (s, _, _) = crate::stage0::test_crate_sprite();
        let part = |extra: &str| format!(r#"{{"name":"p","rest":true,"recipe":"crate"{extra}}}"#);
        let r = rc(1, "", &part(""));
        let so = build(&s, &r).unwrap();
        let c = convert(&so, &r, 4096);
        assert_clean(&c.mesh);
        let rep = meshcheck(&c.mesh);
        assert_eq!((c.mesh.faces.len(), c.reached, rep.pieces), (12, 12, 1));
        assert_eq!(colours(&c.mesh), BTreeSet::from([[255, 0, 0], [0, 255, 0], [0, 0, 255]]));
        // every face is outward: the volume is the box's, 28 x 24 x 20 (the fit is within a pixel)
        let vol: f64 = c.mesh.faces.iter().map(|f| {
            let p = |i: usize| c.mesh.verts[f.v[i] as usize];
            let (a, b, d) = (p(0), p(1), p(2));
            (a[0] * (b[1] * d[2] - b[2] * d[1]) - a[1] * (b[0] * d[2] - b[2] * d[0]) + a[2] * (b[0] * d[1] - b[1] * d[0])) / 6.0
        }).sum();
        assert!((vol - 13440.0).abs() < 1400.0, "volume {vol}");
        // seen from the sprite camera it is the drawing: the sprite gate passes as for any other shape
        let score = crate::spritegate::sprite_match(&uwr_mesh(&c, &so), &s);
        assert!(score.silhouette >= 0.97 && score.colour <= 20.0, "{score:?}");
        // colour cells: closed, neighbouring faces share their edge vertices
        let r = rc(1, "", &part(r#","cells":5"#));
        let so = build(&s, &r).unwrap();
        assert_eq!(so.crates[0].cells.iter().copied().max(), Some(5));
        let c = convert(&so, &r, 4096);
        assert_clean(&c.mesh);
        assert_eq!(c.mesh.faces.len(), crate_triangles(&so.crates[0]));
        assert_eq!(colours(&c.mesh), BTreeSet::from([[255, 0, 0], [0, 255, 0], [0, 0, 255]]));
        // a budget below the cuboid's own triangles leaves it whole
        assert_eq!(convert(&so, &r, 8).mesh.faces.len(), crate_triangles(&so.crates[0]));
    }

    #[test]
    fn crates_at_other_sizes_and_angles_pass_the_gate() {
        // (picture size, box width x depth x height, yaw, pitch, near corner): cells of 1.5 and 4 sprite
        // pixels, the other side turned to the camera, a flat wide box and a tall one
        let cases = [
            (48, [18.0, 12.0, 10.0], 25.0, 30.0, (22.0, 26.0)),
            (48, [14.0, 16.0, 16.0], 62.0, 40.0, (25.0, 24.0)),
            (128, [60.0, 40.0, 30.0], 55.0, 30.0, (60.0, 66.0)),
            (128, [36.0, 36.0, 56.0], 20.0, 45.0, (68.0, 60.0)),
        ];
        for (size, dims, yaw, pitch, near) in cases {
            let (s, _, _) = crate::stage0::test_crate_drawing(size, dims, yaw, pitch, near);
            for cells in ["", r#","cells":4"#] {
                let r = rc(1, "", &format!(r#"{{"name":"p","rest":true,"recipe":"crate"{cells}}}"#));
                let so = build(&s, &r).unwrap_or_else(|e| panic!("{size} px yaw {yaw}: {e}"));
                let c = convert(&so, &r, 4096);
                assert_clean(&c.mesh);
                let sc = crate::spritegate::sprite_match(&uwr_mesh(&c, &so), &s);
                assert!(sc.silhouette >= 0.97 && sc.colour <= 20.0, "{size} px yaw {yaw} {cells}: {sc:?}");
                assert!(crate::spritegate::gate(&sc).is_ok());
            }
        }
    }

    #[test]
    fn crate_stands_up_level_after_the_gate() {
        let (s, _, _) = crate::stage0::test_crate_sprite();
        let r = rc(1, "", r#"{"name":"p","rest":true,"recipe":"crate","cells":4}"#);
        let so = build(&s, &r).unwrap();
        let posed = convert(&so, &r, 4096);
        let (plo, phi) = crate::out_obj::bounds(&posed.mesh);
        let faces = posed.mesh.faces.len();
        let c = stand_up(posed, &so);
        assert_eq!(c.mesh.faces.len(), faces);
        assert_clean(&c.mesh);
        // an upright cuboid on the axes: 28 wide, 24 deep (the side turned more to the camera is the
        // front), 20 high, and every vertex on one of its six planes
        let (lo, hi) = crate::out_obj::bounds(&c.mesh);
        let size: Vec<f64> = (0..3).map(|a| hi[a] - lo[a]).collect();
        for (got, want) in size.iter().zip([28.0, 24.0, 20.0]) {
            assert!((got - want).abs() < 1.5, "size {size:?}");
        }
        assert!(c.mesh.verts.iter().all(|p| (0..3).any(|a| (p[a] - lo[a]).abs() < 1e-6 || (p[a] - hi[a]).abs() < 1e-6)));
        // the lid is red and on top: faces at the highest z are red, the front (lowest y) is not
        let at = |a: usize, v: f64| -> BTreeSet<[u8; 3]> {
            c.mesh.faces.iter().filter(|f| f.v.iter().all(|&i| (c.mesh.verts[i as usize][a] - v).abs() < 1e-6)).map(|f| f.colour).collect()
        };
        assert_eq!(at(2, hi[2]), BTreeSet::from([[255, 0, 0]]));
        assert_eq!(at(1, lo[1]).len(), 1);
        assert!(!at(1, lo[1]).contains(&[255, 0, 0]));
        // same place: lowest point and centres kept
        assert!((lo[2] - plo[2]).abs() < 1e-9 && ((lo[0] + hi[0]) - (plo[0] + phi[0])).abs() < 1e-9);
        // a solid that is not a crate is not turned
        let s2 = sp(&["rr", "rr"]);
        let r2 = rc(4, "", r#"{"name":"p","rest":true,"recipe":"slab","thickness":1}"#);
        let so2 = build(&s2, &r2).unwrap();
        let a = convert(&so2, &r2, 4096);
        let before = a.mesh.verts.clone();
        assert_eq!(stand_up(a, &so2).mesh.verts, before);
    }

    #[test]
    fn stand_up_turn_matches_stand_up() {
        let (s, _, _) = crate::stage0::test_crate_sprite();
        let part = |extra: &str| format!(r#"{{"name":"p","rest":true,"recipe":"crate"{extra}}}"#);
        // plain and with colour cells: the turn must be the same rigid turn stand_up applies
        for extra in ["", r#","cells":4"#] {
            let r = rc(1, "", &part(extra));
            let so = build(&s, &r).unwrap();
            let (rot, shift) = stand_up_turn(&so).expect("a lone crate turns");
            let a = convert(&so, &r, 4096);
            let before = a.mesh.verts.clone();
            let stood = stand_up(a, &so);
            let hand: Vec<[f64; 3]> = before
                .iter()
                .map(|p| {
                    let q = [0, 1, 2].map(|i| (0..3).map(|c| rot[i][c] * p[c]).sum::<f64>());
                    [q[0] + shift[0], q[1] + shift[1], q[2] + shift[2]]
                })
                .collect();
            assert_eq!(stood.mesh.verts.len(), hand.len(), "{extra}");
            for (i, (want, got)) in hand.iter().zip(stood.mesh.verts.iter()).enumerate() {
                for c in 0..3 {
                    assert!(
                        (want[c] - got[c]).abs() < 1e-9,
                        "vertex {i} axis {c}: stand_up {got:?} turn {want:?} ({extra})"
                    );
                }
            }
        }
    }

    #[test]
    fn part_colours_only() {
        let s = sp(&["aca...", "acaggh", ".cahgg"]);
        let parts = r#"{"name":"l","colours":["640000","c80000"],"recipe":"blade","spine":1.0,"edge":0.3},
                       {"name":"r","colours":["00ff00","00a000"],"recipe":"box","depth":1.5}"#;
        let r = rc(3, "", parts);
        let so = build(&s, &r).unwrap();
        assert_eq!(so.parts.len(), 2);
        let c = convert(&so, &r, 4096);
        assert_clean(&c.mesh);
        assert_eq!(colours(&c.mesh), BTreeSet::from([so.parts[0].colour, so.parts[1].colour]));
        assert_eq!(BTreeSet::from([so.parts[0].colour, so.parts[1].colour]), BTreeSet::from([[100, 0, 0], [0, 255, 0]]));
    }

    #[test]
    fn gradient_stays_on_ramp() {
        let s = sp(&["aaaacccc", "aaaacccc", "aaaacccc"]);
        let r = rc(4, r#","colour":"gradient""#, SLAB2);
        let so = build(&s, &r).unwrap();
        let g = so.parts[0].gradient.clone().expect("gradient");
        let c = convert(&so, &r, 200);
        assert_clean(&c.mesh);
        let got = colours(&c.mesh);
        assert!(got.len() >= 2, "{got:?}");
        let ramp: BTreeSet<[u8; 3]> = (0..=15)
            .map(|k| [0, 1, 2].map(|i| (g.lo[i] as f64 + (g.hi[i] as f64 - g.lo[i] as f64) * k as f64 / 15.0).round() as u8))
            .collect();
        for col in &got {
            assert!(ramp.contains(col), "{col:?} is not on the ramp {ramp:?}");
        }
        // part mode on the same solid: the part colour only
        assert_eq!(face_colour(&so.parts[0], ColourMode::Part, [0.0; 3], 4), so.parts[0].colour);
    }

    #[test]
    fn bodies_rest_on_floor() {
        // outline kept: each body is 9 px (1-px bodies would be stray pieces)
        let s = sp(&["kkk.kkk.kkk", "krk.krk.krk", "kkk.kkk.kkk"]);
        let r = rc(2, r#","pieces":"separate","outline":"keep""#, r#"{"name":"p","rest":true,"recipe":"slab","thickness":1}"#);
        let so = build(&s, &r).unwrap();
        let c = convert(&so, &r, 4096);
        assert_eq!(c.bodies, 3);
        assert_clean(&c.mesh);
        assert_eq!(meshcheck(&c.mesh).pieces, 3);
        assert!(c.rest_ok.is_ok(), "{:?}", c.rest_ok);
        // the same mesh before the shift
        let sm = prepare(&so, &r, &[4096]);
        let lm = &sm.get(4096).1;
        assert_eq!(lm.verts.len(), c.mesh.verts.len());
        let vb = vertex_bodies(lm, &sm.pairs);
        assert_eq!(vb.iter().copied().collect::<BTreeSet<u16>>(), BTreeSet::from([1, 2, 3]));
        let alpha = r.floor_deg.to_radians();
        let z0 = c.mesh.verts.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
        let mw = body_min_w(&c.mesh.verts, &vb, 3, z0, so.y_mid, alpha);
        for b in 1..=3 {
            assert!(mw[b].abs() <= 1e-6, "body {b} min w {}", mw[b]);
            // x/z bounds of the body unchanged
            let bnd = |vs: &[[f64; 3]]| {
                let mut lo = [f64::INFINITY; 2];
                let mut hi = [f64::NEG_INFINITY; 2];
                for (p, &vbb) in vs.iter().zip(&vb) {
                    if vbb as usize == b {
                        for (k, a) in [0, 2].into_iter().enumerate() {
                            lo[k] = lo[k].min(p[a]);
                            hi[k] = hi[k].max(p[a]);
                        }
                    }
                }
                (lo, hi)
            };
            assert_eq!(bnd(&c.mesh.verts), bnd(&lm.verts), "body {b}");
        }
        for (a, b) in c.mesh.verts.iter().zip(&lm.verts) {
            assert_eq!((a[0], a[2]), (b[0], b[2]));
        }
    }

    #[test]
    fn corner_contact_is_reported() {
        let sep = r#","pieces":"separate""#;
        // two 2x2 blocks touching at a pixel corner, depth 3 px: the shared corner edge runs along y
        let s = sp(&["rr..", "rr..", "..rr", "..rr"]);
        for shape in [r#""slab","thickness":3"#, r#""box","depth":3"#] {
            let r = rc(4, sep, &format!(r#"{{"name":"p","rest":true,"recipe":{shape}}}"#));
            let c = convert(&build(&s, &r).unwrap(), &r, 4096);
            let e = c.rest_ok.expect_err(shape);
            assert!(e.contains("touch"), "{e}");
            assert!(e.starts_with("bodies 1 and 2 touch"), "{e}");
        }
        // equal resting shifts (one part pushed back 2 px, floor 45 degrees)
        let s = sp(&["aa..", "aa..", "..cc", "..cc"]);
        let parts = r#"{"name":"a","colours":["640000"],"recipe":"slab","thickness":2,"shift":2},
                       {"name":"c","colours":["c80000"],"recipe":"slab","thickness":2}"#;
        let r = rc(4, &format!(r#"{sep},"floor_deg":45"#), parts);
        let c = convert(&build(&s, &r).unwrap(), &r, 4096);
        let e = c.rest_ok.expect_err("equal shifts");
        assert!(e.contains("touch"), "{e}");
        // the same sprites apart by a transparent row: no contact, both on the rest plane
        let s = sp(&["rr...", "rr...", ".....", "...rr", "...rr"]);
        let r = rc(4, sep, r#"{"name":"p","rest":true,"recipe":"slab","thickness":3}"#);
        let c = convert(&build(&s, &r).unwrap(), &r, 4096);
        assert!(c.rest_ok.is_ok(), "{:?}", c.rest_ok);
        // side by side apart by a transparent column: both on the floor, no contact
        let s = sp(&["rr.rr", "rr.rr"]);
        let c = convert(&build(&s, &r).unwrap(), &r, 4096);
        assert!(c.rest_ok.is_ok(), "{:?}", c.rest_ok);
    }

    /// Axis-aligned box [lo, hi] as 12 triangles (outward winding), appended to `m`.
    fn tri_box(m: &mut Mesh, lo: [f64; 3], hi: [f64; 3]) {
        let v: Vec<u32> = (0..8)
            .map(|i| m.add_vert([0, 1, 2].map(|k| if i >> k & 1 == 1 { hi[k] } else { lo[k] })))
            .collect();
        // corner index bits: x = 1, y = 2, z = 4
        for q in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
            m.add_face(vec![v[q[0]], v[q[1]], v[q[2]]], [9, 9, 9]);
            m.add_face(vec![v[q[0]], v[q[2]], v[q[3]]], [9, 9, 9]);
        }
    }

    #[test]
    fn support_stacks() {
        let body_of = |n: &[usize]| -> Vec<u16> {
            // n[k] = vertex count of body k + 1, in the order the boxes were added
            n.iter().enumerate().flat_map(|(k, &c)| std::iter::repeat_n(k as u16 + 1, c)).collect()
        };
        // floor_deg 0 makes the rest plane the horizontal floor z = z0 (scale 4: 1 px = 4 voxels)
        let sup = |m: &Mesh, vb: &[u16], n: usize| supported(m, vb, n, 4, 0.0, 0.0);
        // a box on the plane with a smaller box resting on it (0.25 voxel gap): supported
        let mut m = Mesh::default();
        tri_box(&mut m, [0.0, 0.0, 0.0], [8.0, 8.0, 8.0]);
        tri_box(&mut m, [2.0, 2.0, 8.25], [6.0, 6.0, 12.0]);
        let vb = body_of(&[8, 8]);
        assert_eq!(sup(&m, &vb, 2), Ok(()));
        // 3 voxels up: still within 1 px of the lower box
        let mut m = Mesh::default();
        tri_box(&mut m, [0.0, 0.0, 0.0], [8.0, 8.0, 8.0]);
        tri_box(&mut m, [2.0, 2.0, 11.0], [6.0, 6.0, 14.0]);
        assert_eq!(sup(&m, &vb, 2), Ok(()));
        // 6 voxels up (1.5 px): nothing under it
        let mut m = Mesh::default();
        tri_box(&mut m, [0.0, 0.0, 0.0], [8.0, 8.0, 8.0]);
        tri_box(&mut m, [2.0, 2.0, 14.0], [6.0, 6.0, 16.0]);
        assert_eq!(sup(&m, &vb, 2), Err("body 2 floats: nothing under it (3.5 px above the rest plane)".into()));
        // a three-high stack listed top first: needs the fixed point (body 1 rests on 2, 2 on 3)
        let mut m = Mesh::default();
        tri_box(&mut m, [3.0, 3.0, 18.0], [5.0, 5.0, 20.0]);
        tri_box(&mut m, [2.0, 2.0, 10.0], [6.0, 6.0, 16.0]);
        tri_box(&mut m, [0.0, 0.0, 0.0], [8.0, 8.0, 8.0]);
        let vb3 = body_of(&[8, 8, 8]);
        assert_eq!(sup(&m, &vb3, 3), Ok(()));
        // two boxes side by side on the plane
        let mut m = Mesh::default();
        tri_box(&mut m, [0.0, 0.0, 0.0], [4.0, 4.0, 4.0]);
        tri_box(&mut m, [9.0, 0.0, 0.25], [12.0, 4.0, 3.0]);
        assert_eq!(sup(&m, &vb, 2), Ok(()));
    }

    #[test]
    fn rest_plane_counts_as_support() {
        // a block and a piece drawn 2 px higher, apart: rest puts both on the 58 degree plane
        let s = sp(&["rr.....", "rr.....", "rr.....", ".......", ".......", "...rrrr", "...rrrr"]);
        let r = rc(4, r#","pieces":"separate""#, r#"{"name":"p","rest":true,"recipe":"slab","thickness":1}"#);
        let c = convert(&build(&s, &r).unwrap(), &r, 4096);
        assert!(c.rest_ok.is_ok(), "{:?}", c.rest_ok);
    }

    #[test]
    fn stray_is_relative_to_the_largest_body() {
        let sep = r#","pieces":"separate""#;
        let parts = r#"{"name":"p","rest":true,"recipe":"slab","thickness":1}"#;
        let rest_of = |rows: &[&str]| {
            let r = rc(4, sep, parts);
            let so = build(&sp(rows), &r).unwrap();
            (so.body_px.iter().map(|(n, _)| *n).collect::<Vec<_>>(), convert(&so, &r, 4096).rest_ok)
        };
        // six equal 1-px bodies: real pieces
        let (px, ok) = rest_of(&["r.r.r.r.r.r"]);
        assert_eq!(px, vec![1; 6]);
        assert!(ok.is_ok(), "{ok:?}");
        // a 1-px body beside a 20-px body: stray
        let (px, e) = rest_of(&["r.rrrrr", "..rrrrr", "..rrrrr", "..rrrrr"]);
        assert_eq!(px, vec![1, 20]);
        assert_eq!(e.unwrap_err(), r#"body 1 is a stray 1-px piece: drop its region with "drop": [1]"#);
        // a 3-px body beside a 10-px body: 3 is not under 10 / 4
        let (px, ok) = rest_of(&["r.rrrrr", "r.rrrrr", "r......"]);
        assert_eq!(px, vec![3, 10]);
        assert!(ok.is_ok(), "{ok:?}");
    }

    #[test]
    fn stray_piece_is_reported() {
        let s = sp(&["g......", ".......", "rrrrrrr", "rrrrrrr"]);
        let parts = r#"{"name":"p","rest":true,"recipe":"slab","thickness":1}"#;
        let r = rc(4, r#","pieces":"separate""#, parts);
        let so = build(&s, &r).unwrap();
        assert_eq!(so.body_px, vec![(1, vec![1]), (14, vec![2])]);
        let e = convert(&so, &r, 4096).rest_ok.unwrap_err();
        assert_eq!(e, r#"body 1 is a stray 1-px piece: drop its region with "drop": [1]"#);
        // dropped: one body, nothing stray, the dropped pixel is background for the front check
        let r = rc(4, r#","pieces":"separate","drop":[1]"#, parts);
        let so = build(&s, &r).unwrap();
        assert_eq!((so.bodies, so.px_part[0], so.dropped[0]), (1, 0, true));
        let m = crate::sprite::region_map(&s, r.outline).unwrap();
        crate::stage0::front_ok(&so, &s, &m).unwrap();
        assert!(convert(&so, &r, 4096).rest_ok.is_ok());
    }

    #[test]
    fn point_triangle_distance() {
        let (a, b, c) = ([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]);
        for (p, want) in [
            ([0.5, 0.5, 1.0], 1.0),   // over the face
            ([-1.0, -1.0, 0.0], 2.0), // corner a
            ([3.0, 0.0, 0.0], 1.0),   // corner b
            ([1.0, -2.0, 0.0], 4.0),  // edge ab
            ([2.0, 2.0, 0.0], 2.0),   // edge bc
            ([-3.0, 1.0, 0.0], 9.0),  // edge ca
        ] {
            assert!((point_tri_dist2(p, a, b, c) - want).abs() < 1e-12, "{p:?}");
        }
    }

    #[test]
    fn convert_deterministic() {
        let (so, r) = plank();
        let a = convert(&so, &r, 200);
        let b = convert(&so, &r, 200);
        assert_eq!(a.mesh.verts, b.mesh.verts);
        let fa: Vec<(Vec<u32>, [u8; 3])> = a.mesh.faces.iter().map(|f| (f.v.clone(), f.colour)).collect();
        let fb: Vec<(Vec<u32>, [u8; 3])> = b.mesh.faces.iter().map(|f| (f.v.clone(), f.colour)).collect();
        assert_eq!(fa, fb);
    }

    #[test]
    fn prepared_ladder_as_single_converts() {
        let s = sp(&["...rr...", "..rrrr..", ".rrrrrr.", "rrrrrrrr", ".rrrrrr.", "..rrrr..", "...rr..."]);
        let r = rc(4, "", SLAB2);
        let so = build(&s, &r).unwrap();
        let ladder = [6, 12, 24, 48, 96, 192, 384, 768, 4096];
        let prep = prepare(&so, &r, &ladder);
        let key = |c: &Converted| (c.mesh.verts.clone(), c.mesh.faces.iter().map(|f| (f.v.clone(), f.colour)).collect::<Vec<_>>(), c.reached);
        let single: Vec<_> = ladder.iter().map(|&b| key(&convert(&so, &r, b))).collect();
        for (i, &b) in ladder.iter().enumerate() {
            assert!(key(&prep.convert(&so, &r, b)) == single[i], "budget {b}");
            // final: no bigger budget changes the mesh, and it is within the budget
            let same_above = single[i..].iter().all(|s| *s == single[i]);
            assert_eq!(prep.final_at(b), same_above && single[i].2 <= b, "budget {b}");
        }
        assert!(single[0].2 > 6 && !prep.final_at(6));
        assert!(single[2] != single[3]);
        assert!(prep.final_at(4096));
    }
}
