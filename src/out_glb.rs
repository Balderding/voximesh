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

/// What glTF cannot hold, as an error before anything is written: no triangle at all (an accessor needs a
/// count of 1 or more and `materials` / `primitives` may not be empty), a face that names a missing vertex,
/// and a coordinate that is not a finite 32-bit float (JSON has no NaN or infinity for min/max).
fn check(m: &Mesh) -> Result<(), String> {
    for (i, f) in m.faces.iter().enumerate() {
        if let Some(&v) = f.v.iter().find(|&&v| v as usize >= m.verts.len()) {
            return Err(format!("glb: face {i} uses vertex {v} of {}", m.verts.len()));
        }
    }
    if let Some(i) = m.verts.iter().position(|p| p.iter().any(|&c| !(c as f32).is_finite())) {
        return Err(format!("glb: vertex {i} is not finite"));
    }
    if !m.faces.iter().any(|f| f.v.len() >= 3) {
        return Err("glb: the mesh has no triangles".to_string());
    }
    Ok(())
}

/// glTF 2.0 binary: triangulated, y-up via (x, y, z) -> (x, z, -y) (a rotation, winding kept),
/// one primitive and one material per colour, shared POSITION accessor, u32 indices.
pub fn write_glb(path: &Path, m: &Mesh) -> Result<(), String> {
    check(m)?;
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
    std::fs::write(path, glb_bytes(json, bin)).map_err(|e| format!("{}: {e}", path.display()))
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
    check(m)?;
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
            if !u.is_finite() || !w.is_finite() {
                return Err("glb: a texture coordinate is not finite".to_string());
            }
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
    use crate::json::Json;
    use crate::mesh::tests::{cube, tjunction_box};

    fn u32_at(b: &[u8], o: usize) -> u32 {
        u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
    }

    fn get<'a>(j: &'a Json, k: &str) -> Option<&'a Json> {
        match j {
            Json::Obj(o) => o.iter().find(|(n, _)| n == k).map(|(_, v)| v),
            _ => None,
        }
    }
    fn arr<'a>(j: &'a Json, k: &str) -> &'a [Json] {
        match get(j, k) {
            Some(Json::Arr(a)) => a,
            _ => &[],
        }
    }
    fn num(j: &Json, k: &str) -> Option<f64> {
        match get(j, k) {
            Some(Json::Num(n)) => Some(*n),
            _ => None,
        }
    }
    fn idx(j: &Json, k: &str) -> usize {
        let n = num(j, k).unwrap_or_else(|| panic!("no {k}"));
        assert!(n >= 0.0 && n.fract() == 0.0, "{k} = {n}");
        n as usize
    }

    /// The glTF 2.0 rules a strict validator checks on a file of this writer's kind. Returns the
    /// vertices (glTF space), the triangles and each triangle's material.
    fn validate(b: &[u8]) -> (Vec<[f32; 3]>, Vec<[u32; 3]>, Vec<usize>) {
        // container: header, a JSON chunk padded with spaces, a BIN chunk padded with zeros
        assert_eq!(&b[0..4], b"glTF");
        assert_eq!(u32_at(b, 4), 2);
        assert_eq!(u32_at(b, 8) as usize, b.len());
        assert_eq!(b.len() % 4, 0);
        let jl = u32_at(b, 12) as usize;
        assert_eq!(u32_at(b, 16), 0x4E4F534A);
        assert_eq!(jl % 4, 0);
        let text = std::str::from_utf8(&b[20..20 + jl]).unwrap();
        assert!(text.is_ascii());
        let bo = 20 + jl;
        let bl = u32_at(b, bo) as usize;
        assert_eq!(u32_at(b, bo + 4), 0x004E4942);
        assert_eq!((bl % 4, bo + 8 + bl), (0, b.len()), "one BIN chunk, the last");
        let bin = &b[bo + 8..];
        let j = crate::json::parse(text).unwrap();
        assert_eq!(get(get(&j, "asset").unwrap(), "version"), Some(&Json::Str("2.0".into())));
        // buffer
        let buffers = arr(&j, "buffers");
        assert_eq!(buffers.len(), 1);
        assert!(get(&buffers[0], "uri").is_none());
        let blen = idx(&buffers[0], "byteLength");
        assert!(blen >= 1 && blen <= bl && bl - blen <= 3, "buffer {blen} in a chunk of {bl}");
        assert!(bin[blen..].iter().all(|&x| x == 0));
        // buffer views
        let views = arr(&j, "bufferViews");
        let mut view_use = vec![""; views.len()];
        for v in views {
            assert_eq!(idx(v, "buffer"), 0);
            let (off, len) = (num(v, "byteOffset").unwrap_or(0.0) as usize, idx(v, "byteLength"));
            assert!(len >= 1 && off + len <= blen, "view {off}+{len} in {blen}");
            assert!(matches!(num(v, "target"), None | Some(34962.0) | Some(34963.0)));
            assert!(get(v, "byteStride").is_none());
        }
        // accessors
        let accs = arr(&j, "accessors");
        let acc = |a: usize, kind: &'static str, ctype: f64, ty: &str, view_use: &mut Vec<&'static str>| -> (usize, usize) {
            let a = &accs[a];
            assert_eq!(num(a, "componentType"), Some(ctype));
            assert_eq!(get(a, "type"), Some(&Json::Str(ty.into())));
            let count = idx(a, "count");
            assert!(count >= 1);
            let v = idx(a, "bufferView");
            assert!(view_use[v].is_empty() || view_use[v] == kind, "view {v} used as {} and {kind}", view_use[v]);
            view_use[v] = kind;
            assert_eq!(num(&views[v], "target"), Some(if kind == "index" { 34963.0 } else { 34962.0 }));
            let off = num(&views[v], "byteOffset").unwrap_or(0.0) as usize + num(a, "byteOffset").unwrap_or(0.0) as usize;
            assert_eq!(off % 4, 0, "accessor data must start on a multiple of its component size");
            let comps = match ty {
                "SCALAR" => 1,
                "VEC2" => 2,
                _ => 3,
            };
            assert!(num(a, "byteOffset").unwrap_or(0.0) as usize + count * comps * 4 <= idx(&views[v], "byteLength"));
            (off, count)
        };
        let f32_at = |o: usize| f32::from_le_bytes(bin[o..o + 4].try_into().unwrap());
        let materials = arr(&j, "materials");
        let meshes = arr(&j, "meshes");
        assert_eq!(meshes.len(), 1);
        let prims = arr(&meshes[0], "primitives");
        assert!(!prims.is_empty());
        let (mut pos, mut tris, mut tri_mat) = (Vec::new(), Vec::new(), Vec::new());
        for (pi, p) in prims.iter().enumerate() {
            assert_eq!(num(p, "mode").unwrap_or(4.0), 4.0);
            let at = get(p, "attributes").unwrap();
            let pa = idx(at, "POSITION");
            let (po, pn) = acc(pa, "vertex", 5126.0, "VEC3", &mut view_use);
            // POSITION: finite, min and max present and exact
            let ps: Vec<[f32; 3]> = (0..pn).map(|i| [f32_at(po + i * 12), f32_at(po + i * 12 + 4), f32_at(po + i * 12 + 8)]).collect();
            assert!(ps.iter().flatten().all(|c| c.is_finite()));
            for (key, pick) in [("min", f32::min as fn(f32, f32) -> f32), ("max", f32::max)] {
                let want = arr(&accs[pa], key);
                assert_eq!(want.len(), 3, "POSITION needs {key}");
                for k in 0..3 {
                    let real = ps.iter().map(|q| q[k]).reduce(pick).unwrap();
                    let Json::Num(w) = want[k] else { panic!("{key}") };
                    assert_eq!(w as f32, real, "{key}[{k}]");
                }
            }
            if pi == 0 {
                pos = ps;
            }
            let mat = idx(p, "material");
            let m = &materials[mat];
            let pbr = get(m, "pbrMetallicRoughness").unwrap();
            let f = arr(pbr, "baseColorFactor");
            assert_eq!(f.len(), 4);
            assert!(f.iter().all(|c| matches!(c, Json::Num(n) if (0.0..=1.0).contains(n))));
            for k in ["metallicFactor", "roughnessFactor"] {
                assert!((0.0..=1.0).contains(&num(pbr, k).unwrap()));
            }
            match get(at, "TEXCOORD_0") {
                Some(_) => {
                    let (to, tn) = acc(idx(at, "TEXCOORD_0"), "vertex", 5126.0, "VEC2", &mut view_use);
                    assert_eq!(tn, pn, "every attribute of a primitive has the same count");
                    assert!((0..tn * 2).all(|i| f32_at(to + i * 4).is_finite()));
                    let bt = get(pbr, "baseColorTexture").unwrap();
                    assert_eq!(num(bt, "texCoord").unwrap_or(0.0), 0.0);
                    let tex = &arr(&j, "textures")[idx(bt, "index")];
                    let smp = &arr(&j, "samplers")[idx(tex, "sampler")];
                    assert!(matches!(num(smp, "magFilter"), None | Some(9728.0) | Some(9729.0)));
                    assert!(matches!(num(smp, "minFilter"), None | Some(9728.0) | Some(9729.0) | Some(9984.0) | Some(9985.0) | Some(9986.0) | Some(9987.0)));
                    for k in ["wrapS", "wrapT"] {
                        assert!(matches!(num(smp, k), None | Some(33071.0) | Some(33648.0) | Some(10497.0)));
                    }
                    let img = &arr(&j, "images")[idx(tex, "source")];
                    assert_eq!(get(img, "mimeType"), Some(&Json::Str("image/png".into())));
                    assert!(get(img, "uri").is_none());
                    let iv = idx(img, "bufferView");
                    assert!(view_use[iv].is_empty() || view_use[iv] == "image");
                    view_use[iv] = "image";
                    assert!(get(&views[iv], "target").is_none(), "an image view has no target");
                    let io = num(&views[iv], "byteOffset").unwrap_or(0.0) as usize;
                    let png = &bin[io..io + idx(&views[iv], "byteLength")];
                    assert_eq!(&png[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
                    crate::png::png_decode(png).unwrap();
                }
                None => assert!(get(pbr, "baseColorTexture").is_none(), "a texture needs TEXCOORD_0"),
            }
            let (io, n) = acc(idx(p, "indices"), "index", 5125.0, "SCALAR", &mut view_use);
            assert_eq!(n % 3, 0);
            for t in 0..n / 3 {
                let v = [u32_at(bin, io + t * 12), u32_at(bin, io + t * 12 + 4), u32_at(bin, io + t * 12 + 8)];
                assert!(v.iter().all(|&i| (i as usize) < pn), "index {v:?} of {pn}");
                tris.push(v);
                tri_mat.push(mat);
            }
        }
        assert!(view_use.iter().all(|u| !u.is_empty()), "unused buffer view: {view_use:?}");
        // scene -> node -> mesh
        let scenes = arr(&j, "scenes");
        let nodes = arr(&j, "nodes");
        assert!(idx(&j, "scene") < scenes.len());
        for s in scenes {
            for n in arr(s, "nodes") {
                let Json::Num(n) = n else { panic!("node") };
                assert_eq!(idx(&nodes[*n as usize], "mesh"), 0);
            }
        }
        (pos, tris, tri_mat)
    }

    /// Triangle normals (counter-clockwise = front, as glTF has it) point away from the mesh's middle.
    fn winding_outward(pos: &[[f32; 3]], tris: &[[u32; 3]]) -> bool {
        let n = pos.len() as f32;
        let mid = [0, 1, 2].map(|k| pos.iter().map(|p| p[k]).sum::<f32>() / n);
        tris.iter().all(|t| {
            let [a, b, c] = t.map(|i| pos[i as usize]);
            let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
            let nrm = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            (0..3).map(|k| nrm[k] * (a[k] - mid[k])).sum::<f32>() > 0.0
        })
    }

    #[test]
    fn glb_passes_the_strict_rules() {
        let dir = crate::testutil::tmp("glb_strict");
        let png = crate::png::png_encode_rgb(2, 1, &[[1, 2, 3], [4, 5, 6]]);
        let uv = |p: [f64; 3], n: [f64; 3]| [(p[0] / 8.0 + if n[1].abs() < 0.5 { 0.5 } else { 0.0 }).clamp(0.0, 1.0), p[2].clamp(0.0, 1.0)];
        for (name, m) in [("plate", crate::out_obj::tests::plate_mesh()), ("cube", cube(0.0)), ("tj", tjunction_box())] {
            let p = dir.join(format!("{name}.glb"));
            write_glb(&p, &m).unwrap();
            let (pos, tris, _) = validate(&std::fs::read(&p).unwrap());
            assert_eq!(tris.len(), m.tri_count());
            assert!(winding_outward(&pos, &tris), "{name}");
            // y-up: glTF y is the mesh's z
            let hi = |k: usize| pos.iter().map(|q| q[k]).fold(f32::MIN, f32::max);
            let mz = m.verts.iter().map(|q| q[2]).fold(f64::MIN, f64::max) as f32;
            assert_eq!(hi(1), mz);
            let p = dir.join(format!("{name}-t.glb"));
            write_glb_textured(&p, &m, uv, &png).unwrap();
            let (pos, tris, _) = validate(&std::fs::read(&p).unwrap());
            assert_eq!(tris.len(), m.tri_count());
            assert!(winding_outward(&pos, &tris), "{name} textured");
        }
    }

    #[test]
    fn glb_refuses_what_it_cannot_write_validly() {
        let dir = crate::testutil::tmp("glb_refuse");
        let p = dir.join("x.glb");
        let png = crate::png::png_encode_rgb(1, 1, &[[1, 2, 3]]);
        let uv = |_: [f64; 3], _: [f64; 3]| [0.0, 0.0];
        let both = |m: &Mesh| (write_glb(&p, m).unwrap_err(), write_glb_textured(&p, m, uv, &png).unwrap_err());
        // no triangle: an accessor of count 0 and empty arrays are not valid glTF
        assert_eq!(both(&Mesh::default()), ("glb: the mesh has no triangles".to_string(), "glb: the mesh has no triangles".to_string()));
        // a vertex that is not a number
        let mut m = cube(0.0);
        m.verts[3][1] = f64::NAN;
        assert_eq!(both(&m).0, "glb: vertex 3 is not finite");
        let mut m = cube(0.0);
        m.verts[2][0] = 1e300; // finite as f64, infinite as f32
        assert_eq!(both(&m).1, "glb: vertex 2 is not finite");
        // a face that names a vertex that is not there
        let mut m = cube(0.0);
        m.faces[1].v[0] = 99;
        assert_eq!(both(&m).0, "glb: face 1 uses vertex 99 of 8");
        // a texture coordinate that is not a number
        let bad_uv = |_: [f64; 3], _: [f64; 3]| [f64::NAN, 0.0];
        assert_eq!(write_glb_textured(&p, &cube(0.0), bad_uv, &png).unwrap_err(), "glb: a texture coordinate is not finite");
        assert!(!p.exists());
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
