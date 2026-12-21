//! ELF64 big-endian PowerPC64 parser (PS3 executable format).
//!
//! PS3 executables are ELF64, big-endian (`ELFDATA2MSB`), machine `EM_PPC64`
//! (21). `ET_EXEC` (2) is used for applications and `ET_DYN` (3) for PRX
//! modules. This parser reads headers only; it does not map or execute code.

use crate::{Error, Result};

pub const EM_PPC64: u16 = 21;
pub const ET_EXEC: u16 = 2;
pub const ET_DYN: u16 = 3;
pub const PT_LOAD: u32 = 1;
pub const PT_TLS: u32 = 7;
/// PS3 process parameter segment (`0x6000_0001`).
pub const PT_PROC_PARAM: u32 = 0x6000_0001;
/// PS3 process PRX parameter segment (`sys_proc_prx_param`, `0x6000_0002`).
pub const PT_PROC_PRX_PARAM: u32 = 0x6000_0002;

fn slice<'a>(b: &'a [u8], off: usize, len: usize) -> Result<&'a [u8]> {
    b.get(off..off.checked_add(len).ok_or_else(|| Error::Format("ELF offset overflow".into()))?)
        .ok_or_else(|| {
            Error::Format(format!(
                "ELF truncated: need {len} bytes at {off:#x}, have {:#x}",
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
pub struct ElfHeader {
    pub class: u8,
    pub data: u8,
    pub osabi: u8,
    pub abiversion: u8,
    pub e_type: u16,
    pub e_machine: u16,
    pub e_version: u32,
    pub e_entry: u64,
    pub e_phoff: u64,
    pub e_shoff: u64,
    pub e_flags: u32,
    pub e_ehsize: u16,
    pub e_phentsize: u16,
    pub e_phnum: u16,
    pub e_shentsize: u16,
    pub e_shnum: u16,
    pub e_shstrndx: u16,
}

impl ElfHeader {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 64 {
            return Err(Error::Format(format!(
                "ELF header truncated: {} bytes, need 64",
                data.len()
            )));
        }
        if &data[0..4] != b"\x7fELF" {
            return Err(Error::Format(format!(
                "not an ELF file: magic {:02x?}",
                &data[0..4]
            )));
        }
        let class = data[4];
        if class != 2 {
            return Err(Error::Format(format!(
                "ELF class {class} is not ELF64 (2)"
            )));
        }
        let data_enc = data[5];
        if data_enc != 2 {
            return Err(Error::Format(format!(
                "ELF data encoding {data_enc} is not big-endian (2); PS3 code is big-endian PowerPC64"
            )));
        }
        if data[6] != 1 {
            return Err(Error::Format(format!(
                "ELF identification version {} is not 1",
                data[6]
            )));
        }
        let e_type = be16(data, 16)?;
        let e_machine = be16(data, 18)?;
        if e_machine != EM_PPC64 {
            return Err(Error::Format(format!(
                "ELF machine {e_machine} is not EM_PPC64 (21); not a PS3 executable"
            )));
        }
        Ok(ElfHeader {
            class,
            data: data_enc,
            osabi: data[7],
            abiversion: data[8],
            e_type,
            e_machine,
            e_version: be32(data, 20)?,
            e_entry: be64(data, 24)?,
            e_phoff: be64(data, 32)?,
            e_shoff: be64(data, 40)?,
            e_flags: be32(data, 48)?,
            e_ehsize: be16(data, 52)?,
            e_phentsize: be16(data, 54)?,
            e_phnum: be16(data, 56)?,
            e_shentsize: be16(data, 58)?,
            e_shnum: be16(data, 60)?,
            e_shstrndx: be16(data, 62)?,
        })
    }

    pub fn type_name(&self) -> &'static str {
        match self.e_type {
            ET_EXEC => "ET_EXEC",
            ET_DYN => "ET_DYN",
            _ => "other",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProgramHeader {
    pub p_type: u32,
    pub p_flags: u32,
    pub p_offset: u64,
    pub p_vaddr: u64,
    pub p_paddr: u64,
    pub p_filesz: u64,
    pub p_memsz: u64,
    pub p_align: u64,
}

impl ProgramHeader {
    pub fn parse(b: &[u8]) -> Result<Self> {
        if b.len() < 56 {
            return Err(Error::Format(format!(
                "ELF program header truncated: {} bytes, need 56",
                b.len()
            )));
        }
        Ok(ProgramHeader {
            p_type: be32(b, 0)?,
            p_flags: be32(b, 4)?,
            p_offset: be64(b, 8)?,
            p_vaddr: be64(b, 16)?,
            p_paddr: be64(b, 24)?,
            p_filesz: be64(b, 32)?,
            p_memsz: be64(b, 40)?,
            p_align: be64(b, 48)?,
        })
    }

    pub fn type_name(&self) -> &'static str {
        match self.p_type {
            PT_LOAD => "PT_LOAD",
            2 => "PT_DYNAMIC",
            3 => "PT_INTERP",
            4 => "PT_NOTE",
            6 => "PT_PHDR",
            PT_TLS => "PT_TLS",
            0x6000_0000 => "PT_SCE_RELA",
            PT_PROC_PARAM => "PT_PROC_PARAM",
            PT_PROC_PRX_PARAM => "PT_PROC_PRX_PARAM",
            0x6100_0000 => "PT_SCE_DYNLIBDATA",
            0x6100_0001 => "PT_SCE_PROCESS_PARAM",
            0x6100_0002 => "PT_SCE_MODULE_PARAM",
            0x7000_00a4 => "PT_SCE_PPURELA",
            0x7000_00a8 => "PT_SCE_SEGSYM",
            _ => "other",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SectionHeader {
    pub name: String,
    pub sh_name: u32,
    pub sh_type: u32,
    pub sh_flags: u64,
    pub sh_addr: u64,
    pub sh_offset: u64,
    pub sh_size: u64,
    pub sh_link: u32,
    pub sh_info: u32,
    pub sh_addralign: u64,
    pub sh_entsize: u64,
}

impl SectionHeader {
    pub fn parse(b: &[u8]) -> Result<Self> {
        if b.len() < 64 {
            return Err(Error::Format(format!(
                "ELF section header truncated: {} bytes, need 64",
                b.len()
            )));
        }
        Ok(SectionHeader {
            name: String::new(),
            sh_name: be32(b, 0)?,
            sh_type: be32(b, 4)?,
            sh_flags: be64(b, 8)?,
            sh_addr: be64(b, 16)?,
            sh_offset: be64(b, 24)?,
            sh_size: be64(b, 32)?,
            sh_link: be32(b, 40)?,
            sh_info: be32(b, 44)?,
            sh_addralign: be64(b, 48)?,
            sh_entsize: be64(b, 56)?,
        })
    }
}

#[derive(Debug, Clone)]
pub struct ElfFile {
    pub header: ElfHeader,
    pub phdrs: Vec<ProgramHeader>,
    pub shdrs: Vec<SectionHeader>,
}

impl ElfFile {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let header = ElfHeader::parse(data)?;
        let phdrs = parse_phdrs(data, &header, header.e_phoff, data.len())?;
        let shdrs = parse_shdrs(data, &header, header.e_shoff, 0, data.len())?;
        Ok(ElfFile { header, phdrs, shdrs })
    }
}

pub(crate) fn parse_phdrs(
    data: &[u8],
    header: &ElfHeader,
    table_off: u64,
    limit: usize,
) -> Result<Vec<ProgramHeader>> {
    let count = header.e_phnum as usize;
    if count == 0 {
        return Ok(Vec::new());
    }
    if header.e_phentsize < 56 {
        return Err(Error::Format(format!(
            "ELF e_phentsize {} is smaller than 56",
            header.e_phentsize
        )));
    }
    let stride = header.e_phentsize as usize;
    let off = usize::try_from(table_off)
        .map_err(|_| Error::Format("ELF program header offset does not fit in memory".into()))?;
    let end = count
        .checked_mul(stride)
        .and_then(|n| n.checked_add(off))
        .ok_or_else(|| Error::Format("ELF program header table size overflow".into()))?;
    if end > limit || end > data.len() {
        return Err(Error::Format(format!(
            "ELF program header table ({count} x {stride} bytes at {off:#x}) is outside the inspected range ({limit:#x} bytes)"
        )));
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let o = off + i * stride;
        out.push(ProgramHeader::parse(&data[o..o + 56])?);
    }
    Ok(out)
}

pub(crate) fn parse_shdrs(
    data: &[u8],
    header: &ElfHeader,
    table_off: u64,
    elf_base: u64,
    limit: usize,
) -> Result<Vec<SectionHeader>> {
    let count = header.e_shnum as usize;
    if count == 0 || table_off == 0 {
        return Ok(Vec::new());
    }
    if header.e_shentsize < 64 {
        return Err(Error::Format(format!(
            "ELF e_shentsize {} is smaller than 64",
            header.e_shentsize
        )));
    }
    let stride = header.e_shentsize as usize;
    let off = usize::try_from(table_off)
        .map_err(|_| Error::Format("ELF section header offset does not fit in memory".into()))?;
    let end = count
        .checked_mul(stride)
        .and_then(|n| n.checked_add(off))
        .ok_or_else(|| Error::Format("ELF section header table size overflow".into()))?;
    if end > limit || end > data.len() {
        return Err(Error::Format(format!(
            "ELF section header table ({count} x {stride} bytes at {off:#x}) is outside the inspected range ({limit:#x} bytes)"
        )));
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let o = off + i * stride;
        out.push(SectionHeader::parse(&data[o..o + 64])?);
    }
    // Resolve names from the section-header string table when it is in range.
    if let Some(shstr) = out.get(header.e_shstrndx as usize) {
        let base = usize::try_from(elf_base).unwrap_or(0);
        let start = usize::try_from(shstr.sh_offset)
            .ok()
            .and_then(|o| o.checked_add(base));
        let size = usize::try_from(shstr.sh_size).unwrap_or(0);
        if let Some(start) = start {
            if let Some(end) = start.checked_add(size) {
                if end <= data.len() && end <= limit {
                    let strtab = &data[start..end];
                    for s in out.iter_mut() {
                        let n = s.sh_name as usize;
                        if n < strtab.len() {
                            let e = strtab[n..]
                                .iter()
                                .position(|&c| c == 0)
                                .map(|p| n + p)
                                .unwrap_or(strtab.len());
                            s.name = String::from_utf8_lossy(&strtab[n..e]).into_owned();
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_elf() -> Vec<u8> {
        let mut b = vec![0u8; 64 + 56 + 64];
        b[0..4].copy_from_slice(b"\x7fELF");
        b[4] = 2; // ELFCLASS64
        b[5] = 2; // ELFDATA2MSB
        b[6] = 1; // EV_CURRENT
        b[16..18].copy_from_slice(&ET_EXEC.to_be_bytes());
        b[18..20].copy_from_slice(&EM_PPC64.to_be_bytes());
        b[20..24].copy_from_slice(&1u32.to_be_bytes());
        b[24..32].copy_from_slice(&0x10000u64.to_be_bytes());
        b[32..40].copy_from_slice(&64u64.to_be_bytes());
        b[40..48].copy_from_slice(&120u64.to_be_bytes());
        b[52..54].copy_from_slice(&64u16.to_be_bytes());
        b[54..56].copy_from_slice(&56u16.to_be_bytes());
        b[56..58].copy_from_slice(&1u16.to_be_bytes());
        b[58..60].copy_from_slice(&64u16.to_be_bytes());
        b[60..62].copy_from_slice(&1u16.to_be_bytes());
        // program header at 64
        b[64..68].copy_from_slice(&PT_LOAD.to_be_bytes());
        b[68..72].copy_from_slice(&5u32.to_be_bytes());
        b[72..80].copy_from_slice(&0u64.to_be_bytes());
        b[80..88].copy_from_slice(&0x10000u64.to_be_bytes());
        b[88..96].copy_from_slice(&0x10000u64.to_be_bytes());
        b[96..104].copy_from_slice(&256u64.to_be_bytes());
        b[104..112].copy_from_slice(&256u64.to_be_bytes());
        b[112..120].copy_from_slice(&0x1000u64.to_be_bytes());
        b
    }

    #[test]
    fn parses_ppc64_big_endian_elf() {
        let elf = ElfFile::parse(&minimal_elf()).unwrap();
        assert_eq!(elf.header.e_machine, EM_PPC64);
        assert_eq!(elf.header.e_type, ET_EXEC);
        assert_eq!(elf.header.type_name(), "ET_EXEC");
        assert_eq!(elf.header.e_entry, 0x10000);
        assert_eq!(elf.phdrs.len(), 1);
        assert_eq!(elf.phdrs[0].p_type, PT_LOAD);
        assert_eq!(elf.phdrs[0].p_filesz, 256);
        assert_eq!(elf.shdrs.len(), 1);
    }

    #[test]
    fn rejects_wrong_machine_endianness_and_truncation() {
        let mut b = minimal_elf();
        b[18..20].copy_from_slice(&62u16.to_be_bytes()); // EM_X86_64
        assert!(ElfFile::parse(&b).is_err());

        let mut b = minimal_elf();
        b[5] = 1; // little-endian
        assert!(ElfFile::parse(&b).is_err());

        let b = minimal_elf();
        assert!(ElfFile::parse(&b[..40]).is_err());
        assert!(ElfFile::parse(&b[..100]).is_err());
    }
}
