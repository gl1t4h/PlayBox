//! PS3 disc image reader: UDF 2.50 (with metadata partition) and ISO9660 fallback.
//!
//! PS3 game discs are hybrid ISO9660 + UDF images. The UDF filesystem is the
//! authoritative one: it uses a Metadata Partition (UDF 2.50) whose virtual
//! blocks map either through the metadata file or directly to the physical
//! partition.
//!
//! Retail PS3 images store some sector ranges encrypted (AES-128-CBC per
//! 2048-byte sector, IV = sector number, 16-byte per-disc key from a `.dkey`
//! file). When a [`DiscKey`] is supplied to [`DiscImage::open_with_key`],
//! file reads decrypt the sectors that sector 0 marks as encrypted; without
//! a key the image is read as stored.
//!
//! Observed layout on the GTA IV PS3 disc (`BLUS30127`):
//! * Anchor Volume Descriptor Pointer at sector 256.
//! * Partition Descriptor: physical partition starts at sector 416.
//! * Logical Volume Descriptor: 2048-byte blocks, two partition maps
//!   (0 = physical, 1 = metadata partition), File Set Descriptor at metadata
//!   block 0.
//! * Metadata file: File Entry at partition block 0, 524,288 bytes of data
//!   starting at partition block 32 (256 blocks). Virtual blocks below 256 map
//!   through the metadata file; blocks at or above 256 map directly to the
//!   physical partition. This is how file entries for `PARAM.SFO`, `EBOOT.BIN`
//!   and the `.rpf` packages resolve to their real sectors.
//!
//! All reads are bounds-checked against the image size. Directory and file
//! sizes found in the image are capped before allocation.

use crate::crypto::Aes128;
use crate::{Error, Result};
use std::fmt;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const SECTOR: u64 = 2048;
const MAX_DIR_BYTES: u64 = 16 * 1024 * 1024;
const MAX_VDS_BYTES: usize = 1024 * 1024;

fn slice<'a>(b: &'a [u8], off: usize, len: usize) -> Result<&'a [u8]> {
    b.get(off..off.checked_add(len).ok_or_else(|| Error::Format("offset overflow".into()))?)
        .ok_or_else(|| {
            Error::Format(format!(
                "truncated: need {len} bytes at {off:#x}, have {:#x}",
                b.len()
            ))
        })
}

fn le16(b: &[u8], o: usize) -> Result<u16> {
    let s = slice(b, o, 2)?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn le32(b: &[u8], o: usize) -> Result<u32> {
    let s = slice(b, o, 4)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn le64(b: &[u8], o: usize) -> Result<u64> {
    let s = slice(b, o, 8)?;
    Ok(u64::from_le_bytes(s.try_into().unwrap()))
}

fn be32(b: &[u8], o: usize) -> Result<u32> {
    let s = slice(b, o, 4)?;
    Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

/// Decode a UDF dstring (volume identifiers): first byte is the compression id.
fn decode_dstring(b: &[u8]) -> String {
    if b.is_empty() {
        return String::new();
    }
    match b[0] {
        8 => {
            let bytes: Vec<u8> = b[1..].iter().copied().take_while(|&c| c != 0).collect();
            String::from_utf8_lossy(&bytes).trim_end().to_string()
        }
        16 => {
            let mut units = Vec::new();
            let mut i = 1;
            while i + 1 < b.len() {
                let u = u16::from_be_bytes([b[i], b[i + 1]]);
                if u == 0 {
                    break;
                }
                units.push(u);
                i += 2;
            }
            String::from_utf16_lossy(&units).trim_end().to_string()
        }
        _ => String::from_utf8_lossy(b).trim_matches('\0').trim_end().to_string(),
    }
}

/// Decode an OSTA compressed Unicode file identifier (8-bit or 16-bit).
fn decode_osta(b: &[u8]) -> String {
    if b.is_empty() {
        return String::new();
    }
    match b[0] {
        8 => {
            let bytes: Vec<u8> = b[1..].iter().copied().take_while(|&c| c != 0).collect();
            String::from_utf8_lossy(&bytes).into_owned()
        }
        16 => {
            let mut units = Vec::new();
            let mut i = 1;
            while i + 1 < b.len() {
                let u = u16::from_be_bytes([b[i], b[i + 1]]);
                if u == 0 {
                    break;
                }
                units.push(u);
                i += 2;
            }
            String::from_utf16_lossy(&units)
        }
        _ => String::from_utf8_lossy(b).trim_end_matches('\0').to_string(),
    }
}

struct Reader {
    file: File,
    size: u64,
    crypto: Option<DiscCrypto>,
}

impl Reader {
    fn raw_read_at(&mut self, offset: u64, len: usize) -> Result<Vec<u8>> {
        if len == 0 {
            return Ok(Vec::new());
        }
        let end = offset
            .checked_add(len as u64)
            .ok_or_else(|| Error::Format("read offset overflow".into()))?;
        if end > self.size {
            return Err(Error::Format(format!(
                "read past end of image: {offset:#x}+{len:#x} > {:#x}",
                self.size
            )));
        }
        self.file.seek(SeekFrom::Start(offset))?;
        let mut buf = vec![0u8; len];
        self.file.read_exact(&mut buf)?;
        Ok(buf)
    }

    /// Read `len` bytes at `offset`. With a disc key, every 2048-byte sector
    /// in the read range that sector 0 marks as encrypted is decrypted
    /// (AES-128-CBC, IV = big-endian sector number) before the requested
    /// slice is returned.
    fn read_at(&mut self, offset: u64, len: usize) -> Result<Vec<u8>> {
        let end = offset
            .checked_add(len as u64)
            .ok_or_else(|| Error::Format("read offset overflow".into()))?;
        if end > self.size {
            return Err(Error::Format(format!(
                "read past end of image: {offset:#x}+{len:#x} > {:#x}",
                self.size
            )));
        }
        let mut buf = self.raw_read_at(offset, len)?;
        if len == 0 {
            return Ok(buf);
        }
        let Some(crypto) = &self.crypto else {
            return Ok(buf);
        };
        let first = offset / SECTOR;
        let last = (end - 1) / SECTOR;
        for sector in first..=last {
            if !crypto.regions.is_encrypted(sector) {
                continue;
            }
            let sec_off = sector * SECTOR;
            let from = offset.max(sec_off);
            let to = end.min(sec_off + SECTOR);
            let mut full = [0u8; SECTOR as usize];
            if from == sec_off && to == sec_off + SECTOR {
                let rel = (sec_off - offset) as usize;
                full.copy_from_slice(&buf[rel..rel + SECTOR as usize]);
            } else {
                self.file.seek(SeekFrom::Start(sec_off))?;
                self.file.read_exact(&mut full)?;
            }
            crypto.decrypt_sector(sector, &mut full);
            let a = (from - sec_off) as usize;
            let b = (to - sec_off) as usize;
            let rel = (from - offset) as usize;
            buf[rel..rel + (b - a)].copy_from_slice(&full[a..b]);
        }
        Ok(buf)
    }

    fn read_sector(&mut self, sector: u64) -> Result<Vec<u8>> {
        let off = sector
            .checked_mul(SECTOR)
            .ok_or_else(|| Error::Format("sector offset overflow".into()))?;
        self.read_at(off, SECTOR as usize)
    }
}

/// PS3 per-disc key (16 bytes) for encrypted disc sectors.
///
/// The key is not in the ISO image. It comes from outside the image: a
/// Redump `.dkey` file (32 hexadecimal digits), a raw 16-byte key file, or
/// the same key given directly on the command line. `Debug` never prints the
/// key bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct DiscKey {
    bytes: [u8; 16],
}

impl fmt::Debug for DiscKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DiscKey([redacted])")
    }
}

impl DiscKey {
    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        DiscKey { bytes }
    }

    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.bytes
    }

    /// Parse 32 hexadecimal digits (surrounding whitespace and an optional
    /// `0x` prefix are accepted).
    pub fn parse_hex(text: &str) -> Result<Self> {
        let t = text.trim();
        let t = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
        if t.len() != 32 || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::Format(format!(
                "disc key must be 32 hexadecimal digits (16 bytes); got {} character(s)",
                text.trim().len()
            )));
        }
        let mut bytes = [0u8; 16];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = u8::from_str_radix(&t[2 * i..2 * i + 2], 16)
                .map_err(|_| Error::Format("disc key is not hexadecimal".into()))?;
        }
        Ok(DiscKey { bytes })
    }

    /// Load a key from a file: 16 raw bytes or 32 hexadecimal digits with
    /// optional surrounding whitespace.
    pub fn from_file(path: &Path) -> Result<Self> {
        let raw = std::fs::read(path).map_err(|e| {
            Error::Format(format!("cannot read disc key file {}: {e}", path.display()))
        })?;
        if raw.len() == 16 {
            let mut bytes = [0u8; 16];
            bytes.copy_from_slice(&raw);
            return Ok(DiscKey { bytes });
        }
        if let Ok(text) = std::str::from_utf8(&raw) {
            if text.trim().len() == 32 {
                return Self::parse_hex(text);
            }
        }
        Err(Error::Format(format!(
            "disc key file {} is {} bytes; expected 16 raw bytes or 32 hexadecimal digits",
            path.display(),
            raw.len()
        )))
    }

    /// Parse a command-line key spec: 32 hexadecimal digits, or a path to a
    /// key file.
    pub fn parse_spec(spec: &str) -> Result<Self> {
        let t = spec.trim();
        let is_hex = {
            let h = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
            h.len() == 32 && h.bytes().all(|b| b.is_ascii_hexdigit())
        };
        if is_hex {
            Self::parse_hex(t)
        } else {
            Self::from_file(Path::new(t))
        }
    }
}

/// Expanded disc key plus the encrypted-sector map used to decrypt reads.
#[derive(Clone)]
struct DiscCrypto {
    aes: Aes128,
    regions: DiscRegions,
}

impl DiscCrypto {
    /// Decrypt one 2048-byte sector in place (AES-128-CBC, IV = 12 zero bytes
    /// || big-endian sector number).
    fn decrypt_sector(&self, sector: u64, block: &mut [u8; SECTOR as usize]) {
        let mut iv = [0u8; 16];
        iv[12..16].copy_from_slice(&(sector as u32).to_be_bytes());
        self.aes.decrypt_cbc(&iv, block);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsKind {
    Udf,
    Iso9660,
}

impl FsKind {
    pub fn name(self) -> &'static str {
        match self {
            FsKind::Udf => "UDF",
            FsKind::Iso9660 => "ISO9660",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct Extent {
    pub part: u16,
    pub block: u32,
    pub bytes: u32,
    /// Physical sector in the image (2048-byte sectors).
    pub sector: u64,
}

#[derive(Debug, Clone)]
pub struct FileInfo {
    pub is_dir: bool,
    pub size: u64,
    pub extents: Vec<Extent>,
}

/// PS3 Blu-ray disc encryption region table from sector 0.
///
/// Sector 0 starts with a big-endian `u32` count of unencrypted regions,
/// two zero `u32` words, then `2 * count - 1` big-endian `u32` sector
/// boundaries at offset 12, 16, 20 ... Regions alternate: unencrypted
/// `[0, b0)`, encrypted `[b0, b1)`, unencrypted `[b1, b2)`, and so on. The
/// final boundary is the last sector index of the image (inclusive), as in the
/// documented layout (psdevwiki "Bluray disc"). Retail PS3 discs keep the
/// game data in the encrypted regions; the per-disc key is not in the image
/// and must be supplied as a [`DiscKey`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscRegions {
    bounds: Vec<u64>,
}

impl DiscRegions {
    /// Parse sector 0 of an image with `total_sectors` 2048-byte sectors.
    /// Fails when sector 0 has no table (see [`DiscRegions::parse_opt`]) or
    /// does not hold a table that fits the image.
    pub fn parse(sector0: &[u8], total_sectors: u64) -> Result<Self> {
        Self::parse_opt(sector0, total_sectors)?.ok_or_else(|| {
            Error::Format(
                "sector 0 has no PS3 disc region table (unencrypted region count 0)".into(),
            )
        })
    }

    /// Like [`DiscRegions::parse`], but returns `Ok(None)` when sector 0 has a
    /// zero region count (plain, decrypted or synthetic image) and `Err` when
    /// a non-zero table is malformed or does not fit the image.
    pub fn parse_opt(sector0: &[u8], total_sectors: u64) -> Result<Option<Self>> {
        if total_sectors < 2 {
            return Err(Error::Format(format!(
                "disc image has {total_sectors} sector(s): too small for a region table"
            )));
        }
        let count = be32(sector0, 0)? as usize;
        if count == 0 {
            return Ok(None);
        }
        if count > 16 {
            return Err(Error::Format(format!(
                "sector 0 region count {count} is out of range (1..=16)"
            )));
        }
        let n_bounds = 2 * count - 1;
        let need = 12 + n_bounds * 4;
        if sector0.len() < need {
            return Err(Error::Format(format!(
                "sector 0 is {} bytes; {count} region(s) need {need} bytes",
                sector0.len()
            )));
        }
        let mut bounds = Vec::with_capacity(n_bounds);
        let mut prev = 0u64;
        for i in 0..n_bounds {
            let b = u64::from(be32(sector0, 12 + i * 4)?);
            if b <= prev {
                return Err(Error::Format(format!(
                    "sector 0 region boundary {b:#x} is not after the previous boundary {prev:#x}"
                )));
            }
            if b >= total_sectors {
                return Err(Error::Format(format!(
                    "sector 0 region boundary {b:#x} is past the image ({total_sectors} sectors)"
                )));
            }
            bounds.push(b);
            prev = b;
        }
        let last = *bounds.last().unwrap();
        if last + 1 != total_sectors {
            return Err(Error::Format(format!(
                "sector 0 region table ends at sector {last:#x}; image ends at sector {:#x}",
                total_sectors - 1
            )));
        }
        Ok(Some(DiscRegions { bounds }))
    }

    /// Regions in sector order as `(encrypted, start, end)` with `end`
    /// exclusive. Region 0 is unencrypted, regions alternate, and the last
    /// region includes the image's final sector.
    pub fn regions(&self) -> Vec<(bool, u64, u64)> {
        let n = self.bounds.len();
        let mut out = Vec::with_capacity(n);
        let mut start = 0u64;
        for (i, &bound) in self.bounds.iter().enumerate() {
            let end = if i + 1 == n { bound + 1 } else { bound };
            out.push((i % 2 == 1, start, end));
            start = bound;
        }
        out
    }

    /// One-line summary of the encrypted and unencrypted sector ranges.
    pub fn describe(&self) -> String {
        let mut encrypted = Vec::new();
        let mut unencrypted = Vec::new();
        for (is_encrypted, start, end) in self.regions() {
            let range = format!("{start:#x}..{end:#x}");
            if is_encrypted {
                encrypted.push(range);
            } else {
                unencrypted.push(range);
            }
        }
        format!(
            "encrypted sectors [{}], unencrypted sectors [{}]",
            encrypted.join(", "),
            unencrypted.join(", ")
        )
    }

    /// Encrypted sector ranges as `[start, end)` pairs.
    pub fn encrypted_ranges(&self) -> Vec<(u64, u64)> {
        self.regions()
            .into_iter()
            .filter(|r| r.0)
            .map(|(_, start, end)| (start, end))
            .collect()
    }

    /// Unencrypted sector ranges as `[start, end)` pairs.
    pub fn unencrypted_ranges(&self) -> Vec<(u64, u64)> {
        self.regions()
            .into_iter()
            .filter(|r| !r.0)
            .map(|(_, start, end)| (start, end))
            .collect()
    }

    /// True when the sector lies in an encrypted region of the disc.
    pub fn is_encrypted(&self, sector: u64) -> bool {
        let n = self.bounds.len();
        let mut start = 0u64;
        for (i, &bound) in self.bounds.iter().enumerate() {
            let end = if i + 1 == n { bound + 1 } else { bound };
            if sector >= start && sector < end {
                return i % 2 == 1;
            }
            start = bound;
        }
        false
    }
}

// ---------------------------------------------------------------------------
// UDF
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum PartitionMap {
    Physical,
    Metadata {
        meta_file_loc: u32,
    },
    Unsupported {
        kind: u8,
    },
}

#[derive(Debug, Clone)]
struct RawExtent {
    part: u16,
    block: u32,
    bytes: u32,
    recorded: bool,
}

#[derive(Debug, Clone)]
struct Fe {
    file_type: u8,
    info_len: u64,
    extents: Vec<RawExtent>,
}

#[derive(Debug, Clone)]
struct DirEntry {
    name: String,
    is_dir: bool,
    part: u16,
    block: u32,
}

#[derive(Debug, Clone)]
struct Udf {
    part_start: u32,
    part_len: u32,
    maps: Vec<PartitionMap>,
    /// Metadata file extents in the physical partition: (start block, block count).
    meta_extents: Vec<(u32, u32)>,
    meta_blocks: u32,
    root: (u16, u32),
    volume_id: String,
}

fn parse_fe_block(b: &[u8], part: u16) -> Result<Fe> {
    if b.len() < 176 {
        return Err(Error::Format("UDF file entry truncated".into()));
    }
    let tag_id = le16(b, 0)?;
    let (info_len, l_ea, l_ad, ad_off) = match tag_id {
        261 => (
            le64(b, 56)?,
            le32(b, 168)? as usize,
            le32(b, 172)? as usize,
            176usize,
        ),
        266 => {
            if b.len() < 216 {
                return Err(Error::Format("UDF extended file entry truncated".into()));
            }
            (
                le64(b, 56)?,
                le32(b, 208)? as usize,
                le32(b, 212)? as usize,
                216usize,
            )
        }
        other => {
            return Err(Error::Format(format!(
                "unexpected UDF file entry tag {other} (expected 261 or 266)"
            )))
        }
    };
    let ads_start = ad_off
        .checked_add(l_ea)
        .ok_or_else(|| Error::Format("UDF extended attribute length overflow".into()))?;
    let ads_end = ads_start
        .checked_add(l_ad)
        .ok_or_else(|| Error::Format("UDF allocation descriptor length overflow".into()))?;
    let ads = slice(b, ads_start, l_ad)?;
    if ads_end > b.len() {
        return Err(Error::Format(format!(
            "UDF allocation descriptors ({ads_start:#x}..{ads_end:#x}) outside block ({:#x})",
            b.len()
        )));
    }
    let mut extents = Vec::new();
    let mut o = 0usize;
    while o + 8 <= ads.len() {
        let w = le32(ads, o)?;
        let len = w & 0x3fff_ffff;
        let kind = w >> 30;
        if len == 0 {
            break;
        }
        if kind == 3 {
            if o + 16 > ads.len() {
                return Err(Error::Format("truncated UDF long_ad".into()));
            }
            let block = le32(ads, o + 4)?;
            let p = le16(ads, o + 8)?;
            extents.push(RawExtent {
                part: p,
                block,
                bytes: len,
                recorded: true,
            });
            o += 16;
        } else {
            let block = le32(ads, o + 4)?;
            extents.push(RawExtent {
                part,
                block,
                bytes: len,
                recorded: kind == 0,
            });
            o += 8;
        }
    }
    Ok(Fe {
        file_type: b[27],
        info_len,
        extents,
    })
}

impl Udf {
    fn parse(reader: &mut Reader) -> Result<Udf> {
        let avdp = reader.read_sector(256)?;
        if le16(&avdp, 0)? != 2 {
            return Err(Error::Format(format!(
                "UDF anchor at sector 256 has tag id {} (expected 2)",
                le16(&avdp, 0)?
            )));
        }
        let main_len = le32(&avdp, 16)? as usize;
        let main_loc = le32(&avdp, 20)? as u64;
        if main_len == 0 || main_len > MAX_VDS_BYTES {
            return Err(Error::Format(format!(
                "UDF main volume descriptor sequence length {main_len} is out of range"
            )));
        }
        let vds = reader.read_at(main_loc * SECTOR, main_len)?;
        let mut volume_id = String::new();
        let mut pd: Option<(u16, u32, u32)> = None;
        let mut lvd: Option<(u32, (u16, u32), usize, usize, Vec<u8>)> = None;
        let mut off = 0usize;
        while off + 16 <= vds.len() {
            let d = &vds[off..vds.len().min(off + SECTOR as usize)];
            let tag_id = le16(d, 0)?;
            if tag_id == 0 || tag_id == 8 {
                break;
            }
            match tag_id {
                1 => {
                    volume_id = decode_dstring(slice(d, 24, 32)?);
                }
                5 => {
                    let part_num = le16(d, 22)?;
                    let start = le32(d, 188)?;
                    let len = le32(d, 192)?;
                    pd = Some((part_num, start, len));
                }
                6 => {
                    let lbs = le32(d, 212)?;
                    if lbs != SECTOR as u32 {
                        return Err(Error::Unsupported(format!(
                            "UDF logical block size {lbs} is not 2048"
                        )));
                    }
                    let lvcu_len = le32(d, 248)?;
                    let lvcu_loc = le32(d, 252)?;
                    let lvcu_part = le16(d, 256)?;
                    let _ = lvcu_len;
                    let map_table_len = le32(d, 264)? as usize;
                    let num_maps = le32(d, 268)? as usize;
                    let maps = slice(d, 440, map_table_len)?.to_vec();
                    lvd = Some((lbs, (lvcu_part, lvcu_loc), map_table_len, num_maps, maps));
                }
                _ => {}
            }
            off += SECTOR as usize;
        }
        let (_, part_start, part_len) =
            pd.ok_or_else(|| Error::Format("UDF: no Partition Descriptor in volume descriptor sequence".into()))?;
        let (lbs, lvcu, _map_table_len, num_maps, map_bytes) =
            lvd.ok_or_else(|| Error::Format("UDF: no Logical Volume Descriptor in volume descriptor sequence".into()))?;

        let mut maps = Vec::new();
        let mut mo = 0usize;
        for i in 0..num_maps {
            let head = slice(&map_bytes, mo, 2)?;
            let kind = head[0];
            let len = head[1] as usize;
            if len < 2 {
                return Err(Error::Format(format!("UDF partition map {i} has length {len}")));
            }
            let m = slice(&map_bytes, mo, len)?;
            match kind {
                1 => {
                    if len < 6 {
                        return Err(Error::Format(format!("UDF physical partition map {i} is short ({len} bytes)")));
                    }
                    maps.push(PartitionMap::Physical);
                }
                2 => {
                    if len < 64 {
                        return Err(Error::Format(format!("UDF virtual partition map {i} is short ({len} bytes)")));
                    }
                    maps.push(PartitionMap::Metadata {
                        meta_file_loc: le32(m, 40)?,
                    });
                }
                other => maps.push(PartitionMap::Unsupported { kind: other }),
            }
            mo += len;
        }
        if !maps.iter().any(|m| matches!(m, PartitionMap::Physical)) {
            return Err(Error::Unsupported(
                "UDF: no physical partition map (only virtual/striped maps are present)".into(),
            ));
        }

        // Metadata partition: its File Entry lives at the physical partition
        // block named by the partition map; its data extents are in partition 0.
        let mut meta_extents = Vec::new();
        let mut meta_blocks = 0u32;
        if let Some(PartitionMap::Metadata { meta_file_loc, .. }) =
            maps.iter().find(|m| matches!(m, PartitionMap::Metadata { .. }))
        {
            if *meta_file_loc == 0xffff_ffff {
                return Err(Error::Format("UDF metadata partition has no metadata file".into()));
            }
            let sector = part_start as u64 + *meta_file_loc as u64;
            let block = reader.read_sector(sector)?;
            let fe = parse_fe_block(&block, 0)?;
            meta_blocks = fe.info_len.div_ceil(lbs as u64) as u32;
            let mut total = 0u32;
            for e in &fe.extents {
                if e.part != 0 {
                    return Err(Error::Unsupported(format!(
                        "UDF metadata file extent references partition {} (expected 0)",
                        e.part
                    )));
                }
                let blocks = (e.bytes as u64).div_ceil(lbs as u64) as u32;
                meta_extents.push((e.block, blocks));
                total = total.saturating_add(blocks);
            }
            if total < meta_blocks {
                return Err(Error::Format(format!(
                    "UDF metadata file extents hold {total} blocks, file entry says {meta_blocks}"
                )));
            }
        }

        let mut udf = Udf {
            part_start,
            part_len,
            maps,
            meta_extents,
            meta_blocks,
            root: (0, 0),
            volume_id,
        };

        // File Set Descriptor at the LVD's logical volume contents use.
        let fsd_sector = udf.map_block(lvcu.0, lvcu.1)?;
        let fsd = reader.read_at(fsd_sector * SECTOR, SECTOR as usize)?;
        if le16(&fsd, 0)? != 256 {
            return Err(Error::Format(format!(
                "UDF File Set Descriptor has tag id {} (expected 256)",
                le16(&fsd, 0)?
            )));
        }
        let root_len = le32(&fsd, 400)?;
        let root_loc = le32(&fsd, 404)?;
        let root_part = le16(&fsd, 408)?;
        if root_len == 0 {
            return Err(Error::Format("UDF File Set Descriptor has an empty root ICB".into()));
        }
        udf.root = (root_part, root_loc);
        Ok(udf)
    }

    fn map_block(&self, part: u16, block: u32) -> Result<u64> {
        let map = self.maps.get(part as usize).ok_or_else(|| {
            Error::Format(format!(
                "UDF partition reference {part} out of range ({} partition maps)",
                self.maps.len()
            ))
        })?;
        let phys = match map {
            PartitionMap::Physical => block,
            PartitionMap::Metadata { .. } => {
                if block < self.meta_blocks {
                    let mut rem = block;
                    let mut found = None;
                    for &(start, count) in &self.meta_extents {
                        if rem < count {
                            found = Some(start + rem);
                            break;
                        }
                        rem -= count;
                    }
                    found.ok_or_else(|| {
                        Error::Format(format!(
                            "UDF metadata block {block} is outside the metadata file extents"
                        ))
                    })?
                } else {
                    block
                }
            }
            PartitionMap::Unsupported { kind } => {
                return Err(Error::Unsupported(format!(
                    "UDF partition map type {kind} is not supported"
                )))
            }
        };
        if phys >= self.part_len {
            return Err(Error::Format(format!(
                "UDF block {block} (partition {part}) maps to physical block {phys}, past partition length {}",
                self.part_len
            )));
        }
        Ok(self.part_start as u64 + phys as u64)
    }

    fn read_fe(&self, reader: &mut Reader, part: u16, block: u32) -> Result<Fe> {
        let sector = self.map_block(part, block)?;
        let data = reader.read_at(sector * SECTOR, SECTOR as usize)?;
        parse_fe_block(&data, part)
    }

    fn read_extents(&self, reader: &mut Reader, fe: &Fe, limit: usize) -> Result<Vec<u8>> {
        self.read_extents_at(reader, fe, 0, limit)
    }

    fn read_extents_at(
        &self,
        reader: &mut Reader,
        fe: &Fe,
        offset: u64,
        limit: usize,
    ) -> Result<Vec<u8>> {
        if offset > fe.info_len {
            return Err(Error::Format(format!(
                "UDF read offset {offset:#x} is past file size {:#x}",
                fe.info_len
            )));
        }
        let want = (fe.info_len - offset).min(limit as u64) as usize;
        let mut out = Vec::with_capacity(want.min(1 << 20));
        let mut remaining = want;
        let mut logical = 0u64;
        for e in &fe.extents {
            if remaining == 0 {
                break;
            }
            let extent_len = e.bytes as u64;
            let extent_end = logical
                .checked_add(extent_len)
                .ok_or_else(|| Error::Format("UDF extent offset overflow".into()))?;
            if extent_end <= offset {
                logical = extent_end;
                continue;
            }
            let skip = offset.saturating_sub(logical);
            let take = remaining.min((extent_len - skip) as usize);
            if e.recorded {
                let sector = self.map_block(e.part, e.block)?;
                let off = sector
                    .checked_mul(SECTOR)
                    .ok_or_else(|| Error::Format("UDF extent offset overflow".into()))?
                    .checked_add(skip)
                    .ok_or_else(|| Error::Format("UDF extent offset overflow".into()))?;
                let data = reader.read_at(off, take)?;
                out.extend_from_slice(&data);
            } else {
                out.resize(out.len() + take, 0);
            }
            remaining -= take;
            logical = extent_end;
        }
        if out.len() < want {
            return Err(Error::Format(format!(
                "UDF file extents hold {} bytes from offset {offset:#x}, file entry says {}",
                out.len(),
                fe.info_len
            )));
        }
        Ok(out)
    }

    fn list_dir(&self, reader: &mut Reader, part: u16, block: u32) -> Result<Vec<DirEntry>> {
        let fe = self.read_fe(reader, part, block)?;
        if fe.file_type != 4 {
            return Err(Error::Format(format!(
                "UDF entry at partition {part} block {block} is not a directory (file type {})",
                fe.file_type
            )));
        }
        if fe.info_len > MAX_DIR_BYTES {
            return Err(Error::Format(format!(
                "UDF directory is {} bytes (limit {MAX_DIR_BYTES})",
                fe.info_len
            )));
        }
        let data = self.read_extents(reader, &fe, MAX_DIR_BYTES as usize)?;
        let mut out = Vec::new();
        let mut o = 0usize;
        while o + 38 <= data.len() {
            let id = le16(&data, o)?;
            if id == 0 {
                break;
            }
            if id != 257 {
                return Err(Error::Format(format!(
                    "unexpected UDF directory entry tag {id} at offset {o:#x}"
                )));
            }
            let fc = data[o + 18];
            let l_fi = data[o + 19] as usize;
            let l_iu = le16(&data, o + 36)? as usize;
            let rec_len = 38usize
                .checked_add(l_iu)
                .and_then(|n| n.checked_add(l_fi))
                .ok_or_else(|| Error::Format("UDF directory entry length overflow".into()))?;
            if o + rec_len > data.len() {
                return Err(Error::Format("truncated UDF directory entry".into()));
            }
            let icb_block = le32(&data, o + 24)?;
            let icb_part = le16(&data, o + 28)?;
            let name = decode_osta(&data[o + 38 + l_iu..o + 38 + l_iu + l_fi]);
            if !name.is_empty() && name != "." && name != ".." {
                out.push(DirEntry {
                    name,
                    is_dir: fc & 2 != 0,
                    part: icb_part,
                    block: icb_block,
                });
            }
            o += (rec_len + 3) & !3;
        }
        Ok(out)
    }

    fn file_info(&self, fe: &Fe) -> Result<FileInfo> {
        let mut extents = Vec::with_capacity(fe.extents.len());
        for e in &fe.extents {
            let sector = self.map_block(e.part, e.block)?;
            extents.push(Extent {
                part: e.part,
                block: e.block,
                bytes: e.bytes,
                sector,
            });
        }
        Ok(FileInfo {
            is_dir: fe.file_type == 4,
            size: fe.info_len,
            extents,
        })
    }
}

// ---------------------------------------------------------------------------
// ISO9660
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct IsoEntry {
    name: String,
    is_dir: bool,
    extents: Vec<(u32, u32)>,
    size: u64,
    multi_extent: bool,
}

#[derive(Debug, Clone)]
struct Iso {
    root_lba: u32,
    root_len: u32,
    volume_id: String,
}

fn parse_iso_volume_id(pvd: &[u8]) -> String {
    if pvd.len() < 72 {
        return String::new();
    }
    String::from_utf8_lossy(&pvd[40..72])
        .trim_matches(|c| c == ' ' || c == '\0')
        .to_string()
}

impl Iso {
    fn parse(reader: &mut Reader) -> Result<Iso> {
        let pvd = reader.read_sector(16)?;
        if pvd[0] != 1 || &pvd[1..6] != b"CD001" {
            return Err(Error::Format("not an ISO9660 image: no primary volume descriptor at sector 16".into()));
        }
        let volume_id = parse_iso_volume_id(&pvd);
        let root = slice(&pvd, 156, 34)?;
        let lba = le32(root, 2)?;
        let be_lba = be32(root, 6)?;
        let len = le32(root, 10)?;
        let be_len = be32(root, 14)?;
        if lba != be_lba || len != be_len {
            return Err(Error::Format("ISO9660 root directory record endian copies disagree".into()));
        }
        if root[25] & 2 == 0 {
            return Err(Error::Format("ISO9660 root directory record is not a directory".into()));
        }
        Ok(Iso {
            root_lba: lba,
            root_len: len,
            volume_id,
        })
    }

    fn read_dir(&self, reader: &mut Reader, lba: u32, len: u32) -> Result<Vec<IsoEntry>> {
        if len as u64 > MAX_DIR_BYTES {
            return Err(Error::Format(format!(
                "ISO9660 directory is {len} bytes (limit {MAX_DIR_BYTES})"
            )));
        }
        let data = reader.read_at(lba as u64 * SECTOR, len as usize)?;
        let mut out: Vec<IsoEntry> = Vec::new();
        let mut o = 0usize;
        while o < data.len() {
            let rec_len = data[o] as usize;
            if rec_len == 0 {
                o = (o / SECTOR as usize + 1) * SECTOR as usize;
                continue;
            }
            if o + rec_len > data.len() {
                return Err(Error::Format("truncated ISO9660 directory record".into()));
            }
            let rec = &data[o..o + rec_len];
            if rec.len() < 34 {
                return Err(Error::Format("ISO9660 directory record is shorter than 34 bytes".into()));
            }
            let name_len = rec[32] as usize;
            if 33 + name_len > rec.len() {
                return Err(Error::Format("ISO9660 directory record name overruns record".into()));
            }
            let raw_name = &rec[33..33 + name_len];
            let flags = rec[25];
            let e_lba = le32(rec, 2)?;
            let e_be_lba = be32(rec, 6)?;
            let e_len = le32(rec, 10)?;
            let e_be_len = be32(rec, 14)?;
            if e_lba != e_be_lba || e_len != e_be_len {
                return Err(Error::Format("ISO9660 directory record endian copies disagree".into()));
            }
            if raw_name != [0u8] && raw_name != [1u8] {
                let mut name = String::from_utf8_lossy(raw_name).into_owned();
                if let Some(i) = name.rfind(';') {
                    name.truncate(i);
                }
                if name.ends_with('.') {
                    name.pop();
                }
                let is_dir = flags & 2 != 0;
                let multi = flags & 0x80 != 0;
                if let Some(last) = out.last_mut() {
                    if last.name.eq_ignore_ascii_case(&name) && last.multi_extent {
                        last.extents.push((e_lba, e_len));
                        last.size += e_len as u64;
                        last.multi_extent = multi;
                        o += rec_len;
                        continue;
                    }
                }
                out.push(IsoEntry {
                    name,
                    is_dir,
                    extents: vec![(e_lba, e_len)],
                    size: e_len as u64,
                    multi_extent: multi,
                });
            }
            o += rec_len;
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------
// DiscImage
// ---------------------------------------------------------------------------

pub struct DiscImage {
    reader: Reader,
    fs: FsKind,
    volume_id: String,
    udf: Option<Udf>,
    iso: Option<Iso>,
}

fn path_parts(path: &str) -> Result<Vec<&str>> {
    let mut parts = Vec::new();
    for p in path.split(['/', '\\']) {
        if p.is_empty() || p == "." {
            continue;
        }
        if p == ".." {
            return Err(Error::Format("path traversal ('..') is not allowed".into()));
        }
        parts.push(p);
    }
    Ok(parts)
}

impl DiscImage {
    /// Open a disc image with no disc key: encrypted sectors are read as
    /// stored.
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with_key(path, None)
    }

    /// Open a disc image. With a disc key, sector 0's region table is parsed
    /// (a malformed table fails here) and every later read decrypts sectors
    /// that lie in an encrypted region. An image with no encrypted regions
    /// (plain or already decrypted) needs no key.
    pub fn open_with_key(path: &Path, key: Option<&DiscKey>) -> Result<Self> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut reader = Reader {
            file,
            size,
            crypto: None,
        };
        if let Some(key) = key {
            let sector0 = reader.raw_read_at(0, SECTOR as usize)?;
            let total_sectors = size / SECTOR;
            let regions = DiscRegions::parse_opt(&sector0, total_sectors).map_err(|e| {
                Error::Format(format!(
                    "cannot decrypt with a disc key: sector 0 disc region table is invalid: {e}"
                ))
            })?;
            if let Some(regions) = regions {
                reader.crypto = Some(DiscCrypto {
                    aes: Aes128::new(key.as_bytes()),
                    regions,
                });
            }
        }
        let iso_pvd = if size >= 17 * SECTOR {
            reader
                .read_sector(16)
                .ok()
                .filter(|b| b[0] == 1 && &b[1..6] == b"CD001")
        } else {
            None
        };
        let avdp = if size >= 257 * SECTOR {
            reader
                .read_sector(256)
                .ok()
                .filter(|b| le16(b, 0).ok() == Some(2))
        } else {
            None
        };
        if avdp.is_some() {
            let udf = Udf::parse(&mut reader)?;
            let volume_id = if !udf.volume_id.is_empty() {
                udf.volume_id.clone()
            } else {
                iso_pvd.as_ref().map(|b| parse_iso_volume_id(b)).unwrap_or_default()
            };
            return Ok(DiscImage {
                reader,
                fs: FsKind::Udf,
                volume_id,
                udf: Some(udf),
                iso: None,
            });
        }
        if iso_pvd.is_some() {
            let iso = Iso::parse(&mut reader)?;
            let volume_id = iso.volume_id.clone();
            return Ok(DiscImage {
                reader,
                fs: FsKind::Iso9660,
                volume_id,
                udf: None,
                iso: Some(iso),
            });
        }
        Err(Error::Format(
            "not a PS3 disc image: no UDF anchor at sector 256 and no ISO9660 primary volume descriptor at sector 16".into(),
        ))
    }

    pub fn fs_kind(&self) -> FsKind {
        self.fs
    }

    pub fn volume_id(&self) -> &str {
        &self.volume_id
    }

    pub fn image_size(&self) -> u64 {
        self.reader.size
    }

    /// True when a disc key is active and reads decrypt the encrypted sector
    /// regions of the image.
    pub fn has_disc_key(&self) -> bool {
        self.reader.crypto.is_some()
    }

    /// Read one 2048-byte sector from the image, without filesystem mapping.
    /// Encrypted sectors are decrypted when a disc key is active.
    pub fn read_raw_sector(&mut self, sector: u64) -> Result<Vec<u8>> {
        self.reader.read_sector(sector)
    }

    fn resolve_udf(&mut self, path: &str) -> Result<(u16, u32)> {
        let parts = path_parts(path)?;
        let udf = self
            .udf
            .as_ref()
            .ok_or_else(|| Error::Format("UDF filesystem is not loaded".into()))?;
        let mut cur = udf.root;
        for (i, part) in parts.iter().enumerate() {
            let entries = udf.list_dir(&mut self.reader, cur.0, cur.1)?;
            let e = entries
                .into_iter()
                .find(|e| e.name.eq_ignore_ascii_case(part))
                .ok_or_else(|| Error::Format(format!("path not found: {path} (missing {part})")))?;
            if i + 1 < parts.len() && !e.is_dir {
                return Err(Error::Format(format!("not a directory: {part} in {path}")));
            }
            cur = (e.part, e.block);
        }
        Ok(cur)
    }

    fn resolve_iso(&mut self, path: &str) -> Result<IsoEntry> {
        let parts = path_parts(path)?;
        let iso = self
            .iso
            .as_ref()
            .ok_or_else(|| Error::Format("ISO9660 filesystem is not loaded".into()))?;
        let mut cur = (iso.root_lba, iso.root_len);
        if parts.is_empty() {
            return Ok(IsoEntry {
                name: String::new(),
                is_dir: true,
                extents: vec![cur],
                size: cur.1 as u64,
                multi_extent: false,
            });
        }
        for (i, part) in parts.iter().enumerate() {
            let entries = iso.read_dir(&mut self.reader, cur.0, cur.1)?;
            let e = entries
                .into_iter()
                .find(|e| e.name.eq_ignore_ascii_case(part))
                .ok_or_else(|| Error::Format(format!("path not found: {path} (missing {part})")))?;
            if i + 1 == parts.len() {
                return Ok(e);
            }
            if !e.is_dir {
                return Err(Error::Format(format!("not a directory: {part} in {path}")));
            }
            cur = e.extents[0];
        }
        unreachable!()
    }

    pub fn list_dir(&mut self, path: &str) -> Result<Vec<Entry>> {
        let mut out = Vec::new();
        match self.fs {
            FsKind::Udf => {
                let (part, block) = self.resolve_udf(path)?;
                let udf = self.udf.as_ref().unwrap();
                let entries = udf.list_dir(&mut self.reader, part, block)?;
                for e in entries {
                    let size = if e.is_dir {
                        0
                    } else {
                        udf.read_fe(&mut self.reader, e.part, e.block)?.info_len
                    };
                    out.push(Entry {
                        name: e.name,
                        is_dir: e.is_dir,
                        size,
                    });
                }
            }
            FsKind::Iso9660 => {
                let dir = self.resolve_iso(path)?;
                if !dir.is_dir {
                    return Err(Error::Format(format!("not a directory: {path}")));
                }
                let iso = self.iso.as_ref().unwrap();
                let entries = iso.read_dir(&mut self.reader, dir.extents[0].0, dir.extents[0].1)?;
                for e in entries {
                    out.push(Entry {
                        name: e.name,
                        is_dir: e.is_dir,
                        size: e.size,
                    });
                }
            }
        }
        out.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        });
        Ok(out)
    }

    pub fn stat(&mut self, path: &str) -> Result<FileInfo> {
        match self.fs {
            FsKind::Udf => {
                let (part, block) = self.resolve_udf(path)?;
                let udf = self.udf.as_ref().unwrap();
                let fe = udf.read_fe(&mut self.reader, part, block)?;
                udf.file_info(&fe)
            }
            FsKind::Iso9660 => {
                let e = self.resolve_iso(path)?;
                Ok(FileInfo {
                    is_dir: e.is_dir,
                    size: e.size,
                    extents: e
                        .extents
                        .iter()
                        .map(|&(lba, len)| Extent {
                            part: 0,
                            block: lba,
                            bytes: len,
                            sector: lba as u64,
                        })
                        .collect(),
                })
            }
        }
    }

    /// Look up a file or directory like [`DiscImage::stat`], returning
    /// `Ok(None)` when a path component does not exist.
    pub fn try_stat(&mut self, path: &str) -> Result<Option<FileInfo>> {
        match self.stat(path) {
            Ok(info) => Ok(Some(info)),
            Err(Error::Format(msg)) if msg.starts_with("path not found:") => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Read up to `len` bytes at byte `offset` from a file. Returns fewer
    /// bytes when the range reaches end of file; an offset past end of file
    /// fails loudly.
    pub fn read_range(&mut self, path: &str, offset: u64, len: usize) -> Result<Vec<u8>> {
        match self.fs {
            FsKind::Udf => {
                let (part, block) = self.resolve_udf(path)?;
                let udf = self.udf.as_ref().unwrap();
                let fe = udf.read_fe(&mut self.reader, part, block)?;
                if fe.file_type == 4 {
                    return Err(Error::Format(format!("{path} is a directory")));
                }
                if offset > fe.info_len {
                    return Err(Error::Format(format!(
                        "read offset {offset:#x} is past end of {path} ({} bytes)",
                        fe.info_len
                    )));
                }
                udf.read_extents_at(&mut self.reader, &fe, offset, len)
            }
            FsKind::Iso9660 => {
                let e = self.resolve_iso(path)?;
                if e.is_dir {
                    return Err(Error::Format(format!("{path} is a directory")));
                }
                if offset > e.size {
                    return Err(Error::Format(format!(
                        "read offset {offset:#x} is past end of {path} ({} bytes)",
                        e.size
                    )));
                }
                let want = (e.size - offset).min(len as u64) as usize;
                let mut out = Vec::with_capacity(want.min(1 << 20));
                let mut logical = 0u64;
                for &(lba, extent_bytes) in &e.extents {
                    if out.len() == want {
                        break;
                    }
                    let extent_len = extent_bytes as u64;
                    let extent_end = logical
                        .checked_add(extent_len)
                        .ok_or_else(|| Error::Format("ISO9660 extent offset overflow".into()))?;
                    if extent_end <= offset {
                        logical = extent_end;
                        continue;
                    }
                    let skip = offset.saturating_sub(logical);
                    let take = (want - out.len()).min((extent_len - skip) as usize);
                    if take > 0 {
                        let off = (lba as u64)
                            .checked_mul(SECTOR)
                            .and_then(|n| n.checked_add(skip))
                            .ok_or_else(|| {
                                Error::Format("ISO9660 extent offset overflow".into())
                            })?;
                        out.extend_from_slice(&self.reader.read_at(off, take)?);
                    }
                    logical = extent_end;
                }
                if out.len() < want {
                    return Err(Error::Format(format!(
                        "ISO9660 file extents hold {} bytes, entry says {}",
                        out.len(),
                        e.size
                    )));
                }
                Ok(out)
            }
        }
    }

    /// Read up to `max_bytes` from the start of a file. Returns the bytes and
    /// the full file size.
    pub fn read_prefix(&mut self, path: &str, max_bytes: usize) -> Result<(Vec<u8>, u64)> {
        let info = self.stat(path)?;
        if info.is_dir {
            return Err(Error::Format(format!("{path} is a directory")));
        }
        let want = info.size.min(max_bytes as u64) as usize;
        let data = match self.fs {
            FsKind::Udf => {
                let (part, block) = self.resolve_udf(path)?;
                let udf = self.udf.as_ref().unwrap();
                let fe = udf.read_fe(&mut self.reader, part, block)?;
                udf.read_extents(&mut self.reader, &fe, want)?
            }
            FsKind::Iso9660 => {
                let e = self.resolve_iso(path)?;
                let mut out = Vec::with_capacity(want);
                let mut remaining = want;
                for &(lba, len) in &e.extents {
                    if remaining == 0 {
                        break;
                    }
                    let take = remaining.min(len as usize);
                    let off = (lba as u64)
                        .checked_mul(SECTOR)
                        .ok_or_else(|| Error::Format("ISO9660 extent offset overflow".into()))?;
                    out.extend_from_slice(&self.reader.read_at(off, take)?);
                    remaining -= take;
                }
                out
            }
        };
        Ok((data, info.size))
    }

    /// Read a whole file, refusing files larger than `max_bytes`.
    pub fn read_file(&mut self, path: &str, max_bytes: usize) -> Result<Vec<u8>> {
        let info = self.stat(path)?;
        if info.is_dir {
            return Err(Error::Format(format!("{path} is a directory")));
        }
        if info.size > max_bytes as u64 {
            return Err(Error::Format(format!(
                "{path} is {} bytes; limit is {max_bytes} bytes",
                info.size
            )));
        }
        let (data, _) = self.read_prefix(path, max_bytes)?;
        Ok(data)
    }

    /// Recursively list the image. Returns (path, is_dir, size).
    pub fn walk(&mut self, max_depth: usize) -> Result<Vec<(String, bool, u64)>> {
        let mut out = Vec::new();
        self.walk_dir("", 0, max_depth, &mut out)?;
        Ok(out)
    }

    fn walk_dir(
        &mut self,
        prefix: &str,
        depth: usize,
        max_depth: usize,
        out: &mut Vec<(String, bool, u64)>,
    ) -> Result<()> {
        let entries = self.list_dir(prefix)?;
        for e in entries {
            let path = if prefix.is_empty() {
                e.name.clone()
            } else {
                format!("{prefix}/{}", e.name)
            };
            out.push((path.clone(), e.is_dir, e.size));
            if e.is_dir && depth < max_depth {
                self.walk_dir(&path, depth + 1, max_depth, out)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn temp_image(tag: &str, bytes: &[u8]) -> std::path::PathBuf {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "tombox-ps3-test-{}-{tag}-{n}.img",
            std::process::id()
        ));
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn put_le32(b: &mut [u8], o: usize, v: u32) {
        b[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn put_be32(b: &mut [u8], o: usize, v: u32) {
        b[o..o + 4].copy_from_slice(&v.to_be_bytes());
    }
    fn put_le16(b: &mut [u8], o: usize, v: u16) {
        b[o..o + 2].copy_from_slice(&v.to_le_bytes());
    }
    fn put_le64(b: &mut [u8], o: usize, v: u64) {
        b[o..o + 8].copy_from_slice(&v.to_le_bytes());
    }

    fn iso_record(name: &[u8], lba: u32, len: u32, flags: u8) -> Vec<u8> {
        let mut rec_len = 33 + name.len();
        if name.len() % 2 == 0 {
            rec_len += 1;
        }
        let mut r = vec![0u8; rec_len];
        r[0] = rec_len as u8;
        put_le32(&mut r, 2, lba);
        put_be32(&mut r, 6, lba);
        put_le32(&mut r, 10, len);
        put_be32(&mut r, 14, len);
        r[25] = flags;
        r[32] = name.len() as u8;
        r[33..33 + name.len()].copy_from_slice(name);
        r
    }

    fn synthetic_iso() -> Vec<u8> {
        let mut img = vec![0u8; 32 * SECTOR as usize];
        {
            let pvd = &mut img[16 * 2048..17 * 2048];
            pvd[0] = 1;
            pvd[1..6].copy_from_slice(b"CD001");
            pvd[6] = 1;
            let vol = b"TEST_ISO";
            pvd[40..40 + vol.len()].copy_from_slice(vol);
            for b in &mut pvd[40 + vol.len()..72] {
                *b = b' ';
            }
            let root = iso_record(&[0], 20, 2048, 2);
            pvd[156..156 + root.len()].copy_from_slice(&root);
        }
        {
            let mut dir = Vec::new();
            dir.extend_from_slice(&iso_record(&[0], 20, 2048, 2));
            dir.extend_from_slice(&iso_record(&[1], 20, 2048, 2));
            dir.extend_from_slice(&iso_record(b"HELLO.TXT;1", 21, 11, 0));
            dir.extend_from_slice(&iso_record(b"SUB", 22, 2048, 2));
            img[20 * 2048..20 * 2048 + dir.len()].copy_from_slice(&dir);
        }
        img[21 * 2048..21 * 2048 + 11].copy_from_slice(b"hello world");
        {
            let mut dir = Vec::new();
            dir.extend_from_slice(&iso_record(&[0], 22, 2048, 2));
            dir.extend_from_slice(&iso_record(&[1], 20, 2048, 2));
            dir.extend_from_slice(&iso_record(b"INNER.BIN;1", 23, 4, 0));
            img[22 * 2048..22 * 2048 + dir.len()].copy_from_slice(&dir);
        }
        img[23 * 2048..23 * 2048 + 4].copy_from_slice(&[1, 2, 3, 4]);
        img
    }

    fn synthetic_udf() -> Vec<u8> {
        let mut img = vec![0u8; 420 * SECTOR as usize];
        // Anchor at sector 256.
        {
            let a = &mut img[256 * 2048..257 * 2048];
            put_le16(a, 0, 2);
            put_le16(a, 2, 3);
            put_le32(a, 16, 4 * 2048);
            put_le32(a, 20, 32);
        }
        // PVD at sector 32.
        {
            let d = &mut img[32 * 2048..33 * 2048];
            put_le16(d, 0, 1);
            put_le16(d, 2, 3);
            d[24] = 8;
            d[25..33].copy_from_slice(b"TEST_UDF");
        }
        // Partition Descriptor at sector 33.
        {
            let d = &mut img[33 * 2048..34 * 2048];
            put_le16(d, 0, 5);
            put_le16(d, 2, 3);
            put_le16(d, 22, 0);
            put_le32(d, 184, 1);
            put_le32(d, 188, 400);
            put_le32(d, 192, 1000);
        }
        // Logical Volume Descriptor at sector 34.
        {
            let d = &mut img[34 * 2048..35 * 2048];
            put_le16(d, 0, 6);
            put_le16(d, 2, 3);
            put_le32(d, 212, 2048);
            put_le32(d, 248, 2048);
            put_le32(d, 252, 0);
            put_le16(d, 256, 1);
            put_le32(d, 264, 70);
            put_le32(d, 268, 2);
            // map 0: physical
            d[440] = 1;
            d[441] = 6;
            put_le16(d, 442, 1);
            put_le16(d, 444, 0);
            // map 1: metadata partition
            let m = &mut d[446..510];
            m[0] = 2;
            m[1] = 64;
            m[4] = 0;
            m[5..28].copy_from_slice(b"*UDF Metadata Partition");
            put_le16(m, 36, 1);
            put_le16(m, 38, 0);
            put_le32(m, 40, 0);
            put_le32(m, 44, 0xffff_ffff);
            put_le32(m, 48, 0xffff_ffff);
            put_le32(m, 52, 32);
            put_le16(m, 56, 32);
            put_le16(m, 58, 0);
        }
        // Terminator at sector 35.
        {
            let d = &mut img[35 * 2048..36 * 2048];
            put_le16(d, 0, 8);
            put_le16(d, 2, 3);
        }
        // Partition block 0 (sector 400): metadata file FE, 4 blocks at block 1.
        {
            let d = &mut img[400 * 2048..401 * 2048];
            put_le16(d, 0, 261);
            put_le16(d, 2, 3);
            d[27] = 5;
            put_le64(d, 56, 8192);
            put_le32(d, 168, 0);
            put_le32(d, 172, 8);
            put_le32(d, 176, 8192);
            put_le32(d, 180, 1);
        }
        // Virtual block 0 (sector 401): File Set Descriptor, root ICB at 400.
        {
            let d = &mut img[401 * 2048..402 * 2048];
            put_le16(d, 0, 256);
            put_le16(d, 2, 3);
            put_le32(d, 400, 2048);
            put_le32(d, 404, 1);
            put_le16(d, 408, 1);
        }
        // Virtual block 1 (sector 402): root directory FE -> block 2.
        {
            let d = &mut img[402 * 2048..403 * 2048];
            put_le16(d, 0, 261);
            put_le16(d, 2, 3);
            put_le32(d, 12, 1);
            d[27] = 4;
            put_le64(d, 56, 48);
            put_le32(d, 168, 0);
            put_le32(d, 172, 8);
            put_le32(d, 176, 48);
            put_le32(d, 180, 2);
        }
        // Virtual block 2 (sector 403): FID for HELLO.TXT -> block 3.
        {
            let d = &mut img[403 * 2048..404 * 2048];
            put_le16(d, 0, 257);
            put_le16(d, 2, 3);
            put_le32(d, 12, 2);
            put_le16(d, 16, 1);
            d[18] = 0;
            d[19] = 10;
            put_le32(d, 20, 2048);
            put_le32(d, 24, 3);
            put_le16(d, 28, 1);
            put_le16(d, 36, 0);
            d[38] = 8;
            d[39..48].copy_from_slice(b"HELLO.TXT");
        }
        // Virtual block 3 (sector 404): HELLO.TXT FE -> physical block 10.
        {
            let d = &mut img[404 * 2048..405 * 2048];
            put_le16(d, 0, 261);
            put_le16(d, 2, 3);
            put_le32(d, 12, 3);
            d[27] = 5;
            put_le64(d, 56, 11);
            put_le32(d, 168, 0);
            put_le32(d, 172, 8);
            put_le32(d, 176, 2048);
            put_le32(d, 180, 10);
        }
        // Physical partition block 10 (sector 410): file data.
        img[410 * 2048..410 * 2048 + 11].copy_from_slice(b"hello world");
        img
    }

    #[test]
    fn reads_iso9660_image() {
        let p = temp_image("iso", &synthetic_iso());
        let mut disc = DiscImage::open(&p).unwrap();
        assert_eq!(disc.fs_kind(), FsKind::Iso9660);
        assert_eq!(disc.volume_id(), "TEST_ISO");
        let root = disc.list_dir("").unwrap();
        assert_eq!(root.len(), 2);
        assert_eq!(root[0].name, "HELLO.TXT");
        assert_eq!(root[0].size, 11);
        assert!(root[1].is_dir);
        assert_eq!(disc.read_file("hello.txt", 100).unwrap(), b"hello world");
        assert_eq!(disc.read_file("SUB/INNER.BIN", 100).unwrap(), vec![1, 2, 3, 4]);
        assert!(disc.read_file("hello.txt", 4).is_err());
        assert!(disc.stat("../etc/passwd").is_err());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn reads_udf_metadata_partition_image() {
        let p = temp_image("udf", &synthetic_udf());
        let mut disc = DiscImage::open(&p).unwrap();
        assert_eq!(disc.fs_kind(), FsKind::Udf);
        assert_eq!(disc.volume_id(), "TEST_UDF");
        let root = disc.list_dir("").unwrap();
        assert_eq!(root.len(), 1);
        assert_eq!(root[0].name, "HELLO.TXT");
        assert_eq!(root[0].size, 11);
        let info = disc.stat("hello.txt").unwrap();
        assert_eq!(info.size, 11);
        assert_eq!(info.extents.len(), 1);
        assert_eq!(info.extents[0].sector, 410);
        assert_eq!(disc.read_file("hello.txt", 100).unwrap(), b"hello world");
        let (prefix, size) = disc.read_prefix("HELLO.TXT", 5).unwrap();
        assert_eq!(prefix, b"hello");
        assert_eq!(size, 11);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn udf_read_range_uses_file_offset_and_reports_errors() {
        let p = temp_image("udf-range", &synthetic_udf());
        let mut disc = DiscImage::open(&p).unwrap();
        assert_eq!(disc.read_range("HELLO.TXT", 2, 5).unwrap(), b"llo w");
        assert_eq!(disc.read_range("hello.txt", 10, 10).unwrap(), b"d");
        assert_eq!(disc.read_range("HELLO.TXT", 11, 4).unwrap(), b"");
        let err = disc.read_range("HELLO.TXT", 12, 1).unwrap_err();
        assert!(err.to_string().contains("past end"), "{err}");
        assert!(disc.read_range("missing.txt", 0, 1).is_err());
        assert!(disc.read_range("", 0, 1).is_err());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn rejects_non_disc_and_truncated_udf() {
        let p = temp_image("junk", &[0u8; 1024]);
        assert!(DiscImage::open(&p).is_err());
        let _ = std::fs::remove_file(&p);

        let mut img = synthetic_udf();
        img.truncate(300 * 2048); // cut before the partition
        let p = temp_image("udf-trunc", &img);
        assert!(DiscImage::open(&p).is_err());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn disc_region_table_matches_the_observed_gta_iv_layout() {
        let sec0 = crate::test_support::gta_iv_disc_sector0();
        let r = DiscRegions::parse(&sec0, 5_511_264).unwrap();
        assert_eq!(r.encrypted_ranges(), vec![(0x69f, 0x521840)]);
        assert_eq!(
            r.unencrypted_ranges(),
            vec![(0, 0x69f), (0x521840, 5_511_264)]
        );
        // PARAM.SFO is in the first unencrypted region; EBOOT.BIN, audio.rpf,
        // common.rpf and ps3.rpf are in the encrypted region; the update PUP
        // and the last sector are unencrypted again.
        assert!(!r.is_encrypted(705));
        assert!(r.is_encrypted(0x517cba));
        assert!(r.is_encrypted(0x515710));
        assert!(r.is_encrypted(0x515bef));
        assert!(r.is_encrypted(0x519ff5));
        assert!(!r.is_encrypted(0x521840));
        assert!(!r.is_encrypted(5_511_263));
    }

    #[test]
    fn disc_region_table_handles_three_unencrypted_regions() {
        // psdevwiki "Bluray disc" example: count 3, five boundaries.
        let mut sec0 = vec![0u8; 2048];
        sec0[0..4].copy_from_slice(&3u32.to_be_bytes());
        let bounds = [0x99fu64, 0xa26160, 0xba73ff, 0x11ddda0, 0x11fddbf];
        for (i, b) in bounds.iter().enumerate() {
            sec0[12 + i * 4..16 + i * 4].copy_from_slice(&(*b as u32).to_be_bytes());
        }
        let r = DiscRegions::parse(&sec0, 0x11fddc0).unwrap();
        assert_eq!(
            r.unencrypted_ranges(),
            vec![(0, 0x99f), (0xa26160, 0xba73ff), (0x11ddda0, 0x11fddc0)]
        );
        assert_eq!(
            r.encrypted_ranges(),
            vec![(0x99f, 0xa26160), (0xba73ff, 0x11ddda0)]
        );
        assert!(r.is_encrypted(0x9a0));
        assert!(!r.is_encrypted(0x99e));
        assert!(!r.is_encrypted(0xa26160));
        assert!(r.is_encrypted(0xba73ff));
        assert!(!r.is_encrypted(0x11ddda0));
    }

    #[test]
    fn disc_region_table_rejects_zero_and_malformed_tables() {
        assert!(DiscRegions::parse(&vec![0u8; 2048], 5_511_264).is_err());
        let sec0 = crate::test_support::gta_iv_disc_sector0();
        // Table does not span the image.
        assert!(DiscRegions::parse(&sec0, 5_511_263).is_err());
        // Truncated table.
        assert!(DiscRegions::parse(&sec0[..20], 5_511_264).is_err());
        // Boundaries out of order.
        let mut bad = sec0.clone();
        bad[16..20].copy_from_slice(&0x600u32.to_be_bytes());
        assert!(DiscRegions::parse(&bad, 5_511_264).is_err());
    }

    #[test]
    fn disc_region_table_handles_one_all_unencrypted_region() {
        // Count 1: one unencrypted region; the single boundary is the last
        // sector index, so the whole image is unencrypted.
        let mut sec0 = vec![0u8; 2048];
        sec0[0..4].copy_from_slice(&1u32.to_be_bytes());
        sec0[12..16].copy_from_slice(&99u32.to_be_bytes());
        let r = DiscRegions::parse(&sec0, 100).unwrap();
        assert_eq!(r.unencrypted_ranges(), vec![(0, 100)]);
        assert!(r.encrypted_ranges().is_empty());
        assert!(!r.is_encrypted(0));
        assert!(!r.is_encrypted(99));
        assert_eq!(
            r.describe(),
            "encrypted sectors [], unencrypted sectors [0x0..0x64]"
        );
    }

    #[test]
    fn disc_region_table_parse_opt_distinguishes_absent_from_invalid() {
        // Zero count (plain, decrypted or synthetic image) is absent, not an error.
        let zeros = vec![0u8; 2048];
        assert!(DiscRegions::parse_opt(&zeros, 5_511_264).unwrap().is_none());
        assert!(DiscRegions::parse(&zeros, 5_511_264).is_err());
        // Non-zero count with a bad table is an error.
        let mut bad = crate::test_support::gta_iv_disc_sector0();
        bad[20..24].copy_from_slice(&0x10u32.to_be_bytes());
        let err = DiscRegions::parse_opt(&bad, 5_511_264).unwrap_err().to_string();
        assert!(err.contains("not after the previous boundary"), "{err}");
    }

    #[test]
    fn disc_key_parses_hex_and_key_files() {
        let k = DiscKey::parse_hex("80004375bd894862186281ca9305c377").unwrap();
        assert_eq!(
            k.as_bytes(),
            &[0x80, 0x00, 0x43, 0x75, 0xbd, 0x89, 0x48, 0x62, 0x18, 0x62, 0x81, 0xca, 0x93, 0x05, 0xc3, 0x77]
        );
        assert_eq!(
            DiscKey::parse_hex("  0x80004375BD894862186281CA9305C377\n").unwrap(),
            k
        );
        // Debug output never shows the key bytes.
        let dbg = format!("{k:?}");
        assert_eq!(dbg, "DiscKey([redacted])");
        assert!(!dbg.contains("8000"));
        // Wrong length or non-hex characters.
        assert!(DiscKey::parse_hex("80004375").is_err());
        assert!(DiscKey::parse_hex(&"zz".repeat(16)).is_err());
        assert!(DiscKey::parse_hex("").is_err());

        // 16 raw bytes, 32 hex digits with a newline, and wrong sizes.
        let dir = std::env::temp_dir();
        let raw = dir.join(format!("tombox-dkey-raw-{}.dkey", std::process::id()));
        std::fs::write(&raw, k.as_bytes()).unwrap();
        assert_eq!(DiscKey::from_file(&raw).unwrap(), k);
        let _ = std::fs::remove_file(&raw);
        let hex = dir.join(format!("tombox-dkey-hex-{}.dkey", std::process::id()));
        std::fs::write(&hex, "80004375BD894862186281CA9305C377\n").unwrap();
        assert_eq!(DiscKey::from_file(&hex).unwrap(), k);
        assert_eq!(
            DiscKey::parse_spec(&hex.display().to_string()).unwrap(),
            k
        );
        let _ = std::fs::remove_file(&hex);
        let short = dir.join(format!("tombox-dkey-short-{}.dkey", std::process::id()));
        std::fs::write(&short, b"123").unwrap();
        let err = DiscKey::from_file(&short).unwrap_err().to_string();
        assert!(err.contains("is 3 bytes; expected 16 raw bytes or 32 hexadecimal digits"), "{err}");
        let _ = std::fs::remove_file(&short);
        assert!(DiscKey::parse_spec("not-a-hex-key").is_err());
    }

    #[test]
    fn try_stat_reports_files_directories_and_missing_paths() {
        let img = synthetic_iso();
        let path = temp_image("try-stat", &img);
        let mut disc = DiscImage::open(&path).unwrap();
        let file = disc.try_stat("HELLO.TXT").unwrap().unwrap();
        assert!(!file.is_dir);
        assert_eq!(file.size, 11);
        let dir = disc.try_stat("SUB").unwrap().unwrap();
        assert!(dir.is_dir);
        assert!(disc.try_stat("MISSING.TXT").unwrap().is_none());
        assert!(disc.try_stat("SUB/MISSING.TXT").unwrap().is_none());
        let err = disc.stat("MISSING.TXT").unwrap_err();
        assert!(err.to_string().starts_with("path not found:"), "{err}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn decrypts_encrypted_sectors_when_a_key_is_supplied() {
        // Synthetic ISO9660 image; encrypt the sector that holds HELLO.TXT and
        // mark it as an encrypted region in sector 0.
        let mut img = synthetic_iso();
        let base_sectors = img.len() / 2048;
        let total = base_sectors + 4;
        img.resize(total * 2048, 0);
        // Locate the file sectors with a plain read first.
        let plain_path = temp_image("disc-key-plain", &img);
        let mut plain = DiscImage::open(&plain_path).unwrap();
        let hello_sector = plain.stat("HELLO.TXT").unwrap().extents.first().unwrap().sector;
        let inner_sector = plain.stat("SUB/INNER.BIN").unwrap().extents.first().unwrap().sector;
        assert_ne!(hello_sector, inner_sector);
        let last_clear = total as u32 - 1;
        assert!(hello_sector < inner_sector && inner_sector < last_clear as u64);
        drop(plain);
        let _ = std::fs::remove_file(&plain_path);

        // Clear [0, hello), encrypted [hello, hello+1), clear [hello+1, total).
        let key = [0x42u8; 16];
        crate::test_support::encrypt_disc_range(&mut img, &key, hello_sector, hello_sector + 1);
        let mut sec0 = vec![0u8; 2048];
        sec0[0..4].copy_from_slice(&2u32.to_be_bytes());
        for (i, b) in [hello_sector as u32, hello_sector as u32 + 1, last_clear]
            .iter()
            .enumerate()
        {
            sec0[12 + i * 4..16 + i * 4].copy_from_slice(&b.to_be_bytes());
        }
        img[..2048].copy_from_slice(&sec0);
        let p = temp_image("disc-key", &img);

        // Without a key: the encrypted file reads as ciphertext, the clear
        // file still reads normally.
        let mut no_key = DiscImage::open(&p).unwrap();
        assert!(!no_key.has_disc_key());
        let raw = no_key.read_file("HELLO.TXT", 100).unwrap();
        assert_eq!(raw.len(), 11);
        assert_ne!(raw, b"hello world");
        assert_eq!(no_key.read_file("SUB/INNER.BIN", 100).unwrap(), vec![1, 2, 3, 4]);

        // With the key: both files read in plaintext; short (unaligned) reads
        // decrypt too, and the decrypted sector is visible through
        // read_raw_sector.
        let dk = DiscKey::from_bytes(key);
        let mut disc = DiscImage::open_with_key(&p, Some(&dk)).unwrap();
        assert!(disc.has_disc_key());
        assert_eq!(disc.read_file("HELLO.TXT", 100).unwrap(), b"hello world");
        assert_eq!(disc.read_prefix("HELLO.TXT", 5).unwrap().0, b"hello");
        assert_eq!(disc.read_file("SUB/INNER.BIN", 100).unwrap(), vec![1, 2, 3, 4]);
        let raw_sec = disc.read_raw_sector(hello_sector).unwrap();
        assert_eq!(&raw_sec[..11], b"hello world");

        // A wrong key gives wrong plaintext (no silent fallback).
        let wrong = DiscKey::from_bytes([0x43u8; 16]);
        let mut bad = DiscImage::open_with_key(&p, Some(&wrong)).unwrap();
        assert_ne!(bad.read_file("HELLO.TXT", 100).unwrap(), b"hello world");
        let _ = std::fs::remove_file(&p);

        // A malformed region table fails loudly when a key is supplied; a
        // plain image with no region table ignores the key.
        let mut broken = img.clone();
        broken[12..16].copy_from_slice(&0xFFFFu32.to_be_bytes());
        let pb = temp_image("disc-key-broken", &broken);
        let err = match DiscImage::open_with_key(&pb, Some(&dk)) {
            Ok(_) => panic!("malformed region table accepted with a disc key"),
            Err(e) => e.to_string(),
        };
        assert!(err.contains("cannot decrypt with a disc key: sector 0 disc region table is invalid"), "{err}");
        let _ = std::fs::remove_file(&pb);
        let mut plain_img = synthetic_iso();
        plain_img.resize(total * 2048, 0);
        let pp = temp_image("disc-key-absent", &plain_img);
        let mut d = DiscImage::open_with_key(&pp, Some(&dk)).unwrap();
        assert!(!d.has_disc_key());
        assert_eq!(d.read_file("HELLO.TXT", 100).unwrap(), b"hello world");
        let _ = std::fs::remove_file(&pp);
    }
}
