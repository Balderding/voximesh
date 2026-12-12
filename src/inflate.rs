//! std-only zlib / DEFLATE (RFC 1950, RFC 1951) decompressor.

struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
    bit: u32,
}

impl Bits<'_> {
    fn one(&mut self) -> Result<u32, String> {
        let b = *self.d.get(self.pos).ok_or("inflate: truncated")?;
        let v = (b >> self.bit) & 1;
        self.bit += 1;
        if self.bit == 8 {
            self.bit = 0;
            self.pos += 1;
        }
        Ok(v as u32)
    }

    fn bits(&mut self, n: u32) -> Result<u32, String> {
        let mut v = 0;
        for i in 0..n {
            v |= self.one()? << i;
        }
        Ok(v)
    }

    fn align(&mut self) {
        if self.bit != 0 {
            self.bit = 0;
            self.pos += 1;
        }
    }
}

struct Huff {
    count: [u16; 16],
    sym: Vec<u16>,
}

impl Huff {
    fn new(lens: &[u8]) -> Result<Huff, String> {
        let mut count = [0u16; 16];
        for &l in lens {
            count[l as usize] += 1;
        }
        count[0] = 0;
        let mut left = 1i32;
        for c in &count[1..] {
            left = (left << 1) - *c as i32;
            if left < 0 {
                return Err("inflate: oversubscribed code".into());
            }
        }
        let mut offs = [0u16; 16];
        for l in 1..15 {
            offs[l + 1] = offs[l] + count[l];
        }
        let mut sym = vec![0u16; lens.len()];
        for (s, &l) in lens.iter().enumerate() {
            if l != 0 {
                sym[offs[l as usize] as usize] = s as u16;
                offs[l as usize] += 1;
            }
        }
        Ok(Huff { count, sym })
    }

    fn decode(&self, br: &mut Bits) -> Result<usize, String> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= br.one()? as i32;
            let c = self.count[len] as i32;
            if code - c < first {
                return Ok(self.sym[(index + (code - first)) as usize] as usize);
            }
            index += c;
            first = (first + c) << 1;
            code <<= 1;
        }
        Err("inflate: bad code".into())
    }
}

const LBASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227,
    258,
];
const LEXT: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DBASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097,
    6145, 8193, 12289, 16385, 24577,
];
const DEXT: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13,
];
const TOO_MUCH: &str = "inflate: too much data";

fn codes(br: &mut Bits, out: &mut Vec<u8>, max: usize, lit: &Huff, dist: &Huff) -> Result<(), String> {
    loop {
        let s = lit.decode(br)?;
        if s < 256 {
            if out.len() >= max {
                return Err(TOO_MUCH.into());
            }
            out.push(s as u8);
        } else if s == 256 {
            return Ok(());
        } else {
            let s = s - 257;
            if s >= 29 {
                return Err("inflate: bad length code".into());
            }
            let len = LBASE[s] as usize + br.bits(LEXT[s] as u32)? as usize;
            let ds = dist.decode(br)?;
            if ds >= 30 {
                return Err("inflate: bad distance code".into());
            }
            let d = DBASE[ds] as usize + br.bits(DEXT[ds] as u32)? as usize;
            if d > out.len() {
                return Err("inflate: distance too far back".into());
            }
            if out.len() + len > max {
                return Err(TOO_MUCH.into());
            }
            for _ in 0..len {
                out.push(out[out.len() - d]);
            }
        }
    }
}

fn dynamic(br: &mut Bits) -> Result<(Huff, Huff), String> {
    let nlen = br.bits(5)? as usize + 257;
    let ndist = br.bits(5)? as usize + 1;
    let ncode = br.bits(4)? as usize + 4;
    if nlen > 286 || ndist > 30 {
        return Err("inflate: bad table sizes".into());
    }
    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
    let mut cl = [0u8; 19];
    for &o in ORDER.iter().take(ncode) {
        cl[o] = br.bits(3)? as u8;
    }
    let clh = Huff::new(&cl)?;
    let mut lens = vec![0u8; nlen + ndist];
    let mut i = 0;
    while i < lens.len() {
        let s = clh.decode(br)?;
        let (val, rep) = match s {
            0..=15 => (s as u8, 1),
            16 => {
                if i == 0 {
                    return Err("inflate: repeat with no previous length".into());
                }
                (lens[i - 1], 3 + br.bits(2)? as usize)
            }
            17 => (0, 3 + br.bits(3)? as usize),
            _ => (0, 11 + br.bits(7)? as usize),
        };
        if i + rep > lens.len() {
            return Err("inflate: too many code lengths".into());
        }
        for _ in 0..rep {
            lens[i] = val;
            i += 1;
        }
    }
    Ok((Huff::new(&lens[..nlen])?, Huff::new(&lens[nlen..])?))
}

fn inflate(data: &[u8], max: usize) -> Result<(Vec<u8>, usize), String> {
    let mut br = Bits { d: data, pos: 0, bit: 0 };
    let mut out = Vec::new();
    loop {
        let last = br.one()?;
        match br.bits(2)? {
            0 => {
                br.align();
                let h = data.get(br.pos..br.pos + 4).ok_or("inflate: truncated")?;
                let len = u16::from_le_bytes([h[0], h[1]]);
                if len != !u16::from_le_bytes([h[2], h[3]]) {
                    return Err("inflate: stored length mismatch".into());
                }
                let a = br.pos + 4;
                let body = data.get(a..a + len as usize).ok_or("inflate: truncated")?;
                if out.len() + body.len() > max {
                    return Err(TOO_MUCH.into());
                }
                out.extend_from_slice(body);
                br.pos = a + len as usize;
            }
            1 => {
                let mut l = [8u8; 288];
                l[144..256].fill(9);
                l[256..280].fill(7);
                codes(&mut br, &mut out, max, &Huff::new(&l)?, &Huff::new(&[5u8; 30])?)?;
            }
            2 => {
                let (lit, dist) = dynamic(&mut br)?;
                codes(&mut br, &mut out, max, &lit, &dist)?;
            }
            _ => return Err("inflate: bad block type".into()),
        }
        if last == 1 {
            br.align();
            return Ok((out, br.pos));
        }
    }
}

fn adler32(d: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in d {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

/// Decompress a zlib stream (CMF/FLG checked, no preset dictionary, Adler-32 checked).
pub fn zlib_decompress(data: &[u8], max_out: usize) -> Result<Vec<u8>, String> {
    if data.len() < 6 {
        return Err("zlib: truncated".into());
    }
    if data[0] & 15 != 8 || data[0] >> 4 > 7 || (((data[0] as u32) << 8) | data[1] as u32) % 31 != 0 {
        return Err("zlib: bad header".into());
    }
    if data[1] & 0x20 != 0 {
        return Err("zlib: preset dictionary not supported".into());
    }
    let (out, used) = inflate(&data[2..], max_out)?;
    let t = data.get(2 + used..2 + used + 4).ok_or("zlib: truncated")?;
    if u32::from_be_bytes([t[0], t[1], t[2], t[3]]) != adler32(&out) {
        return Err("zlib: adler32 mismatch".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::zlib_stored;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
    }
    const FIXED: &str = "78da4b040000620062";
    const DYN: &str = "78daedcbc711803000c4c05ae54344936cfa1f9ae0c9fe177ca49b0677bcf094c3ec50e386ab2c6686298ea80c265022fffdfcbe683d9ec4";

    fn dyn_expected() -> Vec<u8> {
        (0..400usize).map(|i| 97 + if i % 3 != 0 { (i * i * 7 + i * 3) % 5 } else { (i * 13) % 20 } as u8).collect()
    }

    #[test]
    fn inflate_stored() {
        assert_eq!(zlib_decompress(&zlib_stored(b"voximesh"), 100).unwrap(), b"voximesh");
    }

    #[test]
    fn inflate_fixed() {
        assert_eq!(zlib_decompress(&unhex(FIXED), 10).unwrap(), b"a");
    }

    #[test]
    fn inflate_dynamic() {
        let z = unhex(DYN);
        assert_eq!((z[2] >> 1) & 3, 2, "first block must be BTYPE 2");
        assert_eq!(zlib_decompress(&z, 400).unwrap(), dyn_expected());
    }

    #[test]
    fn inflate_bad_adler() {
        let mut z = unhex(FIXED);
        *z.last_mut().unwrap() ^= 1;
        assert!(zlib_decompress(&z, 10).unwrap_err().contains("adler"));
    }

    #[test]
    fn inflate_limit() {
        assert!(zlib_decompress(&unhex(DYN), 100).unwrap_err().contains("too much data"));
    }
}
