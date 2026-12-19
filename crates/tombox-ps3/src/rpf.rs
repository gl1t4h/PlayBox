//! RAGE Package File (RPF2 / RPF3) archive parser for GTA IV.
//!
//! Reads the plaintext header, table of contents, name table and directory
//! tree of an RPF2 (GTA IV) or RPF3 (GTA IV audio) archive. A table of
//! contents with a non-zero header decryption tag is decrypted with the
//! public GTA IV RAGE cipher (16 chained AES-256-ECB operations per 16-byte
//! block). Compressed binary entries are inflated (raw DEFLATE, or zlib if a
//! zlib header is present). Archives with a non-zero `FileDecryptionTag`,
//! RAGE resource entries and malformed data fail loudly and name the reason.
//!
//! Layout (public documentation: GTAMods "RPF archive", Swage `rpf.md`,
//! ThirteenAG GTAIV.EFLC.FusionFix `rpfloader.ixx`):
//!
//! * Header: 20 bytes, plus the GTA IV `FileDecryptionTag` at offset 20
//!   (24 bytes total): magic `RPF2`/`RPF3`, table-of-contents size, entry
//!   count, unknown, header decryption tag, file decryption tag. Fields are
//!   read in the archive's byte order. Retail GTA IV archives on the PS3 are
//!   little-endian (observed on the disc, the same layout as PC archives),
//!   although community sources describe PS3 archives as big-endian; both
//!   orders are accepted by the detection below.
//! * Table of contents at offset `0x800`: `entry_count` 16-byte entries, then
//!   (RPF2 only) the NUL-terminated name table. RPF3 entries carry a 32-bit
//!   name hash instead of a name offset.
//! * Entry words: name offset (RPF2) or name hash (RPF3); size (binary),
//!   on-disk size (resource) or flags (directory); offset, or content index
//!   with bit 31 = directory; last word with bit 31 = resource, bit 30 =
//!   compressed, low 30 bits = size in archive (binary), entry count
//!   (directory) or resource flags.
//! * Entry 0 is the root directory; a directory lists contiguous child entry
//!   ranges (`entries_index`, `entries_count`).
//!
//! Endianness is detected from the header fields: big-endian is tried first
//! and little-endian is accepted when the big-endian fields are implausible
//! and the little-endian fields are plausible; when both look plausible, a
//! failed table parse is retried in the other order.

use crate::crypto::{rage_decrypt, rage_encrypt};
use crate::disc::DiscImage;
use crate::inflate::{inflate_raw, inflate_zlib};
use crate::{entropy, Error, Result};

/// Start of the table of contents inside the archive.
pub const TOC_START: usize = 0x800;
/// Inflate cap for one compressed entry (bounds allocation on hostile archives).
const MAX_INFLATED_ENTRY: u32 = 256 * 1024 * 1024;
/// Size of one table-of-contents entry.
pub const ENTRY_SIZE: usize = 16;
/// Smallest header: the 20-byte RPF2/RPF3 header (no FileDecryptionTag).
pub const HEADER_MIN: usize = 20;
/// GTA IV header: 20 bytes plus the `FileDecryptionTag`.
pub const HEADER_GTA_IV: usize = 24;
/// Largest directory nesting depth (edges from the root) accepted by the
/// tree validation. Bounds path lengths for [`RpfArchive::files`].
pub const MAX_DEPTH: usize = 64;
/// First read when loading a package from a disc image.
pub const DISC_PREFIX_LEN: usize = 64 * 1024;
/// Largest table of contents the disc loader reads.
pub const MAX_DISC_TOC: u64 = 64 * 1024 * 1024;
/// Public GTA IV RAGE key (same on PC, Xbox 360 and PS3; documented by
/// GTAMods "Cryptography" and community RPF tools). It encrypts the RPF
/// table of contents and other RAGE "NG" blocks with 16 chained
/// AES-256-ECB operations per 16-byte block.
pub const GTA_IV_RAGE_KEY: [u8; 32] = [
    0x1A, 0xB5, 0x6F, 0xED, 0x7E, 0xC3, 0xFF, 0x01, 0x22, 0x7B, 0x69, 0x15, 0x33, 0x97, 0x5D, 0xCE,
    0x47, 0xD7, 0x69, 0x65, 0x3F, 0xF7, 0x75, 0x42, 0x6A, 0x96, 0xCD, 0x6D, 0x53, 0x07, 0x56, 0x5D,
];

const DIR_FLAG: u32 = 0x8000_0000;
const RESOURCE_FLAG: u32 = 0x8000_0000;
const COMPRESSED_FLAG: u32 = 0x4000_0000;
const LOW30: u32 = 0x3FFF_FFFF;
/// Sanity caps for header detection and parsing.
const MAX_ENTRIES: u32 = 1 << 24;
const MAX_TOC: u32 = 1 << 28;

/// RPF archive version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RpfVersion {
    /// GTA IV base archives. Entry names are offsets into the name table.
    Rpf2,
    /// GTA IV audio archives. Entry names are 32-bit hashes.
    Rpf3,
}

impl RpfVersion {
    pub fn name(self) -> &'static str {
        match self {
            RpfVersion::Rpf2 => "RPF2",
            RpfVersion::Rpf3 => "RPF3",
        }
    }
}

/// Byte order of the header, table-of-contents entries and name hashes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteOrder {
    BigEndian,
    LittleEndian,
}

impl ByteOrder {
    pub fn name(self) -> &'static str {
        match self {
            ByteOrder::BigEndian => "big-endian",
            ByteOrder::LittleEndian => "little-endian",
        }
    }

    fn other(self) -> ByteOrder {
        match self {
            ByteOrder::BigEndian => ByteOrder::LittleEndian,
            ByteOrder::LittleEndian => ByteOrder::BigEndian,
        }
    }
}

/// Parsed RPF2/RPF3 header (plaintext fields only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RpfHeader {
    pub version: RpfVersion,
    pub order: ByteOrder,
    /// Size of the table of contents in bytes (entries + name table).
    pub toc_size: u32,
    /// Number of table-of-contents entries, including the root directory.
    pub entry_count: u32,
    /// Unknown header word (`dwordC` in GTAMods; 0 in plain archives).
    pub unknown: u32,
    /// Header decryption tag. Non-zero (retail GTA IV archives use
    /// `0xffffffff`) means the table of contents is encrypted with the GTA IV
    /// RAGE cipher; [`RpfArchive::parse`] decrypts it.
    pub encryption_tag: u32,
    /// GTA IV `FileDecryptionTag`. Non-zero means file contents are
    /// encrypted. Zero for 20-byte headers and plaintext archives.
    pub file_encryption_tag: u32,
}

#[derive(Debug, Clone, Copy)]
struct HeaderFields {
    toc_size: u32,
    entry_count: u32,
    unknown: u32,
    encryption_tag: u32,
    file_encryption_tag: u32,
}

impl HeaderFields {
    fn plausible(&self) -> bool {
        self.entry_count >= 1
            && self.entry_count <= MAX_ENTRIES
            && self.toc_size <= MAX_TOC
            && (self.entry_count as u64) * (ENTRY_SIZE as u64) <= self.toc_size as u64
    }

    fn summary(&self) -> String {
        format!(
            "toc_size {}, entry_count {}, encryption_tag {:#010x}, file_encryption_tag {:#010x}",
            self.toc_size, self.entry_count, self.encryption_tag, self.file_encryption_tag
        )
    }
}

fn read_u32(bytes: &[u8], off: usize, order: ByteOrder) -> u32 {
    let arr: [u8; 4] = bytes[off..off + 4].try_into().unwrap();
    match order {
        ByteOrder::BigEndian => u32::from_be_bytes(arr),
        ByteOrder::LittleEndian => u32::from_le_bytes(arr),
    }
}

fn header_fields(data: &[u8], order: ByteOrder) -> HeaderFields {
    let file_encryption_tag = if data.len() >= HEADER_GTA_IV {
        read_u32(data, 20, order)
    } else {
        0
    };
    HeaderFields {
        toc_size: read_u32(data, 4, order),
        entry_count: read_u32(data, 8, order),
        unknown: read_u32(data, 12, order),
        encryption_tag: read_u32(data, 16, order),
        file_encryption_tag,
    }
}

impl RpfHeader {
    /// Parse the header from the start of an archive (or a prefix of it).
    /// Returns the header even when the table of contents is encrypted, so
    /// callers can report the encryption tags; [`RpfArchive::parse`] rejects
    /// encrypted tables.
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 4 {
            return Err(Error::Format(format!(
                "RPF header truncated: {} byte(s), need at least the 4-byte magic",
                data.len()
            )));
        }
        let version = match &data[0..4] {
            b"RPF2" => RpfVersion::Rpf2,
            b"RPF3" => RpfVersion::Rpf3,
            m if &m[0..3] == b"RPF" && m[3].is_ascii_digit() => {
                return Err(Error::Unsupported(format!(
                    "RPF{} archive version is not supported (this parser handles RPF2 for GTA IV and RPF3 for GTA IV audio)",
                    m[3] as char
                )));
            }
            m => {
                return Err(Error::Format(format!(
                    "not an RPF archive: first bytes [{}]",
                    m.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
                )));
            }
        };
        if data.len() < HEADER_MIN {
            return Err(Error::Format(format!(
                "{} header truncated: {} bytes, need at least {HEADER_MIN}",
                version.name(),
                data.len()
            )));
        }
        let be = header_fields(data, ByteOrder::BigEndian);
        let le = header_fields(data, ByteOrder::LittleEndian);
        let (order, chosen) = if be.plausible() {
            (ByteOrder::BigEndian, be)
        } else if le.plausible() {
            (ByteOrder::LittleEndian, le)
        } else {
            return Err(Error::Format(format!(
                "{} header fields are implausible in both byte orders: big-endian [{}], little-endian [{}] (entry_count must be 1..={MAX_ENTRIES}, toc_size >= 16 x entry_count and <= {MAX_TOC})",
                version.name(),
                be.summary(),
                le.summary()
            )));
        };
        Ok(Self::from_fields(version, order, chosen))
    }

    /// Header from `data` in a specific byte order; fails when the fields are
    /// not plausible in that order. Used to retry the other byte order when
    /// both orders look plausible in [`RpfHeader::parse`].
    fn parse_in_order(data: &[u8], version: RpfVersion, order: ByteOrder) -> Result<Self> {
        if data.len() < HEADER_MIN {
            return Err(Error::Format(format!(
                "{} header truncated: {} bytes, need at least {HEADER_MIN}",
                version.name(),
                data.len()
            )));
        }
        let f = header_fields(data, order);
        if !f.plausible() {
            return Err(Error::Format(format!(
                "{} header fields are implausible in {} byte order: [{}]",
                version.name(),
                order.name(),
                f.summary()
            )));
        }
        Ok(Self::from_fields(version, order, f))
    }

    fn from_fields(version: RpfVersion, order: ByteOrder, chosen: HeaderFields) -> Self {
        Self {
            version,
            order,
            toc_size: chosen.toc_size,
            entry_count: chosen.entry_count,
            unknown: chosen.unknown,
            encryption_tag: chosen.encryption_tag,
            file_encryption_tag: chosen.file_encryption_tag,
        }
    }

    /// Byte offset just past the table of contents (`0x800 + toc_size`).
    pub fn toc_end(&self) -> u64 {
        TOC_START as u64 + self.toc_size as u64
    }

    /// Size of the entry array in bytes (`entry_count * 16`).
    pub fn entries_bytes(&self) -> u64 {
        self.entry_count as u64 * ENTRY_SIZE as u64
    }

    /// True when the table of contents or the file contents are encrypted.
    pub fn is_encrypted(&self) -> bool {
        self.encryption_tag != 0 || self.file_encryption_tag != 0
    }

    /// One-line description of the header.
    pub fn describe(&self) -> String {
        let mut s = format!(
            "{}, {} entries, {}-byte TOC at 0x800",
            self.version.name(),
            self.entry_count,
            self.toc_size
        );
        if self.encryption_tag != 0 {
            s.push_str(&format!(
                "; TOC encrypted (tag {:#010x})",
                self.encryption_tag
            ));
        } else {
            s.push_str("; plaintext TOC");
        }
        if self.file_encryption_tag != 0 {
            s.push_str(&format!(
                "; file data encrypted (FileDecryptionTag {:#010x})",
                self.file_encryption_tag
            ));
        }
        s
    }
}

/// Parsed table-of-contents entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RpfEntryKind {
    /// Directory: children are the contiguous entry indices
    /// `entries_index .. entries_index + entries_count`.
    Directory {
        flags: u32,
        entries_index: u32,
        entries_count: u32,
    },
    /// Binary file: plain bytes at `offset`, `stored_size` bytes on disk,
    /// `size` bytes after decompression (`stored_size == size` unless
    /// `compressed`).
    Binary {
        offset: u32,
        stored_size: u32,
        size: u32,
        compressed: bool,
    },
    /// RAGE resource: `offset` is aligned to 0x100 (the low byte of the
    /// offset word is the resource type); `flags` are the resource flags.
    Resource {
        offset: u32,
        stored_size: u32,
        resource_type: u8,
        flags: u32,
    },
}

/// One table-of-contents entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpfEntry {
    pub index: usize,
    pub name: String,
    pub kind: RpfEntryKind,
}

impl RpfEntry {
    pub fn is_dir(&self) -> bool {
        matches!(self.kind, RpfEntryKind::Directory { .. })
    }

    pub fn is_file(&self) -> bool {
        !self.is_dir()
    }
}

/// A file entry with its full path inside the archive.
#[derive(Debug, Clone)]
pub struct RpfFile<'a> {
    pub path: String,
    pub entry: &'a RpfEntry,
}

/// Parsed RPF2/RPF3 archive. Keeps the loaded bytes (at least the table of
/// contents) so [`RpfArchive::read`] can return uncompressed binary files.
#[derive(Debug)]
pub struct RpfArchive {
    data: Vec<u8>,
    header: RpfHeader,
    entries: Vec<RpfEntry>,
    toc_end: usize,
    toc_decrypted: bool,
}

/// Describe data that does not start with an RPF header: size, first bytes
/// and entropy of the inspected prefix.
fn describe_non_rpf(prefix: &[u8], size: u64) -> String {
    format!(
        "no RPF2/RPF3 header: {size} bytes, first bytes [{}], entropy {:.4} bits/byte over {} bytes",
        prefix
            .iter()
            .take(4)
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(" "),
        entropy(prefix),
        prefix.len()
    )
}

/// Read a package's header and full table of contents from a disc image.
/// Returns the loaded bytes (the 64 KiB prefix, or a re-read up to the
/// table-of-contents end when that is larger) and the full file size.
fn read_disc_toc(disc: &mut DiscImage, path: &str) -> Result<(Vec<u8>, u64)> {
    let (prefix, size) = disc.read_prefix(path, DISC_PREFIX_LEN)?;
    if prefix.len() < 4 || &prefix[0..3] != b"RPF" || !prefix[3].is_ascii_digit() {
        return Err(Error::Format(describe_non_rpf(&prefix, size)));
    }
    let header = RpfHeader::parse(&prefix)?;
    if header.file_encryption_tag != 0 {
        return Err(Error::Unsupported(format!(
            "{}: file contents are encrypted (FileDecryptionTag {:#010x}): RPF file payload decryption is not implemented",
            header.version.name(),
            header.file_encryption_tag
        )));
    }
    let need = header.toc_end();
    if need > MAX_DISC_TOC {
        return Err(Error::Format(format!(
            "{} table of contents ({need} bytes) exceeds the {MAX_DISC_TOC}-byte limit",
            header.version.name()
        )));
    }
    if need > size {
        return Err(Error::Format(format!(
            "{} table of contents is truncated: need {need} bytes (0x800 + {}), file is {size} bytes",
            header.version.name(),
            header.toc_size
        )));
    }
    let buf = if need <= prefix.len() as u64 {
        prefix
    } else {
        disc.read_prefix(path, need as usize)?.0
    };
    if (buf.len() as u64) < need {
        return Err(Error::Format(format!(
            "{} table of contents is truncated: need {need} bytes, read {}",
            header.version.name(),
            buf.len()
        )));
    }
    Ok((buf, size))
}

fn read_name(names: &[u8], off: usize, is_root: bool) -> std::result::Result<String, String> {
    if off >= names.len() {
        return Err(format!(
            "name offset {off:#x} is outside the {}-byte name table",
            names.len()
        ));
    }
    let rest = &names[off..];
    let Some(len) = rest.iter().position(|&b| b == 0) else {
        return Err(format!(
            "name at offset {off:#x} is not NUL-terminated inside the name table"
        ));
    };
    let name = std::str::from_utf8(&rest[..len])
        .map_err(|_| format!("name at offset {off:#x} is not valid UTF-8"))?;
    if name.is_empty() && !is_root {
        return Err(format!("entry name at offset {off:#x} is empty"));
    }
    // Retail GTA IV archives name the root directory "/" (name table offset
    // 0); every other name must be a single path component.
    if is_root && name == "/" {
        return Ok(name.to_string());
    }
    if name == "." || name == ".." || name.contains('/') || name.contains('\\') {
        return Err(format!(
            "name {name:?} at offset {off:#x} is not a valid path component"
        ));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(format!(
            "name {name:?} at offset {off:#x} contains a control character"
        ));
    }
    Ok(name.to_string())
}

impl RpfArchive {
    /// Load an RPF2/RPF3 package from a disc image: read the header and the
    /// full table of contents (`DISC_PREFIX_LEN`, then a re-read up to the
    /// TOC end; `MAX_DISC_TOC` cap), decrypt a tagged table of contents with
    /// the GTA IV RAGE cipher, parse the tree and validate data extents
    /// against the file size. Encrypted file contents (`FileDecryptionTag`),
    /// truncated or oversized tables and non-RPF data fail loudly.
    pub fn from_disc(disc: &mut DiscImage, path: &str) -> Result<Self> {
        let (buf, size) = read_disc_toc(disc, path)?;
        let archive = Self::parse_owned(buf)?;
        archive.validate_extents(size)?;
        Ok(archive)
    }

    /// Parse the header, table of contents and directory tree from `data`
    /// (the archive or a buffer that holds at least the table of contents).
    /// Keeps a copy of `data` for [`RpfArchive::read`].
    pub fn parse(data: &[u8]) -> Result<Self> {
        Self::parse_owned(data.to_vec())
    }

    /// Parse a whole archive held in memory (`data` is the complete package)
    /// and validate data extents against its length. Needed when entry data
    /// lies beyond the table-of-contents buffer kept by [`RpfArchive::from_disc`].
    pub fn parse_full(data: Vec<u8>) -> Result<Self> {
        let len = data.len() as u64;
        let archive = Self::parse_owned(data)?;
        archive.validate_extents(len)?;
        Ok(archive)
    }

    fn parse_owned(data: Vec<u8>) -> Result<Self> {
        let header = RpfHeader::parse(&data)?;
        let mut data = data;
        Self::apply_toc_cipher(&mut data, &header, true)?;
        match Self::parse_with_header(&data, header) {
            Ok((header, entries, toc_end)) => Ok(Self {
                data,
                header,
                entries,
                toc_end,
                toc_decrypted: header.encryption_tag != 0,
            }),
            Err(first) => {
                // Both byte orders can look plausible from the header fields
                // (for example a little-endian archive whose sizes read as
                // small big-endian values). Retry in the other order when its
                // header fields are plausible and its table parses cleanly;
                // otherwise report the first error.
                if matches!(first, Error::Unsupported(_)) {
                    return Err(first);
                }
                let alt_order = header.order.other();
                let Ok(alt_header) = RpfHeader::parse_in_order(&data, header.version, alt_order)
                else {
                    return Err(first);
                };
                // Undo the first header's TOC cipher state, then apply the
                // alternate header's, before retrying the table parse.
                Self::apply_toc_cipher(&mut data, &header, false)?;
                Self::apply_toc_cipher(&mut data, &alt_header, true)?;
                match Self::parse_with_header(&data, alt_header) {
                    Ok((header, entries, toc_end)) => Ok(Self {
                        data,
                        header,
                        entries,
                        toc_end,
                        toc_decrypted: header.encryption_tag != 0,
                    }),
                    Err(_) => Err(first),
                }
            }
        }
    }

    /// Decrypt (or, with `decrypt = false`, re-encrypt) the table of contents
    /// in place when the header's encryption tag is non-zero, using the GTA IV
    /// RAGE cipher and [`GTA_IV_RAGE_KEY`]. A buffer shorter than the TOC end
    /// is left unchanged; the caller's table parse reports the truncation.
    fn apply_toc_cipher(data: &mut [u8], header: &RpfHeader, decrypt: bool) -> Result<()> {
        if header.encryption_tag == 0 {
            return Ok(());
        }
        let toc_end = usize::try_from(header.toc_end()).map_err(|_| {
            Error::Format(format!(
                "{} table of contents size overflows the address space",
                header.version.name()
            ))
        })?;
        if data.len() < toc_end {
            return Ok(());
        }
        let toc = &mut data[TOC_START..toc_end];
        if decrypt {
            rage_decrypt(toc, &GTA_IV_RAGE_KEY);
        } else {
            rage_encrypt(toc, &GTA_IV_RAGE_KEY);
        }
        Ok(())
    }

    /// Parse the table of contents, entries and tree for an already parsed
    /// header (with the table of contents already in plaintext). Returns the
    /// header, entries and table-of-contents end offset.
    fn parse_with_header(
        data: &[u8],
        header: RpfHeader,
    ) -> Result<(RpfHeader, Vec<RpfEntry>, usize)> {
        let toc_end_u64 = header.toc_end();
        let toc_end = usize::try_from(toc_end_u64).map_err(|_| {
            Error::Format(format!(
                "{} table of contents size overflows the address space",
                header.version.name()
            ))
        })?;
        if data.len() < toc_end {
            return Err(Error::Format(format!(
                "{} table of contents is truncated: need {toc_end} bytes (0x800 + {}), have {}",
                header.version.name(),
                header.toc_size,
                data.len()
            )));
        }
        let n = header.entry_count as usize;
        let entries_bytes = header.entries_bytes() as usize;
        let toc = &data[TOC_START..toc_end];
        let (entries_data, names_data) = toc.split_at(entries_bytes);
        let order = header.order;
        let mut entries = Vec::with_capacity(n);
        for i in 0..n {
            let base = i * ENTRY_SIZE;
            let d0 = read_u32(entries_data, base, order);
            let d1 = read_u32(entries_data, base + 4, order);
            let d2 = read_u32(entries_data, base + 8, order);
            let d3 = read_u32(entries_data, base + 12, order);
            let kind = if d2 & DIR_FLAG != 0 {
                RpfEntryKind::Directory {
                    flags: d1,
                    entries_index: d2 & !DIR_FLAG,
                    entries_count: d3 & LOW30,
                }
            } else if d3 & RESOURCE_FLAG != 0 {
                RpfEntryKind::Resource {
                    offset: d2 & 0x7FFF_FF00,
                    resource_type: (d2 & 0xFF) as u8,
                    stored_size: d1,
                    flags: d3 & LOW30,
                }
            } else {
                RpfEntryKind::Binary {
                    offset: d2 & 0x7FFF_FFFF,
                    stored_size: d3 & LOW30,
                    size: d1,
                    compressed: d3 & COMPRESSED_FLAG != 0,
                }
            };
            let name = match header.version {
                RpfVersion::Rpf2 => read_name(names_data, d0 as usize, i == 0)
                    .map_err(|m| Error::Format(format!("RPF2 entry {i}: {m}")))?,
                RpfVersion::Rpf3 => format!("0x{d0:08X}"),
            };
            entries.push(RpfEntry { index: i, name, kind });
        }

        // The archive must be one tree: root entry 0 is a directory and every
        // entry is reachable from it exactly once.
        if !matches!(entries[0].kind, RpfEntryKind::Directory { .. }) {
            return Err(Error::Format(format!(
                "{} root entry (index 0) is not a directory",
                header.version.name()
            )));
        }
        let mut visited = vec![false; n];
        visited[0] = true;
        let mut visited_count = 1usize;
        let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
        while let Some((d, depth)) = stack.pop() {
            let RpfEntryKind::Directory {
                entries_index,
                entries_count,
                ..
            } = entries[d].kind
            else {
                continue;
            };
            let start = entries_index as u64;
            let end = start + entries_count as u64;
            if end > n as u64 {
                return Err(Error::Format(format!(
                    "directory entry {d} ({:?}) lists entries {start}..{end}, past the {n}-entry table",
                    entries[d].name
                )));
            }
            let child_depth = depth + 1;
            for it in (start as usize)..(end as usize) {
                if visited[it] {
                    return Err(Error::Format(format!(
                        "entry {it} ({:?}) is reachable more than once (directory cycle or shared child listed by directory entry {d})",
                        entries[it].name
                    )));
                }
                visited[it] = true;
                visited_count += 1;
                if child_depth > MAX_DEPTH {
                    return Err(Error::Format(format!(
                        "entry {it} ({:?}) is nested {child_depth} levels deep from the root; the limit is {MAX_DEPTH}",
                        entries[it].name
                    )));
                }
                if matches!(entries[it].kind, RpfEntryKind::Directory { .. }) {
                    stack.push((it, child_depth));
                }
            }
        }
        if visited_count != n {
            let missing = visited.iter().position(|v| !v).unwrap();
            return Err(Error::Format(format!(
                "entry {missing} ({:?}) is not reachable from the root directory ({visited_count} of {n} entries reachable)",
                entries[missing].name
            )));
        }

        Ok((header, entries, toc_end))
    }

    pub fn header(&self) -> &RpfHeader {
        &self.header
    }

    /// True when the table of contents was encrypted in the file and was
    /// decrypted with the GTA IV RAGE cipher while parsing.
    pub fn toc_decrypted(&self) -> bool {
        self.toc_decrypted
    }

    /// One-line description of the parsed archive, including whether its table
    /// of contents was decrypted.
    pub fn describe(&self) -> String {
        let h = &self.header;
        let mut s = format!(
            "{}, {} entries, {}-byte TOC at 0x800; ",
            h.version.name(),
            h.entry_count,
            h.toc_size
        );
        if self.toc_decrypted {
            s.push_str(&format!(
                "TOC decrypted (GTA IV RAGE cipher, tag {:#010x})",
                h.encryption_tag
            ));
        } else {
            s.push_str("plaintext TOC");
        }
        if h.file_encryption_tag != 0 {
            s.push_str(&format!(
                "; file data encrypted (FileDecryptionTag {:#010x})",
                h.file_encryption_tag
            ));
        }
        s
    }

    pub fn entries(&self) -> &[RpfEntry] {
        &self.entries
    }

    pub fn root(&self) -> &RpfEntry {
        &self.entries[0]
    }

    pub fn entry(&self, index: usize) -> Option<&RpfEntry> {
        self.entries.get(index)
    }

    /// All file entries (not directories) with paths relative to the root,
    /// in archive order. Names are not part of the path. Each path component
    /// is the entry name; for RPF3 the names are `0xXXXXXXXX` hashes.
    pub fn files(&self) -> Vec<RpfFile<'_>> {
        let mut out = Vec::new();
        let RpfEntryKind::Directory {
            entries_index,
            entries_count,
            ..
        } = self.entries[0].kind
        else {
            return out;
        };
        let mut stack: Vec<(usize, String)> = Vec::new();
        for it in (entries_index as usize..(entries_index as usize + entries_count as usize)).rev()
        {
            stack.push((it, String::new()));
        }
        while let Some((it, parent)) = stack.pop() {
            let e = &self.entries[it];
            let path = if parent.is_empty() {
                e.name.clone()
            } else {
                format!("{parent}/{}", e.name)
            };
            if let RpfEntryKind::Directory {
                entries_index,
                entries_count,
                ..
            } = e.kind
            {
                for c in (entries_index as usize..(entries_index as usize + entries_count as usize))
                    .rev()
                {
                    stack.push((c, path.clone()));
                }
            } else {
                out.push(RpfFile { path, entry: e });
            }
        }
        out
    }

    /// Find a file by path (case-insensitive ASCII, `/` separators, leading
    /// `/` ignored). Returns the entry index. Walks the tree directly and
    /// does not build the full path list.
    pub fn find(&self, path: &str) -> Option<usize> {
        let mut parts = path
            .trim_start_matches('/')
            .split('/')
            .filter(|p| !p.is_empty())
            .peekable();
        let mut dir = 0usize;
        while let Some(part) = parts.next() {
            let RpfEntryKind::Directory {
                entries_index,
                entries_count,
                ..
            } = self.entries[dir].kind
            else {
                return None;
            };
            let start = entries_index as usize;
            let end = start + entries_count as usize;
            let it = (start..end).find(|&i| self.entries[i].name.eq_ignore_ascii_case(part))?;
            if parts.peek().is_none() {
                return if self.entries[it].is_file() {
                    Some(it)
                } else {
                    None
                };
            }
            dir = it;
        }
        None
    }

    /// Validate one file entry's data range: uncompressed binary entries must
    /// have on-disk size equal to size, and non-empty ranges must start after
    /// the table of contents and end at or before `upper_bound`. Returns the
    /// byte range for file entries and `None` for directories.
    fn checked_data_range(
        &self,
        entry: &RpfEntry,
        upper_bound: u64,
        bound_desc: &str,
    ) -> Result<Option<(usize, usize)>> {
        let (offset, stored_size, label) = match &entry.kind {
            RpfEntryKind::Directory { .. } => return Ok(None),
            RpfEntryKind::Binary {
                offset,
                stored_size,
                size,
                compressed,
            } => {
                if !*compressed && stored_size != size {
                    return Err(Error::Format(format!(
                        "entry {} ({:?}): uncompressed binary entry has on-disk size {stored_size} but size {size}",
                        entry.index, entry.name
                    )));
                }
                (*offset as u64, *stored_size as u64, "data")
            }
            RpfEntryKind::Resource {
                offset,
                stored_size,
                ..
            } => (*offset as u64, *stored_size as u64, "resource data"),
        };
        let end = offset + stored_size;
        let toc_end = self.toc_end as u64;
        if stored_size > 0 && offset < toc_end {
            return Err(Error::Format(format!(
                "entry {} ({:?}): {label} range {offset:#x}..{end:#x} overlaps the table of contents (ends at {toc_end:#x})",
                entry.index, entry.name
            )));
        }
        if stored_size > 0 && end > upper_bound {
            return Err(Error::Format(format!(
                "entry {} ({:?}): {label} range {offset:#x}..{end:#x} extends past {bound_desc}",
                entry.index, entry.name
            )));
        }
        let overflow = || {
            Error::Format(format!(
                "entry {} ({:?}): data range overflows",
                entry.index, entry.name
            ))
        };
        let start = usize::try_from(offset).map_err(|_| overflow())?;
        let end = usize::try_from(end).map_err(|_| overflow())?;
        Ok(Some((start, end)))
    }

    /// Check every file entry's data range against the archive size: the
    /// range must lie after the table of contents and inside the archive.
    pub fn validate_extents(&self, archive_size: u64) -> Result<()> {
        let bound = format!("the archive size {archive_size} bytes");
        for e in &self.entries {
            self.checked_data_range(e, archive_size, &bound)?;
        }
        Ok(())
    }

    /// Read a binary file entry's bytes from the loaded buffer. Compressed
    /// entries are inflated (raw DEFLATE, or zlib when a zlib header is
    /// present) and must produce exactly the entry's uncompressed size.
    /// Resource entries and files in an archive with a non-zero
    /// `FileDecryptionTag` fail loudly. For archives loaded with
    /// [`RpfArchive::from_disc`], only bytes inside the loaded table-of-contents
    /// buffer are available.
    pub fn read(&self, entry: &RpfEntry) -> Result<Vec<u8>> {
        match &entry.kind {
            RpfEntryKind::Directory { .. } => Err(Error::Format(format!(
                "entry {} ({:?}) is a directory, not a file",
                entry.index, entry.name
            ))),
            RpfEntryKind::Resource { .. } => Err(Error::Unsupported(format!(
                "entry {} ({:?}): RAGE resource entries are not extracted yet",
                entry.index, entry.name
            ))),
            RpfEntryKind::Binary {
                compressed,
                stored_size,
                size,
                ..
            } => {
                if self.header.file_encryption_tag != 0 {
                    return Err(Error::Unsupported(format!(
                        "entry {} ({:?}): files in this {} archive are encrypted (FileDecryptionTag {:#010x}): RPF file payload decryption is not implemented",
                        entry.index,
                        entry.name,
                        self.header.version.name(),
                        self.header.file_encryption_tag
                    )));
                }
                let bound = format!(
                    "the available {} bytes (truncated archive or prefix; pass at least the whole archive)",
                    self.data.len()
                );
                let (start, end) = match self.checked_data_range(entry, self.data.len() as u64, &bound)? {
                    Some(r) => r,
                    None => {
                        return Err(Error::Format(format!(
                            "entry {} ({:?}) is not a file with data",
                            entry.index, entry.name
                        )))
                    }
                };
                let stored = &self.data[start..end];
                if !*compressed {
                    return Ok(stored.to_vec());
                }
                if *size > MAX_INFLATED_ENTRY {
                    return Err(Error::Unsupported(format!(
                        "entry {} ({:?}): declared uncompressed size {size} exceeds the {MAX_INFLATED_ENTRY}-byte inflate limit",
                        entry.index, entry.name
                    )));
                }
                let limit = *size as usize;
                // Raw DEFLATE has no header; a stream whose first two bytes
                // pass the RFC 1950 header check is treated as zlib (a raw
                // stream that happens to match it would fail the Adler-32
                // check and is not retried as raw).
                let zlib_header = stored.len() >= 2
                    && stored[0] & 0x0f == 8
                    && stored[0] >> 4 <= 7
                    && (u16::from(stored[0]) * 256 + u16::from(stored[1])) % 31 == 0;
                let inflated = if zlib_header {
                    inflate_zlib(stored, limit)
                } else {
                    inflate_raw(stored, limit)
                }
                .map_err(|e| {
                    Error::Format(format!(
                        "entry {} ({:?}): compressed RPF entry ({stored_size} bytes on disk, {size} bytes uncompressed): {e}",
                        entry.index, entry.name
                    ))
                })?;
                if inflated.len() != limit {
                    return Err(Error::Format(format!(
                        "entry {} ({:?}): compressed RPF entry decompressed to {} bytes, entry size is {size}",
                        entry.index,
                        entry.name,
                        inflated.len()
                    )));
                }
                Ok(inflated)
            }
        }
    }

    /// Read a file by path (see [`RpfArchive::find`]).
    pub fn read_path(&self, path: &str) -> Result<Vec<u8>> {
        let idx = self
            .find(path)
            .ok_or_else(|| Error::Format(format!("no file {path:?} in the RPF archive")))?;
        self.read(&self.entries[idx])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{rpf2_archive, rpf2_archive_le, rpf3_archive};

    fn set_u32(buf: &mut [u8], off: usize, v: u32, order: ByteOrder) {
        let bytes = match order {
            ByteOrder::BigEndian => v.to_be_bytes(),
            ByteOrder::LittleEndian => v.to_le_bytes(),
        };
        buf[off..off + 4].copy_from_slice(&bytes);
    }

    fn entry_off(index: usize) -> usize {
        TOC_START + index * ENTRY_SIZE
    }

    fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack.windows(needle.len()).position(|w| w == needle)
    }

    #[test]
    fn parses_plaintext_rpf2_tree_and_reads_files() {
        let bytes = rpf2_archive(&[
            ("readme.txt", b"hello rpf"),
            ("dir/a.bin", &[1, 2, 3]),
            ("dir/sub/b.bin", &[4u8; 10]),
            ("empty.dat", b""),
        ]);
        let arc = RpfArchive::parse(&bytes).unwrap();
        assert_eq!(arc.header().version, RpfVersion::Rpf2);
        assert_eq!(arc.header().order, ByteOrder::BigEndian);
        assert!(!arc.header().is_encrypted());
        // root, readme.txt, dir, dir/a.bin, dir/sub, dir/sub/b.bin, empty.dat
        assert_eq!(arc.entries().len(), 7);
        assert!(arc.root().is_dir());
        match &arc.root().kind {
            RpfEntryKind::Directory {
                entries_index,
                entries_count,
                flags,
            } => {
                assert_eq!(*entries_index, 1);
                assert_eq!(*entries_count, 3); // readme.txt, dir, empty.dat
                assert_eq!(*flags, 0);
            }
            other => panic!("root kind: {other:?}"),
        }
        let files: Vec<String> = arc.files().into_iter().map(|f| f.path).collect();
        assert_eq!(
            files,
            ["readme.txt", "dir/a.bin", "dir/sub/b.bin", "empty.dat"]
        );
        let checks: [(&str, &[u8]); 4] = [
            ("readme.txt", b"hello rpf"),
            ("dir/a.bin", &[1, 2, 3]),
            ("dir/sub/b.bin", &[4u8; 10]),
            ("empty.dat", b""),
        ];
        for (path, want) in checks {
            let idx = arc.find(path).unwrap_or_else(|| panic!("missing {path}"));
            assert_eq!(arc.read(arc.entry(idx).unwrap()).unwrap(), want, "{path}");
        }
        // Case-insensitive lookup and leading slash.
        assert_eq!(arc.read_path("/DIR/Sub/B.BIN").unwrap(), &[4u8; 10]);
        assert!(arc.find("dir/nope").is_none());
        let err = arc.read_path("dir/nope").unwrap_err().to_string();
        assert!(err.contains("no file \"dir/nope\""), "{err}");
        arc.validate_extents(bytes.len() as u64).unwrap();

        let desc = arc.header().describe();
        assert!(desc.contains("RPF2, 7 entries"), "{desc}");
        assert!(desc.contains("2048-byte TOC at 0x800"), "{desc}");
        assert!(desc.contains("plaintext TOC"), "{desc}");
        assert!(!desc.contains("encrypted"), "{desc}");
    }

    #[test]
    fn parses_archive_with_only_a_root_directory() {
        let bytes = rpf2_archive(&[]);
        let arc = RpfArchive::parse(&bytes).unwrap();
        assert_eq!(arc.entries().len(), 1);
        assert!(arc.files().is_empty());
        arc.validate_extents(bytes.len() as u64).unwrap();
        assert!(arc.find("x").is_none());
        let err = arc.read(arc.root()).unwrap_err().to_string();
        assert!(err.contains("is a directory, not a file"), "{err}");
    }

    #[test]
    fn parses_little_endian_rpf2_archive() {
        let bytes = rpf2_archive_le(&[("x.txt", b"little"), ("d/y.bin", &[9, 8, 7])]);
        let arc = RpfArchive::parse(&bytes).unwrap();
        assert_eq!(arc.header().order, ByteOrder::LittleEndian);
        assert_eq!(arc.header().version, RpfVersion::Rpf2);
        assert_eq!(arc.read_path("x.txt").unwrap(), b"little");
        assert_eq!(arc.read_path("d/y.bin").unwrap(), &[9, 8, 7]);
        arc.validate_extents(bytes.len() as u64).unwrap();
    }

    #[test]
    fn parses_rpf3_hashed_name_archive() {
        let bytes = rpf3_archive(&[("shader.cgb", b"vp"), ("dir/z.bin", b"zzz")]);
        let arc = RpfArchive::parse(&bytes).unwrap();
        assert_eq!(arc.header().version, RpfVersion::Rpf3);
        assert_eq!(arc.header().order, ByteOrder::BigEndian);
        let files = arc.files();
        assert_eq!(files.len(), 2);
        for f in &files {
            assert!(f.entry.name.starts_with("0x"), "{}", f.entry.name);
            assert_eq!(f.entry.name.len(), 10, "{}", f.entry.name);
            assert!(
                f.entry.name[2..]
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase()),
                "{}",
                f.entry.name
            );
            for part in f.path.split('/') {
                assert!(part.starts_with("0x") && part.len() == 10, "{}", f.path);
            }
        }
        // The nested file's path has two hash components.
        assert!(files.iter().any(|f| f.path.split('/').count() == 2));
        let mut contents: Vec<Vec<u8>> = files
            .iter()
            .map(|f| arc.read(f.entry).unwrap())
            .collect();
        contents.sort();
        assert_eq!(contents, [b"vp".to_vec(), b"zzz".to_vec()]);
        arc.validate_extents(bytes.len() as u64).unwrap();
        let desc = arc.header().describe();
        assert!(desc.contains("RPF3, 4 entries"), "{desc}");
    }

    #[test]
    fn decrypts_gta_iv_rage_encrypted_toc() {
        use crate::test_support::rpf2_archive_le_encrypted_toc;
        let bytes = rpf2_archive_le_encrypted_toc(
            0xFFFF_FFFF,
            &[("readme.txt", b"hello encrypted rpf"), ("dir/a.bin", &[1, 2, 3])],
        );
        // The header is plaintext in little-endian order, the TOC is not.
        let h = RpfHeader::parse(&bytes).unwrap();
        assert_eq!(h.order, ByteOrder::LittleEndian);
        assert_eq!(h.encryption_tag, 0xFFFF_FFFF);
        assert!(h.is_encrypted());
        assert!(h.describe().contains("TOC encrypted (tag 0xffffffff)"), "{}", h.describe());
        assert_ne!(&bytes[TOC_START..TOC_START + 4], b"\0\0\0\0");

        let arc = RpfArchive::parse(&bytes).unwrap();
        assert!(arc.toc_decrypted());
        assert_eq!(arc.header().order, ByteOrder::LittleEndian);
        assert_eq!(arc.header().entry_count, 4);
        let desc = arc.describe();
        assert!(desc.contains("RPF2, 4 entries, 2048-byte TOC at 0x800"), "{desc}");
        assert!(desc.contains("TOC decrypted (GTA IV RAGE cipher, tag 0xffffffff)"), "{desc}");
        assert_eq!(arc.read_path("readme.txt").unwrap(), b"hello encrypted rpf");
        assert_eq!(arc.read_path("/DIR/A.BIN").unwrap(), &[1, 2, 3]);
        arc.validate_extents(bytes.len() as u64).unwrap();

        // A tagged archive whose TOC is not valid ciphertext fails loudly
        // (the tree checks reject the garbage entries).
        let mut corrupt = rpf2_archive_le(&[("a.bin", b"abc")]);
        set_u32(&mut corrupt, 16, 0xFFFF_FFFF, ByteOrder::LittleEndian);
        assert!(RpfArchive::parse(&corrupt).is_err());
    }

    #[test]
    fn accepts_a_root_named_slash_and_rejects_slashes_in_other_names() {
        // Retail GTA IV archives name the root directory "/".
        let mut bytes = rpf2_archive(&[("a.bin", b"abc")]);
        let pos = find_subslice(&bytes, b"root").unwrap();
        bytes[pos] = b'/';
        bytes[pos + 1] = 0;
        // The name table now reads "/\0ot\0a.bin\0".
        let arc = RpfArchive::parse(&bytes).unwrap();
        assert_eq!(arc.root().name, "/");
        assert_eq!(arc.files()[0].path, "a.bin");
        assert_eq!(arc.read_path("a.bin").unwrap(), b"abc");

        // A non-root entry named "/" is still rejected.
        let mut bad = bytes.clone();
        let root_off = u32::from_be_bytes(bad[TOC_START..TOC_START + 4].try_into().unwrap());
        set_u32(&mut bad, entry_off(1), root_off, ByteOrder::BigEndian);
        let err = RpfArchive::parse(&bad).unwrap_err().to_string();
        assert!(err.contains("RPF2 entry 1: name \"/\""), "{err}");
        assert!(err.contains("not a valid path component"), "{err}");
    }

    #[test]
    fn reports_file_encryption_tag_and_refuses_to_read_files() {
        let mut bytes = rpf2_archive(&[("a.bin", b"abc")]);
        set_u32(&mut bytes, 20, 0xDEAD_BEEF, ByteOrder::BigEndian);
        let arc = RpfArchive::parse(&bytes).unwrap();
        assert!(arc.header().is_encrypted());
        assert_eq!(arc.header().file_encryption_tag, 0xDEAD_BEEF);
        let desc = arc.describe();
        assert!(desc.contains("plaintext TOC"), "{desc}");
        assert!(
            desc.contains("file data encrypted (FileDecryptionTag 0xdeadbeef)"),
            "{desc}"
        );
        let idx = arc.find("a.bin").unwrap();
        let err = arc.read(arc.entry(idx).unwrap()).unwrap_err().to_string();
        assert!(err.contains("FileDecryptionTag 0xdeadbeef"), "{err}");
        assert!(err.contains("RPF file payload decryption is not implemented"), "{err}");
    }

    #[test]
    fn inflates_compressed_rpf_entries() {
        // Raw DEFLATE (fixed Huffman) of "hello hello hello hello hello".
        let deflate = [
            0xcbu8, 0x48, 0xcd, 0xc9, 0xc9, 0x57, 0xc8, 0xc0, 0x4e, 0x02, 0x00,
        ];
        let mut bytes = rpf2_archive(&[("a.bin", &[0u8; 11])]);
        // Entry 1 is a.bin at data offset 0x1000: store the deflate stream
        // and mark the entry compressed (29 bytes uncompressed, 11 on disk).
        let off = match &RpfArchive::parse(&bytes).unwrap().entry(1).unwrap().kind {
            RpfEntryKind::Binary { offset, .. } => *offset as usize,
            other => panic!("kind: {other:?}"),
        };
        bytes[off..off + deflate.len()].copy_from_slice(&deflate);
        let o = entry_off(1);
        set_u32(&mut bytes, o + 4, 29, ByteOrder::BigEndian);
        set_u32(&mut bytes, o + 12, COMPRESSED_FLAG | deflate.len() as u32, ByteOrder::BigEndian);
        let arc = RpfArchive::parse(&bytes).unwrap();
        let idx = arc.find("a.bin").unwrap();
        let loc = arc.entry(idx).unwrap();
        match &loc.kind {
            RpfEntryKind::Binary {
                compressed,
                stored_size,
                size,
                ..
            } => {
                assert!(*compressed);
                assert_eq!(*stored_size, deflate.len() as u32);
                assert_eq!(*size, 29);
            }
            other => panic!("kind: {other:?}"),
        }
        assert_eq!(arc.read(loc).unwrap(), b"hello hello hello hello hello");
        arc.validate_extents(bytes.len() as u64).unwrap();

        // Declared uncompressed size that does not match the stream.
        let mut wrong = bytes.clone();
        set_u32(&mut wrong, o + 4, 30, ByteOrder::BigEndian);
        let arc_wrong = RpfArchive::parse(&wrong).unwrap();
        let err = arc_wrong
            .read(arc_wrong.entry(idx).unwrap())
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("entry 1 (\"a.bin\"): compressed RPF entry decompressed to 29 bytes, entry size is 30"),
            "{err}"
        );

        // Corrupt stream.
        let mut corrupt = bytes.clone();
        corrupt[off] = 0xff;
        corrupt[off + 1] = 0xff;
        let arc_bad = RpfArchive::parse(&corrupt).unwrap();
        let err = arc_bad
            .read(arc_bad.entry(idx).unwrap())
            .unwrap_err()
            .to_string();
        assert!(err.contains("compressed RPF entry"), "{err}");
    }

    #[test]
    fn inflates_zlib_wrapped_rpf_entries() {
        // zlib header 78 9c + raw deflate of "abc" + Adler-32 0x024d0127.
        let z = [0x78u8, 0x9c, 0x4b, 0x4c, 0x4a, 0x06, 0x00, 0x02, 0x4d, 0x01, 0x27];
        let mut bytes = rpf2_archive(&[("a.bin", &[0u8; 11])]);
        let off = match &RpfArchive::parse(&bytes).unwrap().entry(1).unwrap().kind {
            RpfEntryKind::Binary { offset, .. } => *offset as usize,
            other => panic!("kind: {other:?}"),
        };
        bytes[off..off + z.len()].copy_from_slice(&z);
        let o = entry_off(1);
        set_u32(&mut bytes, o + 4, 3, ByteOrder::BigEndian);
        set_u32(&mut bytes, o + 12, COMPRESSED_FLAG | z.len() as u32, ByteOrder::BigEndian);
        let arc = RpfArchive::parse(&bytes).unwrap();
        assert_eq!(arc.read_path("a.bin").unwrap(), b"abc");
    }

    #[test]
    fn parses_resource_entries_and_refuses_extraction() {
        let bytes0 = rpf2_archive(&[("a.rsc", &[7u8; 32])]);
        // Entry 1 is a.rsc at data offset 0x1000.
        let offset = match &RpfArchive::parse(&bytes0).unwrap().entry(1).unwrap().kind {
            RpfEntryKind::Binary { offset, .. } => *offset,
            other => panic!("kind: {other:?}"),
        };
        assert_eq!(offset, 0x1000);
        let mut bytes = bytes0.clone();
        let o = entry_off(1);
        set_u32(&mut bytes, o + 4, 32, ByteOrder::BigEndian); // stored size
        set_u32(&mut bytes, o + 8, offset | 0x55, ByteOrder::BigEndian); // type 0x55
        set_u32(&mut bytes, o + 12, RESOURCE_FLAG | 0x1234, ByteOrder::BigEndian); // flags
        let arc = RpfArchive::parse(&bytes).unwrap();
        let idx = arc.find("a.rsc").unwrap();
        let loc = arc.entry(idx).unwrap();
        assert_eq!(
            loc.kind,
            RpfEntryKind::Resource {
                offset,
                stored_size: 32,
                resource_type: 0x55,
                flags: 0x1234,
            }
        );
        let err = arc.read(loc).unwrap_err().to_string();
        assert!(err.contains("RAGE resource entries are not extracted yet"), "{err}");
        arc.validate_extents(bytes.len() as u64).unwrap();
    }

    #[test]
    fn rejects_non_rpf_data() {
        let garbage = [0x19u8, 0x34, 0x22, 0x9e, 0, 0, 0, 0];
        let err = RpfHeader::parse(&garbage).unwrap_err().to_string();
        assert!(err.contains("not an RPF archive"), "{err}");
        assert!(err.contains("19 34 22 9e"), "{err}");
        assert!(RpfArchive::parse(&garbage).is_err());
        let err = RpfHeader::parse(b"RPF").unwrap_err().to_string();
        assert!(err.contains("RPF header truncated: 3 byte(s)"), "{err}");
    }

    #[test]
    fn rejects_unsupported_rpf_versions() {
        for (magic, version) in [(b"RPF0", "RPF0"), (b"RPF4", "RPF4"), (b"RPF7", "RPF7")] {
            let mut b = vec![0u8; 32];
            b[..4].copy_from_slice(magic);
            let err = RpfHeader::parse(&b).unwrap_err().to_string();
            assert!(
                err.contains(&format!("{version} archive version is not supported")),
                "{err}"
            );
            assert!(err.contains("handles RPF2 for GTA IV and RPF3"), "{err}");
        }
    }

    #[test]
    fn rejects_truncated_header_and_toc() {
        let err = RpfHeader::parse(b"RPF2").unwrap_err().to_string();
        assert!(err.contains("RPF2 header truncated: 4 bytes, need at least 20"), "{err}");
        let bytes = rpf2_archive(&[("a.bin", b"abc")]);
        // Cut inside the table of contents (header says TOC = 2048 bytes).
        let err = RpfArchive::parse(&bytes[..TOC_START + 8]).unwrap_err().to_string();
        assert!(err.contains("RPF2 table of contents is truncated: need 4096 bytes (0x800 + 2048), have 2056"), "{err}");
        let err = RpfArchive::parse(&bytes[..HEADER_MIN - 4]).unwrap_err().to_string();
        assert!(err.contains("RPF2 header truncated: 16 bytes, need at least 20"), "{err}");
    }

    #[test]
    fn rejects_implausible_header_fields() {
        let base = rpf2_archive(&[("a.bin", b"abc")]);
        // toc_size smaller than the entries array.
        let mut small_toc = base.clone();
        set_u32(&mut small_toc, 4, 8, ByteOrder::BigEndian);
        let err = RpfHeader::parse(&small_toc).unwrap_err().to_string();
        assert!(
            err.contains("RPF2 header fields are implausible in both byte orders"),
            "{err}"
        );
        assert!(err.contains("toc_size 8, entry_count 2"), "{err}");
        assert!(err.contains("little-endian"), "{err}");
        // Zero entry count.
        let mut zero_count = base.clone();
        set_u32(&mut zero_count, 8, 0, ByteOrder::BigEndian);
        let err = RpfHeader::parse(&zero_count).unwrap_err().to_string();
        assert!(err.contains("entry_count 0"), "{err}");
        // Huge table of contents.
        let mut huge = base.clone();
        set_u32(&mut huge, 4, MAX_TOC + 1, ByteOrder::BigEndian);
        assert!(RpfHeader::parse(&huge).is_err());
    }

    #[test]
    fn rejects_bad_names() {
        let bytes = rpf2_archive(&[("readme.txt", b"data")]);
        let pos = find_subslice(&bytes, b"readme.txt").unwrap();
        // Path separator inside a name (same length: "readme.txt" -> "read/me.tx").
        let mut with_slash = bytes.clone();
        with_slash[pos..pos + 10].copy_from_slice(b"read/me.tx");
        let err = RpfArchive::parse(&with_slash).unwrap_err().to_string();
        assert!(err.contains("RPF2 entry 1"), "{err}");
        assert!(err.contains("not a valid path component"), "{err}");
        assert!(err.contains("read/me.tx"), "{err}");
        // Name offset outside the name table.
        let mut bad_off = bytes.clone();
        set_u32(&mut bad_off, entry_off(1), 0xFFFF, ByteOrder::BigEndian);
        let err = RpfArchive::parse(&bad_off).unwrap_err().to_string();
        assert!(err.contains("name offset 0xffff is outside the"), "{err}");
        assert!(err.contains("name table"), "{err}");
        // Unterminated name (fill the rest of the TOC with non-NUL bytes).
        let mut unterminated = bytes.clone();
        for b in &mut unterminated[pos + 10..TOC_START + 2048] {
            *b = b'x';
        }
        let err = RpfArchive::parse(&unterminated).unwrap_err().to_string();
        assert!(err.contains("not NUL-terminated"), "{err}");
        // "." and ".." are rejected even though the builder can emit them.
        for bad in [".", ".."] {
            let bytes = rpf2_archive(&[(bad, b"x")]);
            let err = RpfArchive::parse(&bytes).unwrap_err().to_string();
            assert!(err.contains("not a valid path component"), "{bad}: {err}");
        }
    }

    #[test]
    fn rejects_invalid_directory_ranges_and_cycles() {
        let bytes = rpf2_archive(&[("readme.txt", b"data")]); // entries: root 0, readme 1
        // Child range past the entry table.
        let mut past = bytes.clone();
        set_u32(&mut past, entry_off(0) + 12, 2, ByteOrder::BigEndian);
        let err = RpfArchive::parse(&past).unwrap_err().to_string();
        assert!(err.contains("directory entry 0 (\"root\") lists entries 1..3, past the 2-entry table"), "{err}");
        // Root lists entry 0 (itself): cycle.
        let mut cycle = bytes.clone();
        set_u32(&mut cycle, entry_off(0) + 8, DIR_FLAG, ByteOrder::BigEndian);
        let err = RpfArchive::parse(&cycle).unwrap_err().to_string();
        assert!(err.contains("entry 0 (\"root\") is reachable more than once"), "{err}");
        assert!(err.contains("directory cycle or shared child"), "{err}");
        // Unreachable entry.
        let mut orphan = bytes.clone();
        set_u32(&mut orphan, entry_off(0) + 12, 0, ByteOrder::BigEndian);
        let err = RpfArchive::parse(&orphan).unwrap_err().to_string();
        assert!(err.contains("entry 1 (\"readme.txt\") is not reachable from the root directory"), "{err}");
        assert!(err.contains("1 of 2 entries reachable"), "{err}");
        // Root is not a directory.
        let mut not_dir = bytes.clone();
        set_u32(&mut not_dir, entry_off(0) + 8, 0, ByteOrder::BigEndian);
        let err = RpfArchive::parse(&not_dir).unwrap_err().to_string();
        assert!(err.contains("RPF2 root entry (index 0) is not a directory"), "{err}");
    }

    #[test]
    fn rejects_data_extents_outside_the_archive() {
        let bytes = rpf2_archive(&[("a.bin", b"0123456789")]);
        let len = bytes.len() as u64;
        let arc = RpfArchive::parse(&bytes).unwrap();
        arc.validate_extents(len).unwrap();
        // Archive size too small for the file data.
        let err = arc.validate_extents(1).unwrap_err().to_string();
        assert!(err.contains("entry 1 (\"a.bin\"): data range 0x1000..0x100a extends past the archive size 1 bytes"), "{err}");
        // Data range inside the table of contents.
        let mut overlap = bytes.clone();
        set_u32(&mut overlap, entry_off(1) + 8, 0x900, ByteOrder::BigEndian);
        let arc2 = RpfArchive::parse(&overlap).unwrap();
        let err = arc2.validate_extents(len).unwrap_err().to_string();
        assert!(err.contains("overlaps the table of contents"), "{err}");
        let err = arc2.read(arc2.entry(1).unwrap()).unwrap_err().to_string();
        assert!(err.contains("overlaps the table of contents"), "{err}");
        // Parsing a prefix that stops at the TOC end: read gives a clear error.
        let arc3 = RpfArchive::parse(&bytes[..0x1000]).unwrap();
        let err = arc3.read(arc3.entry(1).unwrap()).unwrap_err().to_string();
        assert!(err.contains("extends past the available 4096 bytes"), "{err}");
        assert!(err.contains("truncated archive or prefix"), "{err}");
        // Uncompressed entry whose on-disk size differs from its size.
        let mut mismatch = bytes.clone();
        set_u32(&mut mismatch, entry_off(1) + 12, 9, ByteOrder::BigEndian);
        let arc4 = RpfArchive::parse(&mismatch).unwrap();
        let err = arc4.validate_extents(len).unwrap_err().to_string();
        assert!(err.contains("on-disk size 9 but size 10"), "{err}");
        let err = arc4.read(arc4.entry(1).unwrap()).unwrap_err().to_string();
        assert!(err.contains("on-disk size 9 but size 10"), "{err}");
    }

    #[test]
    fn detects_little_endian_when_both_byte_orders_are_plausible() {
        // 65,536 entries and a 0x140000-byte TOC in little-endian read as
        // 256 entries and a 0x1400-byte TOC in big-endian, so both header
        // interpretations pass the plausibility check. The big-endian tree is
        // invalid (root entry 0 is not a directory), so the parser must retry
        // in little-endian order.
        let n = 65_536u32;
        let toc_size = 0x14_0000usize;
        let names = b"root\0a\0";
        assert!(n as usize * 16 + names.len() <= toc_size);
        let mut bytes = vec![0u8; TOC_START + toc_size];
        bytes[0..4].copy_from_slice(b"RPF2");
        bytes[4..8].copy_from_slice(&(toc_size as u32).to_le_bytes());
        bytes[8..12].copy_from_slice(&n.to_le_bytes());
        let put = |b: &mut [u8], off: usize, v: u32| b[off..off + 4].copy_from_slice(&v.to_le_bytes());
        // Root directory: name "root", children 1..n (65,535 files).
        put(&mut bytes, TOC_START, 0);
        put(&mut bytes, TOC_START + 8, 0x8000_0000 | 1);
        put(&mut bytes, TOC_START + 12, n - 1);
        for i in 1..n as usize {
            put(&mut bytes, TOC_START + i * 16, 5); // name "a"
        }
        bytes[TOC_START + n as usize * 16..TOC_START + n as usize * 16 + names.len()]
            .copy_from_slice(names);

        // Both orders are plausible from the header fields alone.
        let be = RpfHeader::parse_in_order(&bytes, RpfVersion::Rpf2, ByteOrder::BigEndian).unwrap();
        assert_eq!(be.entry_count, 256);
        assert_eq!(be.toc_size, 0x1400);
        let header = RpfHeader::parse(&bytes).unwrap();
        assert_eq!(header.order, ByteOrder::BigEndian); // first guess only

        let arc = RpfArchive::parse(&bytes).unwrap();
        assert_eq!(arc.header().order, ByteOrder::LittleEndian);
        assert_eq!(arc.entries().len(), n as usize);
        assert_eq!(arc.root().name, "root");
        let files = arc.files();
        assert_eq!(files.len(), n as usize - 1);
        assert_eq!(files[0].path, "a");
        assert_eq!(arc.find("a"), Some(1));
        assert!(arc.find("root").is_none()); // directories are not files
        arc.validate_extents(bytes.len() as u64).unwrap();
    }

    #[test]
    fn rejects_directory_chains_deeper_than_the_limit() {
        // 63 nested directories plus a file: the file sits 64 levels below
        // the root, which is the allowed maximum.
        let shallow_dirs = vec!["d"; 63].join("/");
        let ok_path = format!("{shallow_dirs}/f.bin");
        let ok_bytes = rpf2_archive(&[(ok_path.as_str(), b"x")]);
        let arc = RpfArchive::parse(&ok_bytes).unwrap();
        assert_eq!(arc.files()[0].path.split('/').count(), 64);
        assert_eq!(arc.read_path(&ok_path).unwrap(), b"x");

        // 64 nested directories put the file 65 levels below the root.
        let deep_path = format!("{}/f.bin", vec!["d"; 64].join("/"));
        let deep_bytes = rpf2_archive(&[(deep_path.as_str(), b"x")]);
        let err = RpfArchive::parse(&deep_bytes).unwrap_err().to_string();
        assert!(
            err.contains("is nested 65 levels deep from the root; the limit is 64"),
            "{err}"
        );
    }
}
