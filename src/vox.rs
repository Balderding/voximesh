//! MagicaVoxel `.vox` reader and writer (format version 150, first model only).

use std::path::Path;

/// A voxel model. Voxel = `[x, y, z, ci]`, `ci` 1..=255; colour of `ci` is `palette[ci - 1]`.
#[derive(Debug, Clone, PartialEq)]
pub struct VoxModel {
    pub size: [u32; 3],
    pub voxels: Vec<[u8; 4]>,
    pub palette: [[u8; 4]; 256],
    pub warnings: Vec<String>,
}

/// MagicaVoxel's built-in default palette (RGBA), read from the palette image `pal0.png`
/// shipped in the local MagicaVoxel install. Entry `i` is the colour of index `i + 1`.
pub const DEFAULT_PALETTE: [[u8; 4]; 256] = [
    [255, 255, 255, 255], [255, 255, 204, 255], [255, 255, 153, 255], [255, 255, 102, 255], [255, 255, 51, 255], [255, 255, 0, 255], [255, 204, 255, 255], [255, 204, 204, 255],
    [255, 204, 153, 255], [255, 204, 102, 255], [255, 204, 51, 255], [255, 204, 0, 255], [255, 153, 255, 255], [255, 153, 204, 255], [255, 153, 153, 255], [255, 153, 102, 255],
    [255, 153, 51, 255], [255, 153, 0, 255], [255, 102, 255, 255], [255, 102, 204, 255], [255, 102, 153, 255], [255, 102, 102, 255], [255, 102, 51, 255], [255, 102, 0, 255],
    [255, 51, 255, 255], [255, 51, 204, 255], [255, 51, 153, 255], [255, 51, 102, 255], [255, 51, 51, 255], [255, 51, 0, 255], [255, 0, 255, 255], [255, 0, 204, 255],
    [255, 0, 153, 255], [255, 0, 102, 255], [255, 0, 51, 255], [255, 0, 0, 255], [204, 255, 255, 255], [204, 255, 204, 255], [204, 255, 153, 255], [204, 255, 102, 255],
    [204, 255, 51, 255], [204, 255, 0, 255], [204, 204, 255, 255], [204, 204, 204, 255], [204, 204, 153, 255], [204, 204, 102, 255], [204, 204, 51, 255], [204, 204, 0, 255],
    [204, 153, 255, 255], [204, 153, 204, 255], [204, 153, 153, 255], [204, 153, 102, 255], [204, 153, 51, 255], [204, 153, 0, 255], [204, 102, 255, 255], [204, 102, 204, 255],
    [204, 102, 153, 255], [204, 102, 102, 255], [204, 102, 51, 255], [204, 102, 0, 255], [204, 51, 255, 255], [204, 51, 204, 255], [204, 51, 153, 255], [204, 51, 102, 255],
    [204, 51, 51, 255], [204, 51, 0, 255], [204, 0, 255, 255], [204, 0, 204, 255], [204, 0, 153, 255], [204, 0, 102, 255], [204, 0, 51, 255], [204, 0, 0, 255],
    [153, 255, 255, 255], [153, 255, 204, 255], [153, 255, 153, 255], [153, 255, 102, 255], [153, 255, 51, 255], [153, 255, 0, 255], [153, 204, 255, 255], [153, 204, 204, 255],
    [153, 204, 153, 255], [153, 204, 102, 255], [153, 204, 51, 255], [153, 204, 0, 255], [153, 153, 255, 255], [153, 153, 204, 255], [153, 153, 153, 255], [153, 153, 102, 255],
    [153, 153, 51, 255], [153, 153, 0, 255], [153, 102, 255, 255], [153, 102, 204, 255], [153, 102, 153, 255], [153, 102, 102, 255], [153, 102, 51, 255], [153, 102, 0, 255],
    [153, 51, 255, 255], [153, 51, 204, 255], [153, 51, 153, 255], [153, 51, 102, 255], [153, 51, 51, 255], [153, 51, 0, 255], [153, 0, 255, 255], [153, 0, 204, 255],
    [153, 0, 153, 255], [153, 0, 102, 255], [153, 0, 51, 255], [153, 0, 0, 255], [102, 255, 255, 255], [102, 255, 204, 255], [102, 255, 153, 255], [102, 255, 102, 255],
    [102, 255, 51, 255], [102, 255, 0, 255], [102, 204, 255, 255], [102, 204, 204, 255], [102, 204, 153, 255], [102, 204, 102, 255], [102, 204, 51, 255], [102, 204, 0, 255],
    [102, 153, 255, 255], [102, 153, 204, 255], [102, 153, 153, 255], [102, 153, 102, 255], [102, 153, 51, 255], [102, 153, 0, 255], [102, 102, 255, 255], [102, 102, 204, 255],
    [102, 102, 153, 255], [102, 102, 102, 255], [102, 102, 51, 255], [102, 102, 0, 255], [102, 51, 255, 255], [102, 51, 204, 255], [102, 51, 153, 255], [102, 51, 102, 255],
    [102, 51, 51, 255], [102, 51, 0, 255], [102, 0, 255, 255], [102, 0, 204, 255], [102, 0, 153, 255], [102, 0, 102, 255], [102, 0, 51, 255], [102, 0, 0, 255],
    [51, 255, 255, 255], [51, 255, 204, 255], [51, 255, 153, 255], [51, 255, 102, 255], [51, 255, 51, 255], [51, 255, 0, 255], [51, 204, 255, 255], [51, 204, 204, 255],
    [51, 204, 153, 255], [51, 204, 102, 255], [51, 204, 51, 255], [51, 204, 0, 255], [51, 153, 255, 255], [51, 153, 204, 255], [51, 153, 153, 255], [51, 153, 102, 255],
    [51, 153, 51, 255], [51, 153, 0, 255], [51, 102, 255, 255], [51, 102, 204, 255], [51, 102, 153, 255], [51, 102, 102, 255], [51, 102, 51, 255], [51, 102, 0, 255],
    [51, 51, 255, 255], [51, 51, 204, 255], [51, 51, 153, 255], [51, 51, 102, 255], [51, 51, 51, 255], [51, 51, 0, 255], [51, 0, 255, 255], [51, 0, 204, 255],
    [51, 0, 153, 255], [51, 0, 102, 255], [51, 0, 51, 255], [51, 0, 0, 255], [0, 255, 255, 255], [0, 255, 204, 255], [0, 255, 153, 255], [0, 255, 102, 255],
    [0, 255, 51, 255], [0, 255, 0, 255], [0, 204, 255, 255], [0, 204, 204, 255], [0, 204, 153, 255], [0, 204, 102, 255], [0, 204, 51, 255], [0, 204, 0, 255],
    [0, 153, 255, 255], [0, 153, 204, 255], [0, 153, 153, 255], [0, 153, 102, 255], [0, 153, 51, 255], [0, 153, 0, 255], [0, 102, 255, 255], [0, 102, 204, 255],
    [0, 102, 153, 255], [0, 102, 102, 255], [0, 102, 51, 255], [0, 102, 0, 255], [0, 51, 255, 255], [0, 51, 204, 255], [0, 51, 153, 255], [0, 51, 102, 255],
    [0, 51, 51, 255], [0, 51, 0, 255], [0, 0, 255, 255], [0, 0, 204, 255], [0, 0, 153, 255], [0, 0, 102, 255], [0, 0, 51, 255], [238, 0, 0, 255],
    [221, 0, 0, 255], [187, 0, 0, 255], [170, 0, 0, 255], [136, 0, 0, 255], [119, 0, 0, 255], [85, 0, 0, 255], [68, 0, 0, 255], [34, 0, 0, 255],
    [17, 0, 0, 255], [0, 238, 0, 255], [0, 221, 0, 255], [0, 187, 0, 255], [0, 170, 0, 255], [0, 136, 0, 255], [0, 119, 0, 255], [0, 85, 0, 255],
    [0, 68, 0, 255], [0, 34, 0, 255], [0, 17, 0, 255], [0, 0, 238, 255], [0, 0, 221, 255], [0, 0, 187, 255], [0, 0, 170, 255], [0, 0, 136, 255],
    [0, 0, 119, 255], [0, 0, 85, 255], [0, 0, 68, 255], [0, 0, 34, 255], [0, 0, 17, 255], [238, 238, 238, 255], [221, 221, 221, 255], [187, 187, 187, 255],
    [170, 170, 170, 255], [136, 136, 136, 255], [119, 119, 119, 255], [85, 85, 85, 255], [68, 68, 68, 255], [34, 34, 34, 255], [17, 17, 17, 255], [0, 0, 0, 255],
];

fn trunc() -> String {
    "vox file truncated".to_string()
}

fn u32_at(b: &[u8], p: usize) -> Result<u32, String> {
    let s = b.get(p..p.checked_add(4).ok_or_else(trunc)?).ok_or_else(trunc)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

struct Parse {
    sizes: Vec<[u32; 3]>,
    models: Vec<Vec<[u8; 4]>>,
    palette: Option<[[u8; 4]; 256]>,
}

/// Walk the chunks in `b[start..end]`; recurse into the top-level MAIN's children, skip everything else.
/// MAIN is only valid at the top (depth 0): a nested MAIN is an error, so crafted files cannot recurse deeply.
fn walk(b: &[u8], start: usize, end: usize, depth: usize, p: &mut Parse) -> Result<(), String> {
    let mut pos = start;
    while pos < end {
        if end - pos < 12 {
            return Err(trunc());
        }
        let id = &b[pos..pos + 4];
        let clen = u32_at(b, pos + 4)? as usize;
        let kids = u32_at(b, pos + 8)? as usize;
        let cstart = pos + 12;
        let cend = cstart.checked_add(clen).ok_or_else(trunc)?;
        let kend = cend.checked_add(kids).ok_or_else(trunc)?;
        if kend > end {
            return Err(trunc());
        }
        let c = &b[cstart..cend];
        match id {
            b"MAIN" => {
                if depth > 0 {
                    return Err("vox file has a nested MAIN chunk".into());
                }
                walk(b, cend, kend, depth + 1, p)?
            }
            b"SIZE" => {
                if c.len() < 12 {
                    return Err("vox SIZE chunk truncated".into());
                }
                p.sizes.push([u32_at(c, 0)?, u32_at(c, 4)?, u32_at(c, 8)?]);
            }
            b"XYZI" => {
                let n = u32_at(c, 0)? as usize;
                let need = n.checked_mul(4).and_then(|v| v.checked_add(4)).ok_or_else(trunc)?;
                if c.len() < need {
                    return Err("vox XYZI chunk truncated".into());
                }
                p.models.push(c[4..need].chunks_exact(4).map(|v| [v[0], v[1], v[2], v[3]]).collect());
            }
            b"RGBA" => {
                if c.len() < 1024 {
                    return Err("vox RGBA chunk truncated".into());
                }
                let mut pal = [[0u8; 4]; 256];
                for (i, e) in pal.iter_mut().enumerate() {
                    e.copy_from_slice(&c[i * 4..i * 4 + 4]);
                }
                p.palette = Some(pal);
            }
            _ => {}
        }
        pos = kend;
    }
    Ok(())
}

pub fn read(path: &Path) -> Result<VoxModel, String> {
    let b = std::fs::read(path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
    parse(&b)
}

pub fn parse(b: &[u8]) -> Result<VoxModel, String> {
    if b.len() < 8 {
        return Err("vox file truncated".into());
    }
    if &b[0..4] != b"VOX " {
        return Err("not a .vox file (missing VOX header)".into());
    }
    let mut p = Parse { sizes: vec![], models: vec![], palette: None };
    walk(b, 8, b.len(), 0, &mut p)?;
    if p.models.is_empty() {
        return Err("vox file has no model (no XYZI chunk)".into());
    }
    let mut warnings = Vec::new();
    if p.models.len() > 1 {
        warnings.push(format!("{} models in file, using the first", p.models.len()));
    }
    let size = *p.sizes.first().ok_or("vox file has no SIZE chunk")?;
    if size.iter().any(|&s| s > 256) {
        return Err(format!("model size {:?} exceeds 256 per axis", size));
    }
    let voxels: Vec<[u8; 4]> = p.models.swap_remove(0).into_iter().filter(|v| v[3] != 0).collect();
    for v in &voxels {
        if v[0] as u32 >= size[0] || v[1] as u32 >= size[1] || v[2] as u32 >= size[2] {
            return Err(format!("voxel ({}, {}, {}) outside model size {:?}", v[0], v[1], v[2], size));
        }
    }
    Ok(VoxModel { size, voxels, palette: p.palette.unwrap_or(DEFAULT_PALETTE), warnings })
}

fn chunk(out: &mut Vec<u8>, id: &[u8; 4], content: &[u8]) {
    out.extend_from_slice(id);
    out.extend_from_slice(&(content.len() as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(content);
}

pub fn to_bytes(m: &VoxModel) -> Result<Vec<u8>, String> {
    if m.size.iter().any(|&s| s > 256) {
        return Err(format!("model size {:?} exceeds 256 per axis", m.size));
    }
    let mut size = Vec::new();
    for s in m.size {
        size.extend_from_slice(&s.to_le_bytes());
    }
    let mut xyzi = (m.voxels.len() as u32).to_le_bytes().to_vec();
    for v in &m.voxels {
        xyzi.extend_from_slice(v);
    }
    let pal: Vec<u8> = m.palette.iter().flatten().copied().collect();
    let mut kids = Vec::new();
    chunk(&mut kids, b"SIZE", &size);
    chunk(&mut kids, b"XYZI", &xyzi);
    chunk(&mut kids, b"RGBA", &pal);
    let mut out = b"VOX ".to_vec();
    out.extend_from_slice(&150u32.to_le_bytes());
    out.extend_from_slice(b"MAIN");
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(kids.len() as u32).to_le_bytes());
    out.extend_from_slice(&kids);
    Ok(out)
}

pub fn write(path: &Path, m: &VoxModel) -> Result<(), String> {
    let b = to_bytes(m)?;
    std::fs::write(path, b).map_err(|e| format!("cannot write {}: {}", path.display(), e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{chunk, data, nested_main, tmp, wrap_main};

    fn sample() -> VoxModel {
        let mut palette = [[0u8; 4]; 256];
        for (i, e) in palette.iter_mut().enumerate() {
            *e = [i as u8, (i * 3) as u8, 255 - i as u8, 255];
        }
        VoxModel {
            size: [3, 2, 4],
            voxels: vec![[0, 0, 0, 1], [1, 0, 1, 2], [2, 1, 3, 255], [1, 1, 2, 7], [0, 1, 0, 9]],
            palette,
            warnings: vec![],
        }
    }

    fn raw_chunk(id: &[u8; 4], content: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        chunk(&mut v, id, content);
        v
    }

    #[test]
    fn round_trip() {
        let m = sample();
        let f = tmp("vox_round_trip").join("a.vox");
        write(&f, &m).unwrap();
        assert_eq!(read(&f).unwrap(), m);
    }

    #[test]
    fn reads_uwr_item() {
        let Some(d) = data("uwr-items") else { return };
        let m = read(&d.join("003-dagger.vox")).unwrap();
        assert_eq!(m.size, [16, 16, 16]);
        assert!(!m.voxels.is_empty());
        assert!(m.voxels.iter().all(|v| v[1] == 8));
    }

    #[test]
    fn skips_unknown_chunks() {
        let m = sample();
        let b = to_bytes(&m).unwrap();
        // pull SIZE and XYZI chunk bytes out of a valid file
        let size = b[20..20 + 12 + 12].to_vec();
        let xyzi_len = 4 + 4 * m.voxels.len();
        let xyzi = b[44..44 + 12 + xyzi_len].to_vec();
        let rgba = b[44 + 12 + xyzi_len..].to_vec();
        let mut kids = Vec::new();
        kids.extend(&size);
        kids.extend(&xyzi);
        kids.extend(raw_chunk(b"nTRN", &[1, 2, 3, 4, 5]));
        kids.extend(raw_chunk(b"MATL", &[9; 7]));
        kids.extend(&size);
        kids.extend(&xyzi);
        kids.extend(&rgba);
        let r = parse(&wrap_main(&kids)).unwrap();
        assert_eq!(r.voxels, m.voxels);
        assert_eq!(r.palette, m.palette);
        assert!(r.warnings.iter().any(|w| w == "2 models in file, using the first"));
    }

    #[test]
    fn rejects_truncated() {
        let b = to_bytes(&sample()).unwrap();
        let f = tmp("vox_truncated").join("a.vox");
        std::fs::write(&f, &b[..30]).unwrap();
        let e = read(&f).unwrap_err();
        assert!(e.contains("truncated"), "{}", e);
    }

    #[test]
    fn rejects_oversized_size() {
        let mut size = Vec::new();
        for s in [100000u32, 1, 1] {
            size.extend_from_slice(&s.to_le_bytes());
        }
        let mut xyzi = 1u32.to_le_bytes().to_vec();
        xyzi.extend_from_slice(&[0, 0, 0, 1]);
        let mut kids = raw_chunk(b"SIZE", &size);
        kids.extend(raw_chunk(b"XYZI", &xyzi));
        let e = parse(&wrap_main(&kids)).unwrap_err();
        assert!(e.contains("size"), "{}", e);
    }

    #[test]
    fn rejects_nested_main() {
        let e = parse(&nested_main(10_000)).unwrap_err();
        assert!(e.contains("nested MAIN"), "{}", e);
        // one MAIN inside the top one is already an error
        assert!(parse(&nested_main(2)).unwrap_err().contains("nested MAIN"));
    }

    #[test]
    fn missing_rgba_uses_default_palette() {
        let m = sample();
        let b = to_bytes(&m).unwrap();
        let cut = b.len() - (12 + 1024);
        let mut v = b[..cut].to_vec();
        let main_kids = (cut - 20) as u32;
        v[16..20].copy_from_slice(&main_kids.to_le_bytes());
        let r = parse(&v).unwrap();
        assert_eq!(r.palette, DEFAULT_PALETTE);
        assert_eq!(r.palette[0], [255, 255, 255, 255]);
        assert_eq!(r.palette[1], [255, 255, 204, 255]);
    }

    #[test]
    fn hostile_input_is_an_error_not_a_panic() {
        let good = to_bytes(&sample()).unwrap();
        assert!(parse(&good).is_ok());
        // cut anywhere: an error (the MAIN chunk says how long its children are)
        for cut in 0..good.len() {
            assert!(parse(&good[..cut]).is_err(), "cut at {cut}");
        }
        // any byte of the headers and the first chunks replaced: any outcome but a panic
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut rng = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as usize
        };
        for i in 0..good.len().min(120) {
            for val in [0u8, 1, 4, 0x7f, 0x80, 0xff] {
                let mut v = good.clone();
                v[i] = val;
                let _ = parse(&v);
            }
        }
        for _ in 0..5000 {
            let mut v = good.clone();
            for _ in 0..1 + rng() % 4 {
                let i = rng() % v.len();
                v[i] = rng() as u8;
            }
            if let Ok(m) = parse(&v) {
                assert!(m.size.iter().all(|&s| s <= 256));
                assert!(m.voxels.iter().all(|x| (x[0] as u32) < m.size[0] && (x[1] as u32) < m.size[1] && (x[2] as u32) < m.size[2]));
            }
        }
        // a voxel count far past the end of the chunk, and one that overflows when multiplied by 4
        for n in [2u32, 0x4000_0000, u32::MAX] {
            let mut xyzi = n.to_le_bytes().to_vec();
            xyzi.extend_from_slice(&[0, 0, 0, 1]);
            let mut kids = raw_chunk(b"SIZE", &[1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
            kids.extend(raw_chunk(b"XYZI", &xyzi));
            let e = parse(&wrap_main(&kids)).unwrap_err();
            assert!(e.contains("XYZI chunk truncated"), "{n}: {e}");
        }
        // chunk lengths that run past the end or wrap around
        for (clen, kids) in [(u32::MAX, 0u32), (0, u32::MAX), (u32::MAX, u32::MAX), (0x8000_0000, 0x8000_0000)] {
            let mut v = b"VOX ".to_vec();
            v.extend_from_slice(&150u32.to_le_bytes());
            v.extend_from_slice(b"MAIN");
            v.extend_from_slice(&clen.to_le_bytes());
            v.extend_from_slice(&kids.to_le_bytes());
            v.extend_from_slice(&[0; 40]);
            assert!(parse(&v).unwrap_err().contains("truncated"));
        }
        // short chunks
        assert!(parse(&wrap_main(&raw_chunk(b"SIZE", &[1, 0, 0, 0]))).unwrap_err().contains("SIZE chunk truncated"));
        assert!(parse(&wrap_main(&raw_chunk(b"XYZI", &[]))).unwrap_err().contains("truncated"));
        assert!(parse(&wrap_main(&raw_chunk(b"RGBA", &[0; 1023]))).unwrap_err().contains("RGBA chunk truncated"));
        // a model without its SIZE, a voxel outside the size, no model at all, not a vox file
        assert!(parse(&wrap_main(&raw_chunk(b"XYZI", &[1, 0, 0, 0, 0, 0, 0, 1]))).unwrap_err().contains("no SIZE"));
        let mut kids = raw_chunk(b"SIZE", &[1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
        kids.extend(raw_chunk(b"XYZI", &[1, 0, 0, 0, 0, 1, 0, 1]));
        assert!(parse(&wrap_main(&kids)).unwrap_err().contains("outside model size"));
        assert!(parse(&wrap_main(&[])).unwrap_err().contains("no model"));
        assert!(parse(b"VOXX\x96\0\0\0").unwrap_err().contains("not a .vox file"));
        assert!(parse(b"").unwrap_err().contains("truncated"));
    }
}
