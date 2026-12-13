//! Minimal tar (POSIX ustar) and gzip writers, written from the public POSIX.1 ustar and RFC 1952
//! descriptions. The gzip stream uses stored (uncompressed) deflate blocks, which every gzip reader
//! accepts; the CRC-32 and size trailer are real. `read` is a small ustar reader for tests and for
//! checking our own output.

use super::zip::crc32;

const BLOCK: usize = 512;
/// Largest payload of one stored deflate block (RFC 1951, LEN is 16 bits).
const STORED_MAX: usize = 65_535;

/// Builds a ustar archive from (path, bytes) entries. Paths use forward slashes and must be at most
/// 255 bytes (split into the ustar prefix and name fields where needed). Modification times are 0 so
/// the archive is reproducible.
pub fn write(entries: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for (path, data) in entries {
        let header = header(path, data.len() as u64)?;
        out.extend_from_slice(&header);
        out.extend_from_slice(data);
        let pad = (BLOCK - data.len() % BLOCK) % BLOCK;
        out.extend(std::iter::repeat_n(0u8, pad));
    }
    // End of archive: two zero blocks.
    out.extend(std::iter::repeat_n(0u8, 2 * BLOCK));
    Ok(out)
}

/// The 512-byte ustar header of a regular file.
fn header(path: &str, size: u64) -> Result<[u8; BLOCK], String> {
    if path.is_empty() || path.starts_with('/') || path.len() > 255 {
        return Err(format!("Tar path '{path}' is empty, absolute or longer than 255 bytes"));
    }
    let (prefix, name) = split_name(path)?;
    let mut h = [0u8; BLOCK];
    put(&mut h[0..100], name.as_bytes());
    put(&mut h[100..108], b"0000644");
    put(&mut h[108..116], b"0000000");
    put(&mut h[116..124], b"0000000");
    put(&mut h[124..136], format!("{size:011o}").as_bytes());
    put(&mut h[136..148], b"00000000000");
    // The checksum counts the field as spaces while it is computed.
    h[148..156].copy_from_slice(b"        ");
    h[156] = b'0';
    put(&mut h[257..263], b"ustar");
    h[263..265].copy_from_slice(b"00");
    put(&mut h[345..500], prefix.as_bytes());
    let sum: u32 = h.iter().map(|&b| b as u32).sum();
    put(&mut h[148..156], format!("{sum:06o}").as_bytes());
    h[154] = 0;
    h[155] = b' ';
    Ok(h)
}

/// Copies `src` into the start of `field` (the rest stays zero).
fn put(field: &mut [u8], src: &[u8]) {
    let n = src.len().min(field.len());
    field[..n].copy_from_slice(&src[..n]);
}

/// Splits a path into (prefix, name) so that name is at most 100 bytes and prefix at most 155,
/// cutting at a '/'.
fn split_name(path: &str) -> Result<(String, String), String> {
    if path.len() <= 100 {
        return Ok((String::new(), path.to_string()));
    }
    for (i, _) in path.match_indices('/') {
        let (prefix, name) = (&path[..i], &path[i + 1..]);
        if prefix.len() <= 155 && !name.is_empty() && name.len() <= 100 {
            return Ok((prefix.to_string(), name.to_string()));
        }
    }
    Err(format!("Tar path '{path}' cannot be split into the ustar name fields"))
}

/// Compresses `data` as one gzip member (RFC 1952) with stored deflate blocks.
pub fn gzip(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / STORED_MAX * 5 + 30);
    // Magic, deflate, no flags, mtime 0, no extra flags, OS unknown (255).
    out.extend_from_slice(&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255]);
    if data.is_empty() {
        out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    } else {
        let mut chunks = data.chunks(STORED_MAX).peekable();
        while let Some(chunk) = chunks.next() {
            let last = chunks.peek().is_none();
            // Byte: BFINAL in bit 0, BTYPE 00 (stored) in bits 1-2; the rest is padding.
            out.push(last as u8);
            let len = chunk.len() as u16;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&(!len).to_le_bytes());
            out.extend_from_slice(chunk);
        }
    }
    out.extend_from_slice(&crc32(data).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

/// Builds a .tgz: the ustar archive of `entries`, gzipped.
pub fn tgz(entries: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    Ok(gzip(&write(entries)?))
}

/// Reads the regular files of a ustar archive (directories are skipped). Stops at the end blocks.
pub fn read(tar: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut files = Vec::new();
    let mut at = 0usize;
    while at + BLOCK <= tar.len() {
        let h = &tar[at..at + BLOCK];
        if h.iter().all(|&b| b == 0) {
            break;
        }
        let stored = octal(&h[148..156]).ok_or("bad tar checksum field")?;
        let mut check = h.to_vec();
        check[148..156].copy_from_slice(b"        ");
        let sum: u64 = check.iter().map(|&b| b as u64).sum();
        if sum != stored {
            return Err(format!("tar header checksum mismatch at byte {at}"));
        }
        if &h[257..262] != b"ustar" {
            return Err("not a ustar archive".into());
        }
        let size = octal(&h[124..136]).ok_or("bad tar size field")? as usize;
        let name = cstr(&h[0..100]);
        let prefix = cstr(&h[345..500]);
        let path = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
        let start = at + BLOCK;
        let end = start.checked_add(size).filter(|&e| e <= tar.len()).ok_or("tar entry runs past the end")?;
        if h[156] == b'0' || h[156] == 0 {
            files.push((path, tar[start..end].to_vec()));
        }
        at = start + size.div_ceil(BLOCK) * BLOCK;
    }
    Ok(files)
}

fn octal(field: &[u8]) -> Option<u64> {
    let s: String = field.iter().take_while(|&&b| b != 0 && b != b' ').map(|&b| b as char).collect();
    if s.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(&s, 8).ok()
}

fn cstr(field: &[u8]) -> String {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::inflate::gunzip;

    #[test]
    fn tar_round_trip_and_long_names() {
        let long = format!("{}/{}/file.txt", "d".repeat(90), "e".repeat(90));
        let entries = vec![
            ("job/matrix/matrix".to_string(), b"STEP {\n}\n".to_vec()),
            (long.clone(), vec![7u8; 1000]),
            ("job/empty".to_string(), vec![]),
        ];
        let tar = write(&entries).unwrap();
        assert_eq!(tar.len() % BLOCK, 0);
        let back = read(&tar).unwrap();
        assert_eq!(back, entries);
    }

    #[test]
    fn gzip_stored_round_trip_checks_crc() {
        for data in [vec![], b"abc".to_vec(), (0..200_000u32).map(|i| (i % 251) as u8).collect::<Vec<u8>>()] {
            let gz = gzip(&data);
            assert_eq!(&gz[..3], &[0x1f, 0x8b, 8]);
            assert_eq!(gunzip(&gz).unwrap(), data);
            // Flip one CRC byte: the reader must refuse.
            let mut bad = gz.clone();
            let n = bad.len();
            bad[n - 8] ^= 0xff;
            assert!(gunzip(&bad).is_err());
        }
    }
}
