//! Test helpers shared by the unit tests (included from main.rs) and tests/cli.rs.
//! Each test crate uses a different subset, so unused items are expected here.
#![allow(dead_code)]

use std::path::PathBuf;

/// A fresh, empty scratch folder `name` under the cargo target folder (never a fixed drive path).
pub fn tmp(name: &str) -> PathBuf {
    let root = match option_env!("CARGO_TARGET_TMPDIR") {
        Some(d) => PathBuf::from(d),
        None => std::env::var_os("CARGO_TARGET_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"))
            .join("test-tmp"),
    };
    let d = root.join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// `$VOXIMESH_TEST_DATA/<sub>` (the folder holding `uwr-items/` and `uwr-runes-x8/`), or None after
/// printing a skip note, so data tests return early on machines without the model files.
pub fn data(sub: &str) -> Option<PathBuf> {
    match std::env::var_os("VOXIMESH_TEST_DATA") {
        Some(d) => Some(PathBuf::from(d).join(sub)),
        None => {
            println!("skipped: VOXIMESH_TEST_DATA not set");
            None
        }
    }
}

pub fn chunk(out: &mut Vec<u8>, id: &[u8; 4], c: &[u8]) {
    out.extend_from_slice(id);
    out.extend_from_slice(&(c.len() as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(c);
}

/// `VOX ` header + a MAIN chunk whose children are `kids`.
pub fn wrap_main(kids: &[u8]) -> Vec<u8> {
    let mut out = b"VOX ".to_vec();
    out.extend_from_slice(&150u32.to_le_bytes());
    out.extend_from_slice(b"MAIN");
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(kids.len() as u32).to_le_bytes());
    out.extend_from_slice(kids);
    out
}

/// SIZE + XYZI chunks of one model.
pub fn model_chunks(size: [u32; 3], voxels: &[[u8; 4]]) -> Vec<u8> {
    let mut sz = vec![];
    for s in size {
        sz.extend_from_slice(&s.to_le_bytes());
    }
    let mut xyzi = (voxels.len() as u32).to_le_bytes().to_vec();
    for v in voxels {
        xyzi.extend_from_slice(v);
    }
    let mut kids = vec![];
    chunk(&mut kids, b"SIZE", &sz);
    chunk(&mut kids, b"XYZI", &xyzi);
    kids
}

pub fn vox_bytes(size: [u32; 3], voxels: &[[u8; 4]]) -> Vec<u8> {
    wrap_main(&model_chunks(size, voxels))
}

pub fn two_model_vox() -> Vec<u8> {
    let body = model_chunks([1, 1, 1], &[[0, 0, 0, 1]]);
    let mut kids = body.clone();
    kids.extend_from_slice(&body);
    wrap_main(&kids)
}

/// A file with `n` MAIN headers nested inside each other (each child of the one before).
pub fn nested_main(n: usize) -> Vec<u8> {
    let mut out = b"VOX ".to_vec();
    out.extend_from_slice(&150u32.to_le_bytes());
    for i in 0..n {
        out.extend_from_slice(b"MAIN");
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(((n - 1 - i) * 12) as u32).to_le_bytes());
    }
    out
}

/// `$VOXIMESH_SPRITES` (folder of the original 16x16 sprite PNGs), or None after printing a skip note.
pub fn data_sprites() -> Option<PathBuf> {
    match std::env::var_os("VOXIMESH_SPRITES") {
        Some(d) => Some(PathBuf::from(d)),
        None => {
            println!("skipped: VOXIMESH_SPRITES not set");
            None
        }
    }
}

fn crc32(parts: &[&[u8]]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for p in parts {
        for &b in *p {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
    }
    !c
}

/// A zlib stream of stored blocks holding `data`.
pub fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = if data.is_empty() { vec![&[][..]] } else { data.chunks(65535).collect() };
    for (i, b) in blocks.iter().enumerate() {
        out.push((i + 1 == blocks.len()) as u8);
        out.extend_from_slice(&(b.len() as u16).to_le_bytes());
        out.extend_from_slice(&(!(b.len() as u16)).to_le_bytes());
        out.extend_from_slice(b);
    }
    let (mut a, mut s) = (1u32, 0u32);
    for &x in data {
        a = (a + x as u32) % 65521;
        s = (s + a) % 65521;
    }
    out.extend_from_slice(&((s << 16) | a).to_be_bytes());
    out
}

fn png_chunk(out: &mut Vec<u8>, id: &[u8; 4], c: &[u8]) {
    out.extend_from_slice(&(c.len() as u32).to_be_bytes());
    out.extend_from_slice(id);
    out.extend_from_slice(c);
    out.extend_from_slice(&crc32(&[id, c]).to_be_bytes());
}

/// An 8-bit non-interlaced PNG. `raw` is the unfiltered pixel bytes (w * bpp per row); every row gets
/// forward filter `filter` (0-4); the data is wrapped in stored zlib blocks; CRCs are correct.
pub fn png_bytes(w: usize, h: usize, colour_type: u8, raw: &[u8], filter: u8, plte: Option<&[u8]>, trns: Option<&[u8]>) -> Vec<u8> {
    let bpp = match colour_type {
        0 | 3 => 1,
        4 => 2,
        2 => 3,
        _ => 4,
    };
    let stride = w * bpp;
    assert_eq!(raw.len(), stride * h);
    let mut scan = vec![];
    for y in 0..h {
        scan.push(filter);
        for x in 0..stride {
            let a = if x >= bpp { raw[y * stride + x - bpp] as i32 } else { 0 };
            let b = if y > 0 { raw[(y - 1) * stride + x] as i32 } else { 0 };
            let c = if y > 0 && x >= bpp { raw[(y - 1) * stride + x - bpp] as i32 } else { 0 };
            let pred = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => (a + b) / 2,
                _ => {
                    let p = a + b - c;
                    let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
                    if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    }
                }
            };
            scan.push(raw[y * stride + x].wrapping_sub(pred as u8));
        }
    }
    let mut ihdr = (w as u32).to_be_bytes().to_vec();
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, colour_type, 0, 0, 0]);
    let mut out = vec![137, 80, 78, 71, 13, 10, 26, 10];
    png_chunk(&mut out, b"IHDR", &ihdr);
    if let Some(p) = plte {
        png_chunk(&mut out, b"PLTE", p);
    }
    if let Some(t) = trns {
        png_chunk(&mut out, b"tRNS", t);
    }
    png_chunk(&mut out, b"IDAT", &zlib_stored(&scan));
    png_chunk(&mut out, b"IEND", &[]);
    out
}

/// A type-6 (RGBA), filter-0 PNG of `px` (row-major).
pub fn rgba_png(w: usize, h: usize, px: &[[u8; 4]]) -> Vec<u8> {
    let raw: Vec<u8> = px.iter().flatten().copied().collect();
    png_bytes(w, h, 6, &raw, 0, None, None)
}
