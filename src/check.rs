use crate::flat::Flat;
use crate::grid::Grid;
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
        self.uwr_ok_pieces(1)
    }

    /// The same gates with `want` connected pieces (the number of bodies).
    pub fn uwr_ok_pieces(&self, want: usize) -> Result<(), String> {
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
        if self.pieces != want {
            bad.push(format!("{} pieces (need {})", self.pieces, want));
        }
        if bad.is_empty() { Ok(()) } else { Err(bad.join("; ")) }
    }
}

/// Front-coverage check (voxel units): for every (x, z) cell, the triangles facing -y that cover
/// its sample point are exactly one with colour `g.colour(px)` when `px` is filled, none when
/// empty; the same for +y (the back). Err lists the first 10 mismatches as `x,z want got`.
pub fn front_matches(m: &Mesh, f: &Flat, g: &Grid) -> Result<(), String> {
    let (w, h) = (g.w, g.h);
    // irrational offset: a sample never lies on an edge of the centre fans
    let (ox, oz) = (0.5 + 1e-4 * 1.41421356, 0.5 + 1e-4 * 1.7320508);
    let t = m.triangulated();
    // per cell: colours of covering -y triangles, and of +y triangles
    let mut front: Vec<Vec<[u8; 3]>> = vec![Vec::new(); w * h];
    let mut back: Vec<Vec<[u8; 3]>> = vec![Vec::new(); w * h];
    for face in &t.faces {
        let n = t.newell(&face.v);
        let (ax, ay, az) = (n[0].abs(), n[1].abs(), n[2].abs());
        if ay <= ax || ay <= az || ay < 1e-12 {
            continue;
        }
        let p: Vec<[f64; 2]> = face.v.iter().map(|&i| [t.verts[i as usize][0], t.verts[i as usize][2]]).collect();
        let lo = |k: usize| p.iter().map(|q| q[k]).fold(f64::MAX, f64::min);
        let hi = |k: usize| p.iter().map(|q| q[k]).fold(f64::MIN, f64::max);
        // cells whose sample (x + ox, z + oz) can lie in the bounding box
        let x0 = ((lo(0) - ox).floor() as i64).max(0);
        let x1 = ((hi(0) - ox).ceil() as i64).min(w as i64 - 1);
        let z0 = ((lo(1) - oz).floor() as i64).max(0);
        let z1 = ((hi(1) - oz).ceil() as i64).min(h as i64 - 1);
        for z in z0..=z1 {
            for x in x0..=x1 {
                let (sx, sz) = (x as f64 + ox, z as f64 + oz);
                let side = |a: [f64; 2], b: [f64; 2]| (b[0] - a[0]) * (sz - a[1]) - (b[1] - a[1]) * (sx - a[0]);
                let (s0, s1, s2) = (side(p[0], p[1]), side(p[1], p[2]), side(p[2], p[0]));
                let inside = (s0 > 0.0 && s1 > 0.0 && s2 > 0.0) || (s0 < 0.0 && s1 < 0.0 && s2 < 0.0);
                if inside {
                    let c = (x as usize) + (z as usize) * w;
                    if n[1] < 0.0 { front[c].push(face.colour) } else { back[c].push(face.colour) }
                }
            }
        }
    }
    let mut bad: Vec<String> = Vec::new();
    let mut total = 0usize;
    for z in 0..h {
        for x in 0..w {
            let c = x + z * w;
            let ci = f.px[c];
            let want: Vec<[u8; 3]> = if ci == 0 { Vec::new() } else { vec![g.colour(ci)] };
            for (side, got) in [("front", &front[c]), ("back", &back[c])] {
                if *got != want {
                    total += 1;
                    if bad.len() < 10 {
                        bad.push(format!("{side} {x},{z} want {want:?} got {got:?}"));
                    }
                }
            }
        }
    }
    if total == 0 { Ok(()) } else { Err(format!("{total} mismatching cells; first {}: {}", bad.len(), bad.join("; "))) }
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
    fn pieces_gate() {
        let r = CheckReport { open_edges: 0, nonmanifold_edges: 0, triangles: 12, pieces: 3 };
        assert!(r.uwr_ok_pieces(3).is_ok());
        assert!(r.uwr_ok().unwrap_err().contains("3 pieces (need 1)"));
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

    fn plate_grid(w: u32, h: u32, ci: impl Fn(u32, u32) -> u8) -> Grid {
        let mut palette = [[0u8; 4]; 256];
        for (i, p) in palette.iter_mut().enumerate() {
            *p = [i as u8, (i as u8).wrapping_mul(3), 255 - i as u8, 255];
        }
        let mut voxels = Vec::new();
        for z in 0..h {
            for x in 0..w {
                let c = ci(x, z);
                if c != 0 {
                    voxels.push([x as u8, 0, z as u8, c]);
                }
            }
        }
        Grid::from_model(&crate::vox::VoxModel { size: [w, 1, h], voxels, palette, warnings: vec![] })
    }

    #[test]
    fn front_matches_plate() {
        let g = plate_grid(4, 1, |x, _| if x < 2 { 3 } else { 7 });
        let f = crate::flat::detect(&g).unwrap();
        assert_eq!(front_matches(&crate::flat::slab(&g, &f), &f, &g), Ok(()));
        let g = plate_grid(5, 5, |x, z| if (x + z) % 3 == 0 { 0 } else if x > z { 7 } else { 3 });
        let f = crate::flat::detect(&g).unwrap();
        assert_eq!(front_matches(&crate::flat::slab(&g, &f), &f, &g), Ok(()));
    }

    #[test]
    fn front_detects_wrong_colour() {
        let g = plate_grid(4, 1, |x, _| if x < 2 { 3 } else { 7 });
        let f = crate::flat::detect(&g).unwrap();
        let mut m = crate::flat::slab(&g, &f);
        let i = (0..m.faces.len()).find(|&i| m.newell(&m.faces[i].v)[1] < 0.0).unwrap();
        m.faces[i].colour = [1, 2, 3];
        assert!(front_matches(&m, &f, &g).unwrap_err().contains("want"));
        // a missing back face is also caught
        let mut m = crate::flat::slab(&g, &f);
        let i = (0..m.faces.len()).find(|&i| m.newell(&m.faces[i].v)[1] > 0.0).unwrap();
        m.faces.remove(i);
        assert!(front_matches(&m, &f, &g).is_err());
    }

    #[test]
    fn every_uwr_item_front_matches() {
        let t0 = std::time::Instant::now();
        let mut files = Vec::new();
        for sub in ["uwr-items", "uwr-runes-x8"] {
            let Some(dir) = crate::testutil::data(sub) else { return };
            let mut v: Vec<_> = std::fs::read_dir(&dir)
                .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
                .map(|e| e.unwrap().path())
                .filter(|p| p.extension().map_or(false, |x| x == "vox"))
                .collect();
            assert!(!v.is_empty(), "{}", dir.display());
            v.sort();
            files.extend(v);
        }
        for p in &files {
            let g = Grid::from_model(&crate::vox::read(p).unwrap());
            let f = crate::flat::detect(&g).unwrap_or_else(|| panic!("not flat: {}", p.display()));
            let m = crate::flat::slab(&g, &f);
            if let Err(e) = front_matches(&m, &f, &g) {
                panic!("{}: {e}", p.display());
            }
        }
        println!("FRONT-TIME {:.2}s for {} files", t0.elapsed().as_secs_f64(), files.len());
    }
}
