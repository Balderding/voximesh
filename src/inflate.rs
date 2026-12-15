//! std-only zlib / DEFLATE (RFC 1950, RFC 1951) decompressor.

/// LSB-first bit reader with a 64-bit buffer.
struct Bits<'a> {
    d: &'a [u8],
    /// Next byte of `d` to load into `buf`.
    pos: usize,
    buf: u64,
    /// Valid bits in `buf` (the bits above them are 0).
    n: u32,
}

const TRUNCATED: &str = "inflate: truncated";

impl Bits<'_> {
    fn refill(&mut self) {
        while self.n <= 56 && self.pos < self.d.len() {
            self.buf |= (self.d[self.pos] as u64) << self.n;
            self.pos += 1;
            self.n += 8;
        }
    }

    /// The next `n` bits (0..=16), first bit lowest.
    fn bits(&mut self, n: u32) -> Result<u32, String> {
        if self.n < n {
            self.refill();
            if self.n < n {
                return Err(TRUNCATED.into());
            }
        }
        let v = (self.buf & ((1u64 << n) - 1)) as u32;
        self.buf >>= n;
        self.n -= n;
        Ok(v)
    }

    /// Drop the rest of the current byte; returns the position in `d` of the next unread byte and
    /// empties the buffer (the caller reads bytes from there and sets `pos` after them).
    fn align(&mut self) -> usize {
        let at = self.pos - (self.n / 8) as usize;
        self.pos = at;
        self.buf = 0;
        self.n = 0;
        at
    }
}

/// Codes up to this many bits are decoded with one table lookup.
const FAST: u32 = 9;

struct Huff {
    count: [u16; 16],
    sym: Vec<u16>,
    /// Indexed by the next `FAST` bits: `(symbol << 4) | code length`, 0 = a longer (or no) code.
    fast: Vec<u16>,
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
        // canonical codes in order of (length, symbol): `sym` is in exactly that order
        let mut fast = vec![0u16; 1 << FAST];
        let (mut code, mut k) = (0u32, 0usize);
        for len in 1..=FAST {
            for _ in 0..count[len as usize] {
                let rev = code.reverse_bits() >> (32 - len);
                let entry = (sym[k] << 4) | len as u16;
                let mut i = rev as usize;
                while i < fast.len() {
                    fast[i] = entry;
                    i += 1 << len;
                }
                code += 1;
                k += 1;
            }
            code <<= 1;
        }
        Ok(Huff { count, sym, fast })
    }

    fn decode(&self, br: &mut Bits) -> Result<usize, String> {
        if br.n < 15 {
            br.refill();
        }
        let e = self.fast[(br.buf & ((1 << FAST) - 1)) as usize];
        if e != 0 {
            let len = (e & 15) as u32;
            if len > br.n {
                return Err(TRUNCATED.into());
            }
            br.buf >>= len;
            br.n -= len;
            return Ok((e >> 4) as usize);
        }
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= br.bits(1)? as i32;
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
            let from = out.len() - d;
            if d >= len {
                out.extend_from_within(from..from + len);
            } else if d == 1 {
                let v = out[from];
                out.resize(out.len() + len, v);
            } else {
                for i in 0..len {
                    out.push(out[from + i]);
                }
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
    let mut br = Bits { d: data, pos: 0, buf: 0, n: 0 };
    let mut out = Vec::new();
    loop {
        let last = br.bits(1)?;
        match br.bits(2)? {
            0 => {
                let at = br.align();
                let h = data.get(at..at + 4).ok_or(TRUNCATED)?;
                let len = u16::from_le_bytes([h[0], h[1]]);
                if len != !u16::from_le_bytes([h[2], h[3]]) {
                    return Err("inflate: stored length mismatch".into());
                }
                let a = at + 4;
                let body = data.get(a..a + len as usize).ok_or(TRUNCATED)?;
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
            return Ok((out, br.align()));
        }
    }
}

fn adler32(d: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // 5552 bytes is the most that cannot overflow u32 before the next reduction
    for part in d.chunks(5552) {
        for &x in part {
            a += x as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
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

    // Huffman-only stream of 12 symbols with Fibonacci counts: code lengths run up to 11 bits
    const LONG: &str = "780105c18101c3300cc3b0dbd636b125f2ff7b06fc9ef7fdbeef9c73cebdf7de7befcccccccccccceceeeeeeeeeeeeeeeeee6e922449922449922449922449d2b66ddbb66ddbb66ddbb66ddbb66ddbb66ddbb66d01000000000000000000000000000000000000000000505555555555555555555555555555555555555555555555555555555555555555555555fd0374156d4d";
    // matches that overlap their own output, at distances 1, 2, 3 and 8
    const OVERLAP: &str = "78da4b4c4a4ec4822a880440c529a969e919c4d21595e81000d5f736df";

    fn long_expected() -> Vec<u8> {
        let mut fib = vec![1usize, 1];
        while fib.len() < 12 {
            fib.push(fib[fib.len() - 1] + fib[fib.len() - 2]);
        }
        fib.iter().enumerate().flat_map(|(k, &n)| std::iter::repeat_n(65 + k as u8, n)).collect()
    }

    fn overlap_expected() -> Vec<u8> {
        let mut v = b"abcabcabcabcabcabcabcab".to_vec();
        v.extend_from_slice(&[b'x'; 40]);
        v.extend_from_slice(&b"abcdefgh".repeat(6));
        v.extend_from_slice(&b"xy".repeat(9));
        v
    }

    #[test]
    fn inflate_long_codes_and_overlapping_matches() {
        assert_eq!(zlib_decompress(&unhex(LONG), 376).unwrap(), long_expected());
        assert_eq!(zlib_decompress(&unhex(OVERLAP), 129).unwrap(), overlap_expected());
        // the limit is exact: one byte less is an error
        assert!(zlib_decompress(&unhex(LONG), 375).unwrap_err().contains("too much data"));
        assert!(zlib_decompress(&unhex(OVERLAP), 128).unwrap_err().contains("too much data"));
    }

    #[test]
    fn inflate_cut_anywhere_is_an_error() {
        let big = zlib_stored(&[7u8; 70_000]);
        for z in [unhex(FIXED), unhex(DYN), unhex(LONG), unhex(OVERLAP), zlib_stored(b"voximesh"), big] {
            let step = if z.len() > 1000 { 997 } else { 1 };
            for cut in (0..z.len()).step_by(step) {
                let e = zlib_decompress(&z[..cut], 100_000).unwrap_err();
                assert!(e.contains("truncated"), "cut at {cut} of {}: {e}", z.len());
            }
        }
    }

    #[test]
    fn inflate_hostile_input_never_panics() {
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut rng = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as usize
        };
        // damaged real streams: any outcome but a panic, and never more output than the limit
        for src in [FIXED, DYN, LONG, OVERLAP] {
            let z = unhex(src);
            for _ in 0..3000 {
                let mut v = z.clone();
                for _ in 0..1 + rng() % 3 {
                    let i = 2 + rng() % (v.len() - 2);
                    v[i] ^= 1 << (rng() % 8);
                }
                if let Ok(out) = zlib_decompress(&v, 500) {
                    assert!(out.len() <= 500);
                }
            }
        }
        // random bytes after a good header, for every block type in the first three bits
        for round in 0..6000 {
            let n = 1 + rng() % 80;
            let mut v = vec![0x78, 0x9c];
            v.extend((0..n).map(|_| rng() as u8));
            v[2] = (v[2] & !7) | (round % 8) as u8;
            if let Ok(out) = zlib_decompress(&v, 300) {
                assert!(out.len() <= 300);
            }
        }
        // a deflate bomb: the fixed-code stream for "a" then a match of 258 at distance 1, over and over
        // 01100001 (a, 8 bits) then length code 285 (11000101) + distance code 0 (00000), packed LSB first
        let mut bits: Vec<u8> = vec![1, 1, 0];
        bits.extend([1, 0, 0, 1, 0, 0, 0, 1]); // 'a' = 0x30 + 0x61 = 0x91
        for _ in 0..4000 {
            bits.extend([1, 1, 0, 0, 0, 1, 0, 1]); // 285: 0xc0 + 5
            bits.extend([0, 0, 0, 0, 0]);
        }
        bits.extend([0, 0, 0, 0, 0, 0, 0]); // end of block
        let mut v = vec![0x78, 0x9c];
        for c in bits.chunks(8) {
            v.push(c.iter().enumerate().fold(0, |b, (i, &x)| b | (x << i)));
        }
        v.extend_from_slice(&[0; 4]);
        assert!(zlib_decompress(&v, 100_000).unwrap_err().contains("too much data"));
        assert!(zlib_decompress(&v, 2_000_000).unwrap_err().contains("adler32"));
    }

    #[test]
    fn inflate_bad_headers() {
        assert!(zlib_decompress(&[], 10).unwrap_err().contains("truncated"));
        assert!(zlib_decompress(&[0x78, 0x9c, 3, 0, 0], 10).unwrap_err().contains("truncated"));
        assert!(zlib_decompress(&[0x79, 0x9c, 3, 0, 0, 0, 0, 1], 10).unwrap_err().contains("bad header"));
        assert!(zlib_decompress(&[0x78, 0x9d, 3, 0, 0, 0, 0, 1], 10).unwrap_err().contains("bad header"));
        assert!(zlib_decompress(&[0x78, 0xbb, 3, 0, 0, 0, 0, 1], 10).unwrap_err().contains("preset dictionary"));
        // block type 3
        assert!(zlib_decompress(&[0x78, 0x9c, 7, 0, 0, 0, 0, 1], 10).unwrap_err().contains("bad block type"));
        // stored block whose length and its complement disagree
        assert!(zlib_decompress(&[0x78, 0x9c, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0], 10).unwrap_err().contains("stored length"));
        // the empty stream
        assert_eq!(zlib_decompress(&[0x78, 0x9c, 3, 0, 0, 0, 0, 1], 10).unwrap(), b"");
    }
}
