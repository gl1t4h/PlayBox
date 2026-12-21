//! PS3 SELF (Signed ELF) wrapper parser and segment decryptor.
//!
//! Reads the plaintext SCE header, extended header, embedded ELF header,
//! program headers, section headers and segment-info table. For retail SELFs
//! it decrypts the metadata-info block (AES-256-CBC with the APP loader
//! ERK/RIV), decrypts the metadata headers (AES-128-CTR), then decrypts
//! AES-128-CTR segment payloads and optionally inflates zlib-compressed
//! segments. Debug SELF (key revision `0x8000`) has no metadata and stores
//! plaintext segments, optionally zlib-compressed.
//!
//! Only the published APP loader key for self type 4 (`APP`) and key
//! revision `0x0001` is built in. Other self types or key revisions fail
//! loud with an unsupported error. The published ERK/RIV are loader format
//! constants (RPCS3 `Crypto/key_vault.cpp`, scetool `keys.h`, psdevwiki),
//! not per-game keys.
//!
//! Layout references: psdevwiki "Certified File" and "SELF - SPRX", and
//! scetool's `sce.h` (`sce_header_t`, `self_header_t`, `section_info_t`,
//! `metadata_info_t`, `metadata_header_t`, `metadata_section_header_t`).
//!
//! | Offset | Size | Field |
//! |---|---|---|
//! | 0x00 | 4 | magic `SCE\0` (`0x53434500`) |
//! | 0x04 | 4 | version (2 for PS3) |
//! | 0x08 | 2 | key revision / attribute |
//! | 0x0A | 2 | header type (1 = SELF) |
//! | 0x0C | 4 | metadata offset |
//! | 0x10 | 8 | header length |
//! | 0x18 | 8 | data length |
//! | 0x20 | 0x50 | extended header (offsets are absolute file offsets) |
//!
//! Metadata starts at `0x20 + metadata_offset`: a 64-byte encrypted
//! `metadata_info` (16-byte AES-128 key, zero padding, 16-byte counter IV,
//! zero padding) followed by AES-128-CTR-encrypted metadata headers up to
//! `header_len`. The decrypted metadata header names `section_count` 48-byte
//! section entries and `key_count` 16-byte key/IV entries after them. A
//! program section (`section_type == 2`) maps to program header
//! `program_idx`; `encrypted == 3` selects AES-128-CTR with key/IV entries
//! `key_idx`/`iv_idx`, and `compressed == 2` marks a zlib stream.

use crate::crypto::{Aes128, Aes256};
use crate::elf::{
    parse_phdrs, parse_shdrs, ElfHeader, ProgramHeader, SectionHeader, PT_LOAD,
};
use crate::inflate::inflate_zlib;
use crate::{Error, Result};

pub const SCE_MAGIC: u32 = 0x5343_4500; // "SCE\0"
pub const SCE_VERSION_PS3: u32 = 2;
pub const HEADER_TYPE_SELF: u16 = 1;
pub const SELF_EXT_VERSION_PS3: u64 = 3;
pub const KEY_REVISION_DEBUG: u16 = 0x8000;

/// Self type value for normal applications in the application-info header.
pub const SELF_TYPE_APP: u32 = 4;
/// Self type value for NPDRM content (not supported: no NPDRM keys built in).
pub const SELF_TYPE_NPDRM: u32 = 8;
/// Key revision supported by the built-in APP loader keys.
pub const APP_KEY_REVISION: u16 = 0x0001;

/// Published PS3 APP loader ERK for key revision `0x0001` (RPCS3
/// `Crypto/key_vault.cpp`, scetool, psdevwiki).
pub const APP_KEY_REVISION_1_ERK: [u8; 32] = [
    0x79, 0x48, 0x18, 0x39, 0xC4, 0x06, 0xA6, 0x32, 0xBD, 0xB4, 0xAC, 0x09, 0x3D, 0x73, 0xD9,
    0x9A, 0xE1, 0x58, 0x7F, 0x24, 0xCE, 0x7E, 0x69, 0x19, 0x2C, 0x1C, 0xD0, 0x01, 0x02, 0x74,
    0xA8, 0xAB,
];
/// Published PS3 APP loader RIV for key revision `0x0001`.
pub const APP_KEY_REVISION_1_RIV: [u8; 16] = [
    0x6F, 0x0F, 0x25, 0xE1, 0xC8, 0xC4, 0xB7, 0xAE, 0x70, 0xDF, 0x96, 0x8B, 0x04, 0x52, 0x1D,
    0xDA,
];

pub const METADATA_SECTION_TYPE_PROGRAM: u32 = 2;
pub const METADATA_ENCRYPTION_PLAINTEXT: u32 = 1;
pub const METADATA_ENCRYPTION_ENCRYPTED: u32 = 3;
pub const METADATA_COMPRESSION_PLAIN: u32 = 1;
pub const METADATA_COMPRESSION_ZLIB: u32 = 2;

/// Upper bound for one inflated segment payload (matches the PPE loader's
/// total memory limit; a larger segment cannot be loaded anyway).
pub const MAX_DECOMPRESSED_SEGMENT_BYTES: u64 = 256 * 1024 * 1024;

fn slice<'a>(b: &'a [u8], off: usize, len: usize) -> Result<&'a [u8]> {
    b.get(off..off.checked_add(len).ok_or_else(|| Error::Format("SELF offset overflow".into()))?)
        .ok_or_else(|| {
            Error::Format(format!(
                "SELF truncated: need {len} bytes at {off:#x}, have {:#x}",
                b.len()
            ))
        })
}

fn be16(b: &[u8], o: usize) -> Result<u16> {
    let s = slice(b, o, 2)?;
    Ok(u16::from_be_bytes([s[0], s[1]]))
}

fn be32(b: &[u8], o: usize) -> Result<u32> {
    let s = slice(b, o, 4)?;
    Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn be64(b: &[u8], o: usize) -> Result<u64> {
    let s = slice(b, o, 8)?;
    Ok(u64::from_be_bytes(s.try_into().unwrap()))
}

#[derive(Debug, Clone)]
pub struct SceHeader {
    pub magic: u32,
    pub version: u32,
    pub key_revision: u16,
    pub header_type: u16,
    pub metadata_offset: u32,
    pub header_len: u64,
    pub data_len: u64,
}

#[derive(Debug, Clone)]
pub struct SelfHeader {
    pub header_type: u64,
    pub app_info_offset: u64,
    pub elf_offset: u64,
    pub phdr_offset: u64,
    pub shdr_offset: u64,
    pub segment_info_offset: u64,
    pub sce_version_offset: u64,
    pub control_info_offset: u64,
    pub control_info_size: u64,
    pub padding: u64,
}

/// Application-info header pointed to by `SelfHeader::app_info_offset`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppInfo {
    pub auth_id: u64,
    pub vendor_id: u32,
    pub self_type: u32,
    pub version: u64,
    pub padding: u64,
}

impl AppInfo {
    pub fn type_name(self_type: u32) -> &'static str {
        match self_type {
            SELF_TYPE_APP => "APP",
            SELF_TYPE_NPDRM => "NPDRM",
            0 => "none",
            _ => "other",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SegmentInfo {
    pub offset: u64,
    pub size: u64,
    pub compression: u32,
    pub unknown: u32,
    pub encryption: u64,
}

impl SegmentInfo {
    pub fn compression_name(&self) -> &'static str {
        match self.compression {
            METADATA_COMPRESSION_PLAIN => "plain",
            METADATA_COMPRESSION_ZLIB => "zlib",
            _ => "unknown",
        }
    }

    pub fn encryption_name(&self) -> &'static str {
        match self.encryption {
            0 => "unrequested (plaintext)",
            1 => "completed (encrypted)",
            2 => "requested",
            _ => "unknown",
        }
    }
}

/// Decrypted 64-byte `metadata_info` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataInfo {
    pub key: [u8; 16],
    pub key_pad: [u8; 16],
    pub iv: [u8; 16],
    pub iv_pad: [u8; 16],
}

/// Decrypted 32-byte metadata header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataHeader {
    pub signature_input_length: u64,
    pub unknown1: u32,
    pub section_count: u32,
    pub key_count: u32,
    pub opt_header_size: u32,
    pub unknown2: u32,
    pub unknown3: u32,
}

/// One decrypted 48-byte metadata section header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataSection {
    pub data_offset: u64,
    pub data_size: u64,
    pub section_type: u32,
    pub program_idx: u32,
    pub hashed: u32,
    pub sha1_idx: u32,
    pub encrypted: u32,
    pub key_idx: u32,
    pub iv_idx: u32,
    pub compressed: u32,
}

impl MetadataSection {
    pub fn is_program(&self) -> bool {
        self.section_type == METADATA_SECTION_TYPE_PROGRAM
    }

    pub fn encryption_name(&self) -> &'static str {
        match self.encrypted {
            METADATA_ENCRYPTION_PLAINTEXT => "plain",
            METADATA_ENCRYPTION_ENCRYPTED => "encrypted",
            _ => "unknown",
        }
    }

    pub fn compression_name(&self) -> &'static str {
        match self.compressed {
            METADATA_COMPRESSION_PLAIN => "plain",
            METADATA_COMPRESSION_ZLIB => "zlib",
            _ => "unknown",
        }
    }
}

/// Decrypted SELF metadata: info block, header, section entries and the
/// shared table of 16-byte keys/counters.
#[derive(Debug, Clone)]
pub struct SelfMetadata {
    pub info: MetadataInfo,
    pub header: MetadataHeader,
    pub sections: Vec<MetadataSection>,
    pub keys: Vec<[u8; 16]>,
}

/// Decrypted and decompressed SELF payload.
#[derive(Debug, Clone)]
pub struct SelfPayload {
    /// `Some` for a retail SELF with decrypted metadata; `None` for a debug
    /// SELF (key revision `0x8000`) with plaintext segment storage.
    pub metadata: Option<SelfMetadata>,
    /// Segment bytes indexed like `SelfFile::phdrs`. Program sections fill
    /// the matching index; program headers without stored data have an empty
    /// vector.
    pub segments: Vec<Vec<u8>>,
    /// Program sections decrypted with AES-128-CTR.
    pub encrypted_segments_decrypted: usize,
    /// Program sections inflated from zlib.
    pub compressed_segments_inflated: usize,
}

#[derive(Debug, Clone)]
pub struct SelfFile {
    pub sce: SceHeader,
    pub header: SelfHeader,
    pub app_info: Option<AppInfo>,
    pub elf: Option<ElfHeader>,
    pub phdrs: Vec<ProgramHeader>,
    pub shdrs: Vec<SectionHeader>,
    pub segments: Vec<SegmentInfo>,
    pub notes: Vec<String>,
}

impl SelfFile {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 0x70 {
            return Err(Error::Format(format!(
                "SELF header truncated: {} bytes, need at least 0x70",
                data.len()
            )));
        }
        let magic = be32(data, 0)?;
        if magic != SCE_MAGIC {
            return Err(Error::Format(format!(
                "not a SELF: magic {magic:#010x} (expected 0x53434500 \"SCE\\0\")"
            )));
        }
        let version = be32(data, 4)?;
        if version != SCE_VERSION_PS3 {
            return Err(Error::Unsupported(format!(
                "SCE header version {version} is not PS3 SELF version 2"
            )));
        }
        let sce = SceHeader {
            magic,
            version,
            key_revision: be16(data, 8)?,
            header_type: be16(data, 10)?,
            metadata_offset: be32(data, 12)?,
            header_len: be64(data, 16)?,
            data_len: be64(data, 24)?,
        };
        if sce.header_type != HEADER_TYPE_SELF {
            return Err(Error::Format(format!(
                "SCE header type {} is not SELF (1)",
                sce.header_type
            )));
        }
        let header = SelfHeader {
            header_type: be64(data, 0x20)?,
            app_info_offset: be64(data, 0x28)?,
            elf_offset: be64(data, 0x30)?,
            phdr_offset: be64(data, 0x38)?,
            shdr_offset: be64(data, 0x40)?,
            segment_info_offset: be64(data, 0x48)?,
            sce_version_offset: be64(data, 0x50)?,
            control_info_offset: be64(data, 0x58)?,
            control_info_size: be64(data, 0x60)?,
            padding: be64(data, 0x68)?,
        };
        let mut notes = Vec::new();
        if header.header_type != SELF_EXT_VERSION_PS3 {
            notes.push(format!(
                "extended header version {} (expected 3 for PS3)",
                header.header_type
            ));
        }
        let app_info = if header.app_info_offset == 0 {
            None
        } else {
            let off = usize::try_from(header.app_info_offset)
                .map_err(|_| Error::Format("SELF application-info offset too large".into()))?;
            let _ = slice(data, off, 0x20)?;
            Some(AppInfo {
                auth_id: be64(data, off)?,
                vendor_id: be32(data, off + 8)?,
                self_type: be32(data, off + 12)?,
                version: be64(data, off + 16)?,
                padding: be64(data, off + 24)?,
            })
        };
        let elf_off = usize::try_from(header.elf_offset)
            .map_err(|_| Error::Format("SELF ELF offset too large".into()))?;
        if elf_off
            .checked_add(64)
            .map_or(true, |end| end > data.len())
        {
            return Err(Error::Format(format!(
                "SELF ELF header at {:#x} is outside the file ({:#x} bytes)",
                header.elf_offset,
                data.len()
            )));
        }
        let elf = Some(ElfHeader::parse(&data[elf_off..])?);
        let mut phdrs = Vec::new();
        let mut segments = Vec::new();
        if let Some(eh) = &elf {
            let phnum = eh.e_phnum as usize;
            if phnum > 0 {
                phdrs = parse_phdrs(data, eh, header.phdr_offset, data.len())?;
                let si_off = usize::try_from(header.segment_info_offset)
                    .map_err(|_| Error::Format("SELF segment info offset too large".into()))?;
                let si_end = phnum
                    .checked_mul(32)
                    .and_then(|n| n.checked_add(si_off))
                    .ok_or_else(|| Error::Format("SELF segment info table size overflow".into()))?;
                if si_end > data.len() {
                    return Err(Error::Format(format!(
                        "SELF segment info table ({phnum} entries at {si_off:#x}) is outside the file ({:#x} bytes)",
                        data.len()
                    )));
                }
                for i in 0..phnum {
                    let o = si_off + i * 32;
                    segments.push(SegmentInfo {
                        offset: be64(data, o)?,
                        size: be64(data, o + 8)?,
                        compression: be32(data, o + 16)?,
                        unknown: be32(data, o + 20)?,
                        encryption: be64(data, o + 24)?,
                    });
                }
            }
        }
        // In a retail SELF the embedded ELF's file offsets are relative to
        // the end of the SELF header (SELF offset = header_len + ELF offset),
        // so section-string-table offsets resolve against header_len.
        let shdrs = match &elf {
            Some(eh) if eh.e_shnum > 0 && header.shdr_offset != 0 => {
                match parse_shdrs(data, eh, header.shdr_offset, sce.header_len, data.len()) {
                    Ok(s) => s,
                    Err(e) => {
                        notes.push(format!("section headers not parsed: {e}"));
                        Vec::new()
                    }
                }
            }
            _ => Vec::new(),
        };
        Ok(SelfFile {
            sce,
            header,
            app_info,
            elf,
            phdrs,
            shdrs,
            segments,
            notes,
        })
    }

    /// True when the wrapper marks payload segments as encrypted (retail SELF).
    pub fn is_encrypted(&self) -> bool {
        self.sce.key_revision != KEY_REVISION_DEBUG
            && self.segments.iter().any(|s| s.encryption != 0)
    }

    pub fn is_compressed(&self) -> bool {
        self.segments.iter().any(|s| s.compression == 2)
    }

    /// True when every segment is stored plain and unencrypted, so the ELF
    /// payload can be read without decryption or decompression.
    pub fn payload_is_plaintext(&self) -> bool {
        !self.is_encrypted() && !self.is_compressed()
    }

    /// Loader keys for this SELF. Only the public APP key revision `0x0001`
    /// is built in; any other self type or revision fails loudly.
    pub fn loader_keys(&self) -> Result<(&'static [u8; 32], &'static [u8; 16])> {
        let Some(app) = &self.app_info else {
            return Err(Error::Format(
                "SELF has no application-info header; cannot select loader keys".into(),
            ));
        };
        match (app.self_type, self.sce.key_revision) {
            (SELF_TYPE_APP, APP_KEY_REVISION) => {
                Ok((&APP_KEY_REVISION_1_ERK, &APP_KEY_REVISION_1_RIV))
            }
            _ => Err(Error::Unsupported(format!(
                "SELF loader keys are built in only for self type APP (4), key revision 0x0001; this file has self type {} ({}) and key revision {:#06x}",
                app.self_type,
                AppInfo::type_name(app.self_type),
                self.sce.key_revision
            ))),
        }
    }

    /// Decrypt and parse the SELF metadata (metadata-info block, metadata
    /// header, section headers and key table). Not valid for debug SELF.
    pub fn decrypt_metadata(&self, data: &[u8]) -> Result<SelfMetadata> {
        if self.sce.key_revision == KEY_REVISION_DEBUG {
            return Err(Error::Unsupported(
                "debug SELF (key revision 0x8000) has no encrypted metadata".into(),
            ));
        }
        let (erk, riv) = self.loader_keys()?;
        let header_len = usize::try_from(self.sce.header_len)
            .map_err(|_| Error::Format("SELF header length does not fit in memory".into()))?;
        if header_len > data.len() {
            return Err(Error::Format(format!(
                "SELF header length {:#x} exceeds file size {:#x}",
                self.sce.header_len,
                data.len()
            )));
        }
        let info_off = 0x20usize
            .checked_add(
                usize::try_from(self.sce.metadata_offset)
                    .map_err(|_| Error::Format("SELF metadata offset too large".into()))?,
            )
            .ok_or_else(|| Error::Format("SELF metadata offset overflow".into()))?;
        let headers_off = info_off
            .checked_add(0x40)
            .ok_or_else(|| Error::Format("SELF metadata offset overflow".into()))?;
        if headers_off > header_len {
            return Err(Error::Format(format!(
                "SELF metadata info at {info_off:#x}..{headers_off:#x} does not fit before header length {header_len:#x}"
            )));
        }
        let mut info_bytes = slice(data, info_off, 0x40)?.to_vec();
        Aes256::new(erk).decrypt_cbc(riv, &mut info_bytes);
        let info = MetadataInfo {
            key: info_bytes[0..16].try_into().unwrap(),
            key_pad: info_bytes[16..32].try_into().unwrap(),
            iv: info_bytes[32..48].try_into().unwrap(),
            iv_pad: info_bytes[48..64].try_into().unwrap(),
        };
        if info.key_pad.iter().any(|&b| b != 0) || info.iv_pad.iter().any(|&b| b != 0) {
            return Err(Error::Format(
                "SELF metadata info did not decrypt: key/IV padding is not zero (wrong loader keys or corrupted SELF)".into(),
            ));
        }
        let mut headers = data[headers_off..header_len].to_vec();
        Aes128::new(&info.key).ctr_apply(&info.iv, &mut headers);
        if headers.len() < 0x20 {
            return Err(Error::Format(format!(
                "SELF metadata headers are truncated: {} bytes, need at least 0x20",
                headers.len()
            )));
        }
        let header = MetadataHeader {
            signature_input_length: be64(&headers, 0)?,
            unknown1: be32(&headers, 8)?,
            section_count: be32(&headers, 12)?,
            key_count: be32(&headers, 16)?,
            opt_header_size: be32(&headers, 20)?,
            unknown2: be32(&headers, 24)?,
            unknown3: be32(&headers, 28)?,
        };
        let section_count = header.section_count as usize;
        let key_count = header.key_count as usize;
        let sections_len = section_count
            .checked_mul(0x30)
            .ok_or_else(|| Error::Format("SELF metadata section table size overflow".into()))?;
        let keys_off = 0x20usize
            .checked_add(sections_len)
            .ok_or_else(|| Error::Format("SELF metadata section table size overflow".into()))?;
        let keys_len = key_count
            .checked_mul(16)
            .ok_or_else(|| Error::Format("SELF metadata key table size overflow".into()))?;
        let keys_end = keys_off
            .checked_add(keys_len)
            .ok_or_else(|| Error::Format("SELF metadata key table size overflow".into()))?;
        if keys_end > headers.len() {
            return Err(Error::Format(format!(
                "SELF metadata needs {section_count} section header(s) and {key_count} key(s) ({keys_end:#x} bytes), but only {:#x} header bytes are available",
                headers.len()
            )));
        }
        let mut sections = Vec::with_capacity(section_count);
        for i in 0..section_count {
            let o = 0x20 + i * 0x30;
            sections.push(MetadataSection {
                data_offset: be64(&headers, o)?,
                data_size: be64(&headers, o + 8)?,
                section_type: be32(&headers, o + 16)?,
                program_idx: be32(&headers, o + 20)?,
                hashed: be32(&headers, o + 24)?,
                sha1_idx: be32(&headers, o + 28)?,
                encrypted: be32(&headers, o + 32)?,
                key_idx: be32(&headers, o + 36)?,
                iv_idx: be32(&headers, o + 40)?,
                compressed: be32(&headers, o + 44)?,
            });
        }
        let mut keys = Vec::with_capacity(key_count);
        for i in 0..key_count {
            let o = keys_off + i * 16;
            keys.push(headers[o..o + 16].try_into().unwrap());
        }
        for (i, sec) in sections.iter().enumerate() {
            let end = sec.data_offset.checked_add(sec.data_size).ok_or_else(|| {
                Error::Format(format!("SELF metadata section #{i}: data range overflow"))
            })?;
            if end > data.len() as u64 {
                return Err(Error::Format(format!(
                    "SELF metadata section #{i}: data {:#x}..{end:#x} exceeds file size {:#x}",
                    sec.data_offset,
                    data.len()
                )));
            }
            if sec.encrypted == METADATA_ENCRYPTION_ENCRYPTED {
                if sec.key_idx as usize >= keys.len() {
                    return Err(Error::Format(format!(
                        "SELF metadata section #{i}: key index {} is out of range (key_count {})",
                        sec.key_idx,
                        keys.len()
                    )));
                }
                if sec.iv_idx as usize >= keys.len() {
                    return Err(Error::Format(format!(
                        "SELF metadata section #{i}: IV index {} is out of range (key_count {})",
                        sec.iv_idx,
                        keys.len()
                    )));
                }
            }
        }
        Ok(SelfMetadata {
            info,
            header,
            sections,
            keys,
        })
    }

    /// Decrypt, decompress and return the payload bytes for every program
    /// header. Debug SELF segments are copied from the segment-info table
    /// (inflating zlib when needed); retail SELF segments come from the
    /// decrypted metadata program sections.
    pub fn load_payload(&self, data: &[u8]) -> Result<SelfPayload> {
        if self.elf.is_none() {
            return Err(Error::Format("SELF has no embedded ELF header".into()));
        }
        if self.sce.key_revision == KEY_REVISION_DEBUG {
            let mut segments = Vec::with_capacity(self.phdrs.len());
            let mut compressed_inflated = 0usize;
            for (i, ph) in self.phdrs.iter().enumerate() {
                let seg = self.segments.get(i).ok_or_else(|| {
                    Error::Format(format!(
                        "SELF program header #{i} has no segment-info entry"
                    ))
                })?;
                let off = usize::try_from(seg.offset).map_err(|_| {
                    Error::Format(format!("SELF segment #{i}: offset does not fit in memory"))
                })?;
                let len = usize::try_from(seg.size).map_err(|_| {
                    Error::Format(format!("SELF segment #{i}: size does not fit in memory"))
                })?;
                let raw = slice(data, off, len).map_err(|_| {
                    let end = off.saturating_add(len);
                    Error::Format(format!(
                        "SELF segment #{i}: data {off:#x}..{end:#x} exceeds file size {:#x}",
                        data.len()
                    ))
                })?;
                let buf = match seg.compression {
                    METADATA_COMPRESSION_PLAIN => {
                        if seg.size < ph.p_filesz {
                            return Err(Error::Format(format!(
                                "SELF segment #{i}: stored size {:#x} is smaller than p_filesz {:#x}",
                                seg.size, ph.p_filesz
                            )));
                        }
                        raw.to_vec()
                    }
                    METADATA_COMPRESSION_ZLIB => {
                        let inflated = inflate_segment(i, raw, ph.p_filesz)?;
                        compressed_inflated += 1;
                        inflated
                    }
                    other => {
                        return Err(Error::Unsupported(format!(
                            "SELF segment #{i}: compression method {other} is not supported (expected 1 plain or 2 zlib)"
                        )));
                    }
                };
                segments.push(buf);
            }
            return Ok(SelfPayload {
                metadata: None,
                segments,
                encrypted_segments_decrypted: 0,
                compressed_segments_inflated: compressed_inflated,
            });
        }

        let metadata = self.decrypt_metadata(data)?;
        let mut segments = vec![Vec::new(); self.phdrs.len()];
        let mut seen = vec![false; self.phdrs.len()];
        let mut encrypted_decrypted = 0usize;
        let mut compressed_inflated = 0usize;
        for (si, sec) in metadata.sections.iter().enumerate() {
            if !sec.is_program() {
                continue;
            }
            let idx = usize::try_from(sec.program_idx).map_err(|_| {
                Error::Format(format!(
                    "SELF metadata section #{si}: program index {} too large",
                    sec.program_idx
                ))
            })?;
            if idx >= self.phdrs.len() {
                return Err(Error::Format(format!(
                    "SELF metadata section #{si}: program index {} is out of range (program header count {})",
                    sec.program_idx,
                    self.phdrs.len()
                )));
            }
            if seen[idx] {
                return Err(Error::Format(format!(
                    "SELF metadata has more than one program section for program header #{idx}"
                )));
            }
            seen[idx] = true;
            let ph = &self.phdrs[idx];
            let start = usize::try_from(sec.data_offset).map_err(|_| {
                Error::Format(format!(
                    "SELF metadata section #{si}: data offset does not fit in memory"
                ))
            })?;
            let size = usize::try_from(sec.data_size).map_err(|_| {
                Error::Format(format!(
                    "SELF metadata section #{si}: data size does not fit in memory"
                ))
            })?;
            let mut buf = slice(data, start, size)
                .map_err(|_| {
                    let end = start.saturating_add(size);
                    Error::Format(format!(
                        "SELF metadata section #{si} (program #{idx}): data {start:#x}..{end:#x} exceeds file size {:#x}",
                        data.len()
                    ))
                })?
                .to_vec();
            if sec.encrypted == METADATA_ENCRYPTION_ENCRYPTED {
                let key = &metadata.keys[sec.key_idx as usize];
                let iv = &metadata.keys[sec.iv_idx as usize];
                Aes128::new(key).ctr_apply(iv, &mut buf);
                encrypted_decrypted += 1;
            } else if sec.encrypted != METADATA_ENCRYPTION_PLAINTEXT {
                return Err(Error::Format(format!(
                    "SELF metadata section #{si} (program #{idx}): unknown encryption flag {} (expected 1 plain or 3 encrypted)",
                    sec.encrypted
                )));
            }
            match sec.compressed {
                METADATA_COMPRESSION_PLAIN => {
                    if ph.p_type == PT_LOAD && (buf.len() as u64) < ph.p_filesz {
                        return Err(Error::Format(format!(
                            "SELF segment #{idx}: stored size {:#x} is smaller than p_filesz {:#x}",
                            buf.len(),
                            ph.p_filesz
                        )));
                    }
                }
                METADATA_COMPRESSION_ZLIB => {
                    buf = inflate_segment(idx, &buf, ph.p_filesz)?;
                    compressed_inflated += 1;
                }
                other => {
                    return Err(Error::Unsupported(format!(
                        "SELF metadata section #{si} (program #{idx}): compression method {other} is not supported (expected 1 plain or 2 zlib)"
                    )));
                }
            }
            segments[idx] = buf;
        }
        for (i, ph) in self.phdrs.iter().enumerate() {
            if ph.p_type == PT_LOAD && !seen[i] && ph.p_filesz > 0 {
                return Err(Error::Format(format!(
                    "SELF metadata has no program section for PT_LOAD program header #{i} ({:#x} bytes)",
                    ph.p_filesz
                )));
            }
        }
        Ok(SelfPayload {
            metadata: Some(metadata),
            segments,
            encrypted_segments_decrypted: encrypted_decrypted,
            compressed_segments_inflated: compressed_inflated,
        })
    }
}

fn inflate_segment(index: usize, data: &[u8], expected_size: u64) -> Result<Vec<u8>> {
    if expected_size > MAX_DECOMPRESSED_SEGMENT_BYTES {
        return Err(Error::Unsupported(format!(
            "SELF segment #{index}: decompressed size {expected_size:#x} exceeds the {MAX_DECOMPRESSED_SEGMENT_BYTES:#x}-byte limit"
        )));
    }
    let expected = usize::try_from(expected_size)
        .map_err(|_| Error::Format(format!("SELF segment #{index}: p_filesz does not fit in memory")))?;
    let inflated = inflate_zlib(data, expected).map_err(|e| {
        Error::Format(format!(
            "SELF segment #{index}: zlib decompression failed: {e}"
        ))
    })?;
    if inflated.len() != expected {
        return Err(Error::Format(format!(
            "SELF segment #{index}: zlib data inflated to {:#x} bytes, expected p_filesz {:#x}",
            inflated.len(),
            expected
        )));
    }
    Ok(inflated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::elf::{EM_PPC64, ET_EXEC, PT_LOAD};
    use crate::test_support::{
        hello_elf, wrap_compressed_plain_self, wrap_encrypted_self, wrap_plain_self,
    };

    fn minimal_self(key_revision: u16, encryption: u64) -> Vec<u8> {
        let mut b = vec![0u8; 0x200];
        // SCE header
        b[0..4].copy_from_slice(&SCE_MAGIC.to_be_bytes());
        b[4..8].copy_from_slice(&2u32.to_be_bytes());
        b[8..10].copy_from_slice(&key_revision.to_be_bytes());
        b[10..12].copy_from_slice(&HEADER_TYPE_SELF.to_be_bytes());
        b[12..16].copy_from_slice(&0x200u32.to_be_bytes());
        b[16..24].copy_from_slice(&0x200u64.to_be_bytes());
        b[24..32].copy_from_slice(&0x100u64.to_be_bytes());
        // Extended header
        b[0x20..0x28].copy_from_slice(&SELF_EXT_VERSION_PS3.to_be_bytes());
        b[0x28..0x30].copy_from_slice(&0x70u64.to_be_bytes());
        b[0x30..0x38].copy_from_slice(&0x90u64.to_be_bytes());
        b[0x38..0x40].copy_from_slice(&0xd0u64.to_be_bytes());
        b[0x48..0x50].copy_from_slice(&0x110u64.to_be_bytes());
        // ELF header at 0x90
        let e = 0x90;
        b[e..e + 4].copy_from_slice(b"\x7fELF");
        b[e + 4] = 2;
        b[e + 5] = 2;
        b[e + 6] = 1;
        b[e + 16..e + 18].copy_from_slice(&ET_EXEC.to_be_bytes());
        b[e + 18..e + 20].copy_from_slice(&EM_PPC64.to_be_bytes());
        b[e + 20..e + 24].copy_from_slice(&1u32.to_be_bytes());
        b[e + 24..e + 32].copy_from_slice(&0x10000u64.to_be_bytes());
        b[e + 32..e + 40].copy_from_slice(&0x40u64.to_be_bytes());
        b[e + 52..e + 54].copy_from_slice(&64u16.to_be_bytes());
        b[e + 54..e + 56].copy_from_slice(&56u16.to_be_bytes());
        b[e + 56..e + 58].copy_from_slice(&1u16.to_be_bytes());
        b[e + 58..e + 60].copy_from_slice(&64u16.to_be_bytes());
        // Program header at 0xd0
        let p = 0xd0;
        b[p..p + 4].copy_from_slice(&PT_LOAD.to_be_bytes());
        b[p + 4..p + 8].copy_from_slice(&5u32.to_be_bytes());
        b[p + 32..p + 40].copy_from_slice(&0x100u64.to_be_bytes());
        b[p + 40..p + 48].copy_from_slice(&0x100u64.to_be_bytes());
        // Segment info at 0x110
        let s = 0x110;
        b[s..s + 8].copy_from_slice(&0x180u64.to_be_bytes());
        b[s + 8..s + 16].copy_from_slice(&0x100u64.to_be_bytes());
        b[s + 16..s + 20].copy_from_slice(&1u32.to_be_bytes());
        b[s + 24..s + 32].copy_from_slice(&encryption.to_be_bytes());
        b
    }

    #[test]
    fn parses_plaintext_self() {
        let s = SelfFile::parse(&minimal_self(KEY_REVISION_DEBUG, 0)).unwrap();
        assert_eq!(s.sce.version, 2);
        assert_eq!(s.sce.key_revision, KEY_REVISION_DEBUG);
        assert_eq!(s.header.header_type, 3);
        assert_eq!(s.elf.as_ref().unwrap().e_machine, EM_PPC64);
        assert_eq!(s.phdrs.len(), 1);
        assert_eq!(s.segments.len(), 1);
        assert_eq!(s.segments[0].compression_name(), "plain");
        assert!(s.payload_is_plaintext());
        assert!(!s.is_encrypted());
    }

    #[test]
    fn reports_encrypted_segment() {
        let s = SelfFile::parse(&minimal_self(0x0001, 1)).unwrap();
        assert!(s.is_encrypted());
        assert!(!s.payload_is_plaintext());
        assert_eq!(s.segments[0].encryption_name(), "completed (encrypted)");
        // Attribute 0x8000 is the fake/debug key revision: not encrypted.
        let fake = SelfFile::parse(&minimal_self(KEY_REVISION_DEBUG, 1)).unwrap();
        assert!(!fake.is_encrypted());
    }

    #[test]
    fn rejects_non_self_and_truncated() {
        let mut b = minimal_self(KEY_REVISION_DEBUG, 0);
        b[0] = 0;
        assert!(SelfFile::parse(&b).is_err());
        let b = minimal_self(KEY_REVISION_DEBUG, 0);
        assert!(SelfFile::parse(&b[..0x80]).is_err());
    }

    const TEST_META_INFO_OFF: usize = 0x1a0;
    const TEST_META_HEADERS_OFF: usize = 0x1e0;
    const TEST_META_HEADER_LEN: usize = 0x1000;

    fn test_meta_key() -> [u8; 16] {
        std::array::from_fn(|i| 0x10 + i as u8)
    }

    fn test_meta_iv() -> [u8; 16] {
        std::array::from_fn(|i| 0x30 + i as u8)
    }

    /// Re-encrypt the metadata headers after `mutate` edits the plaintext.
    fn mutate_metadata_headers(wrapped: &mut [u8], mutate: impl FnOnce(&mut [u8])) {
        let mut headers = wrapped[TEST_META_HEADERS_OFF..TEST_META_HEADER_LEN].to_vec();
        Aes128::new(&test_meta_key()).ctr_apply(&test_meta_iv(), &mut headers);
        mutate(&mut headers);
        Aes128::new(&test_meta_key()).ctr_apply(&test_meta_iv(), &mut headers);
        wrapped[TEST_META_HEADERS_OFF..TEST_META_HEADER_LEN].copy_from_slice(&headers);
    }

    #[test]
    fn decrypts_metadata_and_encrypted_segments_with_or_without_zlib() {
        let elf = hello_elf(b"encrypted self\n", 3);
        let p_offset = u64::from_be_bytes(elf[72..80].try_into().unwrap()) as usize;
        let filesz = u64::from_be_bytes(elf[96..104].try_into().unwrap()) as usize;
        let original = &elf[p_offset..p_offset + filesz];
        for compress in [false, true] {
            let wrapped = wrap_encrypted_self(&elf, compress);
            let s = SelfFile::parse(&wrapped).unwrap();
            assert!(s.is_encrypted());
            assert!(!s.payload_is_plaintext());
            let app = s.app_info.as_ref().unwrap();
            assert_eq!(app.self_type, SELF_TYPE_APP);
            assert_eq!(AppInfo::type_name(app.self_type), "APP");

            let payload = s.load_payload(&wrapped).unwrap();
            let meta = payload.metadata.as_ref().unwrap();
            assert_eq!(meta.header.section_count, 1);
            assert_eq!(meta.header.key_count, 2);
            assert_eq!(meta.sections.len(), 1);
            assert_eq!(meta.keys.len(), 2);
            assert_eq!(meta.sections[0].encrypted, METADATA_ENCRYPTION_ENCRYPTED);
            assert_eq!(
                meta.sections[0].compressed,
                if compress {
                    METADATA_COMPRESSION_ZLIB
                } else {
                    METADATA_COMPRESSION_PLAIN
                }
            );
            assert_eq!(payload.encrypted_segments_decrypted, 1);
            assert_eq!(payload.compressed_segments_inflated, usize::from(compress));
            assert_eq!(payload.segments.len(), 1);
            assert_eq!(payload.segments[0], original);
        }
    }

    #[test]
    fn corrupt_metadata_info_fails_loudly() {
        let elf = hello_elf(b"x", 0);
        let mut wrapped = wrap_encrypted_self(&elf, false);
        // Flip a byte in the ciphertext block that decrypts to key_pad.
        wrapped[TEST_META_INFO_OFF + 16] ^= 0x01;
        let s = SelfFile::parse(&wrapped).unwrap();
        let err = s.load_payload(&wrapped).unwrap_err();
        assert!(matches!(err, Error::Format(_)), "{err}");
        assert!(err.to_string().contains("metadata info did not decrypt"), "{err}");
    }

    #[test]
    fn rejects_invalid_metadata_section_fields_loudly() {
        let elf = hello_elf(b"x", 0);

        // key_idx = 2 with key_count = 2.
        let mut wrapped = wrap_encrypted_self(&elf, false);
        mutate_metadata_headers(&mut wrapped, |h| {
            h[0x20 + 36..0x20 + 40].copy_from_slice(&2u32.to_be_bytes());
        });
        let err = SelfFile::parse(&wrapped)
            .unwrap()
            .load_payload(&wrapped)
            .unwrap_err()
            .to_string();
        assert!(err.contains("key index 2 is out of range"), "{err}");

        // program_idx out of range.
        let mut wrapped = wrap_encrypted_self(&elf, false);
        mutate_metadata_headers(&mut wrapped, |h| {
            h[0x20 + 20..0x20 + 24].copy_from_slice(&5u32.to_be_bytes());
        });
        let err = SelfFile::parse(&wrapped)
            .unwrap()
            .load_payload(&wrapped)
            .unwrap_err()
            .to_string();
        assert!(err.contains("program index 5 is out of range"), "{err}");

        // Unknown encryption flag.
        let mut wrapped = wrap_encrypted_self(&elf, false);
        mutate_metadata_headers(&mut wrapped, |h| {
            h[0x20 + 32..0x20 + 36].copy_from_slice(&9u32.to_be_bytes());
        });
        let err = SelfFile::parse(&wrapped)
            .unwrap()
            .load_payload(&wrapped)
            .unwrap_err()
            .to_string();
        assert!(err.contains("unknown encryption flag 9"), "{err}");

        // Unknown compression method.
        let mut wrapped = wrap_encrypted_self(&elf, false);
        mutate_metadata_headers(&mut wrapped, |h| {
            h[0x20 + 44..0x20 + 48].copy_from_slice(&9u32.to_be_bytes());
        });
        let err = SelfFile::parse(&wrapped)
            .unwrap()
            .load_payload(&wrapped)
            .unwrap_err()
            .to_string();
        assert!(err.contains("compression method 9"), "{err}");

        // No program section for the PT_LOAD segment.
        let mut wrapped = wrap_encrypted_self(&elf, false);
        mutate_metadata_headers(&mut wrapped, |h| {
            h[0x20 + 16..0x20 + 20].copy_from_slice(&1u32.to_be_bytes());
        });
        let err = SelfFile::parse(&wrapped)
            .unwrap()
            .load_payload(&wrapped)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("no program section for PT_LOAD program header #0"),
            "{err}"
        );

        // Section-count table size past the metadata headers.
        let mut wrapped = wrap_encrypted_self(&elf, false);
        mutate_metadata_headers(&mut wrapped, |h| {
            h[12..16].copy_from_slice(&1000u32.to_be_bytes());
        });
        let err = SelfFile::parse(&wrapped)
            .unwrap()
            .load_payload(&wrapped)
            .unwrap_err()
            .to_string();
        assert!(err.contains("SELF metadata needs 1000 section header(s)"), "{err}");
    }

    #[test]
    fn rejects_zlib_segment_with_wrong_p_filesz() {
        let elf = hello_elf(b"x", 0);
        let mut wrapped = wrap_encrypted_self(&elf, true);
        let filesz = u64::from_be_bytes(wrapped[0xf0..0xf8].try_into().unwrap());
        wrapped[0xf0..0xf8].copy_from_slice(&(filesz + 1).to_be_bytes());
        let s = SelfFile::parse(&wrapped).unwrap();
        let err = s.load_payload(&wrapped).unwrap_err();
        assert!(matches!(err, Error::Format(_)), "{err}");
        assert!(err.to_string().contains("zlib data inflated to"), "{err}");
    }

    #[test]
    fn debug_self_loads_stored_and_compressed_payloads() {
        let elf = hello_elf(b"debug self\n", 0);
        let p_offset = u64::from_be_bytes(elf[72..80].try_into().unwrap()) as usize;
        let filesz = u64::from_be_bytes(elf[96..104].try_into().unwrap()) as usize;
        let original = &elf[p_offset..p_offset + filesz];

        let plain = wrap_plain_self(&elf);
        let s = SelfFile::parse(&plain).unwrap();
        let payload = s.load_payload(&plain).unwrap();
        assert!(payload.metadata.is_none());
        assert_eq!(payload.encrypted_segments_decrypted, 0);
        assert_eq!(payload.compressed_segments_inflated, 0);
        assert_eq!(payload.segments.len(), 1);
        assert_eq!(payload.segments[0], original);

        let compressed = wrap_compressed_plain_self(&elf);
        let s = SelfFile::parse(&compressed).unwrap();
        let payload = s.load_payload(&compressed).unwrap();
        assert!(payload.metadata.is_none());
        assert_eq!(payload.compressed_segments_inflated, 1);
        assert_eq!(payload.segments[0], original);
    }

    #[test]
    fn section_headers_resolve_names_against_header_len() {
        let mut b = minimal_self(KEY_REVISION_DEBUG, 0);
        b.resize(0x386, 0);
        // Extended header shdr offset = SELF offset 0x300.
        b[0x40..0x48].copy_from_slice(&0x300u64.to_be_bytes());
        // ELF header at 0x90: e_shnum = 2, e_shstrndx = 1.
        b[0x90 + 60..0x90 + 62].copy_from_slice(&2u16.to_be_bytes());
        b[0x90 + 62..0x90 + 64].copy_from_slice(&1u16.to_be_bytes());
        // Section 1 at 0x300 + 64: name offset 1, type PROGBITS,
        // sh_offset 0x180 (ELF-relative -> SELF 0x200 + 0x180 = 0x380).
        let s1 = 0x340;
        b[s1..s1 + 4].copy_from_slice(&1u32.to_be_bytes());
        b[s1 + 4..s1 + 8].copy_from_slice(&1u32.to_be_bytes());
        b[s1 + 24..s1 + 32].copy_from_slice(&0x180u64.to_be_bytes());
        b[s1 + 32..s1 + 40].copy_from_slice(&6u64.to_be_bytes());
        b[0x380..0x386].copy_from_slice(b"\0test\0");

        let s = SelfFile::parse(&b).unwrap();
        assert_eq!(s.shdrs.len(), 2);
        assert_eq!(s.shdrs[1].name, "test");
    }

    #[test]
    fn rejects_elf_offset_overflow_without_panicking() {
        let mut b = minimal_self(KEY_REVISION_DEBUG, 0);
        b[0x30..0x38].copy_from_slice(&u64::MAX.to_be_bytes());
        let err = SelfFile::parse(&b).unwrap_err();
        assert!(matches!(err, Error::Format(_)), "{err}");
        assert!(err.to_string().contains("SELF ELF header"), "{err}");
    }

    #[test]
    fn unsupported_self_key_revision_fails_loudly() {
        let elf = hello_elf(b"x", 0);
        let mut wrapped = wrap_encrypted_self(&elf, false);
        wrapped[8..10].copy_from_slice(&0x0002u16.to_be_bytes());
        let s = SelfFile::parse(&wrapped).unwrap();
        let err = s.load_payload(&wrapped).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("self type APP (4)"), "{msg}");
        assert!(msg.contains("key revision 0x0002"), "{msg}");
    }
}
