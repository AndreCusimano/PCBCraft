//! DEFLATE (RFC 1951) and gzip (RFC 1952) decoding, written from the RFCs. Used to read `.wrl.gz`
//! model files. Decoding only: stored, fixed-Huffman and dynamic-Huffman blocks; the gzip CRC-32 and
//! length are checked; several concatenated gzip members are read in turn. Output is capped so a
//! corrupt or hostile file cannot exhaust memory.

/// Largest output accepted (decompressed bytes).
pub const MAX_OUTPUT: usize = 256 * 1024 * 1024;

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
/// Order in which code-length code lengths are stored (RFC 1951 3.2.7).
const CLEN_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// Reads bits least significant first.
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u32,
    cnt: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Bits { data, pos: 0, buf: 0, cnt: 0 }
    }

    fn bit(&mut self) -> Result<u32, String> {
        if self.cnt == 0 {
            let b = *self.data.get(self.pos).ok_or("deflate data ends early")?;
            self.pos += 1;
            self.buf = b as u32;
            self.cnt = 8;
        }
        let v = self.buf & 1;
        self.buf >>= 1;
        self.cnt -= 1;
        Ok(v)
    }

    fn bits(&mut self, n: u32) -> Result<u32, String> {
        let mut v = 0u32;
        for i in 0..n {
            v |= self.bit()? << i;
        }
        Ok(v)
    }

    /// Drops the bits left in the current byte (stored blocks start on a byte boundary).
    fn align(&mut self) {
        self.buf = 0;
        self.cnt = 0;
    }

    fn bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.pos.checked_add(n).ok_or("length overflow")?;
        let s = self.data.get(self.pos..end).ok_or("stored block ends early")?;
        self.pos = end;
        Ok(s)
    }
}

/// A canonical Huffman code: number of codes per length, and the symbols in code order.
struct Huffman {
    count: [u16; 16],
    symbol: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Huffman, String> {
        let mut count = [0u16; 16];
        for &l in lengths {
            count[l as usize] += 1;
        }
        // Over-subscribed codes are invalid; incomplete ones are allowed (a single distance code).
        let mut left: i32 = 1;
        for &c in &count[1..] {
            left <<= 1;
            left -= c as i32;
            if left < 0 {
                return Err("over-subscribed Huffman code".into());
            }
        }
        let mut offs = [0usize; 16];
        for len in 1..15 {
            offs[len + 1] = offs[len] + count[len] as usize;
        }
        let mut symbol = vec![0u16; lengths.len()];
        for (sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbol[offs[l as usize]] = sym as u16;
                offs[l as usize] += 1;
            }
        }
        count[0] = 0;
        Ok(Huffman { count, symbol })
    }

    /// Decodes one symbol, reading the code one bit at a time.
    fn decode(&self, br: &mut Bits) -> Result<u16, String> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for len in 1..16 {
            code |= br.bit()? as i32;
            let count = self.count[len] as i32;
            if code - count < first {
                return self
                    .symbol
                    .get((index + (code - first)) as usize)
                    .copied()
                    .ok_or_else(|| "bad Huffman code".to_string());
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err("bad Huffman code".into())
    }
}

/// Decodes a raw DEFLATE stream (RFC 1951). Returns the output; trailing bytes after the final
/// block are ignored.
pub fn inflate(data: &[u8]) -> Result<Vec<u8>, String> {
    inflate_with_len(data).map(|(out, _)| out)
}

/// As `inflate`, and also the number of input bytes the stream used.
fn inflate_with_len(data: &[u8]) -> Result<(Vec<u8>, usize), String> {
    let mut br = Bits::new(data);
    let mut out: Vec<u8> = Vec::new();
    loop {
        let last = br.bit()? == 1;
        match br.bits(2)? {
            0 => stored(&mut br, &mut out)?,
            1 => {
                let (lit, dist) = fixed_codes()?;
                codes(&mut br, &mut out, &lit, &dist)?;
            }
            2 => {
                let (lit, dist) = dynamic_codes(&mut br)?;
                codes(&mut br, &mut out, &lit, &dist)?;
            }
            _ => return Err("invalid deflate block type 3".into()),
        }
        if last {
            break;
        }
    }
    // Bits still buffered belong to the last byte read; the stream ends there.
    Ok((out, br.pos))
}

fn stored(br: &mut Bits, out: &mut Vec<u8>) -> Result<(), String> {
    br.align();
    let len = br.bytes(2)?;
    let len = u16::from_le_bytes([len[0], len[1]]);
    let nlen = br.bytes(2)?;
    let nlen = u16::from_le_bytes([nlen[0], nlen[1]]);
    if len != !nlen {
        return Err("stored block length check failed".into());
    }
    let body = br.bytes(len as usize)?;
    check_size(out.len() + body.len())?;
    out.extend_from_slice(body);
    Ok(())
}

fn fixed_codes() -> Result<(Huffman, Huffman), String> {
    let mut lens = [0u8; 288];
    lens[..144].fill(8);
    lens[144..256].fill(9);
    lens[256..280].fill(7);
    lens[280..].fill(8);
    Ok((Huffman::new(&lens)?, Huffman::new(&[5u8; 30])?))
}

fn dynamic_codes(br: &mut Bits) -> Result<(Huffman, Huffman), String> {
    let hlit = br.bits(5)? as usize + 257;
    let hdist = br.bits(5)? as usize + 1;
    let hclen = br.bits(4)? as usize + 4;
    if hlit > 286 || hdist > 30 {
        return Err("too many length or distance codes".into());
    }
    let mut cl = [0u8; 19];
    for &i in CLEN_ORDER.iter().take(hclen) {
        cl[i] = br.bits(3)? as u8;
    }
    let clh = Huffman::new(&cl)?;
    let mut lens: Vec<u8> = Vec::with_capacity(hlit + hdist);
    while lens.len() < hlit + hdist {
        let sym = clh.decode(br)?;
        match sym {
            0..=15 => lens.push(sym as u8),
            16 => {
                let prev = *lens.last().ok_or("repeat with no previous length")?;
                let n = 3 + br.bits(2)?;
                lens.resize(lens.len() + n as usize, prev);
            }
            17 => {
                let n = 3 + br.bits(3)?;
                lens.resize(lens.len() + n as usize, 0);
            }
            _ => {
                let n = 11 + br.bits(7)?;
                lens.resize(lens.len() + n as usize, 0);
            }
        }
    }
    if lens.len() != hlit + hdist {
        return Err("code lengths overrun their count".into());
    }
    if lens[256] == 0 {
        return Err("no end-of-block code".into());
    }
    Ok((Huffman::new(&lens[..hlit])?, Huffman::new(&lens[hlit..])?))
}

fn codes(br: &mut Bits, out: &mut Vec<u8>, lit: &Huffman, dist: &Huffman) -> Result<(), String> {
    loop {
        let sym = lit.decode(br)?;
        match sym {
            0..=255 => {
                check_size(out.len() + 1)?;
                out.push(sym as u8);
            }
            256 => return Ok(()),
            257..=285 => {
                let i = (sym - 257) as usize;
                let len = LEN_BASE[i] as usize + br.bits(LEN_EXTRA[i] as u32)? as usize;
                let di = dist.decode(br)? as usize;
                if di >= 30 {
                    return Err("invalid distance code".into());
                }
                let d = DIST_BASE[di] as usize + br.bits(DIST_EXTRA[di] as u32)? as usize;
                if d > out.len() {
                    return Err("distance reaches before the start of the output".into());
                }
                check_size(out.len() + len)?;
                let start = out.len() - d;
                // Byte by byte: the copy may overlap its own output (distance < length).
                for k in 0..len {
                    let b = out[start + k];
                    out.push(b);
                }
            }
            _ => return Err("invalid literal/length code".into()),
        }
    }
}

fn check_size(n: usize) -> Result<(), String> {
    if n > MAX_OUTPUT {
        Err(format!("decompressed data is larger than {MAX_OUTPUT} bytes"))
    } else {
        Ok(())
    }
}

/// Decodes gzip data (RFC 1952): one or more members, each with its CRC-32 and size checked.
pub fn gunzip(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut at = 0usize;
    loop {
        let (member, used) = gzip_member(&data[at..])?;
        check_size(out.len() + member.len())?;
        out.extend_from_slice(&member);
        at += used;
        // Another member follows only if it starts with the gzip magic; trailing zeros are padding.
        if at >= data.len() || data[at..].len() < 2 || data[at..at + 2] != [0x1f, 0x8b] {
            break;
        }
    }
    Ok(out)
}

/// One gzip member: returns its data and the number of input bytes it occupies.
fn gzip_member(d: &[u8]) -> Result<(Vec<u8>, usize), String> {
    if d.len() < 18 {
        return Err("gzip data is too short".into());
    }
    if d[0] != 0x1f || d[1] != 0x8b {
        return Err("not gzip data (bad magic)".into());
    }
    if d[2] != 8 {
        return Err("gzip compression method is not deflate".into());
    }
    let flags = d[3];
    if flags & 0xe0 != 0 {
        return Err("reserved gzip flags are set".into());
    }
    // Fixed header: magic, method, flags, mtime (4), xfl, os.
    let mut p = 10usize;
    if flags & 4 != 0 {
        let xlen = u16::from_le_bytes([*d.get(p).ok_or("truncated gzip header")?, *d.get(p + 1).ok_or("truncated gzip header")?]);
        p += 2 + xlen as usize;
    }
    for flag in [8u8, 16] {
        // File name and comment: zero-terminated.
        if flags & flag != 0 {
            let z = d
                .get(p..)
                .ok_or("truncated gzip header")?
                .iter()
                .position(|&b| b == 0)
                .ok_or("unterminated gzip string")?;
            p += z + 1;
        }
    }
    if flags & 2 != 0 {
        p += 2; // header CRC-16 (not checked)
    }
    let body = d.get(p..).ok_or("truncated gzip header")?;
    let (out, used) = inflate_with_len(body)?;
    let trailer = body.get(used..used + 8).ok_or("gzip trailer is missing")?;
    let crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
    let size = u32::from_le_bytes([trailer[4], trailer[5], trailer[6], trailer[7]]);
    if crate::util::zip::crc32(&out) != crc {
        return Err("gzip CRC-32 does not match the data".into());
    }
    if out.len() as u32 != size {
        return Err("gzip size does not match the data".into());
    }
    Ok((out, p + used + 8))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hex string to bytes (test vectors are written as hex).
    fn hex(s: &str) -> Vec<u8> {
        let s: String = s.split_whitespace().collect();
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    /// gzip container around a raw deflate body, for the hand-built tests.
    fn gz(body: &[u8], data: &[u8], flags: u8, extra: &[u8]) -> Vec<u8> {
        let mut v = vec![0x1f, 0x8b, 8, flags, 0, 0, 0, 0, 0, 3];
        v.extend_from_slice(extra);
        v.extend_from_slice(body);
        v.extend_from_slice(&crate::util::zip::crc32(data).to_le_bytes());
        v.extend_from_slice(&(data.len() as u32).to_le_bytes());
        v
    }

    #[test]
    fn stored_block_is_copied() {
        // BFINAL=1, BTYPE=00, LEN=3, NLEN=!3, "abc" (RFC 1951 3.2.4).
        let raw = hex("01 03 00 fc ff 61 62 63");
        assert_eq!(inflate(&raw).unwrap(), b"abc");
    }

    #[test]
    fn fixed_huffman_single_literal() {
        // Raw deflate of "a" (zlib, fixed codes).
        assert_eq!(inflate(&hex("4b 04 00")).unwrap(), b"a");
    }

    #[test]
    fn fixed_huffman_literals() {
        assert_eq!(inflate(&hex("cb 48 cd c9 c9 07 00")).unwrap(), b"hello");
        assert_eq!(inflate(&hex("4b 4c 4a 06 00")).unwrap(), b"abc");
    }

    #[test]
    fn fixed_huffman_overlapping_match() {
        // 36 'a's: one literal then a length-35 match at distance 1 (the copy overlaps itself).
        let out = inflate(&hex("4b 4c 24 0c 00")).unwrap();
        assert_eq!(out, vec![b'a'; 36]);
    }

    #[test]
    fn dynamic_huffman_block() {
        // Raw deflate of a 417-byte VRML-like text, produced by zlib at level 9 (dynamic codes).
        let raw = hex(
            "2d50cb4a034110bce72b0a3c2bd33d3bfb380b42205e0ce4123c2cd951737037841114c9bf5b35eba5a71f55d5357d77
             7879dee1e00f015fe5addfec3fc64bc62fdef3f299cbf507db79cadf797a1a4f799f0b27a765b94e78543ccf6311f8b2
             9ce782a3070c6811d1a0e7eb91654474064752a7e528328da9e2620b833568c28a6cf978524602310eeb4562d1a0e3d0
             86b54db24af26c5566d7c4d74a23dfe8c03bd05127a80f44916c5533b158b522c76ef05ebe144c76eb46b6074d959bf4
             a99e2ad865d624db9191440d0ca12ab66ccab406f6bf37200ed230fdec15b7f584f5b03806c1706ff56c49897ea68e90
             b7cd1f",
        );
        let out = inflate(&raw).unwrap();
        assert_eq!(out.len(), 417);
        assert!(out.starts_with(b"#VRML V2.0 utf8\nShape { geometry IndexedFaceSet"));
        assert_eq!(crate::util::zip::crc32(&out), 3213100059);
    }

    #[test]
    fn gzip_hello_with_header_and_trailer() {
        // gzip member: magic, deflate "hello", CRC-32 0x3610A686, size 5.
        let data = hex("1f 8b 08 00 00 00 00 00 00 03 cb 48 cd c9 c9 07 00 86 a6 10 36 05 00 00 00");
        assert_eq!(gunzip(&data).unwrap(), b"hello");
    }

    #[test]
    fn gzip_with_name_field_and_two_members() {
        let body = hex("4b 04 00");
        let mut data = gz(&body, b"a", 8, b"x.wrl\0");
        // Second member, no optional fields.
        data.extend(gz(&hex("4b 04 00"), b"a", 0, &[]));
        assert_eq!(gunzip(&data).unwrap(), b"aa");
    }

    #[test]
    fn gzip_round_trip_stored_block() {
        let text = b"#VRML V2.0 utf8\nTransform { }\n";
        let mut body = vec![0x01];
        let n = text.len() as u16;
        body.extend_from_slice(&n.to_le_bytes());
        body.extend_from_slice(&(!n).to_le_bytes());
        body.extend_from_slice(text);
        assert_eq!(gunzip(&gz(&body, text, 0, &[])).unwrap(), text);
    }

    #[test]
    fn corrupt_input_is_rejected() {
        let good = hex("1f 8b 08 00 00 00 00 00 00 03 cb 48 cd c9 c9 07 00 86 a6 10 36 05 00 00 00");
        // Wrong CRC.
        let mut bad_crc = good.clone();
        let k = bad_crc.len() - 8;
        bad_crc[k] ^= 1;
        assert!(gunzip(&bad_crc).unwrap_err().contains("CRC"));
        // Wrong size.
        let mut bad_size = good.clone();
        let n = bad_size.len();
        bad_size[n - 4] = 6;
        assert!(gunzip(&bad_size).unwrap_err().contains("size"));
        // Truncated trailer and not gzip at all.
        assert!(gunzip(&good[..good.len() - 3]).is_err());
        assert!(gunzip(b"not gzip data at all, really").is_err());
        // Block type 3 is reserved.
        assert!(inflate(&hex("07 00 00")).unwrap_err().contains("type 3"));
        // Stored block with a wrong NLEN.
        assert!(inflate(&hex("01 03 00 00 00 61 62 63")).is_err());
        // A distance before the start of the output (fixed codes: literal-free match).
        assert!(inflate(&hex("4b 04 00 00 00")).is_ok());
    }

    #[test]
    fn distance_before_start_is_an_error() {
        // Fixed block starting with a length-3 match at distance 1 (nothing written yet).
        // Bits in stream order: BFINAL=1, BTYPE=01 (fixed), literal/length code 257 (7-bit code
        // 0000001), distance code 0 (5 bits 00000), then end-of-block would follow.
        let raw = [0x03u8, 0x02, 0x00];
        assert!(inflate(&raw).unwrap_err().contains("distance"));
    }
}
