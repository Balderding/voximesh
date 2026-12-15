//! std-only PNG decoder (every standard colour type and bit depth, tRNS, Adam7 interlace, to straight
//! 8-bit RGBA) and a small encoder (8-bit RGB, stored zlib blocks).

use crate::inflate::zlib_decompress;
use std::path::Path;

pub struct Image {
    pub w: usize,
    pub h: usize,
    /// Row-major from the top row, straight (non-premultiplied) RGBA.
    pub px: Vec<[u8; 4]>,
}

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t[n] = c;
        n += 1;
    }
    t
};

fn crc32(parts: &[&[u8]]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for p in parts {
        for &b in *p {
            c = CRC_TABLE[((c ^ b as u32) & 255) as usize] ^ (c >> 8);
        }
    }
    !c
}

/// Undo the row filters in place: `raw` is `rows` scanlines of `stride` bytes, each after its filter byte.
fn unfilter(raw: &mut [u8], stride: usize, rows: usize, bpp: usize) -> Result<(), String> {
    let line = stride + 1;
    for y in 0..rows {
        let (before, rest) = raw.split_at_mut(y * line);
        let f = rest[0];
        let cur = &mut rest[1..line];
        let prev: Option<&[u8]> = if y > 0 { Some(&before[(y - 1) * line + 1..]) } else { None };
        match (f, prev) {
            (0, _) | (2, None) => {}
            (1, _) => {
                for x in bpp..stride {
                    cur[x] = cur[x].wrapping_add(cur[x - bpp]);
                }
            }
            (2, Some(up)) => {
                for x in 0..stride {
                    cur[x] = cur[x].wrapping_add(up[x]);
                }
            }
            (3, _) => {
                for x in 0..stride {
                    let a = if x >= bpp { cur[x - bpp] as u32 } else { 0 };
                    let b = prev.map_or(0, |up| up[x] as u32);
                    cur[x] = cur[x].wrapping_add(((a + b) / 2) as u8);
                }
            }
            (4, _) => {
                for x in 0..stride {
                    let a = if x >= bpp { cur[x - bpp] as i32 } else { 0 };
                    let b = prev.map_or(0, |up| up[x] as i32);
                    let c = if x >= bpp { prev.map_or(0, |up| up[x - bpp] as i32) } else { 0 };
                    let p = a + b - c;
                    let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
                    let pred = if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    };
                    cur[x] = cur[x].wrapping_add(pred as u8);
                }
            }
            _ => return Err(format!("png: bad filter type {f}")),
        }
    }
    Ok(())
}

/// A `depth`-bit sample as 8 bits: full range to full range (16-bit rounded to nearest).
fn to8(v: u16, depth: u8) -> u8 {
    match depth {
        1 => (v * 255) as u8,
        2 => (v * 85) as u8,
        4 => (v * 17) as u8,
        8 => v as u8,
        _ => ((v as u32 * 255 + 32895) >> 16) as u8,
    }
}

/// What a scanline's samples mean.
struct Format<'a> {
    ct: u8,
    depth: u8,
    plte: &'a [u8],
    /// Palette pictures: alpha per palette entry.
    trns: &'a [u8],
    /// Grey and RGB pictures: the sample values (tRNS) that are fully transparent.
    key: Option<[u16; 3]>,
}

impl Format<'_> {
    /// The `n` pixels of one unfiltered scanline, in order, to `put(column, rgba)`. `samples` is scratch.
    fn row(&self, row: &[u8], n: usize, samples: &mut Vec<u16>, mut put: impl FnMut(usize, [u8; 4])) -> Result<(), String> {
        let depth = self.depth;
        if depth == 8 && self.key.is_none() {
            // the common cases without the per-sample work
            match self.ct {
                6 => row.chunks_exact(4).enumerate().for_each(|(c, p)| put(c, [p[0], p[1], p[2], p[3]])),
                2 => row.chunks_exact(3).enumerate().for_each(|(c, p)| put(c, [p[0], p[1], p[2], 255])),
                4 => row.chunks_exact(2).enumerate().for_each(|(c, p)| put(c, [p[0], p[0], p[0], p[1]])),
                0 => row.iter().enumerate().for_each(|(c, &g)| put(c, [g, g, g, 255])),
                _ => {
                    for (c, &i) in row.iter().enumerate() {
                        put(c, self.palette(i as usize)?);
                    }
                }
            }
            return Ok(());
        }
        samples.clear();
        match depth {
            8 => samples.extend(row.iter().map(|&v| v as u16)),
            16 => samples.extend(row.chunks_exact(2).map(|v| u16::from_be_bytes([v[0], v[1]]))),
            d => {
                // packed from the high bit (grey and palette only: one sample per pixel); the padding
                // bits after the last pixel are not pixels, whatever they hold
                let mask = (1u16 << d) - 1;
                for &byte in row {
                    let mut shift = 8;
                    while shift > 0 {
                        shift -= d;
                        samples.push((byte >> shift) as u16 & mask);
                    }
                }
                samples.truncate(n);
            }
        }
        let s8 = |v: u16| to8(v, depth);
        match self.ct {
            0 => {
                let key = self.key.map(|k| k[0]);
                for (c, &v) in samples.iter().enumerate() {
                    let g = s8(v);
                    put(c, [g, g, g, if key == Some(v) { 0 } else { 255 }]);
                }
            }
            2 => {
                for (c, p) in samples.chunks_exact(3).enumerate() {
                    let a = if self.key == Some([p[0], p[1], p[2]]) { 0 } else { 255 };
                    put(c, [s8(p[0]), s8(p[1]), s8(p[2]), a]);
                }
            }
            3 => {
                for (c, &i) in samples.iter().enumerate() {
                    put(c, self.palette(i as usize)?);
                }
            }
            4 => {
                for (c, p) in samples.chunks_exact(2).enumerate() {
                    let g = s8(p[0]);
                    put(c, [g, g, g, s8(p[1])]);
                }
            }
            _ => {
                for (c, p) in samples.chunks_exact(4).enumerate() {
                    put(c, [s8(p[0]), s8(p[1]), s8(p[2]), s8(p[3])]);
                }
            }
        }
        Ok(())
    }

    fn palette(&self, i: usize) -> Result<[u8; 4], String> {
        match self.plte.get(i * 3..i * 3 + 3) {
            Some(c) => Ok([c[0], c[1], c[2], self.trns.get(i).copied().unwrap_or(255)]),
            None => Err(format!("png: palette index {i} out of range (palette has {} colours)", self.plte.len() / 3)),
        }
    }
}

/// Adam7 passes: (first x, first y, x step, y step).
const ADAM7: [(usize, usize, usize, usize); 7] =
    [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)];

/// Decode a PNG to straight RGBA, 8 bits per channel. All standard colour types and bit depths
/// (grey 1/2/4/8/16, RGB 8/16, palette 1/2/4/8, grey+alpha 8/16, RGBA 8/16), with tRNS, plain or
/// Adam7 interlaced; 16-bit samples are rounded to 8. Size limit 4096 x 4096.
pub fn png_decode(b: &[u8]) -> Result<Image, String> {
    if b.len() < 8 || b[..8] != [137, 80, 78, 71, 13, 10, 26, 10] {
        return Err("png: not a PNG file".into());
    }
    let mut pos = 8usize;
    let (mut w, mut h, mut ct, mut depth, mut interlaced) = (0usize, 0usize, 0u8, 8u8, false);
    let mut seen_ihdr = false;
    let mut plte: &[u8] = &[];
    let mut trns: &[u8] = &[];
    let mut idat: Vec<u8> = vec![];
    loop {
        let head = b.get(pos..).and_then(|r| r.get(..8)).ok_or("png: truncated")?;
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let ty = &head[4..8];
        let rest = &b[pos + 8..];
        if rest.len() < len || rest.len() - len < 4 {
            return Err("png: truncated".into());
        }
        let (data, c) = (&rest[..len], &rest[len..len + 4]);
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
                    return Err(format!("png: bad size {w}x{h} (1 to 4096 per side)"));
                }
                depth = data[8];
                ct = data[9];
                if !matches!(ct, 0 | 2 | 3 | 4 | 6) {
                    return Err(format!("png: colour type {ct} not supported"));
                }
                let ok = match ct {
                    0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
                    3 => matches!(depth, 1 | 2 | 4 | 8),
                    _ => matches!(depth, 8 | 16),
                };
                if !ok {
                    return Err(format!("png: bit depth {depth} not valid for colour type {ct}"));
                }
                if data[10] != 0 || data[11] != 0 {
                    return Err("png: unknown compression or filter method".into());
                }
                interlaced = match data[12] {
                    0 => false,
                    1 => true,
                    m => return Err(format!("png: unknown interlace method {m}")),
                };
            }
            b"PLTE" => {
                if len == 0 || len % 3 != 0 || len > 768 {
                    return Err(format!("png: bad PLTE length {len}"));
                }
                plte = data;
            }
            b"tRNS" => trns = data,
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ if ty[0] & 0x20 == 0 => return Err(format!("png: unknown critical chunk {}", String::from_utf8_lossy(ty))),
            _ => {}
        }
    }
    if ct == 3 && plte.is_empty() {
        return Err("png: palette image without PLTE".into());
    }
    if idat.is_empty() {
        return Err("png: no image data (no IDAT chunk)".into());
    }
    let channels = match ct {
        0 | 3 => 1,
        4 => 2,
        2 => 3,
        _ => 4,
    };
    let bits = channels * depth as usize;
    let bpp = (bits / 8).max(1);
    let stride_of = |pw: usize| (pw * bits).div_ceil(8);
    // (first x, first y, x step, y step, columns, rows) of each pass that has pixels
    let passes: Vec<(usize, usize, usize, usize, usize, usize)> = if interlaced {
        ADAM7
            .iter()
            .filter(|p| w > p.0 && h > p.1)
            .map(|&(xs, ys, dx, dy)| (xs, ys, dx, dy, (w - xs).div_ceil(dx), (h - ys).div_ceil(dy)))
            .collect()
    } else {
        vec![(0, 0, 1, 1, w, h)]
    };
    let want: usize = passes.iter().map(|p| p.5 * (1 + stride_of(p.4))).sum();
    let mut raw = zlib_decompress(&idat, want).map_err(|e| format!("png: {e}"))?;
    drop(idat);
    if raw.len() != want {
        return Err("png: truncated image data".into());
    }
    // tRNS of grey and RGB pictures: the one sample value (per channel) that is fully transparent
    let mask = ((1u32 << depth) - 1) as u16;
    let k = |i: usize| u16::from_be_bytes([trns[2 * i], trns[2 * i + 1]]) & mask;
    let key = match ct {
        0 if trns.len() >= 2 => Some([k(0); 3]),
        2 if trns.len() >= 6 => Some([k(0), k(1), k(2)]),
        _ => None,
    };
    let fmt = Format { ct, depth, plte, trns, key };
    let mut px = vec![[0u8; 4]; w * h];
    let mut samples = Vec::new();
    let mut off = 0;
    for (xs, ys, dx, dy, pw, ph) in passes {
        let stride = stride_of(pw);
        let block = &mut raw[off..off + ph * (stride + 1)];
        off += ph * (stride + 1);
        unfilter(block, stride, ph, bpp)?;
        for r in 0..ph {
            let row = &block[r * (stride + 1) + 1..(r + 1) * (stride + 1)];
            let line = &mut px[(ys + r * dy) * w..][..w];
            fmt.row(row, pw, &mut samples, |c, p| line[xs + c * dx] = p)?;
        }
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

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
    }

    /// A PNG from scanline bytes that already hold their filter bytes (stored zlib, correct CRCs).
    #[allow(clippy::too_many_arguments)]
    fn mk(w: u32, h: u32, depth: u8, ct: u8, interlace: u8, scan: &[u8], plte: Option<&[u8]>, trns: Option<&[u8]>) -> Vec<u8> {
        let mut ihdr = w.to_be_bytes().to_vec();
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[depth, ct, 0, 0, interlace]);
        let mut out = vec![137, 80, 78, 71, 13, 10, 26, 10];
        put_chunk(&mut out, b"IHDR", &ihdr);
        if let Some(p) = plte {
            put_chunk(&mut out, b"PLTE", p);
        }
        if let Some(t) = trns {
            put_chunk(&mut out, b"tRNS", t);
        }
        put_chunk(&mut out, b"IDAT", &zlib_stored(scan));
        put_chunk(&mut out, b"IEND", &[]);
        out
    }

    /// Recompute every chunk CRC, as far as the chunk structure can be followed.
    fn recrc(v: &mut [u8]) {
        let mut pos = 8;
        while pos + 12 <= v.len() {
            let len = u32::from_be_bytes([v[pos], v[pos + 1], v[pos + 2], v[pos + 3]]) as usize;
            if len > v.len() - pos - 12 {
                break;
            }
            let c = crc32(&[&v[pos + 4..pos + 8 + len]]);
            v[pos + 8 + len..pos + 12 + len].copy_from_slice(&c.to_be_bytes());
            pos += 12 + len;
        }
    }

    fn rng(seed: &mut u64) -> usize {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 11) as usize
    }

    /// Scanline bytes needed for a picture (filter bytes included).
    fn scan_len(w: usize, h: usize, depth: u8, ct: u8, interlace: bool) -> usize {
        let bits = [1, 0, 3, 1, 2, 0, 4][ct as usize] * depth as usize;
        let one = |pw: usize, ph: usize| if pw == 0 || ph == 0 { 0 } else { ph * (1 + (pw * bits).div_ceil(8)) };
        if !interlace {
            return one(w, h);
        }
        ADAM7.iter().map(|&(xs, ys, dx, dy)| one(w.saturating_sub(xs).div_ceil(dx), h.saturating_sub(ys).div_ceil(dy))).sum()
    }

    // Small pictures of every colour type and bit depth, plain and Adam7, with random row filters and
    // real deflate (two IDAT chunks, one tEXt). (name, file, expected RGBA.) The first fifteen were written
    // by a script straight from the PNG specification and checked against Pillow's decoder where Pillow
    // follows it; the pil_ ones were saved by Pillow.
    const FIXTURES: [(&str, &str, &str); 19] = [
        ("g1", "89504e470d0a1a0a0000000d49484452000000060000000501000000004e23a04b00000003744558746b0076cb04f390000000094944415478da63b2612e63bac0bbaa29470000000949444154f0813904000cd202d109048b3c0000000049454e44ae426082", "000000ff000000ffffffffffffffffffffffffffffffffffffffffff000000ff000000ffffffffff000000ffffffffff000000ffffffffffffffffff000000ff000000ffffffffffffffffffffffffffffffffffffffffff000000ff000000ffffffffffffffffff000000ff000000ffffffffffffffffff"),
        ("g2_trns_adam7", "89504e470d0a1a0a0000000d49484452000000060000000502000000017e84ea0d0000000274524e5300010194fdae00000003744558746b0076cb04f390000000104944415478da6368606660096064607260b26028c12e24aa0000001049444154612c61bec5323d92293c01002dab04c8e9601a2e0000000049454e44ae426082", "aaaaaaff55555500000000ffffffffff000000ff55555500aaaaaaff5555550055555500ffffffffffffffffffffffff000000ff55555500ffffffffffffffffaaaaaaff55555500ffffffffaaaaaaffffffffffaaaaaaff555555005555550055555500000000ff55555500555555005555550055555500"),
        ("g4", "89504e470d0a1a0a0000000d494844520000000600000005040000000086c32f3b00000003744558746b0076cb04f3900000000e4944415478da635a2277864943f12bcb34fdf5a60d4b0000000f49444154494cf6873e30276c9b0000488e07c8b60e3f200000000049454e44ae426082", "aaaaaaff444444ff111111ffeeeeeeffccccccffccccccffccccccffccccccff333333ffffffffffccccccff111111ff666666ff222222ff666666ffeeeeeeff555555ff333333ffaaaaaaff111111ff333333ff000000ff444444ff333333ffbbbbbbff000000ff222222ff666666ffccccccff444444ff"),
        ("g8_adam7", "89504e470d0a1a0a0000000d49484452000000060000000508000000013434f2ac00000003744558746b0076cb04f390000000194944415478da63b663fccab86d2dcb4f661da6afdc3b19acdf7d6708cac4607d7c0000001949444154f46652e0d4679e7fc74460aa01535eeed3409e73002a030e7774d177cb0000000049454e44ae426082", "3e3e3eff3b3b3bfff9f9f9ffeeeeeefff5f5f5fff7f7f7ff9f9f9fff2b2b2bff494949ff343434ffafafafff878787fff5f5f5ff525252ff0b0b0bff696969ffb9b9b9ff4b4b4bff0d0d0dff989898ff2e2e2eff858585ffbbbbbbff555555ffb6b6b6ff727272ffa8a8a8ff727272ff636363ff7a7a7aff"),
        ("g16_trns", "89504e470d0a1a0a0000000d494844520000000600000005100000000013a31e790000000274524e53742576c4a58d00000003744558746b0076cb04f390000000264944415478da014100beff0163254d2034b6cef908bd6f8b0170e0c46d40d87c89740848350168a38f7be352ea23000000264944415409dcf583bba47b47003d64c6ee660df4c07425de2b01aa3f822b9e412378e05f5ef8ab581d57248ce8200000000049454e44ae426082", "636363ffb0b0b0ffe4e4e4ffb2b2b2ffbababaff292929ff707070ff343434ff74747400f0f0f0ff646464ffacacacff686868fff6f6f6ff010101fff5f5f5ffafafafff2b2b2bff3d3d3dffc6c6c6ff666666fff4f4f4ff74747400ddddddffaaaaaaff2c2c2cffcacacaffecececffcdcdcdff2b2b2bff"),
        ("rgb8_trns_adam7", "89504e470d0a1a0a0000000d49484452000000060000000508020000019e3d3a270000000674524e5300ea00d700421cd6dbe600000003744558746b0076cb04f390000000384944415478da0165009aff01ee4af2026c0e80023e4fbb7252dc000a073402e569fc003d1fa67f618d0e20e202b34f4347de636c957b0444e7da62542d8bed8a0000003849444154a45f34a603ce66389ca0bd16fe6703a684d6f0dd4ac9c8e8d89ec037fedc2a47cc00e7f47e8467e546d53ec8e2a1ead742256c9ba77d30ff5d6790c20000000049454e44ae426082", "ee4af2ffb34f43ff0a0734ff47de63ff6c0e80ff6c957bffa684d6ff431fb5ffead742004d09e1ff5d024cff5848f2ff3d1fa6fff7361dff7f618dff1532e7ff0e20e2ffa6668dffe7f47eff8467e5ff46d53effc8e2a1ffead74200256c9bff3e4fbbff498146ffef7030ffcbf953ff7252dcffceadd7ff"),
        ("rgb16_trns", "89504e470d0a1a0a0000000d4948445200000006000000051002000000b9aad6f20000000674524e53d9c3251389b05d8e0ad600000003744558746b0076cb04f390000000624944415478da01b90046ff02c4c8a9ba974520ea39c7750535a52b0a87f88b3914445cf48a774255d8318468cfd84c7900fd3da7722dcd8ee11d745ddfd9c3251389b0089e2d5885672ae071df221c87663e4ce8550387cb5a6cbf7e403fdd9d7d3ec9a105ece0273e990000006249444154034245bee79af1370fd35ae85dbcf20d26f122f2015b158a81b1aaae37f6b96141fe8f89364f15ec38745983e4e6b0a84aa5ccf07f7882e57c017589af7665b2d20020be4c40d44f7343565a095d4066d53e2f609a804fb7706d74fc51c20a5e5903d8286eb50000000049454e44ae426082", "c4a997ff213a75ff352b87ff8b145dff8a42d7ff84cf4cfffca72eff8e1d5effd9258900092d85ff2b7122ff873ee7ff06add5ff894216ff7a3852ff861a5cff679f9cff6994e3ff5b8ab1ff098013ff080961fff27de4ffd9258900c89d6eff75af65ff47ceb1ff1c4207ff2482dcff531c2bffc2907cff"),
        ("pal1", "89504e470d0a1a0a0000000d49484452000000060000000501030000005c960fa500000006504c5445a54dca182530893ab98b00000003744558746b0076cb04f390000000094944415478da63bac3b483d184d1b981590000000949444154a185650900103402faab90fd9b0000000049454e44ae426082", "182530ff182530ffa54dcaff182530ff182530ff182530ff182530ffa54dcaffa54dcaff182530ffa54dcaff182530ffa54dcaffa54dcaff182530ff182530ffa54dcaff182530ff182530ffa54dcaffa54dcaffa54dcaffa54dcaff182530ffa54dcaffa54dcaff182530ffa54dcaff182530ffa54dcaff"),
        ("pal2_trns", "89504e470d0a1a0a0000000d49484452000000060000000502030000001b3675750000000c504c5445a54dca182530bb1d6d132cdece1b01180000000274524e5300809b2b4e1800000003744558746b0076cb04f3900000000b4944415478da63ae5666bab48181b1921478be0000000c4944415481e9fd07c69e12002649058932545b6f0000000049454e44ae426082", "18253080132cdeffbb1d6dff132cdeff18253080bb1d6dff18253080a54dca00132cdeff18253080a54dca0018253080a54dca00a54dca00a54dca0018253080bb1d6dffa54dca00132cdeff132cdeffa54dca00a54dca0018253080132cdeffbb1d6dffa54dca00132cdeffa54dca00a54dca00a54dca00"),
        ("pal4_trns_adam7", "89504e470d0a1a0a0000000d4948445200000006000000050403000001e371b04300000030504c5445a54dca182530bb1d6d132cded6237b2ed91e3f721fcb1971174494d6493c9d5c3460be31201e69fedaa0eee8b9997f5c69775d8a0000000374524e53ff004d4c83cd1e00000003744558746b0076cb04f390000000134944415478da6349603cc0348fe1017301c34a06a67a05be567d0f000000144944415466d7790cf30c587ecaf2312fce9401008138086a8d7fdf700000000049454e44ae426082", "3f721fffcb1971ffeee8b9ff997f5cff201e69ffbb1d6d4d997f5cffd6493cff182530003f721fffbb1d6d4dd6237bff9d5c34ff174494ffd6493cffd6237bffa54dcaff997f5cff18253000997f5cff174494ff132cdeff3f721fff997f5cffd6493cffd6493cffeee8b9ffeee8b9ffeee8b9ff132cdeff"),
        ("pal8_adam7", "89504e470d0a1a0a0000000d494844520000000600000005080300000126815d4200000030504c5445a54dca182530bb1d6d132cded6237b2ed91e3f721fcb1971174494d6493c9d5c3460be31201e69fedaa0eee8b9997f5c69775d8a0000000174524e5309393a60c200000003744558746b0076cb04f390000000174944415478da05c1010a00200804303d0f1315fcff4f230ada1002e62675a5000000174944415430e11652d3dae7ca1a813f03a31806dd4cfa07534104b2fb21ce900000000049454e44ae426082", "174494ff201e69ff3f721fff3f721fffbb1d6dffbb1d6dffd6237bff174494ff60be31ffd6237bff174494ff132cdeff60be31ffcb1971ff997f5cff997f5cff201e69ffa54dca092ed91effa54dca09997f5cffeee8b9ff201e69ffd6493cffd6237bfffedaa0ff60be31ff201e69ff9d5c34ff132cdeff"),
        ("ga8_adam7", "89504e470d0a1a0a0000000d4948445200000006000000050804000001bb5665fb00000003744558746b0076cb04f390000000294944415478da014700b8ff0121c9028f3404266a21f800b8db022fcf0119d27926c5f902c7278c181a92021f1fc9551fd500000029494441548d29ba1d04182acd6a9654014c7f3c6019821e7a4ff15a5d0090988285cf7a9af7c93d555280b71af68618c1ec0000000049454e44ae426082", "212121c9c7c7c727b8b8b8db8c8c8c188f8f8f341a1a1a924c4c4c7f888888dfa1a1a161bfbfbfdb0e0e0ecc68686829191919d2e6e6e646929292f819191941575757f1d4d4d4af9090909882828285cfcfcf7a9a9a9af7c9c9c93d555555522626266afefefe70e7e7e7aae6e6e6da474747627c7c7c2e"),
        ("ga16", "89504e470d0a1a0a0000000d49484452000000060000000510040000009cc1892e00000003744558746b0076cb04f390000000444944415478da017d0082ff03d358c4036abc09845780551a4daeda98a9f87fb3395ef967029b3a6b66b7db14b004f14250371fbe53a0b47d1489c2d010026b21c3e7700781e2618d87cf17230000004449444154fcc90b6a08c3e0762caa316f3f88014ddb37c09d4bf4c52a19d52e2c167761d3ea24752e45e56203b9891e094e5cf28e763350ca5a24197506017009acdd5aa008573753215f8cd70000000049454e44ae426082", "d3d3d3c3d3d3d36bc0c0c08aacacac20fefefe8eb8b8b8406e6e6e2f8a8a8a7fc4c4c4cce3e3e3dc9f9f9f0b41414110d9d9d9f1fafafa00252525c8efefefe57f7f7f387272724f4e4e4e38e9e9e92b14141401404040771313139b41414180dfdfdf393333332499999962c6c6c685727272010505059a"),
        ("rgba8_adam7", "89504e470d0a1a0a0000000d4948445200000006000000050806000001115fad7000000003744558746b0076cb04f390000000474944415478da0183007cff03787e0ed203fc11add703cf14c0113b8338f902ffd7298303e4b599780348d41a1e15be479983ad9555019d1c0b63d7bdb21145f1a88f0310bbe16ff88d1e86a34e9c30000000474944415455c28df801ed201f839e8bf703966161b000952269fd669f6376ee71879737fd5f72f8d51c4ac91b6d0c02936dc0b671a0074cc82d5695e2f5054cec8d897029f465725c8f3d6a9895fa730000000049454e44ae426082", "787e0ed29d1c0b63ffd7298374d9bd74fc11add7b9ca6503952269fd669f6376ee71879737fd5f72f8d51c4ac91b6d0c48d41a1e5ec9e6a0392854a8615eef109fc1bfa9e2563701288f29b3d73f6ac2b69edd2c19f264bee462a5baf20fd27ecf14c011ed201f836320adb98bab1686a28d9801210c7736"),
        ("rgba16_adam7", "89504e470d0a1a0a0000000d494844520000000600000005100600000141cf713300000003744558746b0076cb04f390000000834944415478da01fb0004ff024d7978e7a7d5a39b015246da6535df24f20327e76825101cfdc28a0aa1dd123d218c03c88a51e37e9fd0c501ca644f212eab53cf00900d6062a715212e337aed8612f43464bf6c14aa965c773d03ebebb94528746506acafb534e26674c6778d23e1ef5bdefa01cac980d87ded76773883733cf9676f103bbd26b8d43a61ad0000008349444154ebbb7ee203922ae0f99285f8ae4f3b019a2e280554328883313cc98f1900d795ff38e4d858ac77e8440fd56cebfe78493e09967d966a8f0d890bbef68213854a65fce0f87eaf5f187d9d78934e80002675be955b03e5f28517033e3628b30b6f6f132dbcc7ae164861169c686f82841393682905d3a78dd167be5d5ecb9fd8dee975e2588672ec0000000049454e44ae426082", "4d78a7a3ebb92865c8527ed02111f6a652da3625872b6a31d7fee4587744d5eb783e96968e89be828566e07e5f7d784e8f60a621ca807d7633ed133402f276e5bf1596773d1a616326be5be5850336b26f13bcad48176882136806a7d1be5e9f286810fdf720d034ca4f2e53cb8ad1909dd51a9fb6d3d409"),
        ("pil_pal4", "89504e470d0a1a0a0000000d4948445200000006000000050403000000947680d500000024504c5445e5d076cab99554d59a6a8679e761d5e05b0b8b6241d336869347b69a1a6f41276d440a1eb32c5b8d0000001c49444154789c63940e776250f760638a3afb8f71031b13cb0e6e15002f8e04f6a9ac0f0c0000000049454e44ae426082", "cab995ff440a1effd33686ff54d59aff440a1effe761d5ff54d59affd33686ffe761d5ff9347b6ffe5d076ff8b6241ff9347b6ffcab995ffcab995ffe05b0bffe5d076ffe761d5ff440a1effe5d076ff440a1eff8b6241ff440a1eff9347b6ff8b6241ff9347b6ffd33686ff6a8679ff9a1a6fffd33686ff"),
        ("pil_pal_trns", "89504e470d0a1a0a0000000d4948445200000006000000050403000000947680d50000000f504c5445dac7825ac292be6179ae3089421d53ec98f9120000000374524e53ffff00d7ca0d410000001c49444154789c6364d1156410366661306062667460f9cfc47cf73d0014ae03d86b95c0e70000000049454e44ae426082", "dac782ff421d53ffae3089ff5ac292ff421d53ffbe6179005ac292ffae3089ffae3089ffae3089ffdac782ff421d53ffae3089ffdac782ffdac782ffbe617900dac782ffae3089ff421d53ffdac782ff421d53ff421d53ff421d53ffae3089ff421d53ffae3089ffbe6179005ac292ffae3089ffbe617900"),
        ("pil_bilevel", "89504e470d0a1a0a0000000d49484452000000060000000501000000004e23a04b0000001249444154789c6398c224c27484e90a9308000c56025d837416260000000049454e44ae426082", "ffffffff000000ff000000ffffffffff000000ffffffffffffffffff000000ffffffffff000000ffffffffff000000ff000000ffffffffffffffffff000000ffffffffffffffffff000000ffffffffff000000ff000000ff000000ff000000ff000000ffffffffff000000ffffffffff000000ffffffffff"),
        ("pil_la", "89504e470d0a1a0a0000000d4948445200000006000000050804000000cc51556d0000004c49444154789c014100beff01c65355f5520f22fba572647c02e4c843292706b6fe7988cad304c1ce61960c73e61d37e3eae8002cb7b5e2192a4ac1203862930433fcb4aa66cbfdae05251c14f2c31e474d09bf6f0000000049454e44ae426082", "c6c6c6531b1b1b486d6d6d578f8f8f52343434c498989840aaaaaa1b5e5e5e719494945d45454550adadad4c626262136b6b6be9bfbfbf7fcbcbcbe47a7a7a01e4e4e4e4979797cc2c2c2cb7b5b5b5e21919192a4a4a4ac120202038626262935f5f5fb36969698c7f7f7ff57c7c7ca34f4f4f5d7e7e7ea7"),
    ];

    #[test]
    fn png_every_colour_type_and_depth() {
        for (name, file, want) in FIXTURES {
            let (file, want) = (unhex(file), unhex(want));
            let im = png_decode(&file).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!((im.w, im.h), (6, 5), "{name}");
            let got: Vec<u8> = im.px.iter().flatten().copied().collect();
            assert_eq!(got, want, "{name}");
            // a file cut anywhere is an error, never a panic or a partial picture
            for cut in 0..file.len() {
                assert!(png_decode(&file[..cut]).is_err(), "{name} cut at {cut}");
            }
        }
        // sample scaling: full range maps to full range
        assert_eq!([to8(1, 1), to8(3, 2), to8(15, 4), to8(200, 8)], [255, 255, 255, 200]);
        assert_eq!([to8(0, 16), to8(65535, 16), to8(0x0101, 16), to8(0x80, 16), to8(0x81, 16)], [0, 255, 1, 0, 1]);
    }

    #[test]
    fn png_adam7_any_size() {
        // every size from 1x1 to 9x9: some passes are empty below 5 px
        for h in 1..=9usize {
            for w in 1..=9usize {
                let px: Vec<[u8; 4]> = (0..w * h).map(|i| [i as u8, (i * 7) as u8, (w * 16 + h) as u8, 255 - i as u8]).collect();
                let mut scan = vec![];
                for (xs, ys, dx, dy) in ADAM7 {
                    if xs >= w {
                        continue;
                    }
                    for y in (ys..h).step_by(dy) {
                        scan.push(0);
                        for x in (xs..w).step_by(dx) {
                            scan.extend_from_slice(&px[x + y * w]);
                        }
                    }
                }
                assert_eq!(scan.len(), scan_len(w, h, 8, 6, true));
                let im = png_decode(&mk(w as u32, h as u32, 8, 6, 1, &scan, None, None)).unwrap_or_else(|e| panic!("{w}x{h}: {e}"));
                assert_eq!(im.px, px, "{w}x{h}");
            }
        }
    }

    #[test]
    fn png_hostile_input_never_panics() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        // damaged real files, with the chunk CRCs repaired so the damage reaches the decoder
        for (_, file, _) in FIXTURES {
            let file = unhex(file);
            for _ in 0..400 {
                let mut v = file.clone();
                for _ in 0..1 + rng(&mut seed) % 3 {
                    let i = 8 + rng(&mut seed) % (v.len() - 8);
                    v[i] = rng(&mut seed) as u8;
                }
                recrc(&mut v);
                let _ = png_decode(&v);
            }
        }
        // random scanline bytes for every format: right length, one short, one long
        let pal = [7u8; 48];
        for (ct, depths) in [(0u8, &[1u8, 2, 4, 8, 16][..]), (2, &[8, 16]), (3, &[1, 2, 4, 8]), (4, &[8, 16]), (6, &[8, 16])] {
            for &depth in depths {
                for round in 0..60 {
                    let (w, h) = (1 + rng(&mut seed) % 10, 1 + rng(&mut seed) % 10);
                    let inter = round % 2 == 1;
                    let n = scan_len(w, h, depth, ct, inter);
                    let scan: Vec<u8> = (0..n).map(|_| rng(&mut seed) as u8).collect();
                    let plte = (ct == 3).then_some(&pal[..]);
                    let tag = format!("ct {ct} depth {depth} {w}x{h} interlace {inter}");
                    match png_decode(&mk(w as u32, h as u32, depth, ct, inter as u8, &scan, plte, Some(&scan[..n.min(7)]))) {
                        Ok(im) => assert_eq!(im.px.len(), w * h, "{tag}"),
                        Err(e) => assert!(e.contains("bad filter type") || (ct == 3 && e.contains("palette index")), "{tag}: {e}"),
                    }
                    let e = png_decode(&mk(w as u32, h as u32, depth, ct, inter as u8, &scan[..n - 1], plte, None)).err().expect(&tag);
                    assert!(e.contains("truncated image data"), "{tag}: {e}");
                    let mut long = scan.clone();
                    long.push(0);
                    let e = png_decode(&mk(w as u32, h as u32, depth, ct, inter as u8, &long, plte, None)).err().expect(&tag);
                    assert!(e.contains("too much data"), "{tag}: {e}");
                }
            }
        }
    }

    #[test]
    fn png_rejects() {
        let good = png_bytes(2, 1, 0, &[0, 200], 0, None, None);
        let err = |v: &[u8]| png_decode(v).err().expect("must be an error");
        // IHDR data starts at byte 16: w(4) h(4) depth(1) ct(1) comp(1) filter(1) interlace(1).
        let ihdr = |at: usize, val: u8| {
            let mut v = good.clone();
            v[at] = val;
            recrc(&mut v);
            err(&v)
        };
        assert!(ihdr(28, 2).contains("unknown interlace method 2"));
        assert!(ihdr(24, 3).contains("bit depth 3 not valid for colour type 0"));
        assert!(ihdr(25, 5).contains("colour type 5 not supported"));
        assert!(ihdr(26, 1).contains("compression"));
        assert!(ihdr(27, 1).contains("filter method"));
        assert!(ihdr(19, 0).contains("bad size 0x1"));
        assert!(ihdr(18, 0x20).contains("bad size 8194x1"));
        assert!(ihdr(20, 0xff).contains("bad size"));
        assert!(err(&mk(1, 1, 16, 3, 0, &[0, 0, 0], Some(&[1, 2, 3]), None)).contains("bit depth 16 not valid for colour type 3"));
        assert!(err(&mk(1, 1, 4, 2, 0, &[0, 0, 0], None, None)).contains("bit depth 4 not valid for colour type 2"));
        let mut v = good.clone();
        v[29] ^= 1;
        assert!(err(&v).contains("crc"));
        assert!(err(&good[..40]).contains("truncated"));
        assert!(err(b"nope").contains("not a PNG"));
        // a chunk length far past the end of the file
        let mut v = good.clone();
        v[33..37].copy_from_slice(&[0xff; 4]);
        assert!(err(&v).contains("truncated"));
        // palette trouble
        assert!(err(&mk(1, 1, 8, 3, 0, &[0, 0], None, None)).contains("without PLTE"));
        assert!(err(&mk(1, 1, 8, 3, 0, &[0, 0], Some(&[1, 2, 3, 4]), None)).contains("bad PLTE length 4"));
        assert!(err(&mk(1, 1, 8, 3, 0, &[0, 0], Some(&[]), None)).contains("bad PLTE length 0"));
        assert!(err(&mk(1, 1, 8, 3, 0, &[0, 2], Some(&[1, 2, 3, 4, 5, 6]), None)).contains("palette index 2 out of range (palette has 2 colours)"));
        assert!(err(&mk(2, 1, 1, 3, 0, &[0, 0x40], Some(&[1, 2, 3]), None)).contains("palette index 1 out of range"));
        // the padding bits after the last pixel of a row are not palette indexes
        let im = png_decode(&mk(1, 2, 2, 3, 0, &[0, 0x7f, 0, 0x3f], Some(&[1, 2, 3, 4, 5, 6]), None)).unwrap();
        assert_eq!(im.px, [[4, 5, 6, 255], [1, 2, 3, 255]]);
        // image data trouble
        assert!(err(&mk(1, 1, 8, 0, 0, &[5, 0], None, None)).contains("bad filter type 5"));
        let mut v = vec![137, 80, 78, 71, 13, 10, 26, 10];
        put_chunk(&mut v, b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 0, 0, 0, 0]);
        put_chunk(&mut v, b"IEND", &[]);
        assert!(err(&v).contains("no image data"));
        // a short tRNS is ignored, not read out of bounds
        let im = png_decode(&mk(1, 1, 8, 2, 0, &[0, 1, 2, 3], None, Some(&[0, 1, 0]))).unwrap();
        assert_eq!(im.px, [[1, 2, 3, 255]]);
        let _ = tmp("png_rejects");
    }

    #[test]
    fn png_low_depth_and_16_bit_by_hand() {
        // 1-bit grey, 10 px wide: two bytes per row, the last 6 bits are padding
        let im = png_decode(&mk(10, 1, 1, 0, 0, &[0, 0b1010_0000, 0b0111_1111], None, None)).unwrap();
        let bits: Vec<u8> = im.px.iter().map(|p| p[0]).collect();
        assert_eq!(bits, [255, 0, 255, 0, 0, 0, 0, 0, 0, 255]);
        // 2-bit palette with tRNS; 5 px
        let pal = [10, 11, 12, 20, 21, 22, 30, 31, 32, 40, 41, 42];
        let im = png_decode(&mk(5, 1, 2, 3, 0, &[0, 0b00_01_10_11, 0b01_00_00_00], Some(&pal), Some(&[0, 99]))).unwrap();
        assert_eq!(im.px, [[10, 11, 12, 0], [20, 21, 22, 99], [30, 31, 32, 255], [40, 41, 42, 255], [20, 21, 22, 99]]);
        // 4-bit grey with a tRNS value: only the low 4 bits of the tRNS sample count
        let im = png_decode(&mk(2, 1, 4, 0, 0, &[0, 0x3f], None, Some(&[0xff, 0xf3]))).unwrap();
        assert_eq!(im.px, [[51, 51, 51, 0], [255, 255, 255, 255]]);
        // 16-bit RGB: the tRNS colour must match all 16 bits
        let scan = [0, 0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0x12, 0x34, 0x56, 0x78, 0x9a, 0xbd];
        let im = png_decode(&mk(2, 1, 16, 2, 0, &scan, None, Some(&[0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc]))).unwrap();
        assert_eq!(im.px, [[0x12, 0x56, 0x9a, 0], [0x12, 0x56, 0x9a, 255]]);
        // 16-bit RGBA with the Sub filter (filter unit = 8 bytes)
        let scan = [1, 0xff, 0xff, 0, 0, 0x80, 0, 0x40, 0, 1, 1, 0, 0, 0, 0, 0, 0];
        let im = png_decode(&mk(2, 1, 16, 6, 0, &scan, None, None)).unwrap();
        assert_eq!(im.px, [[255, 0, 128, 64], [0, 0, 128, 64]]);
    }

    /// Optional: with VOXIMESH_PNG_REF set to a folder of `name.png` + `name.rgba` pairs (`.rgba` = width
    /// and height as u32 LE, then the RGBA bytes another decoder gave), every picture must decode to
    /// exactly those bytes. Prints the decode time of each (run with --nocapture to see it).
    #[test]
    fn png_matches_reference_folder() {
        let Some(dir) = std::env::var_os("VOXIMESH_PNG_REF") else { return };
        let mut n = 0;
        let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
        names.sort();
        for p in names.iter().filter(|p| p.extension().is_some_and(|x| x == "png")) {
            let Ok(want) = std::fs::read(p.with_extension("rgba")) else { continue };
            let file = std::fs::read(p).unwrap();
            let t0 = std::time::Instant::now();
            let im = png_decode(&file).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            let ms = t0.elapsed().as_secs_f64() * 1000.0;
            println!("{:>9.3} ms  {}x{}  {}", ms, im.w, im.h, p.file_name().unwrap().to_string_lossy());
            assert_eq!(want[..4], (im.w as u32).to_le_bytes(), "{}", p.display());
            assert_eq!(want[4..8], (im.h as u32).to_le_bytes(), "{}", p.display());
            let got: Vec<u8> = im.px.iter().flatten().copied().collect();
            assert!(got == want[8..], "{}: pixels differ", p.display());
            n += 1;
        }
        assert!(n > 0, "no png + rgba pair in {}", std::path::Path::new(&dir).display());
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
