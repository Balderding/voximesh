//! Quad-dominant output for Blender: pairs of adjacent triangles of one colour merge into convex
//! quads. Greedy by quad quality, each triangle used at most once; the rest stay triangles.

use crate::mesh::{Face, Mesh};
use std::collections::BTreeMap;

/// Largest dihedral angle between the two triangles of a quad, degrees.
const MAX_DIHEDRAL_DEG: f64 = 30.0;
/// Largest corner angle of a quad, degrees.
const MAX_CORNER_DEG: f64 = 170.0;

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn len(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

/// Score (max deviation of a corner from 90 degrees, in degrees) of the quad `q` when it is a
/// valid merge: strictly convex in its best-fit plane, every corner <= 170 degrees. None otherwise.
fn quad_score(m: &Mesh, q: &[u32; 4]) -> Option<f64> {
    let p = |i: usize| m.verts[q[i] as usize];
    let n = m.newell(q);
    if len(n) <= 1e-12 {
        return None;
    }
    let mut score: f64 = 0.0;
    for i in 0..4 {
        let (a, b, c) = (p((i + 3) % 4), p(i), p((i + 1) % 4));
        let (u, w) = (sub(a, b), sub(c, b));
        let (lu, lw) = (len(u), len(w));
        if lu <= 1e-12 || lw <= 1e-12 {
            return None;
        }
        // turn at b, seen from outside: positive for a convex corner of a CCW polygon
        if dot(cross(sub(b, a), sub(c, b)), n) <= 1e-12 * lu * lw {
            return None;
        }
        let ang = (dot(u, w) / (lu * lw)).clamp(-1.0, 1.0).acos().to_degrees();
        if ang > MAX_CORNER_DEG {
            return None;
        }
        score = score.max((90.0 - ang).abs());
    }
    Some(score)
}

pub fn tris_to_quads(m: &Mesh) -> Mesh {
    let tri_normal = |f: &Face| {
        let p = |i: u32| m.verts[i as usize];
        cross(sub(p(f.v[1]), p(f.v[0])), sub(p(f.v[2]), p(f.v[0])))
    };
    // undirected edge -> triangles using it
    let mut edges: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    for (ti, f) in m.faces.iter().enumerate() {
        if f.v.len() != 3 {
            continue;
        }
        for k in 0..3 {
            let (a, b) = (f.v[k], f.v[(k + 1) % 3]);
            edges.entry((a.min(b), a.max(b))).or_default().push(ti);
        }
    }
    let cos_max = MAX_DIHEDRAL_DEG.to_radians().cos();
    // (score, min vertex, max vertex, triangle a, triangle b, quad)
    let mut cands: Vec<(f64, u32, u32, usize, usize, [u32; 4])> = Vec::new();
    for (&(lo, hi), ts) in &edges {
        if ts.len() != 2 {
            continue;
        }
        let (ta, tb) = (ts[0], ts[1]);
        let (fa, fb) = (&m.faces[ta], &m.faces[tb]);
        if fa.colour != fb.colour {
            continue;
        }
        let (na, nb) = (tri_normal(fa), tri_normal(fb));
        let (la, lb) = (len(na), len(nb));
        if la <= 1e-12 || lb <= 1e-12 || dot(na, nb) / (la * lb) < cos_max {
            continue;
        }
        // orient: triangle `x` runs u -> v along the shared edge, `y` runs v -> u
        let run = |f: &Face| (0..3).find(|&k| f.v[k] == lo && f.v[(k + 1) % 3] == hi);
        let (x, y, k) = match run(fa) {
            Some(k) => (fa, fb, k),
            None => match run(fb) {
                Some(k) => (fb, fa, k),
                None => continue,
            },
        };
        let (u, v, c) = (x.v[k], x.v[(k + 1) % 3], x.v[(k + 2) % 3]);
        let ky = match (0..3).find(|&j| y.v[j] == v && y.v[(j + 1) % 3] == u) {
            Some(j) => j,
            None => continue,
        };
        let d = y.v[(ky + 2) % 3];
        if d == c {
            continue;
        }
        let q = [u, d, v, c];
        if let Some(s) = quad_score(m, &q) {
            cands.push((s, lo, hi, ta, tb, q));
        }
    }
    cands.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap().then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut merged: Vec<Option<[u32; 4]>> = vec![None; m.faces.len()];
    let mut used = vec![false; m.faces.len()];
    for (_, _, _, ta, tb, q) in cands {
        if used[ta] || used[tb] {
            continue;
        }
        used[ta] = true;
        used[tb] = true;
        merged[ta.min(tb)] = Some(q);
    }
    let mut out = m.clone();
    out.faces.clear();
    for (ti, f) in m.faces.iter().enumerate() {
        match merged[ti] {
            Some(q) => out.faces.push(Face { v: q.to_vec(), colour: f.colour }),
            None if used[ti] => {}
            None => out.faces.push(f.clone()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::meshcheck;
    use crate::dc::{dual_contour, in_band, Occ, OutwardField, SmoothParams};
    use crate::decimate::decimate;

    fn occ(n: usize, f: impl Fn(i32, i32, i32) -> bool) -> Occ {
        let mut label = vec![0u16; n * n * n];
        for z in 0..n {
            for y in 0..n {
                for x in 0..n {
                    label[x + n * (y + n * z)] = f(x as i32, y as i32, z as i32) as u16;
                }
            }
        }
        Occ { w: n, d: n, h: n, label }
    }

    fn decimated(o: &Occ, budget: usize) -> Mesh {
        let mut m = dual_contour(o, &SmoothParams::for_scale(1, 0.5));
        let f = OutwardField::new(o, 1);
        decimate(&mut m, budget, &|v| in_band(o, v, 0.5), &|v| f.get(v));
        m.to_mesh(|_, _| [10, 20, 30])
    }

    fn all_convex(m: &Mesh) -> bool {
        m.faces.iter().filter(|f| f.v.len() == 4).all(|f| quad_score(m, &[f.v[0], f.v[1], f.v[2], f.v[3]]).is_some())
    }

    #[test]
    fn box_six_quads() {
        let o = occ(12, |x, y, z| [x, y, z].iter().all(|c| (1..11).contains(c)));
        let t = decimated(&o, 1000);
        assert_eq!(t.faces.len(), 12);
        let q = tris_to_quads(&t);
        assert_eq!(q.faces.len(), 6);
        assert!(q.faces.iter().all(|f| f.v.len() == 4));
        let r = meshcheck(&q);
        assert_eq!((r.open_edges, r.nonmanifold_edges, r.pieces), (0, 0, 1));
        assert_eq!(r.triangles, 12);
    }

    #[test]
    fn sphere_mostly_quads() {
        let o = occ(16, |x, y, z| {
            let c = |v: i32| v as f64 + 0.5 - 8.0;
            c(x) * c(x) + c(y) * c(y) + c(z) * c(z) <= 36.0
        });
        let t = decimated(&o, 400);
        let q = tris_to_quads(&t);
        let r = meshcheck(&q);
        assert_eq!((r.open_edges, r.nonmanifold_edges), (0, 0), "{r:?}");
        let quads = q.faces.iter().filter(|f| f.v.len() == 4).count();
        println!("SPHERE-QUADS {} tris -> {} faces, {quads} quads", t.faces.len(), q.faces.len());
        // quad-dominant = most of the surface in quads: triangles merged into quads >= 60% of the input
        assert!(quads * 2 * 10 >= t.faces.len() * 6, "{} of {} triangles in quads", quads * 2, t.faces.len());
        assert!(all_convex(&q));
        assert_eq!(q.tri_count(), t.faces.len());
    }

    #[test]
    fn colours_and_creases_stay_apart() {
        let o = occ(12, |x, y, z| [x, y, z].iter().all(|c| (1..11).contains(c)));
        let mut t = decimated(&o, 1000);
        t.faces[0].colour = [1, 2, 3];
        let q = tris_to_quads(&t);
        // the odd triangle cannot merge, so its partner stays a triangle too
        assert_eq!(q.faces.len(), 7);
        assert_eq!(q.faces.iter().filter(|f| f.v.len() == 3).count(), 2);
    }
}
