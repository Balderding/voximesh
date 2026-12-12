#![allow(dead_code)]
use crate::mesh::Mesh;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckReport {
    pub open_edges: usize,
    pub nonmanifold_edges: usize,
    pub triangles: usize,
    pub pieces: usize,
}

pub const MAX_TRIANGLES: usize = 4096;

fn find(p: &mut [usize], mut x: usize) -> usize {
    while p[x] != x {
        p[x] = p[p[x]];
        x = p[x];
    }
    x
}

/// Checks the triangulated mesh. Edges are counted by vertex index pairs.
pub fn meshcheck(m: &Mesh) -> CheckReport {
    let t = m.triangulated();
    let tris = t.faces.len();
    let mut edges: BTreeMap<(u32, u32), usize> = BTreeMap::new();
    let mut parent: Vec<usize> = (0..tris).collect();
    let mut first: BTreeMap<(u32, u32), usize> = BTreeMap::new();
    for (ti, f) in t.faces.iter().enumerate() {
        for k in 0..3 {
            let a = f.v[k];
            let b = f.v[(k + 1) % 3];
            let key = if a < b { (a, b) } else { (b, a) };
            *edges.entry(key).or_insert(0) += 1;
            match first.get(&key) {
                Some(&o) => {
                    let (ra, rb) = (find(&mut parent, o), find(&mut parent, ti));
                    if ra != rb {
                        parent[ra.max(rb)] = ra.min(rb);
                    }
                }
                None => {
                    first.insert(key, ti);
                }
            }
        }
    }
    let pieces = (0..tris).filter(|&i| find(&mut parent, i) == i).count();
    CheckReport {
        open_edges: edges.values().filter(|&&c| c == 1).count(),
        nonmanifold_edges: edges.values().filter(|&&c| c > 2).count(),
        triangles: tris,
        pieces,
    }
}

impl CheckReport {
    /// uwr gates: 0 open edges, 0 non-manifold edges, <= 4096 triangles, one connected piece.
    pub fn uwr_ok(&self) -> Result<(), String> {
        let mut bad: Vec<String> = Vec::new();
        if self.open_edges != 0 {
            bad.push(format!("open edges {}", self.open_edges));
        }
        if self.nonmanifold_edges != 0 {
            bad.push(format!("non-manifold edges {}", self.nonmanifold_edges));
        }
        if self.triangles > MAX_TRIANGLES {
            bad.push(format!("{} triangles > {}", self.triangles, MAX_TRIANGLES));
        }
        if self.pieces != 1 {
            bad.push(format!("{} pieces (need 1)", self.pieces));
        }
        if bad.is_empty() { Ok(()) } else { Err(bad.join("; ")) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::tests::{cube, cube_missing_top, tjunction_box};

    #[test]
    fn cube_passes() {
        let r = meshcheck(&cube(0.0));
        assert_eq!(r, CheckReport { open_edges: 0, nonmanifold_edges: 0, triangles: 12, pieces: 1 });
        assert!(r.uwr_ok().is_ok());
    }

    #[test]
    fn missing_face_is_open() {
        let r = meshcheck(&cube_missing_top());
        assert_eq!(r.open_edges, 4);
        assert!(r.uwr_ok().unwrap_err().contains("open edges 4"));
    }

    #[test]
    fn tjunction_closed_after_weld() {
        let mut m = tjunction_box();
        assert!(meshcheck(&m).open_edges > 0);
        m.weld_tjunctions();
        let r = meshcheck(&m);
        assert_eq!(r.open_edges, 0);
        assert_eq!(r.nonmanifold_edges, 0);
    }

    #[test]
    fn over_budget() {
        let r = CheckReport { open_edges: 0, nonmanifold_edges: 0, triangles: 4097, pieces: 1 };
        assert!(r.uwr_ok().unwrap_err().contains("4097 triangles > 4096"));
    }

    #[test]
    fn two_pieces() {
        let mut m = cube(0.0);
        let b = cube(5.0);
        let off = m.verts.len() as u32;
        m.verts.extend(b.verts.iter().copied());
        for f in &b.faces {
            m.faces.push(crate::mesh::Face { v: f.v.iter().map(|i| i + off).collect(), colour: f.colour });
        }
        let r = meshcheck(&m);
        assert_eq!(r.pieces, 2);
        assert!(r.uwr_ok().unwrap_err().contains("2 pieces"));
    }
}
