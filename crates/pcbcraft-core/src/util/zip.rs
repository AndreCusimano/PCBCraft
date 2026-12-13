//! Minimal ZIP writer and reader, written from the public ZIP format description (PKWARE
//! APPNOTE). Entries are stored (method 0, no compression); names are UTF-8 (flag bit 11); paths use
//! forward slashes. The reader accepts only stored entries and checks each CRC-32.

const SIG_LOCAL: u32 = 0x0403_4b50;
const SIG_CENTRAL: u32 = 0x0201_4b50;
const SIG_END: u32 = 0x0605_4b50;
/// Version needed to extract (2.0) and version made by (2.0, MS-DOS host).
const VERSION: u16 = 20;
/// General purpose flag bit 11: file names are UTF-8.
const FLAG_UTF8: u16 = 1 << 11;
/// DOS date 1980-01-01 and time 00:00:00: the default, so archives are reproducible.
pub const DOS_EPOCH: (u16, u16) = (0x0021, 0x0000);

/// CRC-32 (IEEE 802.3, reflected polynomial 0xEDB88320), table built at compile time.
const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
};

/// CRC-32 of `bytes`.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc = CRC_TABLE[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

/// DOS (time, date) of a calendar moment. Years before 1980 are clamped to 1980.
pub fn dos_datetime(year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> (u16, u16) {
    let y = year.max(1980) - 1980;
    let date = (y << 9) | ((month as u16 & 0xF) << 5) | (day as u16 & 0x1F);
    let time = ((hour as u16 & 0x1F) << 11) | ((minute as u16 & 0x3F) << 5) | ((second as u16 / 2) & 0x1F);
    (time, date)
}

/// Builds a ZIP archive from (name, bytes) entries, every date set to `DOS_EPOCH`.
pub fn write(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    write_dated(entries, DOS_EPOCH)
}

/// Builds a ZIP archive whose entries all carry the DOS (time, date) given.
/// Archives are limited to 65535 entries and 4 GiB (no ZIP64); larger inputs are not checked.
pub fn write_dated(entries: &[(String, Vec<u8>)], (dos_time, dos_date): (u16, u16)) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    // (name bytes, crc, size, local header offset) for each entry, for the central directory.
    let mut central: Vec<(&[u8], u32, u32, u32)> = Vec::with_capacity(entries.len());
    for (name, data) in entries {
        let name_bytes = name.as_bytes();
        let crc = crc32(data);
        let size = data.len() as u32;
        let offset = out.len() as u32;
        put_u32(&mut out, SIG_LOCAL);
        put_u16(&mut out, VERSION);
        put_u16(&mut out, FLAG_UTF8);
        put_u16(&mut out, 0); // method: stored
        put_u16(&mut out, dos_time);
        put_u16(&mut out, dos_date);
        put_u32(&mut out, crc);
        put_u32(&mut out, size); // compressed size
        put_u32(&mut out, size); // uncompressed size
        put_u16(&mut out, name_bytes.len() as u16);
        put_u16(&mut out, 0); // extra field length
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);
        central.push((name_bytes, crc, size, offset));
    }
    let cd_offset = out.len() as u32;
    for (name_bytes, crc, size, offset) in &central {
        put_u32(&mut out, SIG_CENTRAL);
        put_u16(&mut out, VERSION); // version made by
        put_u16(&mut out, VERSION); // version needed
        put_u16(&mut out, FLAG_UTF8);
        put_u16(&mut out, 0); // method
        put_u16(&mut out, dos_time);
        put_u16(&mut out, dos_date);
        put_u32(&mut out, *crc);
        put_u32(&mut out, *size);
        put_u32(&mut out, *size);
        put_u16(&mut out, name_bytes.len() as u16);
        put_u16(&mut out, 0); // extra field length
        put_u16(&mut out, 0); // comment length
        put_u16(&mut out, 0); // disk number start
        put_u16(&mut out, 0); // internal attributes
        put_u32(&mut out, 0); // external attributes
        put_u32(&mut out, *offset);
        out.extend_from_slice(name_bytes);
    }
    let cd_size = out.len() as u32 - cd_offset;
    let count = entries.len() as u16;
    put_u32(&mut out, SIG_END);
    put_u16(&mut out, 0); // this disk
    put_u16(&mut out, 0); // disk with the central directory
    put_u16(&mut out, count); // entries on this disk
    put_u16(&mut out, count); // entries in total
    put_u32(&mut out, cd_size);
    put_u32(&mut out, cd_offset);
    put_u16(&mut out, 0); // comment length
    out
}

/// Reads a ZIP archive written with stored entries (this module's `write`, or any archive whose
/// entries are stored). Returns (name, bytes) in central directory order. Compressed entries,
/// ZIP64 archives and CRC mismatches are errors.
pub fn read(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let eocd = find_end_record(bytes).ok_or("not a ZIP archive (no end of central directory)")?;
    let count = get_u16(bytes, eocd + 10)? as usize;
    let cd_offset = get_u32(bytes, eocd + 16)? as usize;
    let mut pos = cd_offset;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if get_u32(bytes, pos)? != SIG_CENTRAL {
            return Err("bad central directory entry".into());
        }
        let method = get_u16(bytes, pos + 10)?;
        let crc = get_u32(bytes, pos + 16)?;
        let csize = get_u32(bytes, pos + 20)? as usize;
        let usize_ = get_u32(bytes, pos + 24)? as usize;
        let name_len = get_u16(bytes, pos + 28)? as usize;
        let extra_len = get_u16(bytes, pos + 30)? as usize;
        let comment_len = get_u16(bytes, pos + 32)? as usize;
        let local = get_u32(bytes, pos + 42)? as usize;
        let name = slice(bytes, pos + 46, name_len)?;
        let name = String::from_utf8(name.to_vec()).map_err(|_| "entry name is not UTF-8".to_string())?;
        pos += 46 + name_len + extra_len + comment_len;

        if method != 0 {
            return Err(format!("'{name}' is compressed (method {method}); only stored entries are read"));
        }
        if csize != usize_ {
            return Err(format!("'{name}': stored entry with different sizes"));
        }
        if get_u32(bytes, local)? != SIG_LOCAL {
            return Err(format!("'{name}': bad local header"));
        }
        let local_name = get_u16(bytes, local + 26)? as usize;
        let local_extra = get_u16(bytes, local + 28)? as usize;
        let data = slice(bytes, local + 30 + local_name + local_extra, csize)?;
        if crc32(data) != crc {
            return Err(format!("'{name}': CRC mismatch"));
        }
        out.push((name, data.to_vec()));
    }
    Ok(out)
}

/// Offset of the end of central directory record: searched from the end, since a comment may follow it.
fn find_end_record(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 22 {
        return None;
    }
    let lowest = bytes.len().saturating_sub(22 + 0xFFFF);
    (lowest..=bytes.len() - 22).rev().find(|&i| get_u32(bytes, i).ok() == Some(SIG_END))
}

fn slice(bytes: &[u8], at: usize, len: usize) -> Result<&[u8], String> {
    bytes
        .get(at..at.checked_add(len).ok_or("bad length")?)
        .ok_or_else(|| "archive is truncated".to_string())
}

fn get_u16(bytes: &[u8], at: usize) -> Result<u16, String> {
    let s = slice(bytes, at, 2)?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn get_u32(bytes: &[u8], at: usize) -> Result<u32, String> {
    let s = slice(bytes, at, 4)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_of_check_string() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn round_trip_three_entries_with_utf8_name() {
        let entries = vec![
            ("Project/one.txt".to_string(), b"hello".to_vec()),
            ("Project/Città – résumé.json".to_string(), br#"{"a":1}"#.to_vec()),
            ("empty.bin".to_string(), vec![]),
        ];
        let bytes = write(&entries);
        assert_eq!(&bytes[..4], &SIG_LOCAL.to_le_bytes());
        let back = read(&bytes).unwrap();
        assert_eq!(back, entries);
    }

    #[test]
    fn written_flags_and_dates() {
        let bytes = write_dated(&[("é.txt".to_string(), vec![1, 2, 3])], dos_datetime(2026, 11, 10, 12, 30, 4));
        // local header: flag bit 11 set, method 0
        assert_eq!(u16::from_le_bytes([bytes[6], bytes[7]]) & FLAG_UTF8, FLAG_UTF8);
        assert_eq!(u16::from_le_bytes([bytes[8], bytes[9]]), 0);
        assert_eq!(read(&bytes).unwrap()[0].1, vec![1, 2, 3]);
        assert_eq!(
            dos_datetime(2026, 11, 10, 12, 30, 4),
            (((12 << 11) | (30 << 5) | 2) as u16, (((2026 - 1980) << 9) | (11 << 5) | 10) as u16)
        );
    }

    #[test]
    fn empty_archive_is_just_the_end_record() {
        let bytes = write(&[]);
        assert_eq!(bytes.len(), 22);
        assert!(read(&bytes).unwrap().is_empty());
    }

    #[test]
    fn corrupt_data_is_rejected() {
        let mut bytes = write(&[("a.txt".to_string(), b"abcdef".to_vec())]);
        bytes[30 + 5 + 2] ^= 0xFF; // flip a data byte
        assert!(read(&bytes).unwrap_err().contains("CRC"));
        assert!(read(b"not a zip at all, nothing to see here").is_err());
    }
}
