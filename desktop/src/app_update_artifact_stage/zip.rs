//! Strict non-extracting validator for flat, managed Windows ZIP32 images.
//! Reject ambiguous variants rather than choosing one ZIP interpretation.
use super::{malformed, BUFFER};
use flate2::{Decompress, FlushDecompress, Status};
use std::io::{self, Read, Seek, SeekFrom};

const MANIFEST: &[&str] = &[
    "pressense-launcher.exe",
    "pressense-desktop.exe",
    "pressensectl.exe",
    "pressense.exe",
];
const MAX_EXPANDED: u64 = 160 * 1024 * 1024;
const MAX_FILE: u64 = 96 * 1024 * 1024;

pub(super) struct Entry {
    pub(super) name: &'static str,
    pub(super) expanded: u64,
    compressed: u64,
    offset: u64,
    crc: u32,
    method: u16,
    flags: u16,
}

impl Entry {
    pub(super) fn managed_v1(&self) -> bool { self.method == 0 && self.flags == 0 }
}

// Copy only the authenticated, already structurally validated managed v1
// stored entry. Recheck its length/CRC while deriving the per-image SHA.
pub(super) fn copy_managed_entry(
    archive: &mut (impl Read + Seek), entry: &Entry, mut out: impl std::io::Write, current: impl Fn() -> bool,
) -> io::Result<[u8;32]> {
    use sha2::{Digest, Sha256};
    if !entry.managed_v1() || entry.compressed != entry.expanded { return Err(malformed()); }
    let payload = entry.offset.checked_add(30 + entry.name.len() as u64).ok_or_else(malformed)?;
    archive.seek(SeekFrom::Start(payload))?;
    let mut left = entry.expanded;
    let mut crc = crc32fast::Hasher::new();
    let mut sha = Sha256::new();
    let mut buffer = [0; BUFFER];
    while left != 0 {
        if !current() { return Err(malformed()); }
        let len = left.min(BUFFER as u64) as usize;
        archive.read_exact(&mut buffer[..len])?;
        if !current() { return Err(malformed()); }
        out.write_all(&buffer[..len])?;
        crc.update(&buffer[..len]);
        sha.update(&buffer[..len]);
        left -= len as u64;
    }
    if !current() || crc.finalize() != entry.crc { return Err(malformed()); }
    Ok(sha.finalize().into())
}

pub(super) fn verify_managed_pe(file: &mut (impl Read + Seek), size: u64) -> io::Result<()> {
    let mut dos = [0u8;64];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut dos)?;
    let offset = u64::from(u32_at(&dos, 60));
    if &dos[..2] != b"MZ" || offset < 64 || offset.checked_add(26).is_none_or(|end| end > size) {
        return Err(malformed());
    }
    let mut pe = [0u8;26];
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut pe)?;
    let characteristics = u16_at(&pe, 22);
    if &pe[..4] != b"PE\0\0" || u16_at(&pe, 4) != 0x8664 || u16_at(&pe, 24) != 0x20b
        || (characteristics & 0x0002) == 0 || (characteristics & 0x2000) != 0 {
        return Err(malformed());
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn staged_pe_fixture() -> (Vec<u8>, [u8;128]) {
    let mut payload = [0u8;128];
    payload[..2].copy_from_slice(b"MZ");
    payload[60] = 64;
    payload[64..68].copy_from_slice(b"PE\0\0");
    payload[68..70].copy_from_slice(&0x8664u16.to_le_bytes());
    payload[86..88].copy_from_slice(&2u16.to_le_bytes());
    payload[88..90].copy_from_slice(&0x20bu16.to_le_bytes());
    (tests::pack(MANIFEST, false, false, None, &payload), payload)
}

fn u16_at(b: &[u8], i: usize) -> u16 { u16::from_le_bytes([b[i], b[i + 1]]) }
fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

pub(super) fn validate(
    file: &mut (impl Read + Seek),
    size: u64,
    current: impl Fn() -> bool,
) -> io::Result<Vec<Entry>> {
    if !current() || size < 22 { return Err(malformed()); }
    let end = size - 22;
    file.seek(SeekFrom::Start(end))?;
    let mut eocd = [0; 22];
    file.read_exact(&mut eocd)?;
    let count = MANIFEST.len() as u16;
    let cd = u64::from(u32_at(&eocd, 16));
    if eocd[..4] != *b"PK\x05\x06" || u16_at(&eocd, 4) != 0 || u16_at(&eocd, 6) != 0
        || u16_at(&eocd, 8) != count || u16_at(&eocd, 10) != count || u16_at(&eocd, 20) != 0
        || cd.checked_add(u64::from(u32_at(&eocd, 12))) != Some(end)
    {
        return Err(malformed());
    }
    let mut entries = Vec::<Entry>::with_capacity(usize::from(count));
    file.seek(SeekFrom::Start(cd))?;
    let mut expanded_total = 0u64;
    for _ in 0..count {
        if !current() || file.stream_position()?.checked_add(46).is_none_or(|i| i > end) {
            return Err(malformed());
        }
        let mut h = [0; 46];
        file.read_exact(&mut h)?;
        let flags = u16_at(&h, 8);
        let method = u16_at(&h, 10);
        let attributes = u32_at(&h, 38);
        let mode = (attributes >> 16) & 0xf000;
        let n = usize::from(u16_at(&h, 28));
        if h[..4] != *b"PK\x01\x02" || (flags & !0x0800) != 0 || !matches!(method, 0 | 8)
            || u16_at(&h, 30) != 0 || u16_at(&h, 32) != 0 || u16_at(&h, 34) != 0
            || !matches!(mode, 0 | 0x8000) || (attributes & (0x10 | 0x400)) != 0
            || !(1..=64).contains(&n) || file.stream_position()?.checked_add(n as u64).is_none_or(|i| i > end)
        {
            return Err(malformed());
        }
        let mut name = [0; 64];
        file.read_exact(&mut name[..n])?;
        let name = MANIFEST.iter().copied().find(|exact| exact.as_bytes() == &name[..n])
            .ok_or_else(malformed)?;
        if entries.iter().any(|old| old.name == name) {
            return Err(malformed());
        }
        let compressed = u64::from(u32_at(&h, 20));
        let expanded = u64::from(u32_at(&h, 24));
        let offset = u64::from(u32_at(&h, 42));
        expanded_total = expanded_total.checked_add(expanded).ok_or_else(malformed)?;
        if compressed == 0 || !(1..=MAX_FILE).contains(&expanded) || expanded_total > MAX_EXPANDED
            || (method == 0 && expanded != compressed) || offset >= cd
        {
            return Err(malformed());
        }
        entries.push(Entry { name, expanded, compressed, offset, crc: u32_at(&h, 16), method, flags });
    }
    if file.stream_position()? != end { return Err(malformed()); }

    entries.sort_unstable_by_key(|entry| entry.offset);
    let mut cursor = 0;
    for entry in &entries {
        if !current() || entry.offset != cursor { return Err(malformed()); }
        let n = entry.name.len();
        let data_start = cursor.checked_add(30 + n as u64).ok_or_else(malformed)?;
        cursor = data_start.checked_add(entry.compressed).filter(|i| *i <= cd).ok_or_else(malformed)?;
        file.seek(SeekFrom::Start(entry.offset))?;
        let mut local = [0; 30];
        file.read_exact(&mut local)?;
        let mut name = [0; 64];
        file.read_exact(&mut name[..n])?;
        if local[..4] != *b"PK\x03\x04" || u16_at(&local, 6) != entry.flags
            || u16_at(&local, 8) != entry.method || u32_at(&local, 14) != entry.crc
            || u64::from(u32_at(&local, 18)) != entry.compressed
            || u64::from(u32_at(&local, 22)) != entry.expanded
            || usize::from(u16_at(&local, 26)) != n || u16_at(&local, 28) != 0
            || &name[..n] != entry.name.as_bytes()
        {
            return Err(malformed());
        }
        let capped = (&mut *file).take(entry.compressed);
        if entry.method == 0 {
            let mut identity = capped;
            verify_body(&mut identity, entry, &current)?;
            if identity.limit() != 0 { return Err(malformed()); }
        } else {
            verify_deflate(capped, entry, &current)?;
        }
    }
    if cursor != cd || !current() { return Err(malformed()); }
    Ok(entries)
}

fn verify_body(reader: &mut impl Read, entry: &Entry, current: &impl Fn() -> bool) -> io::Result<()> {
    let mut left = entry.expanded;
    let mut crc = crc32fast::Hasher::new();
    let mut buffer = [0; BUFFER];
    while left != 0 {
        if !current() { return Err(malformed()); }
        let amount = left.min(BUFFER as u64) as usize;
        reader.read_exact(&mut buffer[..amount])?;
        crc.update(&buffer[..amount]);
        left -= amount as u64;
    }
    if !current() || reader.read(&mut buffer[..1])? != 0 || crc.finalize() != entry.crc {
        return Err(malformed());
    }
    Ok(())
}


fn verify_deflate(mut compressed: impl Read, entry: &Entry, current: &impl Fn() -> bool) -> io::Result<()> {
    let mut decoder = Decompress::new(false);
    let mut crc = crc32fast::Hasher::new();
    let (mut input, mut output) = ([0; BUFFER], [0; BUFFER]);
    let (mut start, mut end) = (0, 0);
    loop {
        if !current() { return Err(malformed()); }
        if start == end {
            end = compressed.read(&mut input)?;
            start = 0;
        }
        let (old_in, old_out) = (decoder.total_in(), decoder.total_out());
        let limit = (entry.expanded - old_out + 1).min(BUFFER as u64) as usize;
        let status = decoder.decompress(&input[start..end], &mut output[..limit], FlushDecompress::None)
            .map_err(|_| malformed())?;
        let produced = (decoder.total_out() - old_out) as usize;
        let consumed = (decoder.total_in() - old_in) as usize;
        if decoder.total_out() > entry.expanded { return Err(malformed()); }
        start += consumed;
        crc.update(&output[..produced]);
        if status == Status::StreamEnd {
            if decoder.total_in() != entry.compressed || decoder.total_out() != entry.expanded
                || crc.finalize() != entry.crc || !current()
            {
                return Err(malformed());
            }
            return Ok(());
        }
        if consumed == 0 && produced == 0 { return Err(malformed()); }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{write::DeflateEncoder, Compression};
    use std::io::{Cursor, Write};

    fn h16(b: &mut [u8], at: usize, x: u16) { b[at..at+2].copy_from_slice(&x.to_le_bytes()); }
    fn h32(b: &mut [u8], at: usize, x: u32) { b[at..at+4].copy_from_slice(&x.to_le_bytes()); }

    fn sample(names: &[&str], compressed: bool, extra_deflate: bool, claimed: Option<u32>) -> Vec<u8> {
        pack(names, compressed, extra_deflate, claimed, b"disposable non-executable test entry")
    }

    pub(super) fn pack(names: &[&str], compressed: bool, extra_deflate: bool, claimed: Option<u32>,
                        data: &[u8]) -> Vec<u8> {
        let mut out = vec![];
        let mut central = vec![];
        for name in names {
            let crc = crc32fast::hash(data);
            let method = if compressed { 8 } else { 0 };
            let packed = if compressed {
                let mut deflate = DeflateEncoder::new(Vec::new(), Compression::fast());
                deflate.write_all(data).unwrap();
                let mut bytes = deflate.finish().unwrap();
                if extra_deflate { bytes.push(0); }
                bytes
            } else { data.to_vec() };
            let expanded = claimed.unwrap_or(data.len() as u32);
            let mut local = [0;30];
            local[..4].copy_from_slice(b"PK\x03\x04");
            h16(&mut local, 8, method);
            h32(&mut local, 14, crc);
            h32(&mut local, 18, packed.len() as u32);
            h32(&mut local, 22, expanded);
            h16(&mut local, 26, name.len() as u16);
            let mut dir = [0;46];
            dir[..4].copy_from_slice(b"PK\x01\x02");
            dir[10..12].copy_from_slice(&local[8..10]);
            dir[16..30].copy_from_slice(&local[14..28]);
            h32(&mut dir, 42, out.len() as u32);
            central.extend(dir);
            central.extend(name.bytes());
            out.extend(local);
            out.extend(name.bytes());
            out.extend(packed);
        }
        let mut end = [0;22];
        end[..4].copy_from_slice(b"PK\x05\x06");
        h16(&mut end, 8, names.len() as u16);
        h16(&mut end, 10, names.len() as u16);
        h32(&mut end, 12, central.len() as u32);
        h32(&mut end, 16, out.len() as u32);
        out.extend(central);
        out.extend(end);
        out
    }

    fn accepts(bytes: Vec<u8>) -> bool {
        let size = bytes.len() as u64;
        validate(&mut Cursor::new(bytes), size, || true).is_ok()
    }

    #[test]
    fn artifact_stage_zip_rejects_aliases_corruption_and_unbounded_expansion() {
        assert!(accepts(sample(MANIFEST, false, false, None)));
        assert!(accepts(sample(MANIFEST, true, false, None)));
        assert!(!accepts(sample(MANIFEST, true, true, None)));
        assert!(!accepts(sample(MANIFEST, true, false, Some(2))));
        assert!(!accepts(sample(MANIFEST, true, false, Some(MAX_FILE as u32 + 1))));
        for wrong in ["../pressense.exe", "PRESSENSE.EXE", "pressense.exe:payload", "CON",
            "static\\pressense.exe", "pressense.exe.", MANIFEST[1]]
        {
            let names = &[MANIFEST[0], MANIFEST[1], MANIFEST[2], wrong];
            assert!(!accepts(sample(names, false, false, None)));
        }
        let mut bad = sample(MANIFEST, false, false, None);
        bad[30 + MANIFEST[0].len()] ^= 1;
        assert!(!accepts(bad));
        let mut bad = sample(MANIFEST, false, false, None);
        let cd = u32_at(&bad, bad.len() - 6) as usize;
        h32(&mut bad, cd + 38, 0xa0000000);
        assert!(!accepts(bad));
    }
}
