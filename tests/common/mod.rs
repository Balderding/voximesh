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
