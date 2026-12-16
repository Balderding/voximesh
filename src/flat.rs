//! Flat (1- or 2-voxel-thick) models: detection and the closed slab mesh.

use crate::grid::Grid;
use crate::mesh::Mesh;

/// A flat model: every filled (x, z) column fills y0..=y1 with one colour index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flat {
    pub y0: i32,
    /// inclusive
    pub y1: i32,
    /// w*h, row-major in (x, z) (index x + z*w), colour index or 0
    pub px: Vec<u8>,
}

/// Flat when every filled (x, z) column holds one colour index across its filled y cells, all
/// filled cells lie in one y range of depth <= 2, and every filled column fills that whole range.
/// An empty grid is not flat.
pub fn detect(g: &Grid) -> Option<Flat> {
    let (w, d, h) = (g.w as i32, g.d as i32, g.h as i32);
    let (mut y0, mut y1) = (i32::MAX, i32::MIN);
    for z in 0..h {
        for y in 0..d {
            for x in 0..w {
                if g.get(x, y, z) != 0 {
                    y0 = y0.min(y);
                    y1 = y1.max(y);
                }
            }
        }
    }
    if y0 > y1 || y1 - y0 + 1 > 2 {
        return None;
    }
    let mut px = vec![0u8; g.w * g.h];
    for z in 0..h {
        for x in 0..w {
            let ci = g.get(x, y0, z);
            for y in y0..=y1 {
                if g.get(x, y, z) != ci {
                    return None;
                }
            }
            px[(x + z * w) as usize] = ci;
        }
    }
    Some(Flat { y0, y1, px })
}

/// Closed slab in voxel units: front face at y = y0 (normal -y), back at y = y1 + 1 (normal +y),
/// greedy rectangles per colour on both, one wall quad per exposed unit edge. Vertices at a
/// diagonal pinch carry a per-cell tag so every edge has exactly two faces. T-junctions welded.
pub fn slab(g: &Grid, f: &Flat) -> Mesh {
    let (w, h) = (g.w as i32, g.h as i32);
    let at = |x: i32, z: i32| -> u8 {
        if x < 0 || z < 0 || x >= w || z >= h {
            0
        } else {
            f.px[(x + z * w) as usize]
        }
    };
    // Grid corner (cx, cz) is a pinch when exactly two diagonal cells around it are filled.
    let pinch = |cx: i32, cz: i32| -> bool {
        let a = at(cx - 1, cz - 1) != 0;
        let b = at(cx, cz - 1) != 0;
        let c = at(cx - 1, cz) != 0;
        let e = at(cx, cz) != 0;
        a == e && b == c && a != b
    };
    let (ya, yb) = (f.y0 as f64, (f.y1 + 1) as f64);
    let mut m = Mesh::default();
    // Vertex at corner (cx, cz), height y, on a face of cell (x, z).
    let vert = |m: &mut Mesh, cx: i32, y: f64, cz: i32, x: i32, z: i32| -> u32 {
        let tag = if pinch(cx, cz) { 1 + (x + z * w) as u32 } else { 0 };
        m.add_vert_tagged([cx as f64, y, cz as f64], tag)
    };

    // front and back: greedy rectangles per colour
    let mut used = vec![false; f.px.len()];
    for z in 0..h {
        for x in 0..w {
            let ci = at(x, z);
            if ci == 0 || used[(x + z * w) as usize] {
                continue;
            }
            let mut x1 = x + 1;
            while x1 < w && at(x1, z) == ci && !used[(x1 + z * w) as usize] {
                x1 += 1;
            }
            let mut z1 = z + 1;
            while z1 < h && (x..x1).all(|xx| at(xx, z1) == ci && !used[(xx + z1 * w) as usize]) {
                z1 += 1;
            }
            for zz in z..z1 {
                for xx in x..x1 {
                    used[(xx + zz * w) as usize] = true;
                }
            }
            let col = g.colour(ci);
            // corners with the rectangle cell touching each
            let c = [(x, z, x, z), (x1, z, x1 - 1, z), (x1, z1, x1 - 1, z1 - 1), (x, z1, x, z1 - 1)];
            // front, normal -y: (x0,z0) -> (x1,z0) -> (x1,z1) -> (x0,z1)
            let fv: Vec<u32> = c.iter().map(|&(cx, cz, ox, oz)| vert(&mut m, cx, ya, cz, ox, oz)).collect();
            m.add_face(fv, col);
            // back, normal +y: reversed
            let bv: Vec<u32> = c.iter().rev().map(|&(cx, cz, ox, oz)| vert(&mut m, cx, yb, cz, ox, oz)).collect();
            m.add_face(bv, col);
        }
    }

    // walls: one quad per exposed unit edge, CCW from outside
    for z in 0..h {
        for x in 0..w {
            let ci = at(x, z);
            if ci == 0 {
                continue;
            }
            let col = g.colour(ci);
            // (neighbour dx, dz, edge start corner, edge end corner): walking start -> end at
            // y0, then end -> start at y1+1 gives a quad whose normal points to the neighbour.
            let sides = [
                (-1, 0, (x, z + 1), (x, z)),
                (1, 0, (x + 1, z), (x + 1, z + 1)),
                (0, -1, (x, z), (x + 1, z)),
                (0, 1, (x + 1, z + 1), (x, z + 1)),
            ];
            for (dx, dz, s, e) in sides {
                if at(x + dx, z + dz) != 0 {
                    continue;
                }
                let v = vec![
                    vert(&mut m, s.0, ya, s.1, x, z),
                    vert(&mut m, s.0, yb, s.1, x, z),
                    vert(&mut m, e.0, yb, e.1, x, z),
                    vert(&mut m, e.0, ya, e.1, x, z),
                ];
                m.add_face(v, col);
            }
        }
    }
    m.weld_tjunctions();
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{meshcheck, CheckReport};
    use crate::vox::VoxModel;
    use std::collections::BTreeMap;

    const A: u8 = 3;
    const B: u8 = 7;

    fn grid(size: [u32; 3], voxels: &[[u8; 4]]) -> Grid {
        let mut palette = [[0u8; 4]; 256];
        for (i, p) in palette.iter_mut().enumerate() {
            *p = [i as u8, (i as u8).wrapping_mul(3), 255 - i as u8, 255];
        }
        Grid::from_model(&VoxModel { size, voxels: voxels.to_vec(), palette, warnings: vec![] })
    }

    /// Plate of w x h at y = 0 (1 thick) from a closure giving the colour index per (x, z).
    fn plate(w: u32, h: u32, ci: impl Fn(u32, u32) -> u8) -> Grid {
        let mut v = Vec::new();
        for z in 0..h {
            for x in 0..w {
                let c = ci(x, z);
                if c != 0 {
                    v.push([x as u8, 0, z as u8, c]);
                }
            }
        }
        grid([w, 1, h], &v)
    }

    /// Every directed edge appears once and its reverse once (consistent winding).
    fn winding_consistent(m: &Mesh) -> bool {
        let t = m.triangulated();
        let mut e: BTreeMap<(u32, u32), usize> = BTreeMap::new();
        for f in &t.faces {
            for k in 0..3 {
                *e.entry((f.v[k], f.v[(k + 1) % 3])).or_insert(0) += 1;
            }
        }
        e.iter().all(|(&(a, b), &n)| n == 1 && e.get(&(b, a)) == Some(&1))
    }

    /// No face has two equal consecutive positions (zero-length edge).
    fn no_zero_edges(m: &Mesh) -> bool {
        m.faces.iter().all(|f| {
            let n = f.v.len();
            (0..n).all(|k| m.verts[f.v[k] as usize] != m.verts[f.v[(k + 1) % n] as usize])
        })
    }

    /// Faces whose Newell normal points along (0, s, 0).
    fn faces_facing_y(m: &Mesh, s: f64) -> Vec<[u8; 3]> {
        m.faces
            .iter()
            .filter(|f| {
                let n = m.newell(&f.v);
                n[1] * s > 0.0 && n[0].abs() < 1e-9 && n[2].abs() < 1e-9
            })
            .map(|f| f.colour)
            .collect()
    }

    fn outward(m: &Mesh) -> bool {
        // valid for convex solids only: every face normal points away from the centroid
        let n = m.verts.len() as f64;
        let mut c = [0.0; 3];
        for p in &m.verts {
            for k in 0..3 {
                c[k] += p[k] / n;
            }
        }
        m.faces.iter().all(|f| {
            let nn = m.newell(&f.v);
            let p = m.verts[f.v[0] as usize];
            (0..3).map(|k| nn[k] * (p[k] - c[k])).sum::<f64>() > 0.0
        })
    }

    #[test]
    fn single_voxel_is_cube() {
        let g = grid([3, 3, 3], &[[1, 1, 1, A]]);
        let f = detect(&g).expect("flat");
        assert_eq!((f.y0, f.y1), (1, 1));
        let m = slab(&g, &f);
        assert_eq!(meshcheck(&m), CheckReport { open_edges: 0, nonmanifold_edges: 0, flipped_edges: 0, malformed: 0, triangles: 12, pieces: 1 });
        assert!(outward(&m));
        assert!(winding_consistent(&m));
        let mut lo = [f64::MAX; 3];
        let mut hi = [f64::MIN; 3];
        for p in &m.verts {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        assert_eq!((lo, hi), ([1.0; 3], [2.0; 3]));
    }

    #[test]
    fn plate_3x2() {
        let g = plate(3, 2, |_, _| A);
        let f = detect(&g).expect("flat");
        let m = slab(&g, &f);
        assert_eq!(faces_facing_y(&m, -1.0).len(), 1);
        assert_eq!(faces_facing_y(&m, 1.0).len(), 1);
        let r = meshcheck(&m);
        assert_eq!((r.open_edges, r.nonmanifold_edges, r.pieces), (0, 0, 1));
        assert!(outward(&m));
        assert!(winding_consistent(&m));
    }

    #[test]
    fn two_colours_meet() {
        let g = plate(4, 1, |x, _| if x < 2 { A } else { B });
        let f = detect(&g).expect("flat");
        let m = slab(&g, &f);
        let r = meshcheck(&m);
        assert_eq!((r.open_edges, r.nonmanifold_edges), (0, 0));
        let mut front = faces_facing_y(&m, -1.0);
        front.sort();
        let mut want = vec![g.colour(A), g.colour(B)];
        want.sort();
        assert_eq!(front, want);
        assert!(winding_consistent(&m));
    }

    #[test]
    fn diagonal_pinch() {
        let g = plate(2, 2, |x, z| if x == z { A } else { 0 });
        let f = detect(&g).expect("flat");
        let m = slab(&g, &f);
        let r = meshcheck(&m);
        assert_eq!((r.nonmanifold_edges, r.open_edges, r.pieces), (0, 0, 2));
        assert!(r.uwr_ok().unwrap_err().contains("2 pieces"));
        assert!(winding_consistent(&m));
        assert!(no_zero_edges(&m));
    }

    #[test]
    fn pinch_inside_larger_shape() {
        // L-shapes meeting only at a corner, two colours, 2 thick: still closed and consistent.
        let g = {
            let mut v = Vec::new();
            for (x, z, c) in [(0, 0, A), (1, 0, A), (0, 1, A), (2, 2, B), (3, 2, B), (2, 3, B), (1, 2, 0)] {
                if c != 0 {
                    for y in 2..4 {
                        v.push([x, y, z, c]);
                    }
                }
            }
            grid([4, 5, 4], &v)
        };
        let f = detect(&g).expect("flat");
        assert_eq!((f.y0, f.y1), (2, 3));
        let mut m = slab(&g, &f);
        let r = meshcheck(&m);
        assert_eq!((r.nonmanifold_edges, r.open_edges, r.pieces), (0, 0, 2));
        assert!(winding_consistent(&m));
        assert!(no_zero_edges(&m));
        // welding again changes nothing
        let before: Vec<Vec<u32>> = m.faces.iter().map(|f| f.v.clone()).collect();
        m.weld_tjunctions();
        assert_eq!(before, m.faces.iter().map(|f| f.v.clone()).collect::<Vec<_>>());
    }

    #[test]
    fn border_voxels() {
        let g = plate(16, 16, |x, z| if (x + z) % 5 == 0 { B } else { A });
        let f = detect(&g).expect("flat");
        let m = slab(&g, &f);
        let r = meshcheck(&m);
        assert!(r.uwr_ok().is_ok(), "{r:?}");
        assert!(winding_consistent(&m));
    }

    #[test]
    fn not_flat() {
        let mut v = Vec::new();
        for x in 0..2 {
            for y in 0..3 {
                for z in 0..2 {
                    v.push([x, y, z, A]);
                }
            }
        }
        assert!(detect(&grid([2, 3, 2], &v)).is_none());
        let mut v: Vec<[u8; 4]> = Vec::new();
        for x in 0..3 {
            for z in 0..3 {
                v.push([x, 0, z, A]);
            }
        }
        v.push([1, 1, 1, A]);
        assert!(detect(&grid([3, 2, 3], &v)).is_none());
    }

    #[test]
    fn not_flat_two_colours_in_column() {
        assert!(detect(&grid([1, 2, 1], &[[0, 0, 0, A], [0, 1, 0, B]])).is_none());
        assert!(detect(&grid([2, 2, 2], &[])).is_none());
        let f = detect(&grid([1, 2, 1], &[[0, 0, 0, A], [0, 1, 0, A]])).expect("flat");
        assert_eq!((f.y0, f.y1, f.px.clone()), (0, 1, vec![A]));
    }

    fn vox_files(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut v: Vec<_> = std::fs::read_dir(dir)
            .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().map_or(false, |x| x == "vox"))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn every_uwr_item_is_flat_and_closed() {
        let t0 = std::time::Instant::now();
        let (Some(items), Some(runes)) = (crate::testutil::data("uwr-items"), crate::testutil::data("uwr-runes-x8")) else { return };
        let mut files = vox_files(&items);
        let n_items = files.len();
        files.extend(vox_files(&runes));
        assert!(n_items > 0 && files.len() > n_items);
        let mut listed = Vec::new();
        for p in &files {
            let g = Grid::from_model(&crate::vox::read(p).unwrap());
            let f = detect(&g).unwrap_or_else(|| panic!("not flat: {}", p.display()));
            let r = meshcheck(&slab(&g, &f));
            assert_eq!((r.open_edges, r.nonmanifold_edges), (0, 0), "{}: {r:?}", p.display());
            if r.pieces > 1 || r.triangles > crate::check::MAX_TRIANGLES {
                listed.push(format!("{}: pieces {} triangles {}", p.display(), r.pieces, r.triangles));
            }
        }
        println!("FLAT-LIST {} of {} files with pieces > 1 or triangles > 4096:", listed.len(), files.len());
        for l in &listed {
            println!("FLAT-LIST {l}");
        }
        println!("FLAT-TIME {:.2}s for {} files", t0.elapsed().as_secs_f64(), files.len());
    }
}
