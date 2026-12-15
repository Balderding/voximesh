//! std-only PNG decoder (8-bit, non-interlaced, colour types 0/2/3/4/6, to straight RGBA) and a small
//! encoder (8-bit RGB, stored zlib blocks).

use crate::inflate::zlib_decompress;
use std::path::Path;

pub struct Image {
    pub w: usize,
    pub h: usize,
    /// Row-major from the top row, straight (non-premultiplied) RGBA.
    pub px: Vec<[u8; 4]>,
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

fn unfilter(raw: &[u8], w: usize, h: usize, bpp: usize) -> Result<Vec<u8>, String> {
    let stride = w * bpp;
    let mut out = vec![0u8; stride * h];
    for y in 0..h {
        let f = raw[y * (stride + 1)];
        let src = &raw[y * (stride + 1) + 1..(y + 1) * (stride + 1)];
        for x in 0..stride {
            let a = if x >= bpp { out[y * stride + x - bpp] as i32 } else { 0 };
            let b = if y > 0 { out[(y - 1) * stride + x] as i32 } else { 0 };
            let c = if y > 0 && x >= bpp { out[(y - 1) * stride + x - bpp] as i32 } else { 0 };
            let pred = match f {
                0 => 0,
                1 => a,
                2 => b,
                3 => (a + b) / 2,
                4 => {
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
                _ => return Err(format!("png: bad filter type {f}")),
            };
            out[y * stride + x] = src[x].wrapping_add(pred as u8);
        }
    }
    Ok(out)
}

pub fn png_decode(b: &[u8]) -> Result<Image, String> {
    if b.len() < 8 || b[..8] != [137, 80, 78, 71, 13, 10, 26, 10] {
        return Err("png: not a PNG file".into());
    }
    let mut pos = 8;
    let (mut w, mut h, mut ct) = (0usize, 0usize, 0u8);
    let mut seen_ihdr = false;
    let mut plte: Vec<u8> = vec![];
    let mut trns: Vec<u8> = vec![];
    let mut idat: Vec<u8> = vec![];
    loop {
        let head = b.get(pos..pos + 8).ok_or("png: truncated")?;
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let ty = &head[4..8];
        let data = b.get(pos + 8..pos + 8 + len).ok_or("png: truncated")?;
        let c = b.get(pos + 8 + len..pos + 12 + len).ok_or("png: truncated")?;
        if u32::from_be_bytes([c[0], c[1], c[2], c[3]]) != crc32(&[ty, data]) {
            return Err("png: crc mismatch".into());
        }
        pos += 12 + len;
        if !seen_ihdr && ty != b"IHDR" {
            return Err("png: IHDR must be first".into());
        }
        match ty {
            b"IHDR" => {
                if seen_ihdr || len != 13 {
                    return Err("png: bad IHDR".into());
                }
                seen_ihdr = true;
                w = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
                h = u32::from_be_bytes([data[4], data[5], data[6], data[7]]) as usize;
                if !(1..=4096).contains(&w) || !(1..=4096).contains(&h) {
                    return Err(format!("png: bad size {w}x{h}"));
                }
                if data[8] != 8 {
                    return Err(format!("png: bit depth {} not supported", data[8]));
                }
                ct = data[9];
                if !matches!(ct, 0 | 2 | 3 | 4 | 6) {
                    return Err(format!("png: colour type {ct} not supported"));
                }
                if data[12] != 0 {
                    return Err("png: interlaced PNG not supported".into());
                }
            }
            b"PLTE" => plte = data.to_vec(),
            b"tRNS" => trns = data.to_vec(),
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ if ty[0] & 0x20 == 0 => return Err(format!("png: unknown critical chunk {}", String::from_utf8_lossy(ty))),
            _ => {}
        }
    }
    let bpp = match ct {
        0 | 3 => 1,
        4 => 2,
        2 => 3,
        _ => 4,
    };
    if ct == 3 && plte.len() < 3 {
        return Err("png: palette image without PLTE".into());
    }
    let raw = zlib_decompress(&idat, h * (1 + w * bpp)).map_err(|e| format!("png: {e}"))?;
    if raw.len() != h * (1 + w * bpp) {
        return Err("png: truncated image data".into());
    }
    let s = unfilter(&raw, w, h, bpp)?;
    let mut px = Vec::with_capacity(w * h);
    for p in s.chunks(bpp) {
        px.push(match ct {
            0 => {
                let a = if trns.len() >= 2 && trns[1] == p[0] { 0 } else { 255 };
                [p[0], p[0], p[0], a]
            }
            2 => {
                let a = if trns.len() >= 6 && trns[1] == p[0] && trns[3] == p[1] && trns[5] == p[2] { 0 } else { 255 };
                [p[0], p[1], p[2], a]
            }
            3 => {
                let i = p[0] as usize;
                let c = plte.get(i * 3..i * 3 + 3).ok_or("png: palette index out of range")?;
                [c[0], c[1], c[2], trns.get(i).copied().unwrap_or(255)]
            }
            4 => [p[0], p[0], p[0], p[1]],
            _ => [p[0], p[1], p[2], p[3]],
        });
    }
    Ok(Image { w, h, px })
}

pub fn png_read(path: &Path) -> Result<Image, String> {
    let b = std::fs::read(path).map_err(|e| format!("png: {}: {e}", path.display()))?;
    png_decode(&b).map_err(|e| format!("{e} ({})", path.display()))
}

/// zlib stream of `data` in stored (uncompressed) blocks, with its adler32.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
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

fn put_chunk(out: &mut Vec<u8>, id: &[u8; 4], c: &[u8]) {
    out.extend_from_slice(&(c.len() as u32).to_be_bytes());
    out.extend_from_slice(id);
    out.extend_from_slice(c);
    out.extend_from_slice(&crc32(&[id, c]).to_be_bytes());
}

/// An 8-bit RGB PNG of `px` (row-major from the top, `w * h` pixels), filter 0, stored zlib blocks:
/// the same pixels always give the same bytes.
pub fn png_encode_rgb(w: usize, h: usize, px: &[[u8; 3]]) -> Vec<u8> {
    assert_eq!(px.len(), w * h, "png_encode_rgb: {} pixels for {w}x{h}", px.len());
    let mut raw = Vec::with_capacity(h * (1 + 3 * w));
    for row in px.chunks(w.max(1)) {
        raw.push(0);
        for p in row {
            raw.extend_from_slice(p);
        }
    }
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut out = vec![137, 80, 78, 71, 13, 10, 26, 10];
    put_chunk(&mut out, b"IHDR", &ihdr);
    put_chunk(&mut out, b"IDAT", &zlib_stored(&raw));
    put_chunk(&mut out, b"IEND", &[]);
    out
}

/// Like `png_encode_rgb`, 8-bit RGBA (colour type 6, straight alpha).
pub fn png_encode_rgba(w: usize, h: usize, px: &[[u8; 4]]) -> Vec<u8> {
    assert_eq!(px.len(), w * h, "png_encode_rgba: {} pixels for {w}x{h}", px.len());
    let mut raw = Vec::with_capacity(h * (1 + 4 * w));
    for row in px.chunks(w.max(1)) {
        raw.push(0);
        for p in row {
            raw.extend_from_slice(p);
        }
    }
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut out = vec![137, 80, 78, 71, 13, 10, 26, 10];
    put_chunk(&mut out, b"IHDR", &ihdr);
    put_chunk(&mut out, b"IDAT", &zlib_stored(&raw));
    put_chunk(&mut out, b"IEND", &[]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{data_sprites, png_bytes, rgba_png, tmp};

    #[test]
    fn png_encode_rgba_round_trips() {
        let (w, h) = (130usize, 140usize); // 72 940 raw bytes: more than one stored block
        let px: Vec<[u8; 4]> = (0..w * h).map(|i| [(i % 251) as u8, (i / 7 % 256) as u8, (i * 13 % 256) as u8, (i % 3 * 127) as u8]).collect();
        let b = png_encode_rgba(w, h, &px);
        assert_eq!(b[25], 6);
        let im = png_decode(&b).unwrap();
        assert_eq!((im.w, im.h), (w, h));
        assert_eq!(im.px, px);
        assert_eq!(png_encode_rgba(w, h, &px), b);
    }

    #[test]
    fn png_encode_round_trips() {
        // 200 x 120 RGB = 72 120 raw bytes: more than one stored block
        let (w, h) = (200usize, 120usize);
        let px: Vec<[u8; 3]> = (0..w * h).map(|i| [(i % 251) as u8, (i / 7 % 256) as u8, (i * 13 % 256) as u8]).collect();
        let b = png_encode_rgb(w, h, &px);
        let im = png_decode(&b).unwrap();
        assert_eq!((im.w, im.h), (w, h));
        let want: Vec<[u8; 4]> = px.iter().map(|p| [p[0], p[1], p[2], 255]).collect();
        assert_eq!(im.px, want);
        assert_eq!(b, png_encode_rgb(w, h, &px));
        let one = png_decode(&png_encode_rgb(1, 1, &[[9, 8, 7]])).unwrap();
        assert_eq!(one.px, [[9, 8, 7, 255]]);
    }

    #[test]
    fn png_filters() {
        let px = [[255, 0, 0, 255], [0, 255, 0, 128], [0, 0, 255, 0], [10, 20, 30, 255], [200, 100, 50, 7], [1, 2, 3, 4]];
        for f in 0..=4u8 {
            let raw: Vec<u8> = px.iter().flatten().copied().collect();
            let im = png_decode(&png_bytes(3, 2, 6, &raw, f, None, None)).unwrap();
            assert_eq!((im.w, im.h), (3, 2), "filter {f}");
            assert_eq!(im.px, px, "filter {f}");
        }
        assert_eq!(png_decode(&rgba_png(3, 2, &px)).unwrap().px, px);
    }

    #[test]
    fn png_colour_types() {
        let g = png_decode(&png_bytes(2, 1, 0, &[0, 200], 0, None, None)).unwrap();
        assert_eq!(g.px, [[0, 0, 0, 255], [200, 200, 200, 255]]);
        let ga = png_decode(&png_bytes(2, 1, 4, &[10, 20, 30, 0], 1, None, None)).unwrap();
        assert_eq!(ga.px, [[10, 10, 10, 20], [30, 30, 30, 0]]);
        let rgb = png_decode(&png_bytes(2, 1, 2, &[5, 6, 7, 0, 0, 1], 2, None, Some(&[0, 0, 0, 0, 0, 1]))).unwrap();
        assert_eq!(rgb.px, [[5, 6, 7, 255], [0, 0, 1, 0]]);
        let g2 = png_decode(&png_bytes(2, 1, 0, &[0, 200], 0, None, Some(&[0, 200]))).unwrap();
        assert_eq!(g2.px, [[0, 0, 0, 255], [200, 200, 200, 0]]);
        let pal = png_decode(&png_bytes(3, 1, 3, &[0, 1, 2], 4, Some(&[1, 2, 3, 4, 5, 6, 7, 8, 9]), Some(&[0]))).unwrap();
        assert_eq!(pal.px, [[1, 2, 3, 0], [4, 5, 6, 255], [7, 8, 9, 255]]);
    }

    #[test]
    fn png_rejects() {
        let good = png_bytes(2, 1, 0, &[0, 200], 0, None, None);
        // IHDR data starts at byte 16: w(4) h(4) depth(1) ct(1) comp(1) filter(1) interlace(1).
        let fix_crc = |v: &mut Vec<u8>| {
            let c = crc32(&[&v[12..29]]);
            v[29..33].copy_from_slice(&c.to_be_bytes());
        };
        let mut v = good.clone();
        v[28] = 1;
        fix_crc(&mut v);
        assert!(png_decode(&v).err().unwrap().contains("interlaced"));
        let mut v = good.clone();
        v[24] = 16;
        fix_crc(&mut v);
        assert!(png_decode(&v).err().unwrap().contains("bit depth 16"));
        let mut v = good.clone();
        v[29] ^= 1;
        assert!(png_decode(&v).err().unwrap().contains("crc"));
        assert!(png_decode(&good[..40]).err().unwrap().contains("truncated"));
        assert!(png_decode(b"nope").is_err());
        let _ = tmp("png_rejects");
    }

    #[test]
    fn reads_all_sprites() {
        let Some(dir) = data_sprites() else { return };
        let mut n = 0;
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "png") {
                png_read(&p).unwrap_or_else(|e| panic!("{e}"));
                n += 1;
            }
        }
        assert!(n > 0, "no png in {}", dir.display());
        let im = png_read(&dir.join("004-shortsword.png")).unwrap();
        assert_eq!((im.w, im.h), (16, 16));
        assert_eq!(im.px[0][3], 0);
        assert_eq!(im.px[17], [0, 0, 0, 255]);
    }
}
