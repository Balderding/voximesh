//! glTF 2.0 binary writer.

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

/// The glTF texture parts: one texture from the image in buffer view `image_view`, sampled NEAREST/NEAREST,
/// clamped to the edge.
fn texture_json(image_view: usize) -> String {
    format!(
        "\"textures\":[{{\"sampler\":0,\"source\":0}}],\"samplers\":[{{\"magFilter\":9728,\"minFilter\":9728,\"wrapS\":33071,\"wrapT\":33071}}],\"images\":[{{\"bufferView\":{image_view},\"mimeType\":\"image/png\"}}]"
    )
}

fn glb_bytes(json: String, bin: Vec<u8>) -> Vec<u8> {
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
    out
}

/// Like `write_glb`, textured: the PNG `png` is embedded (buffer view image), every corner gets
/// TEXCOORD_0 = `uv(position, face normal)` (OBJ convention, v up; written as glTF t = 1 - v), corners
/// with equal vertex and UV share one glTF vertex, and each colour's material is named c_RRGGBB with
/// `baseColorTexture` and baseColorFactor 1.
pub fn write_glb_textured(path: &Path, m: &Mesh, uv: impl Fn([f64; 3], [f64; 3]) -> [f64; 2], png: &[u8]) -> Result<(), String> {
    let t = m.triangulated();
    let mut index_of: BTreeMap<(u32, u64, u64), u32> = BTreeMap::new();
    let mut pos: Vec<[f32; 3]> = Vec::new();
    let mut tex: Vec<[f32; 2]> = Vec::new();
    let mut groups: BTreeMap<[u8; 3], Vec<u32>> = BTreeMap::new();
    for f in &t.faces {
        if f.v.len() < 3 {
            continue;
        }
        let n = t.newell(&f.v);
        let g = groups.entry(f.colour).or_default();
        for &v in &f.v {
            let p = t.verts[v as usize];
            let q = uv(p, n);
            let (u, w) = (q[0] as f32, (1.0 - q[1]) as f32);
            let k = *index_of.entry((v, u.to_bits() as u64, w.to_bits() as u64)).or_insert_with(|| {
                pos.push([p[0] as f32, p[2] as f32, -p[1] as f32]);
                tex.push([u, w]);
                pos.len() as u32 - 1
            });
            g.push(k);
        }
    }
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
    for q in &tex {
        for c in q {
            bin.extend_from_slice(&c.to_le_bytes());
        }
    }
    let mut views = vec![
        format!("{{\"buffer\":0,\"byteOffset\":0,\"byteLength\":{pos_len},\"target\":34962}}"),
        format!("{{\"buffer\":0,\"byteOffset\":{pos_len},\"byteLength\":{},\"target\":34962}}", tex.len() * 8),
    ];
    let mut accs = vec![
        format!(
            "{{\"bufferView\":0,\"componentType\":5126,\"count\":{},\"type\":\"VEC3\",\"min\":[{},{},{}],\"max\":[{},{},{}]}}",
            pos.len(), lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]
        ),
        format!("{{\"bufferView\":1,\"componentType\":5126,\"count\":{},\"type\":\"VEC2\"}}", tex.len()),
    ];
    let mut mats = Vec::new();
    let mut prims = Vec::new();
    for (i, (c, idx)) in groups.iter().enumerate() {
        let off = bin.len();
        for v in idx {
            bin.extend_from_slice(&v.to_le_bytes());
        }
        views.push(format!("{{\"buffer\":0,\"byteOffset\":{off},\"byteLength\":{},\"target\":34963}}", idx.len() * 4));
        accs.push(format!("{{\"bufferView\":{},\"componentType\":5125,\"count\":{},\"type\":\"SCALAR\"}}", i + 2, idx.len()));
        mats.push(format!(
            "{{\"name\":\"{}\",\"pbrMetallicRoughness\":{{\"baseColorTexture\":{{\"index\":0,\"texCoord\":0}},\"baseColorFactor\":[1,1,1,1],\"metallicFactor\":0,\"roughnessFactor\":1}}}}",
            crate::out_obj::colour_name(*c)
        ));
        prims.push(format!(
            "{{\"attributes\":{{\"POSITION\":0,\"TEXCOORD_0\":1}},\"indices\":{},\"material\":{i},\"mode\":4}}",
            i + 2
        ));
    }
    let img_off = bin.len();
    bin.extend_from_slice(png);
    let image_view = views.len();
    views.push(format!("{{\"buffer\":0,\"byteOffset\":{img_off},\"byteLength\":{}}}", png.len()));
    pad(&mut bin, 0);
    let json = format!(
        "{{\"asset\":{{\"version\":\"2.0\",\"generator\":\"voximesh {}\"}},\"scene\":0,\"scenes\":[{{\"nodes\":[0]}}],\"nodes\":[{{\"mesh\":0}}],\"meshes\":[{{\"primitives\":[{}]}}],\"materials\":[{}],{},\"accessors\":[{}],\"bufferViews\":[{}],\"buffers\":[{{\"byteLength\":{}}}]}}",
        env!("CARGO_PKG_VERSION"),
        prims.join(","),
        mats.join(","),
        texture_json(image_view),
        accs.join(","),
        views.join(","),
        bin.len()
    );
    std::fs::write(path, glb_bytes(json, bin)).map_err(|e| format!("{}: {e}", path.display()))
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
        let dir = crate::testutil::tmp("glb");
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
    fn glb_textured_valid() {
        let m = crate::out_obj::tests::plate_mesh();
        let dir = crate::testutil::tmp("glb_tex");
        let png = crate::png::png_encode_rgb(2, 1, &[[1, 2, 3], [4, 5, 6]]);
        let uv = |p: [f64; 3], n: [f64; 3]| [p[0] / 4.0 * 0.5 + if n[1].abs() < 0.5 { 0.5 } else { 0.0 }, p[2]];
        let path = dir.join("t.glb");
        write_glb_textured(&path, &m, uv, &png).unwrap();
        let b = std::fs::read(&path).unwrap();
        assert_eq!(&b[0..4], b"glTF");
        assert_eq!(u32_at(&b, 8) as usize, b.len());
        let jl = u32_at(&b, 12) as usize;
        assert_eq!(jl % 4, 0);
        let json = std::str::from_utf8(&b[20..20 + jl]).unwrap();
        let bo = 20 + jl;
        let bl = u32_at(&b, bo) as usize;
        assert_eq!(u32_at(&b, bo + 4), 0x004E4942);
        assert_eq!((bl % 4, bo + 8 + bl), (0, b.len()));
        assert!(json.contains(&format!("\"buffers\":[{{\"byteLength\":{bl}}}]")));
        assert!(json.contains("\"samplers\":[{\"magFilter\":9728,\"minFilter\":9728,\"wrapS\":33071,\"wrapT\":33071}]"));
        assert!(json.contains("\"TEXCOORD_0\":1"));
        assert_eq!(json.matches("\"baseColorTexture\":{\"index\":0,\"texCoord\":0}").count(), 2);
        assert!(json.contains("\"name\":\"c_1e28fa\""));
        // the image view holds the PNG bytes
        let tail = json.split("\"bufferViews\":[").nth(1).unwrap();
        let last = tail.split("},{").last().unwrap();
        let num = |k: &str| -> usize {
            last.split(&format!("\"{k}\":")).nth(1).unwrap().split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap()
        };
        let (off, len) = (num("byteOffset"), num("byteLength"));
        assert_eq!(&b[bo + 8 + off..bo + 8 + off + len], &png[..]);
        assert!(json.contains(&format!("\"images\":[{{\"bufferView\":{},\"mimeType\":\"image/png\"}}]", json.matches("\"target\"").count())));
        // counts: positions == texcoords, indices = 3 per triangle; corners split where the uv differs
        let counts: Vec<usize> = json
            .split("\"count\":")
            .skip(1)
            .map(|s| s.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap())
            .collect();
        assert_eq!(counts[0], counts[1]);
        assert!(counts[0] > m.triangulated().verts.len());
        assert_eq!(counts[2..].iter().sum::<usize>(), m.tri_count() * 3);
        // texcoords: glTF t = 1 - v, all inside [0, 1]
        let tex0 = bo + 8 + counts[0] * 12;
        for k in 0..counts[1] * 2 {
            let x = f32::from_le_bytes(b[tex0 + 4 * k..tex0 + 4 * k + 4].try_into().unwrap());
            assert!((0.0..=1.0).contains(&x), "{x}");
        }
        let p2 = dir.join("t2.glb");
        write_glb_textured(&p2, &m, uv, &png).unwrap();
        assert_eq!(std::fs::read(&p2).unwrap(), b);
    }

    #[test]
    fn glb_linear_colour() {
        let m = crate::out_obj::tests::plate_mesh();
        let dir = crate::testutil::tmp("glb_lin");
        let p = dir.join("c.glb");
        write_glb(&p, &m).unwrap();
        let b = std::fs::read(&p).unwrap();
        let json = String::from_utf8_lossy(&b).to_string();
        // 250/255 sRGB -> 0.955973 linear, 30/255 -> 0.012983
        assert!(json.contains("[0.012983,0.021219,0.955973,1]"), "{json}");
    }
}
