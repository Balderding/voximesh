use std::collections::BTreeMap;

/// Planar polygon, counter-clockwise seen from outside. Faces must be convex (the
/// centre fan and the fan from vertex 0 flip triangles on concave polygons).
#[derive(Debug, Clone)]
pub struct Face {
    pub v: Vec<u32>,
    pub colour: [u8; 3],
}

#[derive(Debug, Clone, Default)]
pub struct Mesh {
    pub verts: Vec<[f64; 3]>,
    pub faces: Vec<Face>,
    /// weld key (position x1024, tag) -> vertex index
    index: BTreeMap<([i64; 3], u32), u32>,
}

/// Triangle mesh with one label per triangle, CCW from outside.
#[derive(Debug, Clone, Default)]
pub struct LabeledMesh {
    pub verts: Vec<[f64; 3]>,
    pub tris: Vec<[u32; 3]>,
    pub label: Vec<u16>,
}

impl LabeledMesh {
    /// One face per triangle, colour from label + centroid; vertices copied 1:1, no welding.
    pub fn to_mesh(&self, colour: impl Fn(u16, [f64; 3]) -> [u8; 3]) -> Mesh {
        let mut m = Mesh::default();
        m.verts = self.verts.clone();
        for (t, &l) in self.tris.iter().zip(&self.label) {
            let mut c = [0.0; 3];
            for &i in t {
                for k in 0..3 {
                    c[k] += self.verts[i as usize][k] / 3.0;
                }
            }
            m.faces.push(Face { v: t.to_vec(), colour: colour(l, c) });
        }
        m
    }
}

const SCALE: f64 = 1024.0;
const EPS: f64 = 1e-9;

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

impl Mesh {
    #[cfg(test)]
    pub fn add_vert(&mut self, p: [f64; 3]) -> u32 {
        self.add_vert_tagged(p, 0)
    }

    /// Weld key is (position scaled by 1024, tag): same position with another tag stays separate.
    pub fn add_vert_tagged(&mut self, p: [f64; 3], tag: u32) -> u32 {
        let key = [
            (p[0] * SCALE).round() as i64,
            (p[1] * SCALE).round() as i64,
            (p[2] * SCALE).round() as i64,
        ];
        if let Some(&i) = self.index.get(&(key, tag)) {
            return i;
        }
        let i = self.verts.len() as u32;
        self.verts.push(p);
        self.index.insert((key, tag), i);
        i
    }

    pub fn add_face(&mut self, v: Vec<u32>, colour: [u8; 3]) {
        self.faces.push(Face { v, colour });
    }

    /// Insert into every face edge each mesh vertex lying strictly inside it (collinear within 1e-9),
    /// ordered along the edge. Deterministic: vertices are visited in index order.
    pub fn weld_tjunctions(&mut self) {
        let verts = self.verts.clone();
        let mut by_x: Vec<(f64, u32)> = verts.iter().enumerate().map(|(i, p)| (p[0], i as u32)).collect();
        by_x.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap().then(a.1.cmp(&b.1)));
        for fi in 0..self.faces.len() {
            let old = self.faces[fi].v.clone();
            let n = old.len();
            let mut out: Vec<u32> = Vec::with_capacity(n);
            for k in 0..n {
                let a = old[k];
                let b = old[(k + 1) % n];
                out.push(a);
                let pa = verts[a as usize];
                let pb = verts[b as usize];
                let d = sub(pb, pa);
                let len2 = dot(d, d);
                if len2 <= EPS * EPS {
                    continue;
                }
                let len = len2.sqrt();
                let mut inside: Vec<(f64, u32)> = Vec::new();
                let lo = [pa[0].min(pb[0]) - EPS, pa[1].min(pb[1]) - EPS, pa[2].min(pb[2]) - EPS];
                let hi = [pa[0].max(pb[0]) + EPS, pa[1].max(pb[1]) + EPS, pa[2].max(pb[2]) + EPS];
                let start = by_x.partition_point(|&(x, _)| x < lo[0]);
                for &(x, i) in &by_x[start..] {
                    if x > hi[0] {
                        break;
                    }
                    if i == a || i == b {
                        continue;
                    }
                    let p = verts[i as usize];
                    if p[1] < lo[1] || p[1] > hi[1] || p[2] < lo[2] || p[2] > hi[2] {
                        continue;
                    }
                    let w = sub(p, pa);
                    let c = cross(d, w);
                    let dist = dot(c, c).sqrt() / len;
                    if dist > EPS {
                        continue;
                    }
                    let t = dot(w, d) / len2;
                    if t * len > EPS && (1.0 - t) * len > EPS {
                        inside.push((t, i));
                    }
                }
                inside.sort_by(|x, y| x.0.partial_cmp(&y.0).unwrap().then(x.1.cmp(&y.1)));
                out.extend(inside.into_iter().map(|(_, i)| i));
            }
            self.faces[fi].v = out;
        }
    }

    /// True when some vertex of the polygon lies on the straight line between its neighbours.
    fn has_collinear(&self, f: &Face) -> bool {
        let n = f.v.len();
        (0..n).any(|i| {
            let p = self.verts[f.v[(i + n - 1) % n] as usize];
            let c = self.verts[f.v[i] as usize];
            let q = self.verts[f.v[(i + 1) % n] as usize];
            let u = sub(c, p);
            let w = sub(q, c);
            let cr = cross(u, w);
            dot(cr, cr).sqrt() <= EPS * (dot(u, u).sqrt() * dot(w, w).sqrt()).max(1.0)
        })
    }

    pub fn triangulated(&self) -> Mesh {
        let mut m = Mesh { verts: self.verts.clone(), faces: Vec::new(), index: BTreeMap::new() };
        for f in &self.faces {
            let n = f.v.len();
            if n < 3 {
                continue;
            }
            let first = m.faces.len();
            if n > 3 && self.has_collinear(f) {
                let mut c = [0.0; 3];
                for &i in &f.v {
                    for k in 0..3 {
                        c[k] += self.verts[i as usize][k] / n as f64;
                    }
                }
                let ci = m.verts.len() as u32;
                m.verts.push(c);
                for k in 0..n {
                    m.faces.push(Face { v: vec![ci, f.v[k], f.v[(k + 1) % n]], colour: f.colour });
                }
            } else {
                for k in 1..n - 1 {
                    m.faces.push(Face { v: vec![f.v[0], f.v[k], f.v[k + 1]], colour: f.colour });
                }
            }
            #[cfg(debug_assertions)]
            {
                let fnorm = self.newell(&f.v);
                for t in &m.faces[first..] {
                    let p = |i: u32| m.verts[i as usize];
                    let tn = cross(sub(p(t.v[1]), p(t.v[0])), sub(p(t.v[2]), p(t.v[0])));
                    debug_assert!(dot(tn, fnorm) > 0.0, "fan triangle flips or is degenerate: faces must be convex");
                }
            }
            let _ = first;
        }
        m
    }

    /// Newell normal (unnormalised) of a polygon given by vertex indices.
    pub fn newell(&self, v: &[u32]) -> [f64; 3] {
        let mut n = [0.0; 3];
        for k in 0..v.len() {
            let p = self.verts[v[k] as usize];
            let q = self.verts[v[(k + 1) % v.len()] as usize];
            n[0] += (p[1] - q[1]) * (p[2] + q[2]);
            n[1] += (p[2] - q[2]) * (p[0] + q[0]);
            n[2] += (p[0] - q[0]) * (p[1] + q[1]);
        }
        n
    }

    /// Copy every vertex and face 1:1 with each position mapped through `f`; vertex identity
    /// (including tags) is kept, nothing is re-welded.
    pub fn map_verts(&self, f: impl Fn([f64; 3]) -> [f64; 3]) -> Mesh {
        let verts: Vec<[f64; 3]> = self.verts.iter().map(|&p| f(p)).collect();
        let mut index = BTreeMap::new();
        for (&(_, tag), &i) in &self.index {
            let p = verts[i as usize];
            let key = [(p[0] * SCALE).round() as i64, (p[1] * SCALE).round() as i64, (p[2] * SCALE).round() as i64];
            index.insert((key, tag), i);
        }
        Mesh { verts, faces: self.faces.clone(), index }
    }

    pub fn tri_count(&self) -> usize {
        self.faces
            .iter()
            .map(|f| {
                let n = f.v.len();
                if n < 3 {
                    0
                } else if n > 3 && self.has_collinear(f) {
                    n
                } else {
                    n - 2
                }
            })
            .sum()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const C: [u8; 3] = [200, 100, 50];

    /// Box [x0,x1]x[0,1]x[0,1] built from quads given as corner lists (CCW from outside).
    fn quad(m: &mut Mesh, p: [[f64; 3]; 4]) {
        let v = p.iter().map(|q| m.add_vert(*q)).collect();
        m.add_face(v, C);
    }

    fn cube_faces(m: &mut Mesh, o: f64, with_top: bool) {
        let p = |x: f64, y: f64, z: f64| [o + x, y, z];
        quad(m, [p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.)]); // bottom z=0
        if with_top {
            quad(m, [p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)]);
        }
        quad(m, [p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.)]); // y=0
        quad(m, [p(0., 1., 0.), p(0., 1., 1.), p(1., 1., 1.), p(1., 1., 0.)]); // y=1
        quad(m, [p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.), p(0., 1., 0.)]); // x=0
        quad(m, [p(1., 0., 0.), p(1., 1., 0.), p(1., 1., 1.), p(1., 0., 1.)]); // x=1
    }

    pub fn cube(o: f64) -> Mesh {
        let mut m = Mesh::default();
        cube_faces(&mut m, o, true);
        m
    }

    pub fn cube_missing_top() -> Mesh {
        let mut m = Mesh::default();
        cube_faces(&mut m, 0.0, false);
        m
    }

    /// 2x1x1 box: top one 2x1 quad, bottom two 1x1 quads, sides split to match.
    pub fn tjunction_box() -> Mesh {
        let mut m = Mesh::default();
        let p = |x: f64, y: f64, z: f64| [x, y, z];
        // bottom (z=0), two quads, normal -z
        quad(&mut m, [p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.)]);
        quad(&mut m, [p(1., 0., 0.), p(1., 1., 0.), p(2., 1., 0.), p(2., 0., 0.)]);
        // top (z=1), one quad
        quad(&mut m, [p(0., 0., 1.), p(2., 0., 1.), p(2., 1., 1.), p(0., 1., 1.)]);
        // y=0 side, split at x=1
        quad(&mut m, [p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.)]);
        quad(&mut m, [p(1., 0., 0.), p(2., 0., 0.), p(2., 0., 1.), p(1., 0., 1.)]);
        // y=1 side, split at x=1
        quad(&mut m, [p(0., 1., 0.), p(0., 1., 1.), p(1., 1., 1.), p(1., 1., 0.)]);
        quad(&mut m, [p(1., 1., 0.), p(1., 1., 1.), p(2., 1., 1.), p(2., 1., 0.)]);
        // ends
        quad(&mut m, [p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.), p(0., 1., 0.)]);
        quad(&mut m, [p(2., 0., 0.), p(2., 1., 0.), p(2., 1., 1.), p(2., 0., 1.)]);
        m
    }

    #[test]
    fn tagged_verts_stay_separate() {
        let mut m = Mesh::default();
        let a = m.add_vert_tagged([1.0, 2.0, 3.0], 0);
        let b = m.add_vert_tagged([1.0, 2.0, 3.0], 5);
        let c = m.add_vert_tagged([1.0, 2.0, 3.0], 5);
        let d = m.add_vert([1.0, 2.0, 3.0]);
        assert_ne!(a, b);
        assert_eq!(b, c);
        assert_eq!(a, d);
        assert_eq!(m.verts.len(), 2);
    }

    #[test]
    fn map_verts_keeps_identity() {
        let mut m = Mesh::default();
        let a = m.add_vert_tagged([1.0, 2.0, 3.0], 0);
        let b = m.add_vert_tagged([1.0, 2.0, 3.0], 5);
        let c = m.add_vert([4.0, 2.0, 3.0]);
        m.add_face(vec![a, b, c], C);
        let mut t = m.map_verts(|p| [p[0] * 2.0 + 1.0, p[1], p[2]]);
        assert_eq!(t.verts, vec![[3.0, 2.0, 3.0], [3.0, 2.0, 3.0], [9.0, 2.0, 3.0]]);
        assert_eq!(t.faces[0].v, vec![0, 1, 2]);
        assert_eq!(t.add_vert_tagged([3.0, 2.0, 3.0], 5), b);
        assert_eq!(t.add_vert([9.0, 2.0, 3.0]), c);
        assert_eq!(t.verts.len(), 3);
    }

    #[test]
    fn triangulation_counts() {
        let m = tjunction_box();
        // before weld: 9 quads = 18 triangles
        assert_eq!(m.tri_count(), 18);
        let mut w = tjunction_box();
        w.weld_tjunctions();
        let t = w.triangulated();
        assert_eq!(t.faces.len(), w.tri_count());
        assert!(t.faces.iter().all(|f| f.v.len() == 3));
        // top becomes a 6-gon with collinear points: centre fan = 6 triangles; other 8 quads = 16
        assert_eq!(w.tri_count(), 22);
    }

    #[test]
    fn fan_keeps_winding() {
        let mut m = Mesh::default();
        let pts = [[0., 0., 0.], [1., 0., 0.], [2., 0., 0.], [3., 0., 0.], [3., 1., 0.], [0., 1., 0.]];
        let v: Vec<u32> = pts.iter().map(|p| m.add_vert(*p)).collect();
        m.add_face(v.clone(), C);
        let fnorm = m.newell(&v);
        assert!(fnorm[2] > 0.0);
        let t = m.triangulated();
        assert_eq!(t.faces.len(), 6);
        for f in &t.faces {
            let p = |i: u32| t.verts[i as usize];
            let n = cross(sub(p(f.v[1]), p(f.v[0])), sub(p(f.v[2]), p(f.v[0])));
            assert!(n[2] > 1e-9, "non-positive area");
            let (a, b) = (dot(n, fnorm), (dot(n, n) * dot(fnorm, fnorm)).sqrt());
            assert!((a - b).abs() < 1e-9, "normal differs from face normal");
        }
    }

    #[test]
    fn weld_tjunctions_large_is_fast() {
        // 128x128 unit quads on z=0 (normal -z), one big quad at z=1, four big side walls.
        let n = 128usize;
        let mut m = Mesh::default();
        for y in 0..n {
            for x in 0..n {
                let (x, y) = (x as f64, y as f64);
                let v = vec![
                    m.add_vert([x, y, 0.0]),
                    m.add_vert([x, y + 1.0, 0.0]),
                    m.add_vert([x + 1.0, y + 1.0, 0.0]),
                    m.add_vert([x + 1.0, y, 0.0]),
                ];
                m.add_face(v, C);
            }
        }
        let k = n as f64;
        let back = [[0., 0., 1.], [k, 0., 1.], [k, k, 1.], [0., k, 1.]];
        let v: Vec<u32> = back.iter().map(|p| m.add_vert(*p)).collect();
        m.add_face(v, C);
        let corners = [[0., 0.], [k, 0.], [k, k], [0., k]];
        for i in 0..4 {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            let v = vec![
                m.add_vert([a[0], a[1], 0.0]),
                m.add_vert([b[0], b[1], 0.0]),
                m.add_vert([b[0], b[1], 1.0]),
                m.add_vert([a[0], a[1], 1.0]),
            ];
            m.add_face(v, C);
        }
        assert!(m.verts.len() > 16000);
        let t0 = std::time::Instant::now();
        m.weld_tjunctions();
        let el = t0.elapsed().as_secs_f64();
        assert!(el < 2.0, "weld took {el}s");
        let r = crate::check::meshcheck(&m);
        assert_eq!(r.open_edges, 0);
        assert_eq!(r.nonmanifold_edges, 0);
    }
}
