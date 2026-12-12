//! glTF 2.0 binary writer.
#![allow(dead_code)]

use crate::mesh::Mesh;
use std::path::Path;

use std::collections::BTreeMap;

fn linear(b: u8) -> f64 {
    let c = b as f64 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn pad(v: &mut Vec<u8>, with: u8) {
    while v.len() % 4 != 0 {
        v.push(with);
    }
}

/// glTF 2.0 binary: triangulated, y-up via (x, y, z) -> (x, z, -y) (a rotation, winding kept),
/// one primitive and one material per colour, shared POSITION accessor, u32 indices.
pub fn write_glb(path: &Path, m: &Mesh) -> Result<(), String> {
    let t = m.triangulated();
    let mut groups: BTreeMap<[u8; 3], Vec<u32>> = BTreeMap::new();
    for f in &t.faces {
        groups.entry(f.colour).or_default().extend_from_slice(&f.v);
    }
    let pos: Vec<[f32; 3]> = t.verts.iter().map(|p| [p[0] as f32, p[2] as f32, -p[1] as f32]).collect();
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for p in &pos {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    if pos.is_empty() {
        lo = [0.0; 3];
        hi = [0.0; 3];
    }
    let mut bin: Vec<u8> = Vec::new();
    for p in &pos {
        for c in p {
            bin.extend_from_slice(&c.to_le_bytes());
        }
    }
    let pos_len = bin.len();
    let mut views = vec![format!("{{\"buffer\":0,\"byteOffset\":0,\"byteLength\":{pos_len},\"target\":34962}}")];
    let mut accs = vec![format!(
        "{{\"bufferView\":0,\"componentType\":5126,\"count\":{},\"type\":\"VEC3\",\"min\":[{},{},{}],\"max\":[{},{},{}]}}",
        pos.len(), lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]
    )];
    let mut mats = Vec::new();
    let mut prims = Vec::new();
    for (i, (c, idx)) in groups.iter().enumerate() {
        let off = bin.len();
        for v in idx {
            bin.extend_from_slice(&v.to_le_bytes());
        }
        views.push(format!(
            "{{\"buffer\":0,\"byteOffset\":{off},\"byteLength\":{},\"target\":34963}}",
            idx.len() * 4
        ));
        accs.push(format!(
            "{{\"bufferView\":{},\"componentType\":5125,\"count\":{},\"type\":\"SCALAR\"}}",
            i + 1,
            idx.len()
        ));
        mats.push(format!(
            "{{\"name\":\"{}\",\"pbrMetallicRoughness\":{{\"baseColorFactor\":[{:.6},{:.6},{:.6},1],\"metallicFactor\":0,\"roughnessFactor\":1}}}}",
            crate::out_obj::colour_name(*c),
            linear(c[0]),
            linear(c[1]),
            linear(c[2])
        ));
        prims.push(format!(
            "{{\"attributes\":{{\"POSITION\":0}},\"indices\":{},\"material\":{i},\"mode\":4}}",
            i + 1
        ));
    }
    pad(&mut bin, 0);
    let json = format!(
        "{{\"asset\":{{\"version\":\"2.0\",\"generator\":\"voximesh {}\"}},\"scene\":0,\"scenes\":[{{\"nodes\":[0]}}],\"nodes\":[{{\"mesh\":0}}],\"meshes\":[{{\"primitives\":[{}]}}],\"materials\":[{}],\"accessors\":[{}],\"bufferViews\":[{}],\"buffers\":[{{\"byteLength\":{}}}]}}",
        env!("CARGO_PKG_VERSION"),
        prims.join(","),
        mats.join(","),
        accs.join(","),
        views.join(","),
        bin.len()
    );
    let mut jb = json.into_bytes();
    pad(&mut jb, b' ');
    let total = 12 + 8 + jb.len() + 8 + bin.len();
    let mut out: Vec<u8> = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(jb.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x4E4F534Au32.to_le_bytes());
    out.extend_from_slice(&jb);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x004E4942u32.to_le_bytes());
    out.extend_from_slice(&bin);
    std::fs::write(path, out).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(b: &[u8], o: usize) -> u32 {
        u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
    }

    #[test]
    fn glb_valid() {
        let m = crate::out_obj::tests::plate_mesh();
        let dir = crate::out_obj::tests::tmp("glb");
        let path = dir.join("a.glb");
        write_glb(&path, &m).unwrap();
        let b = std::fs::read(&path).unwrap();
        assert_eq!(&b[0..4], b"glTF");
        assert_eq!(u32_at(&b, 4), 2);
        assert_eq!(u32_at(&b, 8) as usize, b.len());
        let jl = u32_at(&b, 12) as usize;
        assert_eq!(jl % 4, 0);
        assert_eq!(u32_at(&b, 16), 0x4E4F534A);
        let json = std::str::from_utf8(&b[20..20 + jl]).unwrap();
        assert!(json.contains("\"asset\":{\"version\":\"2.0\""));
        let bo = 20 + jl;
        let bl = u32_at(&b, bo) as usize;
        assert_eq!(u32_at(&b, bo + 4), 0x004E4942);
        assert_eq!(bl % 4, 0);
        assert_eq!(bo + 8 + bl, b.len());
        assert!(json.contains(&format!("\"buffers\":[{{\"byteLength\":{bl}}}]")));
        // accessor counts: positions + 3 per triangle
        let t = m.tri_count();
        let counts: Vec<usize> = json
            .split("\"count\":")
            .skip(1)
            .map(|s| s.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap())
            .collect();
        assert_eq!(counts[0], m.triangulated().verts.len());
        assert_eq!(counts[1..].iter().sum::<usize>(), t * 3);
        assert_eq!(counts.len(), 3); // positions + one index accessor per colour
        assert_eq!(json.matches("\"pbrMetallicRoughness\"").count(), 2);
        // determinism
        let p2 = dir.join("b.glb");
        write_glb(&p2, &m).unwrap();
        assert_eq!(std::fs::read(&p2).unwrap(), b);
    }

    #[test]
    fn glb_linear_colour() {
        let m = crate::out_obj::tests::plate_mesh();
        let dir = crate::out_obj::tests::tmp("glb_lin");
        let p = dir.join("c.glb");
        write_glb(&p, &m).unwrap();
        let b = std::fs::read(&p).unwrap();
        let json = String::from_utf8_lossy(&b).to_string();
        // 250/255 sRGB -> 0.955973 linear, 30/255 -> 0.012983
        assert!(json.contains("[0.012983,0.021219,0.955973,1]"), "{json}");
    }
}
