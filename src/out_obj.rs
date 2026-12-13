//! OBJ/MTL writer plus the uwr and Blender coordinate spaces.

use crate::mesh::Mesh;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Uwr,
    Blender,
}

/// Min and max corner of the mesh vertices ([0;3] twice for an empty mesh).
pub fn bounds(m: &Mesh) -> ([f64; 3], [f64; 3]) {
    if m.verts.is_empty() {
        return ([0.0; 3], [0.0; 3]);
    }
    let mut lo = [f64::MAX; 3];
    let mut hi = [f64::MIN; 3];
    for p in &m.verts {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo, hi)
}

/// uwr space: uniform scale s = 32 / h plus a translation (no mirror, winding unchanged):
/// x' = s*x - 16, y' = s*(y - y_mid), z' = s*z.
pub fn to_uwr_space(m: &Mesh, _w: usize, h: usize, y_mid: f64) -> Mesh {
    let s = 32.0 / h as f64;
    m.map_verts(|p| [s * p[0] - 16.0, s * (p[1] - y_mid), s * p[2]])
}

/// Blender space: 1 voxel = 1 unit, x and y centred on the bounds, lowest point at z = 0.
/// A translation only, so winding is unchanged.
pub fn to_blender_space(m: &Mesh) -> Mesh {
    let (lo, hi) = bounds(m);
    let (cx, cy) = ((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0);
    m.map_verts(|p| [p[0] - cx, p[1] - cy, p[2] - lo[2]])
}

/// The five header lines of an installed uwr item (without the leading "# ").
pub fn uwr_header(nnn: &str, m: &Mesh, open_edges: usize) -> Vec<String> {
    let (lo, hi) = bounds(m);
    vec![
        format!("UW item {nnn}: world model (voximesh {}), flat colours c_RRGGBB = sprite palette", env!("CARGO_PKG_VERSION")),
        "axes: x right, y depth (-y = the side the sprite camera sees), z up along the picture".to_string(),
        "units: 1 = one pixel of the 2x (32 px) picture".to_string(),
        format!("full 3D model; open edges {open_edges}, triangles {}", m.tri_count()),
        format!(
            "bounds: x {:.2}..{:.2}  y {:.2}..{:.2}  z {:.2}..{:.2}",
            lo[0], hi[0], lo[1], hi[1], lo[2], hi[2]
        ),
    ]
}

pub fn colour_name(c: [u8; 3]) -> String {
    format!("c_{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// `stem.obj` + `stem.mtl` in `dir`: one material per colour, faces grouped by material in
/// ascending name order, `\n` line ends, vertices with 4 decimals.
pub fn write_obj(dir: &Path, stem: &str, m: &Mesh, triangulate: bool, header: &[String]) -> Result<(), String> {
    let t;
    let m = if triangulate {
        t = m.triangulated();
        &t
    } else {
        m
    };
    let mut groups: BTreeMap<[u8; 3], Vec<usize>> = BTreeMap::new();
    for (i, f) in m.faces.iter().enumerate() {
        if f.v.len() >= 3 {
            groups.entry(f.colour).or_default().push(i);
        }
    }
    let mut mtl = String::new();
    for c in groups.keys() {
        mtl.push_str(&format!(
            "newmtl {}\nKd {:.6} {:.6} {:.6}\n\n",
            colour_name(*c),
            c[0] as f64 / 255.0,
            c[1] as f64 / 255.0,
            c[2] as f64 / 255.0
        ));
    }
    let mut obj = String::new();
    for h in header {
        obj.push_str(&format!("# {h}\n"));
    }
    obj.push_str(&format!("mtllib {stem}.mtl\no item_{stem}\n"));
    for p in &m.verts {
        obj.push_str(&format!("v {:.4} {:.4} {:.4}\n", p[0], p[1], p[2]));
    }
    for (c, fs) in &groups {
        obj.push_str(&format!("usemtl {}\n", colour_name(*c)));
        for &i in fs {
            obj.push('f');
            for &v in &m.faces[i].v {
                obj.push_str(&format!(" {}", v + 1));
            }
            obj.push('\n');
        }
    }
    std::fs::write(dir.join(format!("{stem}.obj")), obj).map_err(|e| format!("{stem}.obj: {e}"))?;
    std::fs::write(dir.join(format!("{stem}.mtl")), mtl).map_err(|e| format!("{stem}.mtl: {e}"))?;
    Ok(())
}

/// The material name of a textured OBJ.
pub const TEXTURED: &str = "textured";

/// Like `write_obj`, but textured: one `vt` per vertex (`uv` of the written vertex position, 6 decimals),
/// faces `f v/vt ...` in the same order as `write_obj`, all under one material whose .mtl has
/// `Kd` = `kd`, `map_Kd <texture>` and the first line `# voximesh: texture nearest` (sample the
/// texture without filtering).
pub fn write_obj_textured(
    dir: &Path,
    stem: &str,
    m: &Mesh,
    triangulate: bool,
    header: &[String],
    uv: impl Fn([f64; 3]) -> [f64; 2],
    kd: [u8; 3],
    texture: &str,
) -> Result<(), String> {
    let t;
    let m = if triangulate {
        t = m.triangulated();
        &t
    } else {
        m
    };
    let mut groups: BTreeMap<[u8; 3], Vec<usize>> = BTreeMap::new();
    for (i, f) in m.faces.iter().enumerate() {
        if f.v.len() >= 3 {
            groups.entry(f.colour).or_default().push(i);
        }
    }
    let mtl = format!(
        "# voximesh: texture nearest\nnewmtl {TEXTURED}\nKd {:.6} {:.6} {:.6}\nmap_Kd {texture}\n\n",
        kd[0] as f64 / 255.0,
        kd[1] as f64 / 255.0,
        kd[2] as f64 / 255.0
    );
    let mut obj = String::new();
    for h in header {
        obj.push_str(&format!("# {h}\n"));
    }
    obj.push_str(&format!("mtllib {stem}.mtl\no item_{stem}\n"));
    for p in &m.verts {
        obj.push_str(&format!("v {:.4} {:.4} {:.4}\n", p[0], p[1], p[2]));
    }
    for p in &m.verts {
        let t = uv(*p);
        obj.push_str(&format!("vt {:.6} {:.6}\n", t[0], t[1]));
    }
    obj.push_str(&format!("usemtl {TEXTURED}\n"));
    for fs in groups.values() {
        for &i in fs {
            obj.push('f');
            for &v in &m.faces[i].v {
                obj.push_str(&format!(" {0}/{0}", v + 1));
            }
            obj.push('\n');
        }
    }
    std::fs::write(dir.join(format!("{stem}.obj")), obj).map_err(|e| format!("{stem}.obj: {e}"))?;
    std::fs::write(dir.join(format!("{stem}.mtl")), mtl).map_err(|e| format!("{stem}.mtl: {e}"))?;
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::flat::{detect, slab};
    use crate::grid::Grid;
    use crate::vox::VoxModel;

    use crate::testutil::{data, tmp};

    pub fn plate_mesh() -> Mesh {
        let mut palette = [[0u8; 4]; 256];
        palette[2] = [200, 10, 20, 255];
        palette[6] = [30, 40, 250, 255];
        let mut v = Vec::new();
        for x in 0..4u8 {
            v.push([x, 0, 0, if x < 2 { 3 } else { 7 }]);
        }
        let g = Grid::from_model(&VoxModel { size: [4, 1, 1], voxels: v, palette, warnings: vec![] });
        let f = detect(&g).unwrap();
        slab(&g, &f)
    }

    fn bounds_of(m: &Mesh) -> ([f64; 3], [f64; 3]) {
        bounds(m)
    }

    #[test]
    fn uwr_dagger_bounds() {
        let Some(d) = data("uwr-items") else { return };
        let g = Grid::from_model(&crate::vox::read(&d.join("003-dagger.vox")).unwrap());
        let f = detect(&g).unwrap();
        let m = slab(&g, &f);
        let y_mid = (f.y0 + f.y1 + 1) as f64 / 2.0;
        let u = to_uwr_space(&m, g.w, g.h, y_mid);
        let (lo, hi) = bounds_of(&u);
        assert_eq!(format!("{:.2}..{:.2}", lo[0], hi[0]), "-10.00..16.00");
        assert_eq!(format!("{:.2}..{:.2}", lo[2], hi[2]), "0.00..26.00");
        assert_eq!(u.tri_count(), m.tri_count());
    }

    #[test]
    fn obj_round_trip_counts() {
        let m = plate_mesh();
        let dir = tmp("round_trip");
        write_obj(&dir, "007", &m, true, &["hello".to_string(), "world 2".to_string()]).unwrap();
        let obj = std::fs::read_to_string(dir.join("007.obj")).unwrap();
        let mtl = std::fs::read_to_string(dir.join("007.mtl")).unwrap();
        assert!(obj.starts_with("# hello\n# world 2\nmtllib 007.mtl\no item_007\n"));
        let nv = obj.lines().filter(|l| l.starts_with("v ")).count();
        let faces: Vec<&str> = obj.lines().filter(|l| l.starts_with("f ")).collect();
        assert_eq!(obj.lines().filter(|l| l.starts_with("usemtl ")).count(), 2);
        assert_eq!(faces.len(), m.tri_count());
        for f in &faces {
            let idx: Vec<usize> = f[2..].split(' ').map(|s| s.parse().unwrap()).collect();
            assert_eq!(idx.len(), 3);
            assert!(idx.iter().all(|&i| i >= 1 && i <= nv));
        }
        assert_eq!(mtl.lines().filter(|l| l.starts_with("newmtl ")).count(), 2);
        assert!(mtl.contains("newmtl c_1e28fa\nKd 0.117647 0.156863 0.980392\n"));
        assert!(mtl.find("c_1e28fa").unwrap() < mtl.find("c_c80a14").unwrap());
    }

    #[test]
    fn obj_keeps_polygons_when_asked() {
        let m = plate_mesh();
        let dir = tmp("polys");
        write_obj(&dir, "p", &m, false, &[]).unwrap();
        let obj = std::fs::read_to_string(dir.join("p.obj")).unwrap();
        assert_eq!(obj.lines().filter(|l| l.starts_with("f ")).count(), m.faces.len());
    }

    #[test]
    fn textured_obj() {
        let m = plate_mesh();
        let dir = tmp("textured");
        write_obj_textured(&dir, "007", &m, true, &["hi".to_string()], |p| [p[0] / 4.0, p[2]], [10, 20, 30], "007.png").unwrap();
        let obj = std::fs::read_to_string(dir.join("007.obj")).unwrap();
        let mtl = std::fs::read_to_string(dir.join("007.mtl")).unwrap();
        assert_eq!(mtl, "# voximesh: texture nearest\nnewmtl textured\nKd 0.039216 0.078431 0.117647\nmap_Kd 007.png\n\n");
        assert!(obj.starts_with("# hi\nmtllib 007.mtl\no item_007\n"));
        let v: Vec<&str> = obj.lines().filter(|l| l.starts_with("v ")).collect();
        let vt: Vec<&str> = obj.lines().filter(|l| l.starts_with("vt ")).collect();
        assert_eq!(v.len(), vt.len());
        assert_eq!(obj.lines().filter(|l| l.starts_with("usemtl ")).collect::<Vec<_>>(), ["usemtl textured"]);
        // vt k is the uv of v k
        for (a, b) in v.iter().zip(&vt) {
            let p: Vec<f64> = a[2..].split(' ').map(|s| s.parse().unwrap()).collect();
            assert_eq!(*b, format!("vt {:.6} {:.6}", p[0] / 4.0, p[2]));
        }
        // same faces, in the same order, as the flat OBJ
        let flat = tmp("textured_flat");
        write_obj(&flat, "007", &m, true, &["hi".to_string()]).unwrap();
        let fobj = std::fs::read_to_string(flat.join("007.obj")).unwrap();
        let ff: Vec<String> = fobj.lines().filter(|l| l.starts_with("f ")).map(|s| s.to_string()).collect();
        let tf: Vec<String> = obj
            .lines()
            .filter(|l| l.starts_with("f "))
            .map(|l| {
                let parts: Vec<&str> = l[2..].split(' ').collect();
                for p in &parts {
                    let (a, b) = p.split_once('/').unwrap();
                    assert_eq!(a, b);
                }
                format!("f {}", parts.iter().map(|p| p.split('/').next().unwrap()).collect::<Vec<_>>().join(" "))
            })
            .collect();
        assert_eq!(ff, tf);
        assert_eq!(fobj.lines().filter(|l| l.starts_with("v ")).collect::<Vec<_>>(), v);
    }

    #[test]
    fn obj_deterministic() {
        let m = plate_mesh();
        let (a, b) = (tmp("det_a"), tmp("det_b"));
        write_obj(&a, "d", &m, true, &["h".to_string()]).unwrap();
        write_obj(&b, "d", &m, true, &["h".to_string()]).unwrap();
        for f in ["d.obj", "d.mtl"] {
            assert_eq!(std::fs::read(a.join(f)).unwrap(), std::fs::read(b.join(f)).unwrap());
        }
    }

    #[test]
    fn blender_origin() {
        let mut m = Mesh::default();
        let p = |x: f64, y: f64, z: f64| [5.0 + x, 8.0 + y, z];
        let q = |m: &mut Mesh, a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]| {
            let v = vec![m.add_vert(a), m.add_vert(b), m.add_vert(c), m.add_vert(d)];
            m.add_face(v, [1, 2, 3]);
        };
        q(&mut m, p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.));
        q(&mut m, p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.));
        q(&mut m, p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.));
        q(&mut m, p(0., 1., 0.), p(0., 1., 1.), p(1., 1., 1.), p(1., 1., 0.));
        q(&mut m, p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.), p(0., 1., 0.));
        q(&mut m, p(1., 0., 0.), p(1., 1., 0.), p(1., 1., 1.), p(1., 0., 1.));
        let b = to_blender_space(&m);
        let (lo, hi) = bounds_of(&b);
        assert_eq!((lo, hi), ([-0.5, -0.5, 0.0], [0.5, 0.5, 1.0]));
        // OBJ text carries the same bounds and keeps the quads
        let dir = tmp("blender");
        write_obj(&dir, "cube", &b, false, &[]).unwrap();
        let obj = std::fs::read_to_string(dir.join("cube.obj")).unwrap();
        assert!(obj.contains("v -0.5000 -0.5000 0.0000\n"));
        assert_eq!(obj.lines().filter(|l| l.starts_with("f ")).count(), 6);
        // winding stays outward
        for f in &b.faces {
            let n = b.newell(&f.v);
            let p0 = b.verts[f.v[0] as usize];
            assert!(n[0] * (p0[0]) + n[1] * (p0[1]) + n[2] * (p0[2] - 0.5) > 0.0);
        }
    }

    #[test]
    fn uwr_header_lines() {
        let m = plate_mesh();
        let h = uwr_header("003", &m, 0);
        assert_eq!(h.len(), 5);
        assert_eq!(h[0], concat!("UW item 003: world model (voximesh ", env!("CARGO_PKG_VERSION"), "), flat colours c_RRGGBB = sprite palette"));
        assert!(h[3].starts_with("full 3D model; open edges 0, triangles "));
        assert!(h[4].starts_with("bounds: x 0.00..4.00  y 0.00..1.00  z 0.00..1.00"));
    }
}
