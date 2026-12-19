//! PS3 SELF (Signed ELF) wrapper parser.
//!
//! Reads the plaintext SCE header, extended header, embedded ELF header,
//! program headers and segment-info table. SELF segment decryption and
//! decompression are not implemented: encrypted or compressed segments are
//! reported as such and the caller must fail loudly.
//!
//! Layout references: psdevwiki "Certified File" and "SELF - SPRX", and
//! scetool's `sce.h` (`sce_header_t`, `self_header_t`, `section_info_t`).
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
//! The extended header points to the ELF header, program headers, section
//! headers and the segment-info table (one 32-byte entry per program header).

use crate::elf::{parse_phdrs, parse_shdrs, ElfHeader, ProgramHeader, SectionHeader};
use crate::{Error, Result};

pub const SCE_MAGIC: u32 = 0x5343_4500; // "SCE\0"
pub const SCE_VERSION_PS3: u32 = 2;
pub const HEADER_TYPE_SELF: u16 = 1;
pub const SELF_EXT_VERSION_PS3: u64 = 3;
pub const KEY_REVISION_DEBUG: u16 = 0x8000;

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
            1 => "plain",
            2 => "zlib",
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

#[derive(Debug, Clone)]
pub struct SelfFile {
    pub sce: SceHeader,
    pub header: SelfHeader,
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
        let elf_off = usize::try_from(header.elf_offset)
            .map_err(|_| Error::Format("SELF ELF offset too large".into()))?;
        if elf_off + 64 > data.len() {
            return Err(Error::Format(format!(
                "SELF ELF header at {:#x} is outside the inspected range ({:#x} bytes)",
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
                        "SELF segment info table ({phnum} entries at {si_off:#x}) is outside the inspected range ({:#x} bytes)",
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
        let shdrs = match &elf {
            Some(eh) if eh.e_shnum > 0 && header.shdr_offset != 0 => {
                match parse_shdrs(data, eh, header.shdr_offset, header.elf_offset, data.len()) {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::elf::{EM_PPC64, ET_EXEC, PT_LOAD};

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
}
