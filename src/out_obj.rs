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

/// What an OBJ reader cannot take, as an error before anything is written: a face that names a missing vertex
/// (readers reject the file or read past the list) and a coordinate that is not a finite number (`NaN` and
/// `inf` are not OBJ numbers).
fn check(stem: &str, m: &Mesh) -> Result<(), String> {
    for (i, f) in m.faces.iter().enumerate() {
        if let Some(&v) = f.v.iter().find(|&&v| v as usize >= m.verts.len()) {
            return Err(format!("{stem}.obj: face {i} uses vertex {v} of {}", m.verts.len()));
        }
    }
    match m.verts.iter().position(|p| p.iter().any(|c| !c.is_finite())) {
        Some(i) => Err(format!("{stem}.obj: vertex {i} is not finite")),
        None => Ok(()),
    }
}

/// `stem.obj` + `stem.mtl` in `dir`: one material per colour, faces grouped by material in
/// ascending name order, `\n` line ends, vertices with 4 decimals.
pub fn write_obj(dir: &Path, stem: &str, m: &Mesh, triangulate: bool, header: &[String]) -> Result<(), String> {
    check(stem, m)?;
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

/// Like `write_obj` (same `usemtl c_RRGGBB` groups, names and face order, so a reader that takes the colour
/// from the material name sees the flat colours unchanged), plus texture coordinates: `vt` lines after the
/// `v` lines and faces `f v/vt ...`. `uv(position, face normal)` gives a face corner's UV (6 decimals); equal
/// (vertex, UV) pairs share one `vt`, numbered in order of first use. Every material in the .mtl gets
/// `map_Kd <texture>` and `Kd 1 1 1`: the MTL rules multiply the texture by `Kd`, so the flat colour there
/// would tint the picture with itself in readers that follow them (the flat colour stays in the material's
/// name). The .mtl's first line is `# voximesh: texture nearest` (sample the texture without filtering).
pub fn write_obj_textured(
    dir: &Path,
    stem: &str,
    m: &Mesh,
    triangulate: bool,
    header: &[String],
    uv: impl Fn([f64; 3], [f64; 3]) -> [f64; 2],
    texture: &str,
) -> Result<(), String> {
    check(stem, m)?;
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
    let mut mtl = String::from("# voximesh: texture nearest\n");
    for c in groups.keys() {
        mtl.push_str(&format!(
            "newmtl {}\nKd 1.000000 1.000000 1.000000\nmap_Kd {texture}\n\n", colour_name(*c)));
    }
    // vt per (vertex, uv text), in order of first use
    let mut vt_lines: Vec<String> = Vec::new();
    let mut vt_of: BTreeMap<(u32, String), usize> = BTreeMap::new();
    let mut face_lines: Vec<(String, Vec<String>)> = Vec::new();
    for (c, fs) in &groups {
        let mut lines = Vec::with_capacity(fs.len());
        for &i in fs {
            let f = &m.faces[i];
            let n = m.newell(&f.v);
            let mut line = String::from("f");
            for &v in &f.v {
                let q = uv(m.verts[v as usize], n);
                if !q[0].is_finite() || !q[1].is_finite() {
                    return Err(format!("{stem}.obj: a texture coordinate is not finite"));
                }
                let text = format!("vt {:.6} {:.6}", q[0], q[1]);
                let next = vt_lines.len() + 1;
                let k = *vt_of.entry((v, text.clone())).or_insert_with(|| {
                    vt_lines.push(text);
                    next
                });
                line.push_str(&format!(" {}/{k}", v + 1));
            }
            lines.push(line);
        }
        face_lines.push((colour_name(*c), lines));
    }
    let mut obj = String::new();
    for h in header {
        obj.push_str(&format!("# {h}\n"));
    }
    obj.push_str(&format!("mtllib {stem}.mtl\no item_{stem}\n"));
    for p in &m.verts {
        obj.push_str(&format!("v {:.4} {:.4} {:.4}\n", p[0], p[1], p[2]));
    }
    for l in &vt_lines {
        obj.push_str(l);
        obj.push('\n');
    }
    for (name, lines) in &face_lines {
        obj.push_str(&format!("usemtl {name}\n"));
        for l in lines {
            obj.push_str(l);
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

    /// The OBJ without `vt` lines, `/vt` parts and `#` comment lines.
    fn strip_uv(obj: &str) -> String {
        obj.lines()
            .filter(|l| !l.starts_with("vt ") && !l.starts_with('#'))
            .map(|l| {
                if l.starts_with("f ") {
                    l.split(' ').map(|p| p.split('/').next().unwrap()).collect::<Vec<_>>().join(" ")
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn textured_obj() {
        let m = plate_mesh();
        let dir = tmp("textured");
        // side faces (normal not along y) get u + 10, so a vertex on both kinds has two vt
        let uv = |p: [f64; 3], n: [f64; 3]| [p[0] / 4.0 + if n[1].abs() < 0.5 { 10.0 } else { 0.0 }, p[2]];
        write_obj_textured(&dir, "007", &m, true, &["hi".to_string(), "tex".to_string()], uv, "007.png").unwrap();
        let obj = std::fs::read_to_string(dir.join("007.obj")).unwrap();
        let mtl = std::fs::read_to_string(dir.join("007.mtl")).unwrap();
        assert_eq!(
            mtl,
            "# voximesh: texture nearest\nnewmtl c_1e28fa\nKd 1.000000 1.000000 1.000000\nmap_Kd 007.png\n\nnewmtl c_c80a14\nKd 1.000000 1.000000 1.000000\nmap_Kd 007.png\n\n"
        );
        assert!(obj.starts_with("# hi\n# tex\nmtllib 007.mtl\no item_007\n"));
        // without vt and comments it is the flat OBJ: same usemtl c_RRGGBB groups, same faces, same order
        let flat = tmp("textured_flat");
        write_obj(&flat, "007", &m, true, &["hi".to_string()]).unwrap();
        let fobj = std::fs::read_to_string(flat.join("007.obj")).unwrap();
        assert_eq!(strip_uv(&obj), strip_uv(&fobj));
        // each corner's vt is the uv of its vertex and face normal
        let v: Vec<[f64; 3]> = obj
            .lines()
            .filter(|l| l.starts_with("v "))
            .map(|l| {
                let p: Vec<f64> = l[2..].split(' ').map(|s| s.parse().unwrap()).collect();
                [p[0], p[1], p[2]]
            })
            .collect();
        let vt: Vec<&str> = obj.lines().filter(|l| l.starts_with("vt ")).collect();
        assert!(vt.len() > v.len()); // the plate's edge vertices sit on front and side faces
        let t = m.triangulated();
        let fl: Vec<&str> = obj.lines().filter(|l| l.starts_with("f ")).collect();
        assert_eq!(fl.len(), t.faces.len());
        for l in &fl {
            let c: Vec<(usize, usize)> = l[2..]
                .split(' ')
                .map(|p| {
                    let (a, b) = p.split_once('/').unwrap();
                    (a.parse().unwrap(), b.parse().unwrap())
                })
                .collect();
            let idx: Vec<u32> = c.iter().map(|&(a, _)| a as u32 - 1).collect();
            let n = t.newell(&idx);
            for &(a, b) in &c {
                let q = uv(v[a - 1], n);
                assert_eq!(vt[b - 1], format!("vt {:.6} {:.6}", q[0], q[1]));
            }
        }
    }

    #[test]
    fn refuses_what_a_reader_cannot_take() {
        let dir = tmp("obj_refuse");
        let uv = |p: [f64; 3], _: [f64; 3]| [p[0], p[2]];
        let both = |m: &Mesh| (write_obj(&dir, "9", m, true, &[]).unwrap_err(), write_obj_textured(&dir, "9", m, false, &[], uv, "9.png").unwrap_err());
        let mut m = plate_mesh();
        let n = m.verts.len();
        m.faces[2].v[1] = n as u32;
        let want = format!("9.obj: face 2 uses vertex {n} of {n}");
        assert_eq!(both(&m), (want.clone(), want));
        let mut m = plate_mesh();
        m.verts[1][2] = f64::INFINITY;
        assert_eq!(both(&m).0, "9.obj: vertex 1 is not finite");
        let nan = |_: [f64; 3], _: [f64; 3]| [0.0, f64::NAN];
        assert_eq!(write_obj_textured(&dir, "9", &plate_mesh(), true, &[], nan, "9.png").unwrap_err(), "9.obj: a texture coordinate is not finite");
        assert!(!dir.join("9.obj").exists() && !dir.join("9.mtl").exists());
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
