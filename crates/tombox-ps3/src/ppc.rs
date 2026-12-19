//! Cell Broadband Engine PPE interpreter (64-bit big-endian PowerPC).
//!
//! This is the first CPU layer of the PS3 port: a small, bounds-checked
//! interpreter for the integer and floating-point instruction subset needed to
//! execute plain ELF64 big-endian PowerPC64 code. It is not a complete PowerPC
//! implementation. Every instruction, SPR or system call outside the supported
//! subset fails loudly with the PC and instruction word.
//!
//! Supported:
//! * integer arithmetic, carry/overflow, compares, logical and rotate/shift
//!   instructions (word rotates follow the 64-bit ROTL32/MASK rules);
//! * branches (`b`, `bc`, `bclr`, `bcctr`), CR logical ops and `mcrf`;
//! * big-endian integer loads/stores (byte, halfword, word, doubleword,
//!   byte-reversed, indexed and update forms), plus D-form floating-point
//!   loads/stores;
//! * basic floating-point arithmetic/compare/conversion; `frsp`, `fctiw` and
//!   `fcfid` honor FPSCR[RN] (`fctiwz` truncates), while arithmetic supports
//!   only round-to-nearest-even; `stfs`/`stfsu` use the ISA `SINGLE` storage
//!   conversion (truncation, no FPSCR effect);
//! * `mfspr`/`mtspr` for LR, CTR and XER; `mfcr`/`mtcrf`; `sync`/`isync`/cache
//!   hints as no-ops;
//! * `sc` dispatches to the LV2 syscall subset in [`crate::lv2`]; [`Ppc64::run`]
//!   stops when a process-exit syscall records an exit code.
//!
//! Not supported (fails loudly):
//! * system calls (`sc`) outside the LV2 subset in [`crate::lv2`];
//! * privileged instructions (`mfmsr`, `mtmsr`, `rfi`, TLB ops);
//! * atomic reservation instructions (`lwarx`, `stwcx.`, `ldarx`, `stdcx.`);
//! * time base (`mftb`), other SPRs, `dcbz`, `fres`/`frsqrte`, indexed
//!   floating-point loads/stores, FP `Rc=1`;
//! * `lmw`/`stmw`, non-default FPSCR rounding modes for arithmetic, and
//!   invalid forms such as `mulh*` with OE=1, integer load update with
//!   RA=0 or RA=RT, or store/FP load update with RA=0;
//! * any other opcode or extended opcode.
//!
//! FPSCR exception flags/traps and alignment exceptions are not modelled
//! (unaligned multi-byte accesses succeed). `mfocrf` is decoded as `mfcr`
//! (all CR fields are returned).

use crate::elf::{ElfFile, ElfHeader, ProgramHeader, ET_DYN, ET_EXEC, PT_LOAD};
use crate::lv2::Lv2;
use crate::self_file::SelfFile;
use crate::{Error, Result};
use std::cmp::Ordering;
use std::collections::HashMap;

pub const PAGE_SIZE: usize = 4096;
pub const MAX_MEMORY_BYTES: u64 = 256 * 1024 * 1024;
pub const STACK_SIZE: u64 = 1024 * 1024;
/// Top of the initial stack mapped by [`Ppc64::load_elf`].
pub const STACK_TOP: u64 = 0x0000_0000_7fff_0000;

const SPR_XER: u32 = 1;
const SPR_LR: u32 = 8;
const SPR_CTR: u32 = 9;

// XER is a 64-bit architectural register: SO is bit 32, OV bit 33, CA bit 34
// (bit 0 is the MSB), and the byte count is bits 57-63.
const XER_SO: u64 = 1 << 31;
const XER_OV: u64 = 1 << 30;
const XER_CA: u64 = 1 << 29;
const XER_MASK: u64 = XER_SO | XER_OV | XER_CA | 0x7f;

fn sign_extend(value: u64, bits: u32) -> i64 {
    let shift = 64 - bits;
    ((value << shift) as i64) >> shift
}

/// PowerPC MASK(mstart, mstop): ones from mstart through mstop, wrapping
/// across bit 63 when mstart > mstop.
fn mask64(a: u32, b: u32) -> u64 {
    if a <= b {
        (!0u64 >> a) & (!0u64 << (63 - b))
    } else {
        (!0u64 >> a) | (!0u64 << (63 - b))
    }
}

fn add_with_carry(a: u64, b: u64, carry_in: bool) -> (u64, bool, bool) {
    let cin = carry_in as u128;
    let sum = a as u128 + b as u128 + cin;
    let res = sum as u64;
    let carry = sum > u64::MAX as u128;
    let s = a as i64 as i128 + b as i64 as i128 + cin as i128;
    let ov = s < i64::MIN as i128 || s > i64::MAX as i128;
    (res, carry, ov)
}

/// `wide` selects a doubleword trap (`td`/`tdi`); word traps (`tw`/`twi`)
/// compare only the low 32 bits of the operands.
fn trap_taken(to: u32, a: u64, b: u64, wide: bool) -> bool {
    let (sa, sb, ua, ub) = if wide {
        (a as i64 as i128, b as i64 as i128, a as u128, b as u128)
    } else {
        (a as i32 as i128, b as i32 as i128, a as u32 as u128, b as u32 as u128)
    };
    ((to & 16) != 0 && sa < sb)
        || ((to & 8) != 0 && sa > sb)
        || ((to & 4) != 0 && ua == ub)
        || ((to & 2) != 0 && ua < ub)
        || ((to & 1) != 0 && ua > ub)
}

/// Shift right algebraic word: returns `(result, CA)`.
fn sraw_result(rs: u64, n: u32) -> (u64, bool) {
    let v = rs as i32;
    if n >= 32 {
        return (if v < 0 { u64::MAX } else { 0 }, v < 0);
    }
    let res = (v >> n) as i64 as u64;
    let mask = if n == 0 { 0 } else { (1u32 << n) - 1 };
    (res, v < 0 && ((rs as u32) & mask) != 0)
}

/// Shift right algebraic doubleword: returns `(result, CA)`.
fn srad_result(rs: u64, n: u32) -> (u64, bool) {
    let v = rs as i64;
    if n >= 64 {
        return (if v < 0 { u64::MAX } else { 0 }, v < 0);
    }
    let res = (v >> n) as u64;
    let mask = if n == 0 { 0 } else { (1u64 << n) - 1 };
    (res, v < 0 && (rs & mask) != 0)
}

/// Round an f64 to f32 with the FPSCR[RN] mode: 0 nearest-even, 1 toward zero,
/// 2 toward +infinity, 3 toward -infinity.
fn round_to_f32(v: f64, rn: u32) -> f32 {
    let r = v as f32;
    if rn == 0 || !v.is_finite() || (r as f64) == v {
        return r;
    }
    let r64 = r as f64;
    match rn {
        1 => {
            if r64.abs() > v.abs() {
                if r > 0.0 { r.next_down() } else { r.next_up() }
            } else {
                r
            }
        }
        2 => {
            if r64 < v { r.next_up() } else { r }
        }
        _ => {
            if r64 > v { r.next_down() } else { r }
        }
    }
}

/// Power ISA `SINGLE(FRS)` conversion used by `stfs`/`stfsu`.
///
/// This is a storage conversion, not an arithmetic rounding: the low-order
/// fraction bits are truncated regardless of FPSCR[RN], and FPSCR is not
/// altered. Values with double exponents 874..=896 are denormalized; larger
/// magnitudes copy the exponent/fraction bits as the ISA defines (wrapping
/// for out-of-range values); values below the denormal range store ±0 (the
/// ISA leaves that result undefined).
fn single_from_double(bits: u64) -> u32 {
    let exp = ((bits >> 52) & 0x7ff) as i32;
    if exp > 896 {
        (((bits >> 32) & 0xC000_0000) as u32) | (((bits >> 29) & 0x3fff_ffff) as u32)
    } else {
        let mut out = (((bits >> 63) & 1) as u32) << 31;
        if exp >= 874 {
            let sig = (1u64 << 52) | (bits & ((1u64 << 52) - 1));
            out |= (sig >> (896 + 30 - exp)) as u32;
        }
        out
    }
}

/// Convert an i64 to f64 with the FPSCR[RN] mode.
fn i64_to_f64(v: i64, rn: u32) -> f64 {
    let r = v as f64;
    let ri = r as i128;
    let vi = v as i128;
    if rn == 0 || ri == vi {
        return r;
    }
    match rn {
        1 => {
            if ri.abs() > vi.abs() {
                if r > 0.0 { r.next_down() } else { r.next_up() }
            } else {
                r
            }
        }
        2 => {
            if ri < vi { r.next_up() } else { r }
        }
        _ => {
            if ri > vi { r.next_down() } else { r }
        }
    }
}

/// Sparse, page-based big-endian memory. Unmapped reads and writes fail loudly.
#[derive(Debug, Clone, Default)]
pub struct Memory {
    pages: HashMap<u64, Box<[u8; PAGE_SIZE]>>,
}

impl Memory {
    pub fn new() -> Self {
        Self {
            pages: HashMap::new(),
        }
    }

    fn page_key(addr: u64) -> u64 {
        addr & !(PAGE_SIZE as u64 - 1)
    }

    pub fn mapped_bytes(&self) -> u64 {
        self.pages.len() as u64 * PAGE_SIZE as u64
    }

    pub fn is_mapped(&self, addr: u64) -> bool {
        self.pages.contains_key(&Self::page_key(addr))
    }

    /// Map zero-filled pages for `[addr, addr + len)`. Existing pages are kept.
    pub fn map_zero(&mut self, addr: u64, len: u64) -> Result<()> {
        if len == 0 {
            return Ok(());
        }
        let end = addr
            .checked_add(len)
            .ok_or_else(|| Error::Format(format!("memory range {addr:#x}+{len:#x} overflows")))?;
        let first = Self::page_key(addr);
        let last = Self::page_key(end - 1);
        let mut page = first;
        loop {
            if !self.pages.contains_key(&page) {
                if self.mapped_bytes() + PAGE_SIZE as u64 > MAX_MEMORY_BYTES {
                    return Err(Error::Unsupported(format!(
                        "memory limit {MAX_MEMORY_BYTES:#x} bytes exceeded while mapping {addr:#x}..{end:#x}"
                    )));
                }
                self.pages.insert(page, Box::new([0u8; PAGE_SIZE]));
            }
            if page == last {
                break;
            }
            page += PAGE_SIZE as u64;
        }
        Ok(())
    }

    pub fn read_u8(&self, addr: u64) -> Result<u8> {
        let page = self
            .pages
            .get(&Self::page_key(addr))
            .ok_or_else(|| Error::Execution(format!("unmapped memory read at {addr:#x}")))?;
        Ok(page[(addr & (PAGE_SIZE as u64 - 1)) as usize])
    }

    pub fn write_u8(&mut self, addr: u64, value: u8) -> Result<()> {
        let page = self
            .pages
            .get_mut(&Self::page_key(addr))
            .ok_or_else(|| Error::Execution(format!("unmapped memory write at {addr:#x}")))?;
        page[(addr & (PAGE_SIZE as u64 - 1)) as usize] = value;
        Ok(())
    }

    pub fn read_bytes(&self, addr: u64, len: usize) -> Result<Vec<u8>> {
        let mut out = vec![0u8; len];
        let mut off = 0usize;
        let mut cur = addr;
        while off < len {
            let page = self
                .pages
                .get(&Self::page_key(cur))
                .ok_or_else(|| Error::Execution(format!("unmapped memory read at {cur:#x}")))?;
            let in_page = (cur & (PAGE_SIZE as u64 - 1)) as usize;
            let n = (PAGE_SIZE - in_page).min(len - off);
            out[off..off + n].copy_from_slice(&page[in_page..in_page + n]);
            off += n;
            cur = cur
                .checked_add(n as u64)
                .ok_or_else(|| Error::Execution("memory address overflow".into()))?;
        }
        Ok(out)
    }

    pub fn write_bytes(&mut self, addr: u64, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        let end = addr
            .checked_add(data.len() as u64)
            .ok_or_else(|| Error::Execution("memory address overflow".into()))?;
        // Check every page before changing memory so a fault cannot leave a
        // partial multi-byte store behind.
        let first = Self::page_key(addr);
        let last = Self::page_key(end - 1);
        let mut check = first;
        loop {
            if !self.pages.contains_key(&check) {
                let fault = if check == first { addr } else { check };
                return Err(Error::Execution(format!(
                    "unmapped memory write at {fault:#x}"
                )));
            }
            if check == last {
                break;
            }
            check += PAGE_SIZE as u64;
        }
        let mut off = 0usize;
        let mut cur = addr;
        while off < data.len() {
            let page = self
                .pages
                .get_mut(&Self::page_key(cur))
                .ok_or_else(|| Error::Execution(format!("unmapped memory write at {cur:#x}")))?;
            let in_page = (cur & (PAGE_SIZE as u64 - 1)) as usize;
            let n = (PAGE_SIZE - in_page).min(data.len() - off);
            page[in_page..in_page + n].copy_from_slice(&data[off..off + n]);
            off += n;
            cur += n as u64;
        }
        Ok(())
    }

    pub fn read_u16(&self, addr: u64) -> Result<u16> {
        let b = self.read_bytes(addr, 2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    pub fn read_u32(&self, addr: u64) -> Result<u32> {
        let b = self.read_bytes(addr, 4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn read_u64(&self, addr: u64) -> Result<u64> {
        let b = self.read_bytes(addr, 8)?;
        Ok(u64::from_be_bytes(b.try_into().unwrap()))
    }

    pub fn write_u16(&mut self, addr: u64, value: u16) -> Result<()> {
        self.write_bytes(addr, &value.to_be_bytes())
    }

    pub fn write_u32(&mut self, addr: u64, value: u32) -> Result<()> {
        self.write_bytes(addr, &value.to_be_bytes())
    }

    pub fn write_u64(&mut self, addr: u64, value: u64) -> Result<()> {
        self.write_bytes(addr, &value.to_be_bytes())
    }
}

/// Cell PPE state: 32 GPRs, 32 FPRs, PC, LR, CTR, CR, XER, FPSCR and memory.
#[derive(Debug, Clone)]
pub struct Ppc64 {
    pub gpr: [u64; 32],
    pub fpr: [u64; 32],
    pub pc: u64,
    pub lr: u64,
    pub ctr: u64,
    pub cr: u32,
    pub xer: u64,
    pub fpscr: u32,
    pub memory: Memory,
    pub instructions: u64,
    pub lv2: Lv2,
}

impl Ppc64 {
    pub fn new(memory: Memory) -> Self {
        Self {
            gpr: [0; 32],
            fpr: [0; 32],
            pc: 0,
            lr: 0,
            ctr: 0,
            cr: 0,
            xer: 0,
            fpscr: 0,
            memory,
            instructions: 0,
            lv2: Lv2::new(),
        }
    }

    /// Load a plain ELF64 big-endian `ET_EXEC` PPC64 file into memory.
    ///
    /// `ET_DYN` (PRX) files are rejected: PRX loading needs relocation and a
    /// module layer that does not exist yet. A 1 MiB stack is mapped below
    /// [`STACK_TOP`] and r1 points 16 bytes below the top.
    pub fn load_elf(data: &[u8]) -> Result<Self> {
        let elf = ElfFile::parse(data)?;
        let mut segments: Vec<&[u8]> = Vec::with_capacity(elf.phdrs.len());
        for ph in &elf.phdrs {
            if ph.p_type == PT_LOAD {
                let start = usize::try_from(ph.p_offset).map_err(|_| {
                    Error::Format("PT_LOAD file offset does not fit in memory".into())
                })?;
                let len = usize::try_from(ph.p_filesz).map_err(|_| {
                    Error::Format("PT_LOAD file size does not fit in memory".into())
                })?;
                let end = start.checked_add(len).ok_or_else(|| {
                    Error::Format(format!("PT_LOAD at {:#x}: file range overflow", ph.p_vaddr))
                })?;
                if end > data.len() {
                    return Err(Error::Format(format!(
                        "PT_LOAD at {:#x}: file range {:#x}..{:#x} exceeds ELF size {:#x}",
                        ph.p_vaddr,
                        ph.p_offset,
                        end,
                        data.len()
                    )));
                }
                segments.push(&data[start..end]);
            } else {
                segments.push(&[]);
            }
        }
        Self::load_parsed(&elf.header, &elf.phdrs, &segments)
    }

    /// Load a plaintext PS3 SELF wrapping an ELF64 `ET_EXEC` PPC64 file.
    ///
    /// Encrypted payloads (retail SELFs) and zlib-compressed segments are
    /// rejected loudly: SELF segment decryption and decompression are not
    /// implemented.
    /// `ET_DYN`/PRX modules are rejected like in [`Ppc64::load_elf`].
    pub fn load_self(data: &[u8]) -> Result<Self> {
        let s = SelfFile::parse(data)?;
        let eh = s
            .elf
            .as_ref()
            .ok_or_else(|| Error::Format("SELF has no embedded ELF header".into()))?;
        if s.is_encrypted() {
            return Err(Error::Unsupported(
                "SELF payload is encrypted; SELF segment decryption is not implemented"
                    .into(),
            ));
        }
        if s.is_compressed() {
            return Err(Error::Unsupported(
                "SELF payload is zlib-compressed; decompression is not implemented".into(),
            ));
        }
        let mut segments: Vec<&[u8]> = Vec::with_capacity(s.phdrs.len());
        for (i, ph) in s.phdrs.iter().enumerate() {
            if ph.p_type != PT_LOAD {
                segments.push(&[]);
                continue;
            }
            let seg = s.segments.get(i).ok_or_else(|| {
                Error::Format(format!(
                    "SELF program header #{i} (PT_LOAD) has no segment-info entry"
                ))
            })?;
            if seg.size < ph.p_filesz {
                return Err(Error::Format(format!(
                    "SELF segment #{i}: stored size {:#x} is smaller than p_filesz {:#x}",
                    seg.size, ph.p_filesz
                )));
            }
            let off = usize::try_from(seg.offset).map_err(|_| {
                Error::Format(format!("SELF segment #{i}: offset does not fit in memory"))
            })?;
            let len = usize::try_from(ph.p_filesz).map_err(|_| {
                Error::Format(format!("SELF segment #{i}: p_filesz does not fit in memory"))
            })?;
            let end = off.checked_add(len).ok_or_else(|| {
                Error::Format(format!("SELF segment #{i}: data range overflow"))
            })?;
            if end > data.len() {
                return Err(Error::Format(format!(
                    "SELF segment #{i}: data {off:#x}..{end:#x} exceeds file size {:#x}",
                    data.len()
                )));
            }
            segments.push(&data[off..end]);
        }
        Self::load_parsed(eh, &s.phdrs, &segments)
    }

    /// Shared loader: validate and map `PT_LOAD` segments. `segments[i]` is
    /// the stored file content for `phdrs[i]` (empty for non-`PT_LOAD`).
    fn load_parsed(
        header: &ElfHeader,
        phdrs: &[ProgramHeader],
        segments: &[&[u8]],
    ) -> Result<Self> {
        if phdrs.len() != segments.len() {
            return Err(Error::Format(
                "internal: program header and segment data count differ".into(),
            ));
        }
        if header.e_type == ET_DYN {
            return Err(Error::Unsupported(
                "ET_DYN/PRX loading is not implemented; only ET_EXEC plain ELF64 PPC64 is supported"
                    .into(),
            ));
        }
        if header.e_type != ET_EXEC {
            return Err(Error::Format(format!(
                "ELF type {} is not ET_EXEC (2)",
                header.e_type
            )));
        }
        let mut load_count = 0usize;
        let mut total: u64 = 0;
        for (i, ph) in phdrs.iter().enumerate() {
            if ph.p_type != PT_LOAD {
                continue;
            }
            load_count += 1;
            if ph.p_filesz > ph.p_memsz {
                return Err(Error::Format(format!(
                    "PT_LOAD at {:#x}: p_filesz {:#x} > p_memsz {:#x}",
                    ph.p_vaddr, ph.p_filesz, ph.p_memsz
                )));
            }
            ph.p_vaddr.checked_add(ph.p_memsz).ok_or_else(|| {
                Error::Format(format!("PT_LOAD at {:#x}: memory range overflow", ph.p_vaddr))
            })?;
            if ph.p_align > 1 && !ph.p_align.is_power_of_two() {
                return Err(Error::Format(format!(
                    "PT_LOAD at {:#x}: p_align {:#x} is not a power of two",
                    ph.p_vaddr, ph.p_align
                )));
            }
            let stored = segments[i].len() as u64;
            if stored < ph.p_filesz {
                return Err(Error::Format(format!(
                    "PT_LOAD at {:#x}: segment data is {stored:#x} bytes, p_filesz is {:#x}",
                    ph.p_vaddr, ph.p_filesz
                )));
            }
            total = total
                .checked_add(ph.p_memsz)
                .ok_or_else(|| Error::Format("ELF load size overflow".into()))?;
            if total > MAX_MEMORY_BYTES {
                return Err(Error::Unsupported(format!(
                    "ELF load size {total:#x} exceeds the {MAX_MEMORY_BYTES:#x}-byte memory limit"
                )));
            }
        }
        if load_count == 0 {
            return Err(Error::Format("ELF has no PT_LOAD segments".into()));
        }
        let mut memory = Memory::new();
        for (i, ph) in phdrs.iter().enumerate() {
            if ph.p_type != PT_LOAD {
                continue;
            }
            memory.map_zero(ph.p_vaddr, ph.p_memsz)?;
            if ph.p_filesz > 0 {
                let len = usize::try_from(ph.p_filesz)
                    .map_err(|_| Error::Format("PT_LOAD file size does not fit in memory".into()))?;
                memory.write_bytes(ph.p_vaddr, &segments[i][..len])?;
            }
        }
        memory.map_zero(STACK_TOP - STACK_SIZE, STACK_SIZE)?;
        let sp = STACK_TOP - 16;
        memory.write_u64(sp, 0)?;
        let mut cpu = Ppc64::new(memory);
        cpu.pc = header.e_entry;
        cpu.gpr[1] = sp;
        if cpu.pc % 4 != 0 {
            return Err(Error::Format(format!(
                "ELF entry point {:#x} is not 4-byte aligned",
                cpu.pc
            )));
        }
        if !cpu.memory.is_mapped(cpu.pc) {
            return Err(Error::Execution(format!(
                "ELF entry point {:#x} is not mapped",
                cpu.pc
            )));
        }
        Ok(cpu)
    }

    /// Execute up to `max_steps` instructions, stopping early when a
    /// process-exit syscall records an exit code. Returns the number executed.
    pub fn run(&mut self, max_steps: u64) -> Result<u64> {
        let mut done = 0u64;
        while done < max_steps && !self.lv2.exited() {
            self.step()?;
            done += 1;
        }
        Ok(done)
    }

    /// Execute one instruction at `pc`.
    pub fn step(&mut self) -> Result<()> {
        if self.pc % 4 != 0 {
            return Err(Error::Execution(format!(
                "unaligned instruction fetch at PC {:#x}",
                self.pc
            )));
        }
        let pc = self.pc;
        let word = self.memory.read_u32(pc)?;
        let next = pc.wrapping_add(4);
        let op = word >> 26;
        let mut new_pc = next;
        match op {
            2 => self.trap_d(word, pc, "tdi", true)?,
            3 => self.trap_d(word, pc, "twi", false)?,
            7 => {
                // mulli
                let rt = ((word >> 21) & 31) as usize;
                let ra = ((word >> 16) & 31) as usize;
                let si = sign_extend((word & 0xffff) as u64, 16);
                self.gpr[rt] = (self.gpr[ra] as i64).wrapping_mul(si) as u64;
            }
            8 => {
                // subfic
                let rt = ((word >> 21) & 31) as usize;
                let ra = ((word >> 16) & 31) as usize;
                let si = sign_extend((word & 0xffff) as u64, 16) as u64;
                let (res, carry, _) = add_with_carry(si, !self.gpr[ra], true);
                self.gpr[rt] = res;
                self.set_ca(carry);
            }
            10 => self.op_cmpli(word),
            11 => self.op_cmpi(word),
            12 | 13 => {
                // addic / addic.
                let rt = ((word >> 21) & 31) as usize;
                let ra = ((word >> 16) & 31) as usize;
                let si = sign_extend((word & 0xffff) as u64, 16) as u64;
                let (res, carry, _) = add_with_carry(self.gpr[ra], si, false);
                self.gpr[rt] = res;
                self.set_ca(carry);
                if op == 13 {
                    self.set_cr0(res);
                }
            }
            14 => {
                // addi
                let rt = ((word >> 21) & 31) as usize;
                let ra = ((word >> 16) & 31) as usize;
                let si = sign_extend((word & 0xffff) as u64, 16) as u64;
                let base = if ra == 0 { 0 } else { self.gpr[ra] };
                self.gpr[rt] = base.wrapping_add(si);
            }
            15 => {
                // addis
                let rt = ((word >> 21) & 31) as usize;
                let ra = ((word >> 16) & 31) as usize;
                let si = sign_extend((word & 0xffff) as u64, 16) as u64;
                let base = if ra == 0 { 0 } else { self.gpr[ra] };
                self.gpr[rt] = base.wrapping_add(si << 16);
            }
            16 => {
                // bc
                let bo = (word >> 21) & 31;
                let bi = (word >> 16) & 31;
                let bd = sign_extend(((word >> 2) & 0x3fff) as u64, 14);
                let aa = (word >> 1) & 1;
                let lk = word & 1;
                let offset = (bd << 2) as u64;
                let target = if aa == 1 {
                    offset
                } else {
                    pc.wrapping_add(offset)
                };
                if lk == 1 {
                    self.lr = next;
                }
                if self.branch_cond(bo, bi) {
                    new_pc = target;
                }
            }
            17 => {
                // sc: LV2 syscall. Number in r11, arguments in r3-r10, result
                // in r3 (a 32-bit CELL_E* error code on failure).
                let nr = self.gpr[11];
                let mut args = [0u64; 8];
                for (i, a) in args.iter_mut().enumerate() {
                    *a = self.gpr[3 + i];
                }
                let ret = self.lv2.syscall(&mut self.memory, nr, &args)?;
                self.gpr[3] = ret;
            }
            18 => {
                // b / bl
                let li = sign_extend(((word >> 2) & 0xffffff) as u64, 24);
                let aa = (word >> 1) & 1;
                let lk = word & 1;
                let offset = (li << 2) as u64;
                let target = if aa == 1 {
                    offset
                } else {
                    pc.wrapping_add(offset)
                };
                if lk == 1 {
                    self.lr = next;
                }
                new_pc = target;
            }
            19 => new_pc = self.op_xl(word, pc, next)?,
            20 => self.op_rlwimi(word),
            21 => self.op_rlwinm(word),
            23 => self.op_rlwnm(word),
            24 => {
                // ori
                let ra = ((word >> 16) & 31) as usize;
                let rs = ((word >> 21) & 31) as usize;
                self.gpr[ra] = self.gpr[rs] | (word & 0xffff) as u64;
            }
            25 => {
                // oris
                let ra = ((word >> 16) & 31) as usize;
                let rs = ((word >> 21) & 31) as usize;
                self.gpr[ra] = self.gpr[rs] | (((word & 0xffff) as u64) << 16);
            }
            26 => {
                // xori
                let ra = ((word >> 16) & 31) as usize;
                let rs = ((word >> 21) & 31) as usize;
                self.gpr[ra] = self.gpr[rs] ^ (word & 0xffff) as u64;
            }
            27 => {
                // xoris
                let ra = ((word >> 16) & 31) as usize;
                let rs = ((word >> 21) & 31) as usize;
                self.gpr[ra] = self.gpr[rs] ^ (((word & 0xffff) as u64) << 16);
            }
            28 => {
                // andi.
                let ra = ((word >> 16) & 31) as usize;
                let rs = ((word >> 21) & 31) as usize;
                let res = self.gpr[rs] & (word & 0xffff) as u64;
                self.gpr[ra] = res;
                self.set_cr0(res);
            }
            29 => {
                // andis.
                let ra = ((word >> 16) & 31) as usize;
                let rs = ((word >> 21) & 31) as usize;
                let res = self.gpr[rs] & (((word & 0xffff) as u64) << 16);
                self.gpr[ra] = res;
                self.set_cr0(res);
            }
            30 => self.op_md(word, pc)?,
            31 => self.op_31(word, pc)?,
            32..=55 => self.op_mem_d(word, op, pc)?,
            58 => self.op_ld(word, pc)?,
            62 => self.op_std(word, pc)?,
            63 => self.op_fp(word, pc)?,
            _ => {
                return Err(Error::Unsupported(format!(
                    "unsupported instruction {word:#010x} at PC {pc:#x} (primary opcode {op})"
                )));
            }
        }
        self.pc = new_pc;
        self.instructions += 1;
        Ok(())
    }

    // ----- helpers ---------------------------------------------------------

    fn set_ca(&mut self, ca: bool) {
        if ca {
            self.xer |= XER_CA;
        } else {
            self.xer &= !XER_CA;
        }
    }

    fn ca(&self) -> bool {
        (self.xer & XER_CA) != 0
    }

    fn set_ov(&mut self, ov: bool) {
        if ov {
            self.xer |= XER_OV | XER_SO;
        } else {
            self.xer &= !XER_OV;
        }
    }

    fn cr_field(&self, bf: u32) -> u32 {
        (self.cr >> (28 - 4 * bf)) & 0xf
    }

    fn set_cr_field(&mut self, bf: u32, val: u32) {
        let shift = 28 - 4 * bf;
        self.cr = (self.cr & !(0xf << shift)) | ((val & 0xf) << shift);
    }

    fn cr_bit(&self, bi: u32) -> bool {
        (self.cr >> (31 - bi)) & 1 != 0
    }

    fn set_cr_bit(&mut self, bi: u32, val: bool) {
        let mask = 1u32 << (31 - bi);
        if val {
            self.cr |= mask;
        } else {
            self.cr &= !mask;
        }
    }

    fn set_cr0(&mut self, value: u64) {
        let mut nibble = 0u32;
        if (value as i64) < 0 {
            nibble |= 8;
        } else if value == 0 {
            nibble |= 2;
        } else {
            nibble |= 4;
        }
        if (self.xer & XER_SO) != 0 {
            nibble |= 1;
        }
        self.set_cr_field(0, nibble);
    }

    fn set_cr_cmp(&mut self, bf: u32, a: u64, b: u64, signed: bool, wide: bool) {
        let ord = if wide {
            if signed {
                (a as i64).cmp(&(b as i64))
            } else {
                a.cmp(&b)
            }
        } else if signed {
            (a as u32 as i32).cmp(&(b as u32 as i32))
        } else {
            (a as u32).cmp(&(b as u32))
        };
        let mut nibble = match ord {
            Ordering::Less => 8,
            Ordering::Greater => 4,
            Ordering::Equal => 2,
        };
        if (self.xer & XER_SO) != 0 {
            nibble |= 1;
        }
        self.set_cr_field(bf, nibble);
    }

    fn branch_cond(&mut self, bo: u32, bi: u32) -> bool {
        let mut take = true;
        if (bo & 16) == 0 {
            let bit = self.cr_bit(bi);
            let want = (bo & 8) != 0;
            take = bit == want;
        }
        if (bo & 4) == 0 {
            self.ctr = self.ctr.wrapping_sub(1);
            let ctr_ok = if (bo & 2) != 0 {
                self.ctr == 0
            } else {
                self.ctr != 0
            };
            take = take && ctr_ok;
        }
        take
    }

    /// Effective address: RA=0 means zero base (not GPR 0).
    fn ea(&self, ra: usize, offset: u64) -> u64 {
        let base = if ra == 0 { 0 } else { self.gpr[ra] };
        base.wrapping_add(offset)
    }

    /// Integer loads with update are invalid when RA=0 or RA=RT.
    fn check_update_load(ra: usize, rt: usize, name: &str, pc: u64) -> Result<()> {
        if ra == 0 || ra == rt {
            return Err(Error::Execution(format!(
                "{name} at PC {pc:#x}: invalid form (RA={ra}, RT={rt})"
            )));
        }
        Ok(())
    }

    /// Stores with update and floating-point loads with update are invalid
    /// only when RA=0. RA=RS is valid for stores (for example `stdu r1,-128(r1)`
    /// in the 64-bit ELF prologue), and an FP load's data register is an FPR,
    /// not the GPR RA, so RA=FRT is valid too (for example `lfsu f1,4(r1)`).
    fn check_update_ra(ra: usize, name: &str, pc: u64) -> Result<()> {
        if ra == 0 {
            return Err(Error::Execution(format!(
                "{name} at PC {pc:#x}: invalid form (RA=0)"
            )));
        }
        Ok(())
    }

    /// Read 1, 2, 4 or 8 bytes in big-endian order, zero- or sign-extended.
    fn read_gpr(memory: &Memory, ea: u64, bytes: u8, signed: bool) -> Result<u64> {
        let raw = match bytes {
            1 => memory.read_u8(ea)? as u64,
            2 => memory.read_u16(ea)? as u64,
            4 => memory.read_u32(ea)? as u64,
            8 => memory.read_u64(ea)?,
            _ => unreachable!(),
        };
        Ok(if signed {
            sign_extend(raw, bytes as u32 * 8) as u64
        } else {
            raw
        })
    }

    /// Write the low 1, 2, 4 or 8 bytes of `value` in big-endian order.
    fn write_gpr(memory: &mut Memory, ea: u64, value: u64, bytes: u8) -> Result<()> {
        match bytes {
            1 => memory.write_u8(ea, value as u8),
            2 => memory.write_u16(ea, value as u16),
            4 => memory.write_u32(ea, value as u32),
            8 => memory.write_u64(ea, value),
            _ => unreachable!(),
        }
    }

    /// Read 2, 4 or 8 bytes in byte-reversed (little-endian) order.
    fn read_gpr_le(memory: &Memory, ea: u64, bytes: u8) -> Result<u64> {
        let b = memory.read_bytes(ea, bytes as usize)?;
        Ok(match bytes {
            2 => u16::from_le_bytes([b[0], b[1]]) as u64,
            4 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64,
            8 => u64::from_le_bytes(b.try_into().unwrap()),
            _ => unreachable!(),
        })
    }

    /// Write 2, 4 or 8 bytes in byte-reversed (little-endian) order.
    fn write_gpr_le(memory: &mut Memory, ea: u64, value: u64, bytes: u8) -> Result<()> {
        match bytes {
            2 => memory.write_bytes(ea, &(value as u16).to_le_bytes()),
            4 => memory.write_bytes(ea, &(value as u32).to_le_bytes()),
            8 => memory.write_bytes(ea, &value.to_le_bytes()),
            _ => unreachable!(),
        }
    }

    /// Integer load, with the RA=0/RA=RT update check and RA update when
    /// `update` is set.
    #[allow(clippy::too_many_arguments)]
    fn gpr_load(
        &mut self,
        ea: u64,
        ra: usize,
        rt: usize,
        bytes: u8,
        signed: bool,
        update: bool,
        name: &str,
        pc: u64,
    ) -> Result<()> {
        if update {
            Self::check_update_load(ra, rt, name, pc)?;
        }
        let v = Self::read_gpr(&self.memory, ea, bytes, signed)?;
        if update {
            self.gpr[ra] = ea;
        }
        self.gpr[rt] = v;
        Ok(())
    }

    /// Integer store, with the RA=0 update check and RA update when `update`
    /// is set. The value is read from the GPR before RA is updated, so RA=RS
    /// stores the old value.
    #[allow(clippy::too_many_arguments)]
    fn gpr_store(
        &mut self,
        ea: u64,
        ra: usize,
        rt: usize,
        bytes: u8,
        update: bool,
        name: &str,
        pc: u64,
    ) -> Result<()> {
        if update {
            Self::check_update_ra(ra, name, pc)?;
        }
        let v = self.gpr[rt];
        Self::write_gpr(&mut self.memory, ea, v, bytes)?;
        if update {
            self.gpr[ra] = ea;
        }
        Ok(())
    }

    /// Floating-point load (single converts to double), with the RA=0 update
    /// check and GPR RA update when `update` is set.
    #[allow(clippy::too_many_arguments)]
    fn fp_load(
        &mut self,
        ea: u64,
        ra: usize,
        frt: usize,
        single: bool,
        update: bool,
        name: &str,
        pc: u64,
    ) -> Result<()> {
        if update {
            Self::check_update_ra(ra, name, pc)?;
        }
        let v = if single {
            let bits = self.memory.read_u32(ea)?;
            (f32::from_bits(bits) as f64).to_bits()
        } else {
            self.memory.read_u64(ea)?
        };
        if update {
            self.gpr[ra] = ea;
        }
        self.fpr[frt] = v;
        Ok(())
    }

    /// Floating-point store (`stfs` uses the ISA SINGLE conversion), with the
    /// RA=0 update check and GPR RA update when `update` is set.
    #[allow(clippy::too_many_arguments)]
    fn fp_store(
        &mut self,
        ea: u64,
        ra: usize,
        frt: usize,
        single: bool,
        update: bool,
        name: &str,
        pc: u64,
    ) -> Result<()> {
        if update {
            Self::check_update_ra(ra, name, pc)?;
        }
        let v = self.fpr[frt];
        if single {
            self.memory.write_u32(ea, single_from_double(v))?;
        } else {
            self.memory.write_u64(ea, v)?;
        }
        if update {
            self.gpr[ra] = ea;
        }
        Ok(())
    }

    /// Divide by zero and signed division overflow leave RT and CR0[LT,GT,EQ]
    /// undefined. With OE=1, set OV/SO and continue; with OE=0, fail loudly.
    fn div_invalid(
        &mut self,
        rt: usize,
        rc: bool,
        oe: bool,
        name: &str,
        pc: u64,
        reason: &str,
    ) -> Result<()> {
        if !oe {
            return Err(Error::Execution(format!("{name} at PC {pc:#x}: {reason}")));
        }
        self.set_ov(true);
        if rc {
            self.set_cr0(self.gpr[rt]);
        }
        Ok(())
    }

    /// Directed-rounding arithmetic is not modelled; fail loudly if FPSCR[RN]
    /// is not round-to-nearest-even.
    fn require_rn0(&self, name: &str, pc: u64) -> Result<()> {
        let rn = self.fpscr & 3;
        if rn != 0 {
            return Err(Error::Unsupported(format!(
                "{name} at PC {pc:#x}: FPSCR rounding mode {rn} is not implemented for arithmetic (only round-to-nearest-even)"
            )));
        }
        Ok(())
    }

    // ----- traps and compares ---------------------------------------------

    fn trap_d(&mut self, word: u32, pc: u64, name: &str, wide: bool) -> Result<()> {
        let to = (word >> 21) & 31;
        let ra = ((word >> 16) & 31) as usize;
        let si = sign_extend((word & 0xffff) as u64, 16) as u64;
        let a = self.gpr[ra];
        if trap_taken(to, a, si, wide) {
            return Err(Error::Execution(format!(
                "{name} at PC {pc:#x}: trap taken (TO={to:#x}, rA={a:#x}, SI={si:#x})"
            )));
        }
        Ok(())
    }

    fn op_cmpi(&mut self, word: u32) {
        let bf = (word >> 23) & 7;
        let l = (word >> 21) & 1;
        let ra = ((word >> 16) & 31) as usize;
        let si = sign_extend((word & 0xffff) as u64, 16) as u64;
        self.set_cr_cmp(bf, self.gpr[ra], si, true, l == 1);
    }

    fn op_cmpli(&mut self, word: u32) {
        let bf = (word >> 23) & 7;
        let l = (word >> 21) & 1;
        let ra = ((word >> 16) & 31) as usize;
        let ui = (word & 0xffff) as u64;
        self.set_cr_cmp(bf, self.gpr[ra], ui, false, l == 1);
    }

    // ----- rotates ---------------------------------------------------------

    /// ROTL32 in a 64-bit implementation duplicates the rotated low word
    /// into both halves, and the mask is MASK(MB+32, ME+32), so a wrapping
    /// mask (MB > ME) also writes the high-order 32 bits.
    fn dup32(x: u32) -> u64 {
        let v = x as u64;
        v | (v << 32)
    }

    fn op_rlwinm(&mut self, word: u32) {
        let rs = ((word >> 21) & 31) as usize;
        let ra = ((word >> 16) & 31) as usize;
        let sh = (word >> 11) & 31;
        let mb = (word >> 6) & 31;
        let me = (word >> 1) & 31;
        let rc = (word & 1) != 0;
        let rot = (self.gpr[rs] as u32).rotate_left(sh);
        let res = Self::dup32(rot) & mask64(32 + mb, 32 + me);
        self.gpr[ra] = res;
        if rc {
            self.set_cr0(res);
        }
    }

    fn op_rlwimi(&mut self, word: u32) {
        let rs = ((word >> 21) & 31) as usize;
        let ra = ((word >> 16) & 31) as usize;
        let sh = (word >> 11) & 31;
        let mb = (word >> 6) & 31;
        let me = (word >> 1) & 31;
        let rc = (word & 1) != 0;
        let rot = (self.gpr[rs] as u32).rotate_left(sh);
        let mask = mask64(32 + mb, 32 + me);
        let res = (Self::dup32(rot) & mask) | (self.gpr[ra] & !mask);
        self.gpr[ra] = res;
        if rc {
            self.set_cr0(res);
        }
    }

    fn op_rlwnm(&mut self, word: u32) {
        let rs = ((word >> 21) & 31) as usize;
        let ra = ((word >> 16) & 31) as usize;
        let rb = ((word >> 11) & 31) as usize;
        let mb = (word >> 6) & 31;
        let me = (word >> 1) & 31;
        let rc = (word & 1) != 0;
        let n = (self.gpr[rb] & 0x1f) as u32;
        let rot = (self.gpr[rs] as u32).rotate_left(n);
        let res = Self::dup32(rot) & mask64(32 + mb, 32 + me);
        self.gpr[ra] = res;
        if rc {
            self.set_cr0(res);
        }
    }

    fn op_md(&mut self, word: u32, pc: u64) -> Result<()> {
        let rs = ((word >> 21) & 31) as usize;
        let ra = ((word >> 16) & 31) as usize;
        let rb = ((word >> 11) & 31) as usize;
        let sh = (((word >> 1) & 1) << 5) | ((word >> 11) & 0x1f);
        // The 6-bit MB/ME field is shuffled: instruction bits 21..=25 hold
        // its low five bits and bit 26 holds its high bit.
        let mbe = (word >> 5) & 0x3f;
        let mb = (mbe >> 1) | ((mbe & 1) << 5);
        // Bits 27..=30 hold a 4-bit extended opcode. For the MD forms
        // (0..=7), bit 30 is SH[5], not part of the opcode; 8 and 9 are the
        // MDS forms rldcl and rldcr.
        let xo = (word >> 1) & 0xf;
        let rc = (word & 1) != 0;
        let s = self.gpr[rs];
        let res = match xo {
            0..=7 => {
                let rotate = s.rotate_left(sh);
                match xo >> 1 {
                    0 => rotate & mask64(mb, 63),      // rldicl
                    1 => rotate & mask64(0, mb),       // rldicr (mb is me)
                    2 => rotate & mask64(mb, 63 - sh), // rldic
                    _ => {
                        // rldimi
                        let mask = mask64(mb, 63 - sh);
                        (rotate & mask) | (self.gpr[ra] & !mask)
                    }
                }
            }
            8 => {
                // rldcl
                let n = (self.gpr[rb] & 0x3f) as u32;
                s.rotate_left(n) & mask64(mb, 63)
            }
            9 => {
                // rldcr (mb is me)
                let n = (self.gpr[rb] & 0x3f) as u32;
                s.rotate_left(n) & mask64(0, mb)
            }
            _ => {
                return Err(Error::Unsupported(format!(
                    "unsupported instruction {word:#010x} at PC {pc:#x} (primary opcode 30, extended opcode {xo})"
                )));
            }
        };
        self.gpr[ra] = res;
        if rc {
            self.set_cr0(res);
        }
        Ok(())
    }

    // ----- opcode 19 (XL-form) --------------------------------------------

    fn op_xl(&mut self, word: u32, pc: u64, next: u64) -> Result<u64> {
        let xo = (word >> 1) & 0x3ff;
        match xo {
            0 => {
                // mcrf
                let bf = (word >> 23) & 7;
                let bfa = (word >> 18) & 7;
                let val = self.cr_field(bfa);
                self.set_cr_field(bf, val);
                Ok(next)
            }
            16 => {
                // bclr
                let bo = (word >> 21) & 31;
                let bi = (word >> 16) & 31;
                let lk = word & 1;
                let target = self.lr & !3;
                if lk == 1 {
                    self.lr = next;
                }
                if self.branch_cond(bo, bi) {
                    Ok(target)
                } else {
                    Ok(next)
                }
            }
            33 | 129 | 193 | 225 | 257 | 289 | 417 | 449 => {
                // CR logical
                let bt = (word >> 21) & 31;
                let ba = (word >> 16) & 31;
                let bb = (word >> 11) & 31;
                let a = self.cr_bit(ba);
                let b = self.cr_bit(bb);
                let v = match xo {
                    33 => !(a | b),  // crnor
                    129 => a & !b,   // crandc
                    193 => a ^ b,    // crxor
                    225 => !(a & b), // crnand
                    257 => a & b,    // crand
                    289 => !(a ^ b), // creqv
                    417 => a | !b,   // crorc
                    449 => a | b,    // cror
                    _ => unreachable!(),
                };
                self.set_cr_bit(bt, v);
                Ok(next)
            }
            50 => Err(Error::Unsupported(format!(
                "rfi at PC {pc:#x}: privileged interrupt return is not supported"
            ))),
            150 => Ok(next), // isync
            528 => {
                // bcctr
                let bo = (word >> 21) & 31;
                let bi = (word >> 16) & 31;
                let lk = word & 1;
                if (bo & 4) == 0 {
                    return Err(Error::Execution(format!(
                        "bcctr at PC {pc:#x}: invalid form (BO[2] must be 1; CTR decrement is not allowed)"
                    )));
                }
                let target = self.ctr & !3;
                let take = if (bo & 16) == 0 {
                    self.cr_bit(bi) == ((bo & 8) != 0)
                } else {
                    true
                };
                if lk == 1 {
                    self.lr = next;
                }
                if take {
                    Ok(target)
                } else {
                    Ok(next)
                }
            }
            _ => Err(Error::Unsupported(format!(
                "unsupported instruction {word:#010x} at PC {pc:#x} (primary opcode 19, extended opcode {xo})"
            ))),
        }
    }

    // ----- opcode 31 (X-form and XO-form) ---------------------------------

    fn op_31(&mut self, word: u32, pc: u64) -> Result<()> {
        let rt = ((word >> 21) & 31) as usize; // RT / RS / TO / BT
        let ra = ((word >> 16) & 31) as usize; // RA / BI / BA
        let rb = ((word >> 11) & 31) as usize; // RB / BB
        let xo = (word >> 1) & 0x3ff;
        let rc = (word & 1) != 0;
        let xo9 = xo & 0x1ff;
        let oe = (xo & 0x200) != 0;
        let rs_val = self.gpr[rt];
        let ra_val = self.gpr[ra];
        let rb_val = self.gpr[rb];

        // XO-form arithmetic (OE is the top bit of the 10-bit field).
        match xo9 {
            8 | 10 | 40 | 136 | 138 | 200 | 202 | 232 | 234 | 266 => {
                let carry_in = self.ca();
                let (res, carry, ov, updates_ca) = match xo9 {
                    10 => {
                        let (r, c, o) = add_with_carry(ra_val, rb_val, false);
                        (r, c, o, true)
                    }
                    8 => {
                        let (r, c, o) = add_with_carry(rb_val, !ra_val, true);
                        (r, c, o, true)
                    }
                    40 => {
                        let (r, c, o) = add_with_carry(rb_val, !ra_val, true);
                        (r, c, o, false)
                    }
                    136 => {
                        let (r, c, o) = add_with_carry(rb_val, !ra_val, carry_in);
                        (r, c, o, true)
                    }
                    138 => {
                        let (r, c, o) = add_with_carry(ra_val, rb_val, carry_in);
                        (r, c, o, true)
                    }
                    200 => {
                        let (r, c, o) = add_with_carry(!ra_val, 0, carry_in);
                        (r, c, o, true)
                    }
                    202 => {
                        let (r, c, o) = add_with_carry(ra_val, 0, carry_in);
                        (r, c, o, true)
                    }
                    232 => {
                        let (r, c, o) = add_with_carry(!ra_val, u64::MAX, carry_in);
                        (r, c, o, true)
                    }
                    234 => {
                        let (r, c, o) = add_with_carry(ra_val, u64::MAX, carry_in);
                        (r, c, o, true)
                    }
                    266 => {
                        let (r, c, o) = add_with_carry(ra_val, rb_val, false);
                        (r, c, o, false)
                    }
                    _ => unreachable!(),
                };
                self.gpr[rt] = res;
                if updates_ca {
                    self.set_ca(carry);
                }
                if oe {
                    self.set_ov(ov);
                }
                if rc {
                    self.set_cr0(res);
                }
                return Ok(());
            }
            104 => {
                // neg (does not alter CA)
                let (res, _carry, ov) = add_with_carry(!ra_val, 0, true);
                self.gpr[rt] = res;
                if oe {
                    self.set_ov(ov);
                }
                if rc {
                    self.set_cr0(res);
                }
                return Ok(());
            }
            233 => {
                // mulld
                let res = ra_val.wrapping_mul(rb_val);
                let ov = (ra_val as i64 as i128 * rb_val as i64 as i128) != res as i64 as i128;
                self.gpr[rt] = res;
                if oe {
                    self.set_ov(ov);
                }
                if rc {
                    self.set_cr0(res);
                }
                return Ok(());
            }
            73 => {
                // mulhd (OE is reserved and must be 0)
                if oe {
                    return Err(Error::Execution(format!(
                        "mulhd at PC {pc:#x}: invalid form (OE must be 0)"
                    )));
                }
                let p = (ra_val as i64 as i128) * (rb_val as i64 as i128);
                let res = (p >> 64) as u64;
                self.gpr[rt] = res;
                if rc {
                    self.set_cr0(res);
                }
                return Ok(());
            }
            9 => {
                // mulhdu (OE is reserved and must be 0)
                if oe {
                    return Err(Error::Execution(format!(
                        "mulhdu at PC {pc:#x}: invalid form (OE must be 0)"
                    )));
                }
                let p = (ra_val as u128) * (rb_val as u128);
                let res = (p >> 64) as u64;
                self.gpr[rt] = res;
                if rc {
                    self.set_cr0(res);
                }
                return Ok(());
            }
            75 => {
                // mulhw (OE is reserved and must be 0)
                if oe {
                    return Err(Error::Execution(format!(
                        "mulhw at PC {pc:#x}: invalid form (OE must be 0)"
                    )));
                }
                let p = (ra_val as i32 as i64) * (rb_val as i32 as i64);
                let res = ((p >> 32) as i32) as i64 as u64;
                self.gpr[rt] = res;
                if rc {
                    self.set_cr0(res);
                }
                return Ok(());
            }
            11 => {
                // mulhwu (OE is reserved and must be 0)
                if oe {
                    return Err(Error::Execution(format!(
                        "mulhwu at PC {pc:#x}: invalid form (OE must be 0)"
                    )));
                }
                let p = (ra_val as u32 as u64) * (rb_val as u32 as u64);
                let res = (p >> 32) as u32 as u64;
                self.gpr[rt] = res;
                if rc {
                    self.set_cr0(res);
                }
                return Ok(());
            }
            235 => {
                // mullw: full 64-bit product of the low-order 32 bits.
                let p = (ra_val as i32 as i64) * (rb_val as i32 as i64);
                let res = p as u64;
                let ov = p != (p as i32 as i64);
                self.gpr[rt] = res;
                if oe {
                    self.set_ov(ov);
                }
                if rc {
                    self.set_cr0(res);
                }
                return Ok(());
            }
            489 => {
                // divd
                let (x, y) = (ra_val as i64, rb_val as i64);
                if y == 0 || (x == i64::MIN && y == -1) {
                    let reason = if y == 0 { "division by zero" } else { "signed division overflow" };
                    return self.div_invalid(rt, rc, oe, "divd", pc, reason);
                }
                let res = (x / y) as u64;
                self.gpr[rt] = res;
                if oe {
                    self.set_ov(false);
                }
                if rc {
                    self.set_cr0(res);
                }
                return Ok(());
            }
            457 => {
                // divdu
                if rb_val == 0 {
                    return self.div_invalid(rt, rc, oe, "divdu", pc, "division by zero");
                }
                let res = ra_val / rb_val;
                self.gpr[rt] = res;
                if oe {
                    self.set_ov(false);
                }
                if rc {
                    self.set_cr0(res);
                }
                return Ok(());
            }
            491 => {
                // divw
                let (x, y) = (ra_val as i32, rb_val as i32);
                if y == 0 || (x == i32::MIN && y == -1) {
                    let reason = if y == 0 { "division by zero" } else { "signed division overflow" };
                    return self.div_invalid(rt, rc, oe, "divw", pc, reason);
                }
                let res = (x / y) as i64 as u64;
                self.gpr[rt] = res;
                if oe {
                    self.set_ov(false);
                }
                if rc {
                    self.set_cr0(res);
                }
                return Ok(());
            }
            459 => {
                // divwu
                let (x, y) = (ra_val as u32, rb_val as u32);
                if y == 0 {
                    return self.div_invalid(rt, rc, oe, "divwu", pc, "division by zero");
                }
                let res = (x / y) as u64;
                self.gpr[rt] = res;
                if oe {
                    self.set_ov(false);
                }
                if rc {
                    self.set_cr0(res);
                }
                return Ok(());
            }
            _ => {}
        }

        // X-form instructions.
        match xo {
            0 | 32 => {
                // cmp / cmpl
                let bf = (word >> 23) & 7;
                let l = (word >> 21) & 1;
                self.set_cr_cmp(bf, ra_val, rb_val, xo == 0, l == 1);
            }
            4 | 68 => {
                // tw / td
                let to = (word >> 21) & 31;
                let wide = xo == 68;
                let name = if wide { "td" } else { "tw" };
                if trap_taken(to, ra_val, rb_val, wide) {
                    return Err(Error::Execution(format!(
                        "{name} at PC {pc:#x}: trap taken (TO={to:#x}, rA={ra_val:#x}, rB={rb_val:#x})"
                    )));
                }
            }
            19 => {
                // mfcr
                self.gpr[rt] = self.cr as u64;
            }
            144 => {
                // mtcrf
                let fxm = ((word >> 12) & 0xff) as u32;
                for i in 0..8u32 {
                    if (fxm & (0x80 >> i)) != 0 {
                        let val = ((rs_val >> (28 - 4 * i)) & 0xf) as u32;
                        self.set_cr_field(i, val);
                    }
                }
            }
            339 => {
                // mfspr
                let spr = ((word >> 16) & 0x1f) | (((word >> 11) & 0x1f) << 5);
                let val = match spr {
                    SPR_XER => self.xer,
                    SPR_LR => self.lr,
                    SPR_CTR => self.ctr,
                    _ => {
                        return Err(Error::Unsupported(format!(
                            "mfspr at PC {pc:#x}: SPR {spr} is not implemented"
                        )));
                    }
                };
                self.gpr[rt] = val;
            }
            467 => {
                // mtspr
                let spr = ((word >> 16) & 0x1f) | (((word >> 11) & 0x1f) << 5);
                match spr {
                    SPR_XER => self.xer = rs_val & XER_MASK,
                    SPR_LR => self.lr = rs_val,
                    SPR_CTR => self.ctr = rs_val,
                    _ => {
                        return Err(Error::Unsupported(format!(
                            "mtspr at PC {pc:#x}: SPR {spr} is not implemented"
                        )));
                    }
                }
            }
            371 => {
                return Err(Error::Unsupported(format!(
                    "mftb at PC {pc:#x}: time base register is not implemented"
                )));
            }
            83 => {
                return Err(Error::Unsupported(format!(
                    "mfmsr at PC {pc:#x}: privileged MSR access is not supported"
                )));
            }
            146 => {
                return Err(Error::Unsupported(format!(
                    "mtmsr at PC {pc:#x}: privileged MSR access is not supported"
                )));
            }
            20 | 84 | 150 | 214 => {
                return Err(Error::Unsupported(format!(
                    "atomic reservation instruction {word:#010x} at PC {pc:#x} is not implemented"
                )));
            }
            23 | 55 | 87 | 119 | 279 | 311 | 343 | 375 | 21 | 53 => {
                // Indexed integer loads: (bytes, signed, update, name).
                let (bytes, signed, update, name) = match xo {
                    23 => (4, false, false, "lwzx"),
                    55 => (4, false, true, "lwzux"),
                    87 => (1, false, false, "lbzx"),
                    119 => (1, false, true, "lbzux"),
                    279 => (2, false, false, "lhzx"),
                    311 => (2, false, true, "lhzux"),
                    343 => (2, true, false, "lhax"),
                    375 => (2, true, true, "lhaux"),
                    21 => (8, false, false, "ldx"),
                    53 => (8, false, true, "ldux"),
                    _ => unreachable!(),
                };
                let ea = self.ea(ra, rb_val);
                self.gpr_load(ea, ra, rt, bytes, signed, update, name, pc)?;
            }
            151 | 183 | 215 | 247 | 407 | 439 | 149 | 181 => {
                // Indexed integer stores: (bytes, update, name).
                let (bytes, update, name) = match xo {
                    151 => (4, false, "stwx"),
                    183 => (4, true, "stwux"),
                    215 => (1, false, "stbx"),
                    247 => (1, true, "stbux"),
                    407 => (2, false, "sthx"),
                    439 => (2, true, "sthux"),
                    149 => (8, false, "stdx"),
                    181 => (8, true, "stdux"),
                    _ => unreachable!(),
                };
                let ea = self.ea(ra, rb_val);
                self.gpr_store(ea, ra, rt, bytes, update, name, pc)?;
            }
            534 | 790 | 532 => {
                // lwbrx, lhbrx, ldbrx
                let bytes = match xo {
                    534 => 4,
                    790 => 2,
                    532 => 8,
                    _ => unreachable!(),
                };
                let ea = self.ea(ra, rb_val);
                self.gpr[rt] = Self::read_gpr_le(&self.memory, ea, bytes)?;
            }
            662 | 918 | 660 => {
                // stwbrx, sthbrx, stdbrx
                let bytes = match xo {
                    662 => 4,
                    918 => 2,
                    660 => 8,
                    _ => unreachable!(),
                };
                let ea = self.ea(ra, rb_val);
                Self::write_gpr_le(&mut self.memory, ea, rs_val, bytes)?;
            }
            24 => {
                // slw
                let n = (rb_val & 0x3f) as u32;
                let res = if n >= 32 {
                    0
                } else {
                    ((rs_val as u32) << n) as u64
                };
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            536 => {
                // srw
                let n = (rb_val & 0x3f) as u32;
                let res = if n >= 32 {
                    0
                } else {
                    ((rs_val as u32) >> n) as u64
                };
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            792 => {
                // sraw
                let (res, ca) = sraw_result(rs_val, (rb_val & 0x3f) as u32);
                self.gpr[ra] = res;
                self.set_ca(ca);
                if rc {
                    self.set_cr0(res);
                }
            }
            824 => {
                // srawi
                let (res, ca) = sraw_result(rs_val, (word >> 11) & 31);
                self.gpr[ra] = res;
                self.set_ca(ca);
                if rc {
                    self.set_cr0(res);
                }
            }
            27 => {
                // sld
                let n = (rb_val & 0x7f) as u32;
                let res = if n >= 64 { 0 } else { rs_val << n };
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            539 => {
                // srd
                let n = (rb_val & 0x7f) as u32;
                let res = if n >= 64 { 0 } else { rs_val >> n };
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            794 => {
                // srad
                let (res, ca) = srad_result(rs_val, (rb_val & 0x7f) as u32);
                self.gpr[ra] = res;
                self.set_ca(ca);
                if rc {
                    self.set_cr0(res);
                }
            }
            826 | 827 => {
                // sradi (XS-form: XO bits 21-29 = 413, bit 30 = sh5)
                let sh = (((word >> 1) & 1) << 5) | ((word >> 11) & 0x1f);
                let (res, ca) = srad_result(rs_val, sh);
                self.gpr[ra] = res;
                self.set_ca(ca);
                if rc {
                    self.set_cr0(res);
                }
            }
            28 => {
                // and
                let res = rs_val & rb_val;
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            60 => {
                // andc
                let res = rs_val & !rb_val;
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            444 => {
                // or
                let res = rs_val | rb_val;
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            412 => {
                // orc
                let res = rs_val | !rb_val;
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            316 => {
                // xor
                let res = rs_val ^ rb_val;
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            476 => {
                // nand
                let res = !(rs_val & rb_val);
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            124 => {
                // nor
                let res = !(rs_val | rb_val);
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            284 => {
                // eqv
                let res = !(rs_val ^ rb_val);
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            954 => {
                // extsb
                let res = (rs_val as i8 as i64) as u64;
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            922 => {
                // extsh
                let res = (rs_val as i16 as i64) as u64;
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            986 => {
                // extsw
                let res = (rs_val as i32 as i64) as u64;
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            26 => {
                // cntlzw
                let res = (rs_val as u32).leading_zeros() as u64;
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            58 => {
                // cntlzd
                let res = rs_val.leading_zeros() as u64;
                self.gpr[ra] = res;
                if rc {
                    self.set_cr0(res);
                }
            }
            54 | 86 | 246 | 278 | 598 | 854 | 982 => {
                // dcbst, dcbf, dcbtst, dcbt, sync/lwsync, eieio, icbi:
                // no-ops in a single-threaded interpreter without a code cache.
            }
            306 | 566 => {
                return Err(Error::Unsupported(format!(
                    "privileged TLB instruction {word:#010x} at PC {pc:#x} is not supported"
                )));
            }
            1014 => {
                return Err(Error::Unsupported(format!(
                    "dcbz at PC {pc:#x}: cache block zero is not implemented"
                )));
            }
            _ => {
                return Err(Error::Unsupported(format!(
                    "unsupported instruction {word:#010x} at PC {pc:#x} (primary opcode 31, extended opcode {xo})"
                )));
            }
        }
        Ok(())
    }

    // ----- D-form loads and stores (opcodes 32..=55) -----------------------

    fn op_mem_d(&mut self, word: u32, op: u32, pc: u64) -> Result<()> {
        let rt = ((word >> 21) & 31) as usize;
        let ra = ((word >> 16) & 31) as usize;
        let d = sign_extend((word & 0xffff) as u64, 16) as u64;
        let ea = self.ea(ra, d);
        // Every implemented D-form pair is even = normal, odd = update.
        let update = (op & 1) != 0;
        match op {
            32 | 33 => self.gpr_load(ea, ra, rt, 4, false, update, "lwzu", pc)?,
            34 | 35 => self.gpr_load(ea, ra, rt, 1, false, update, "lbzu", pc)?,
            40 | 41 => self.gpr_load(ea, ra, rt, 2, false, update, "lhzu", pc)?,
            42 | 43 => self.gpr_load(ea, ra, rt, 2, true, update, "lhau", pc)?,
            36 | 37 => self.gpr_store(ea, ra, rt, 4, update, "stwu", pc)?,
            38 | 39 => self.gpr_store(ea, ra, rt, 1, update, "stbu", pc)?,
            44 | 45 => self.gpr_store(ea, ra, rt, 2, update, "sthu", pc)?,
            48 | 49 => self.fp_load(ea, ra, rt, true, update, "lfsu", pc)?,
            50 | 51 => self.fp_load(ea, ra, rt, false, update, "lfdu", pc)?,
            52 | 53 => self.fp_store(ea, ra, rt, true, update, "stfsu", pc)?,
            54 | 55 => self.fp_store(ea, ra, rt, false, update, "stfdu", pc)?,
            46 | 47 => {
                let name = if op == 46 { "lmw" } else { "stmw" };
                return Err(Error::Unsupported(format!(
                    "{name} at PC {pc:#x}: multiple-word load/store is not implemented"
                )));
            }
            _ => {
                return Err(Error::Unsupported(format!(
                    "unsupported instruction {word:#010x} at PC {pc:#x} (primary opcode {op})"
                )));
            }
        }
        Ok(())
    }

    // ----- DS-form loads and stores (opcodes 58 and 62) --------------------

    fn op_ld(&mut self, word: u32, pc: u64) -> Result<()> {
        let rt = ((word >> 21) & 31) as usize;
        let ra = ((word >> 16) & 31) as usize;
        let ds = sign_extend(((word >> 2) & 0x3fff) as u64, 14) << 2;
        let xo = word & 3;
        let ea = self.ea(ra, ds as u64);
        match xo {
            // ld
            0 => self.gpr_load(ea, ra, rt, 8, false, false, "ld", pc),
            // ldu
            1 => self.gpr_load(ea, ra, rt, 8, false, true, "ldu", pc),
            // lwa
            2 => self.gpr_load(ea, ra, rt, 4, true, false, "lwa", pc),
            _ => Err(Error::Unsupported(format!(
                "unsupported instruction {word:#010x} at PC {pc:#x} (primary opcode 58, extended opcode {xo})"
            ))),
        }
    }

    fn op_std(&mut self, word: u32, pc: u64) -> Result<()> {
        let rt = ((word >> 21) & 31) as usize;
        let ra = ((word >> 16) & 31) as usize;
        let ds = sign_extend(((word >> 2) & 0x3fff) as u64, 14) << 2;
        let xo = word & 3;
        let ea = self.ea(ra, ds as u64);
        match xo {
            // std
            0 => self.gpr_store(ea, ra, rt, 8, false, "std", pc),
            // stdu
            1 => self.gpr_store(ea, ra, rt, 8, true, "stdu", pc),
            _ => Err(Error::Unsupported(format!(
                "unsupported instruction {word:#010x} at PC {pc:#x} (primary opcode 62, extended opcode {xo})"
            ))),
        }
    }

    // ----- floating point (opcode 63) --------------------------------------

    fn op_fp(&mut self, word: u32, pc: u64) -> Result<()> {
        let frt = ((word >> 21) & 31) as usize;
        let fra = ((word >> 16) & 31) as usize;
        let frb = ((word >> 11) & 31) as usize;
        let frc = ((word >> 6) & 31) as usize;
        let xo5 = (word >> 1) & 0x1f;
        let xo10 = (word >> 1) & 0x3ff;
        let rc = (word & 1) != 0;
        if rc {
            return Err(Error::Unsupported(format!(
                "floating-point instruction {word:#010x} at PC {pc:#x}: Rc=1 (CR1 update) is not implemented"
            )));
        }
        let fa = f64::from_bits(self.fpr[fra]);
        let fb = f64::from_bits(self.fpr[frb]);
        let fc = f64::from_bits(self.fpr[frc]);
        match xo5 {
            21 => {
                self.require_rn0("fadd", pc)?;
                self.fpr[frt] = (fa + fb).to_bits();
                return Ok(());
            }
            20 => {
                self.require_rn0("fsub", pc)?;
                self.fpr[frt] = (fa - fb).to_bits();
                return Ok(());
            }
            25 => {
                self.require_rn0("fmul", pc)?;
                self.fpr[frt] = (fa * fc).to_bits();
                return Ok(());
            }
            18 => {
                self.require_rn0("fdiv", pc)?;
                self.fpr[frt] = (fa / fb).to_bits();
                return Ok(());
            }
            22 => {
                self.require_rn0("fsqrt", pc)?;
                self.fpr[frt] = fb.sqrt().to_bits();
                return Ok(());
            }
            23 => {
                let r = if fa >= 0.0 { fc } else { fb };
                self.fpr[frt] = r.to_bits();
                return Ok(());
            }
            29 => {
                self.require_rn0("fmadd", pc)?;
                self.fpr[frt] = fa.mul_add(fc, fb).to_bits();
                return Ok(());
            }
            28 => {
                self.require_rn0("fmsub", pc)?;
                self.fpr[frt] = fa.mul_add(fc, -fb).to_bits();
                return Ok(());
            }
            31 => {
                self.require_rn0("fnmadd", pc)?;
                self.fpr[frt] = (-fa.mul_add(fc, fb)).to_bits();
                return Ok(());
            }
            30 => {
                self.require_rn0("fnmsub", pc)?;
                self.fpr[frt] = (-fa.mul_add(fc, -fb)).to_bits();
                return Ok(());
            }
            24 | 26 => {
                return Err(Error::Unsupported(format!(
                    "floating-point estimate instruction {word:#010x} at PC {pc:#x} is not implemented"
                )));
            }
            _ => {}
        }
        match xo10 {
            0 | 32 => {
                // fcmpu / fcmpo
                let bf = (word >> 23) & 7;
                let mut nibble = 0u32;
                if fa.is_nan() || fb.is_nan() {
                    nibble |= 1; // FU (unordered)
                } else if fa < fb {
                    nibble |= 8;
                } else if fa > fb {
                    nibble |= 4;
                } else {
                    nibble |= 2;
                }
                self.set_cr_field(bf, nibble);
            }
            12 => {
                // frsp
                let v = round_to_f32(f64::from_bits(self.fpr[frb]), self.fpscr & 3);
                self.fpr[frt] = (v as f64).to_bits();
            }
            14 | 15 => {
                // fctiw / fctiwz
                let v = f64::from_bits(self.fpr[frb]);
                let rn = if xo10 == 15 {
                    1
                } else {
                    (self.fpscr & 3) as u32
                };
                let res: u32 = if v.is_nan() {
                    0x8000_0000
                } else {
                    let r = match rn {
                        0 => v.round_ties_even(),
                        1 => v.trunc(),
                        2 => v.ceil(),
                        _ => v.floor(),
                    };
                    if r > 2147483647.0 {
                        0x7fff_ffff
                    } else if r < -2147483648.0 {
                        0x8000_0000
                    } else {
                        (r as i32) as u32
                    }
                };
                // Bits 0-31 of FRT are undefined by the ISA; this interpreter clears them.
                self.fpr[frt] = res as u64;
            }
            846 => {
                // fcfid
                let v = self.fpr[frb] as i64;
                self.fpr[frt] = i64_to_f64(v, self.fpscr & 3).to_bits();
            }
            72 => {
                // fmr
                self.fpr[frt] = self.fpr[frb];
            }
            40 => {
                // fneg
                self.fpr[frt] = self.fpr[frb] ^ (1u64 << 63);
            }
            264 => {
                // fabs
                self.fpr[frt] = self.fpr[frb] & !(1u64 << 63);
            }
            136 => {
                // fnabs
                self.fpr[frt] = self.fpr[frb] | (1u64 << 63);
            }
            583 => {
                // mffs
                self.fpr[frt] = self.fpscr as u64;
            }
            711 => {
                // mtfsf (classic form: bits 6 and 15 are reserved and must be 0)
                if ((word >> 25) & 1) != 0 || ((word >> 16) & 1) != 0 {
                    return Err(Error::Unsupported(format!(
                        "mtfsf at PC {pc:#x}: L/W extended form is not implemented"
                    )));
                }
                let flm = ((word >> 17) & 0xff) as u32;
                let src = self.fpr[frb] as u32;
                for i in 0..8u32 {
                    if (flm & (0x80 >> i)) != 0 {
                        let shift = 28 - 4 * i;
                        let mask = 0xfu32 << shift;
                        self.fpscr = (self.fpscr & !mask) | (src & mask);
                    }
                }
            }
            70 | 38 => {
                // mtfsb0 / mtfsb1
                let bt = (word >> 21) & 31;
                let mask = 1u32 << (31 - bt);
                if xo10 == 70 {
                    self.fpscr &= !mask;
                } else {
                    self.fpscr |= mask;
                }
            }
            _ => {
                return Err(Error::Unsupported(format!(
                    "unsupported instruction {word:#010x} at PC {pc:#x} (primary opcode 63, extended opcode {xo10})"
                )));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine_with(code: &[u32]) -> Ppc64 {
        let mut mem = Memory::new();
        mem.map_zero(0x10000, 0x1000).unwrap();
        let mut bytes = Vec::new();
        for w in code {
            bytes.extend_from_slice(&w.to_be_bytes());
        }
        mem.write_bytes(0x10000, &bytes).unwrap();
        let mut cpu = Ppc64::new(mem);
        cpu.pc = 0x10000;
        cpu
    }

    #[test]
    fn addi_and_add() {
        let mut cpu = machine_with(&[0x3860_0005, 0x3880_0007, 0x7ca3_2214]);
        cpu.run(3).unwrap();
        assert_eq!(cpu.gpr[3], 5);
        assert_eq!(cpu.gpr[4], 7);
        assert_eq!(cpu.gpr[5], 12);
        assert_eq!(cpu.pc, 0x1000c);
    }

    #[test]
    fn subf_and_neg() {
        let mut cpu = machine_with(&[0x7c64_2850, 0x7cc3_00d0]);
        cpu.gpr[4] = 10;
        cpu.gpr[5] = 3;
        cpu.run(2).unwrap();
        assert_eq!(cpu.gpr[3], (-7i64) as u64);
        assert_eq!(cpu.gpr[6], 7);
        assert_eq!(cpu.xer & XER_CA, 0);
    }

    #[test]
    fn carry_and_extended_add() {
        let mut cpu = machine_with(&[0x7ca3_2014, 0x7cc5_0194]);
        cpu.gpr[3] = u64::MAX;
        cpu.gpr[4] = 1;
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[5], 0);
        assert_ne!(cpu.xer & XER_CA, 0);
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[6], 1);
        assert_eq!(cpu.xer & XER_CA, 0);
    }

    #[test]
    fn compare_and_branch_loop() {
        // li r3,0; li r4,1; li r5,11; loop: add r3,r3,r4; addi r4,r4,1;
        // cmpdi r4,11; blt loop
        let mut cpu = machine_with(&[
            0x3860_0000,
            0x3880_0001,
            0x38a0_000b,
            0x7c63_2214,
            0x3884_0001,
            0x2c24_000b,
            0x4180_fff4,
        ]);
        cpu.run(3 + 10 * 4).unwrap();
        assert_eq!(cpu.gpr[3], 55);
        assert_eq!(cpu.gpr[4], 11);
        assert_eq!(cpu.pc, 0x1001c);
    }

    #[test]
    fn loads_and_stores_are_big_endian() {
        let mut cpu = machine_with(&[0xf864_0000, 0x80a4_0000, 0x88c4_0007, 0xa0e4_0006]);
        cpu.gpr[3] = 0x1122_3344_5566_7788;
        cpu.gpr[4] = 0x10100;
        cpu.run(4).unwrap();
        assert_eq!(cpu.gpr[5], 0x1122_3344);
        assert_eq!(cpu.gpr[6], 0x88);
        assert_eq!(cpu.gpr[7], 0x7788);
        assert_eq!(cpu.memory.read_u64(0x10100).unwrap(), 0x1122_3344_5566_7788);
    }

    #[test]
    fn byte_reversed_load() {
        let mut cpu = machine_with(&[0x7ca0_242c]);
        cpu.gpr[4] = 0x10100;
        cpu.memory.write_u32(0x10100, 0x1122_3344).unwrap();
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[5], 0x4433_2211);
    }

    #[test]
    fn rotates_and_shifts() {
        // rlwinm r3,r4,0,0,31; rldicl r3,r4,32,32; sradi r3,r4,32
        let mut cpu = machine_with(&[0x5483_003e, 0x7883_0022, 0x7c83_0676]);
        cpu.gpr[4] = 0xffff_ffff_8000_0001;
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[3], 0x0000_0000_8000_0001);
        cpu.gpr[4] = 0x1122_3344_5566_7788;
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[3], 0x0000_0000_1122_3344);
        cpu.gpr[4] = 0xffff_ffff_8000_0000;
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[3], u64::MAX);
        assert_ne!(cpu.xer & XER_CA, 0);
    }

    #[test]
    fn floating_point_add_and_store() {
        let mut cpu = machine_with(&[0xc823_0000, 0xfc61_102a, 0xd863_0008]);
        cpu.gpr[3] = 0x10100;
        cpu.memory.write_u64(0x10100, 1.5f64.to_bits()).unwrap();
        cpu.fpr[2] = 2.25f64.to_bits();
        cpu.run(3).unwrap();
        assert_eq!(f64::from_bits(cpu.fpr[3]), 3.75);
        assert_eq!(f64::from_bits(cpu.memory.read_u64(0x10108).unwrap()), 3.75);
    }

    #[test]
    fn unsupported_instruction_fails_loudly() {
        let mut cpu = machine_with(&[0x0000_0000]);
        let err = cpu.step().unwrap_err().to_string();
        assert!(err.contains("unsupported instruction"), "{err}");
        assert!(err.contains("0x10000"), "{err}");
        assert_eq!(cpu.pc, 0x10000);
        assert_eq!(cpu.instructions, 0);
    }

    #[test]
    fn syscall_outside_lv2_subset_fails_loudly() {
        let mut cpu = machine_with(&[0x4400_0002]);
        cpu.gpr[11] = 42;
        let err = cpu.step().unwrap_err().to_string();
        assert!(err.contains("LV2 syscall 42"), "{err}");
        assert!(err.contains("not implemented"), "{err}");
        assert_eq!(cpu.pc, 0x10000, "failed sc must not advance the PC");
    }

    #[test]
    fn unmapped_memory_fails_loudly() {
        let mut cpu = machine_with(&[0x8064_0000]);
        cpu.gpr[4] = 0xdead_0000;
        let err = cpu.step().unwrap_err().to_string();
        assert!(err.contains("unmapped memory read"), "{err}");
        assert!(err.contains("0xdead0000"), "{err}");
    }

    #[test]
    fn division_by_zero_fails_loudly() {
        let mut cpu = machine_with(&[0x7c64_2bd2]);
        cpu.gpr[4] = 10;
        cpu.gpr[5] = 0;
        let err = cpu.step().unwrap_err().to_string();
        assert!(err.contains("division by zero"), "{err}");
    }

    #[test]
    fn trap_taken_fails_loudly_and_untaken_continues() {
        let mut cpu = machine_with(&[0x0fe0_0000]);
        let err = cpu.step().unwrap_err().to_string();
        assert!(err.contains("trap taken"), "{err}");

        let mut cpu = machine_with(&[0x0c83_0005, 0x3860_0001]);
        cpu.gpr[3] = 1;
        cpu.run(2).unwrap();
        assert_eq!(cpu.gpr[3], 1);
    }

    #[test]
    fn privileged_msr_access_fails_loudly() {
        let mut cpu = machine_with(&[0x7c60_00a6]);
        let err = cpu.step().unwrap_err().to_string();
        assert!(err.contains("privileged"), "{err}");
    }

    #[test]
    fn update_form_with_ra_zero_fails_loudly() {
        let mut cpu = machine_with(&[0x8400_0004]); // lwzu r0, 4(r0)
        let err = cpu.step().unwrap_err().to_string();
        assert!(err.contains("invalid form"), "{err}");
    }

    #[test]
    fn link_counter_and_xer_sprs() {
        // mtlr r3; mflr r4; mtctr r3; mfctr r5; mtxer r3; mfxer r6
        let mut cpu = machine_with(&[
            0x7c68_03a6, 0x7c88_02a6, 0x7c69_03a6, 0x7ca9_02a6, 0x7c61_03a6, 0x7cc1_02a6,
        ]);
        cpu.gpr[3] = 0x2000_0000; // XER[CA] = bit 34
        cpu.run(6).unwrap();
        assert_eq!(cpu.gpr[4], 0x2000_0000);
        assert_eq!(cpu.gpr[5], 0x2000_0000);
        assert_eq!(cpu.gpr[6], 0x2000_0000);
        assert_ne!(cpu.xer & XER_CA, 0);
    }

    #[test]
    fn unknown_spr_fails_loudly() {
        let mut cpu = machine_with(&[0x7c7f_42a6]); // mfspr r3, 287 (PVR)
        let err = cpu.step().unwrap_err().to_string();
        assert!(err.contains("SPR 287"), "{err}");
    }

    #[test]
    fn branch_to_link_and_count_registers() {
        let mut cpu = machine_with(&[0x4e80_0421]); // bctrl
        cpu.ctr = 0x10100;
        cpu.step().unwrap();
        assert_eq!(cpu.pc, 0x10100);
        assert_eq!(cpu.lr, 0x10004);

        let mut cpu = machine_with(&[0x4e80_0021]); // blrl
        cpu.lr = 0x10100;
        cpu.step().unwrap();
        assert_eq!(cpu.pc, 0x10100);
        assert_eq!(cpu.lr, 0x10004);
    }

    #[test]
    fn control_register_ops() {
        // mtcrf 0xff, r3; mfcr r4
        let mut cpu = machine_with(&[0x7c6f_f120, 0x7c80_0026]);
        cpu.gpr[3] = 0xa5a5_a5a5;
        cpu.run(2).unwrap();
        assert_eq!(cpu.cr, 0xa5a5_a5a5);
        assert_eq!(cpu.gpr[4], 0xa5a5_a5a5);

        // mcrf cr1, cr0
        let mut cpu = machine_with(&[0x4c80_0000]);
        cpu.cr = 0xa5a5_a5a5;
        cpu.step().unwrap();
        assert_eq!(cpu.cr, 0xaaa5_a5a5);

        // cror cr0[0], cr0[0], cr0[1]
        let mut cpu = machine_with(&[0x4c00_0b82]);
        cpu.cr = 0x4000_0000;
        cpu.step().unwrap();
        assert_eq!(cpu.cr, 0xc000_0000);
    }

    #[test]
    fn shifts_and_sign_extension() {
        // srawi r3,r4,4; sraw r3,r4,r5; sld; srd; srad
        let mut cpu = machine_with(&[0x7c83_2670, 0x7c83_2e30, 0x7c83_2836, 0x7c83_2c36, 0x7c83_2e34]);
        cpu.gpr[4] = (-17i64) as u64;
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[3], (-2i64) as u64);
        assert_ne!(cpu.xer & XER_CA, 0);

        cpu.gpr[4] = 0x8000_0000;
        cpu.gpr[5] = 31;
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[3], u64::MAX);
        assert_eq!(cpu.xer & XER_CA, 0);

        cpu.gpr[4] = 1;
        cpu.gpr[5] = 4;
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[3], 16);

        cpu.gpr[4] = 0x100;
        cpu.gpr[5] = 4;
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[3], 0x10);

        cpu.gpr[4] = (-16i64) as u64;
        cpu.gpr[5] = 2;
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[3], (-4i64) as u64);

        // extsb r3,r4; cntlzw r3,r4
        let mut cpu = machine_with(&[0x7c83_0774, 0x7c83_0034]);
        cpu.gpr[4] = 0x80;
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[3], (-128i64) as u64);
        cpu.gpr[4] = 1;
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[3], 31);
    }

    #[test]
    fn multiply_and_divide() {
        // mulld r3,r4,r5; divd r3,r4,r5; mullw r3,r4,r5; mulhw r3,r4,r5
        let mut cpu = machine_with(&[0x7c64_29d2, 0x7c64_2bd2, 0x7c64_29d6, 0x7c64_2896]);
        cpu.gpr[4] = 6;
        cpu.gpr[5] = 7;
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[3], 42);
        cpu.gpr[4] = 100;
        cpu.gpr[5] = 7;
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[3], 14);
        cpu.gpr[4] = 0x1_0000;
        cpu.gpr[5] = 0x1_0000;
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[3], 0x1_0000_0000);
        cpu.gpr[4] = 0x4000_0000;
        cpu.gpr[5] = 4;
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[3], 1);
    }

    #[test]
    fn update_loads_stores_and_lwa() {
        // lwzu r3,4(r4); stwu r3,-4(r4); lha r3,0(r4); lwa r3,0(r4)
        let mut cpu = machine_with(&[0x8464_0004, 0x9464_fffc, 0xa864_0000, 0xe864_0002]);
        cpu.gpr[4] = 0x10100;
        cpu.memory.write_u32(0x10104, 0x1122_3344).unwrap();
        cpu.run(2).unwrap();
        assert_eq!(cpu.gpr[3], 0x1122_3344);
        assert_eq!(cpu.gpr[4], 0x10100);
        assert_eq!(cpu.memory.read_u32(0x10100).unwrap(), 0x1122_3344);
        cpu.memory.write_u32(0x10100, 0x8000_8001).unwrap();
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[3], 0xffff_ffff_ffff_8000);
        cpu.run(1).unwrap();
        assert_eq!(cpu.gpr[3], 0xffff_ffff_8000_8001);
    }

    #[test]
    fn floating_point_ops() {
        // fmul f3,f1,f2; fdiv f3,f1,f2; fsqrt f3,f1; fsel f3,f1,f2,f4; fmadd f3,f1,f4,f2
        let mut cpu = machine_with(&[0xfc61_00b2, 0xfc61_1024, 0xfc60_082c, 0xfc61_112e, 0xfc61_113a]);
        cpu.fpr[1] = 2.0f64.to_bits();
        cpu.fpr[2] = 3.0f64.to_bits();
        cpu.run(1).unwrap();
        assert_eq!(f64::from_bits(cpu.fpr[3]), 6.0);
        cpu.fpr[1] = 6.0f64.to_bits();
        cpu.run(1).unwrap();
        assert_eq!(f64::from_bits(cpu.fpr[3]), 2.0);
        cpu.fpr[1] = 9.0f64.to_bits();
        cpu.run(1).unwrap();
        assert_eq!(f64::from_bits(cpu.fpr[3]), 3.0);
        cpu.fpr[1] = 1.0f64.to_bits();
        cpu.fpr[2] = 10.0f64.to_bits();
        cpu.fpr[4] = 20.0f64.to_bits();
        cpu.run(1).unwrap();
        assert_eq!(f64::from_bits(cpu.fpr[3]), 20.0);
        cpu.fpr[1] = 2.0f64.to_bits();
        cpu.fpr[2] = 3.0f64.to_bits();
        cpu.fpr[4] = 4.0f64.to_bits();
        cpu.run(1).unwrap();
        // fmadd FRT,FRA,FRC,FRB = FRA*FRC + FRB = 2*4 + 3
        assert_eq!(f64::from_bits(cpu.fpr[3]), 11.0);

        // fcmpu cr0,f1,f2; fctiwz f3,f1; fcfid f3,f1; mffs f3; mtfsf 0xff,f1
        let mut cpu = machine_with(&[
            0xfc01_1000, 0xfc60_081e, 0xfc60_0e9c, 0xfc60_048e, 0xfdfe_0d8e,
        ]);
        cpu.fpr[1] = 1.0f64.to_bits();
        cpu.fpr[2] = 2.0f64.to_bits();
        cpu.run(1).unwrap();
        assert_eq!(cpu.cr, 0x8000_0000);
        cpu.fpr[1] = (-3.9f64).to_bits();
        cpu.run(1).unwrap();
        assert_eq!(cpu.fpr[3], 0xffff_fffd);
        cpu.fpr[1] = 42;
        cpu.run(1).unwrap();
        assert_eq!(f64::from_bits(cpu.fpr[3]), 42.0);
        cpu.fpscr = 0x1234_5678;
        cpu.run(1).unwrap();
        assert_eq!(cpu.fpr[3], 0x1234_5678);
        cpu.fpr[1] = 0xffff_ffff_8765_4321;
        cpu.run(1).unwrap();
        assert_eq!(cpu.fpscr, 0x8765_4321);
    }

    #[test]
    fn word_traps_use_low_32_bits() {
        // tw 16,r3,r4: low 32 bits are -1 and 1, so signed less-than traps,
        // even though the full 64-bit values are 0x1_ffff_ffff and 1.
        let mut cpu = machine_with(&[0x7e03_2008]);
        cpu.gpr[3] = 0x0000_0001_ffff_ffff;
        cpu.gpr[4] = 1;
        let err = cpu.step().unwrap_err().to_string();
        assert!(err.contains("tw at PC 0x10000: trap taken"), "{err}");

        // twi 16,r3,0: low 32 bits are -1, so signed less-than traps.
        let mut cpu = machine_with(&[0x0e03_0000]);
        cpu.gpr[3] = 0x0000_0001_ffff_ffff;
        let err = cpu.step().unwrap_err().to_string();
        assert!(err.contains("twi at PC 0x10000: trap taken"), "{err}");

        // td 16,r3,r4 compares all 64 bits: 0x1_ffff_ffff > 1, so no trap.
        let mut cpu = machine_with(&[0x7e03_2088]);
        cpu.gpr[3] = 0x0000_0001_ffff_ffff;
        cpu.gpr[4] = 1;
        cpu.step().unwrap();
        assert_eq!(cpu.pc, 0x10004);
    }

    #[test]
    fn multiple_word_load_store_fails_loudly() {
        for (word, name) in [(0xb864_0000, "lmw"), (0xbc64_0000, "stmw")] {
            let mut cpu = machine_with(&[word]);
            let err = cpu.step().unwrap_err().to_string();
            assert!(err.contains(name), "{err}");
            assert!(err.contains("not implemented"), "{err}");
        }
    }

    #[test]
    fn fctiw_saturates_and_rounds() {
        // fctiw f3,f1 (XO=14)
        let mut cpu = machine_with(&[0xfc60_081c]);
        for (input, expected) in [
            (2147483648.0f64, 0x7fff_ffffu64),
            (-2147483649.0, 0x8000_0000),
            (f64::NAN, 0x8000_0000),
            (2147483647.9, 0x7fff_ffff),
        ] {
            cpu.pc = 0x10000;
            cpu.fpr[1] = input.to_bits();
            cpu.step().unwrap();
            assert_eq!(cpu.fpr[3], expected);
        }
        for (input, rn, expected) in [
            (1.1f64, 2u32, 2u64),
            (-1.1, 3, 0xffff_fffe),
            (-1.9, 1, 0xffff_ffff),
        ] {
            cpu.pc = 0x10000;
            cpu.fpr[1] = input.to_bits();
            cpu.fpscr = rn;
            cpu.step().unwrap();
            assert_eq!(cpu.fpr[3], expected);
        }
    }

    #[test]
    fn division_overflow_enable() {
        // divdo r3,r4,r5 (XO=489, OE=1); divd r3,r4,r5 (XO=489, OE=0)
        let mut cpu = machine_with(&[0x7c64_2fd2, 0x7c64_2bd2]);
        cpu.xer = XER_OV | XER_SO;
        cpu.gpr[4] = 100;
        cpu.gpr[5] = 7;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[3], 14);
        assert_eq!(cpu.xer & XER_OV, 0);
        assert_ne!(cpu.xer & XER_SO, 0);

        // divdo with divisor 0 sets OV/SO and leaves RT undefined (unchanged).
        cpu.pc = 0x10000;
        cpu.gpr[3] = 0x1234;
        cpu.gpr[5] = 0;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[3], 0x1234);
        assert_ne!(cpu.xer & XER_OV, 0);
        assert_ne!(cpu.xer & XER_SO, 0);

        // divd (OE=0) with divisor 0 fails loudly.
        cpu.pc = 0x10004;
        let err = cpu.step().unwrap_err().to_string();
        assert!(err.contains("division by zero"), "{err}");

        // divdo with INT64_MIN / -1 sets OV/SO.
        cpu.pc = 0x10000;
        cpu.xer = 0;
        cpu.gpr[4] = i64::MIN as u64;
        cpu.gpr[5] = u64::MAX;
        cpu.step().unwrap();
        assert_ne!(cpu.xer & XER_OV, 0);
        assert_ne!(cpu.xer & XER_SO, 0);
    }

    #[test]
    fn multiply_high_rejects_oe() {
        // mulhwo r3,r4,r5 and mulhdo r3,r4,r5 have reserved OE=1.
        for (word, name) in [(0x7c64_2c96, "mulhw"), (0x7c64_2c92, "mulhd")] {
            let mut cpu = machine_with(&[word]);
            let err = cpu.step().unwrap_err().to_string();
            assert!(err.contains(name), "{err}");
            assert!(err.contains("invalid form"), "{err}");
        }
    }

    #[test]
    fn fp_rounding_modes_for_conversions() {
        // frsp f3,f1; fcfid f3,f1
        let mut cpu = machine_with(&[0xfc60_0818, 0xfc60_0e9c]);
        let v = 1.0f64 + 2.0f64.powi(-24) + 2.0f64.powi(-40);
        cpu.fpr[1] = v.to_bits();
        cpu.fpscr = 0;
        cpu.step().unwrap();
        assert_eq!(cpu.fpr[3], (1.0f64 + 2.0f64.powi(-23)).to_bits());
        cpu.pc = 0x10000;
        cpu.fpscr = 1; // toward zero
        cpu.step().unwrap();
        assert_eq!(cpu.fpr[3], 1.0f64.to_bits());

        // fcfid with i64::MAX: RN=0 gives 2^63, RN=1 gives 2^63 - 1024.
        cpu.pc = 0x10004;
        cpu.fpr[1] = i64::MAX as u64;
        cpu.fpscr = 0;
        cpu.step().unwrap();
        assert_eq!(cpu.fpr[3], 9223372036854775808.0f64.to_bits());
        cpu.pc = 0x10004;
        cpu.fpscr = 1;
        cpu.step().unwrap();
        assert_eq!(cpu.fpr[3], 9223372036854774784.0f64.to_bits());
    }

    #[test]
    fn stfs_uses_isa_single_storage_conversion() {
        // stfs f1,0(r3); stfsu f1,4(r3)
        let mut cpu = machine_with(&[0xd023_0000, 0xd423_0004]);
        cpu.gpr[3] = 0x10100;

        // 1 + 2^-24 + 2^-40: the fraction is truncated, not rounded, even
        // with the default round-to-nearest mode.
        let v = 1.0f64 + 2.0f64.powi(-24) + 2.0f64.powi(-40);
        cpu.fpr[1] = v.to_bits();
        cpu.fpscr = 0;
        cpu.step().unwrap();
        assert_eq!(cpu.memory.read_u32(0x10100).unwrap(), 0x3f80_0000);

        // Out-of-range magnitudes copy the exponent/fraction bits as the ISA
        // defines; +inf, NaN and -0 keep their single bit patterns.
        for (double, single) in [
            (0x7fe0_1234_5678_9abc, 0x7f00_91a2),
            (0x7ff0_0000_0000_0000, 0x7f80_0000),
            (0x7ff8_0000_0000_0000, 0x7fc0_0000),
            (0x8000_0000_0000_0000, 0x8000_0000),
        ] {
            cpu.pc = 0x10000;
            cpu.fpr[1] = double;
            cpu.step().unwrap();
            assert_eq!(
                cpu.memory.read_u32(0x10100).unwrap(),
                single,
                "double {double:#x}"
            );
        }

        // 2^-127 (double exponent 896) becomes the single denormal 2^-127.
        cpu.pc = 0x10000;
        cpu.fpr[1] = 0x3800_0000_0000_0000;
        cpu.step().unwrap();
        assert_eq!(cpu.memory.read_u32(0x10100).unwrap(), 0x0040_0000);

        // Below the single denormal range the ISA leaves the result
        // undefined; this interpreter stores zero.
        cpu.pc = 0x10000;
        cpu.fpr[1] = 0x00a0_0000_0000_0000;
        cpu.step().unwrap();
        assert_eq!(cpu.memory.read_u32(0x10100).unwrap(), 0);

        // stfsu f1,4(r3) stores the same conversion and updates r3; FPSCR[RN]
        // does not affect it.
        cpu.pc = 0x10004;
        cpu.fpr[1] = 1.5f64.to_bits();
        cpu.fpscr = 1;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[3], 0x10104);
        assert_eq!(cpu.memory.read_u32(0x10104).unwrap(), 0x3fc0_0000);
    }

    #[test]
    fn fp_load_update_forms_allow_ra_equal_rt() {
        // lfsu f1,4(r1): RA is a GPR and RT is an FPR, so RA=RT=1 is valid.
        let mut cpu = machine_with(&[0xc421_0004]);
        cpu.gpr[1] = 0x10100;
        cpu.memory.write_u32(0x10104, 0x3fc0_0000).unwrap(); // 1.5f32
        cpu.fpr[1] = 0xdead_beef;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[1], 0x10104);
        assert_eq!(cpu.fpr[1], 1.5f64.to_bits());

        // lfdu f1,8(r1): same rule.
        let mut cpu = machine_with(&[0xcc21_0008]);
        cpu.gpr[1] = 0x10108;
        cpu.memory.write_u64(0x10110, (-2.25f64).to_bits()).unwrap();
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[1], 0x10110);
        assert_eq!(cpu.fpr[1], (-2.25f64).to_bits());

        // RA=0 is still an invalid form for both.
        for (word, name) in [(0xc420_0004, "lfsu"), (0xcc20_0008, "lfdu")] {
            let mut cpu = machine_with(&[word]);
            let err = cpu.step().unwrap_err().to_string();
            assert!(err.contains(name), "{err}");
            assert!(err.contains("invalid form"), "{err}");
        }
    }

    #[test]
    fn write_across_page_checks_all_pages_first() {
        let mut mem = Memory::new();
        mem.map_zero(0x1000, PAGE_SIZE as u64).unwrap();

        // An 8-byte store at 0x1ffc spans into unmapped page 0x2000; the first
        // page must stay unchanged after the fault.
        let err = mem
            .write_u64(0x1ffc, 0x0102_0304_0506_0708)
            .unwrap_err()
            .to_string();
        assert!(err.contains("unmapped memory write"), "{err}");
        assert_eq!(mem.read_u32(0x1ff8).unwrap(), 0);
        assert_eq!(mem.read_u32(0x1ffc).unwrap(), 0);

        // With both pages mapped, the cross-page store succeeds.
        mem.map_zero(0x2000, PAGE_SIZE as u64).unwrap();
        mem.write_u64(0x1ffc, 0x0102_0304_0506_0708).unwrap();
        assert_eq!(mem.read_u32(0x1ffc).unwrap(), 0x0102_0304);
        assert_eq!(mem.read_u32(0x2000).unwrap(), 0x0506_0708);
    }

    #[test]
    fn nondefault_rounding_fails_loudly_for_arithmetic() {
        // fadd f3,f1,f2 with FPSCR[RN]=1 (toward zero).
        let mut cpu = machine_with(&[0xfc61_102a]);
        cpu.fpscr = 1;
        let err = cpu.step().unwrap_err().to_string();
        assert!(err.contains("rounding mode 1"), "{err}");
        assert!(err.contains("fadd"), "{err}");
    }

    #[test]
    fn sradi_shift_and_carry() {
        // sradi r3,r4,40
        let mut cpu = machine_with(&[0x7c83_4676]);
        cpu.gpr[4] = u64::MAX;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[3], u64::MAX);
        assert_ne!(cpu.xer & XER_CA, 0);

        cpu.pc = 0x10000;
        cpu.gpr[4] = 0x8000_0000_0000_0000;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[3], (i64::MIN >> 40) as u64);
        assert_eq!(cpu.xer & XER_CA, 0);
    }

    #[test]
    fn algebraic_shift_large_amounts() {
        // sraw r3,r4,r5 with shift 32; srad r3,r4,r5 with shift 64.
        let mut cpu = machine_with(&[0x7c83_2e30, 0x7c83_2e34]);
        cpu.gpr[4] = 0x8000_0000;
        cpu.gpr[5] = 32;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[3], u64::MAX);
        assert_ne!(cpu.xer & XER_CA, 0);
        cpu.gpr[4] = 0x8000_0000_0000_0000;
        cpu.gpr[5] = 64;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[3], u64::MAX);
        assert_ne!(cpu.xer & XER_CA, 0);
    }

    #[test]
    fn store_with_update_allows_ra_equal_rs() {
        // stwu r1,-16(r1): store old r1, then r1 = r1 - 16.
        let mut cpu = machine_with(&[0x9421_fff0]);
        cpu.gpr[1] = 0x10200;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[1], 0x101f0);
        assert_eq!(cpu.memory.read_u32(0x101f0).unwrap(), 0x10200);

        // stdu r1,-16(r1): store old r1, then r1 = r1 - 16.
        let mut cpu = machine_with(&[0xf821_fff1]);
        cpu.gpr[1] = 0x10200;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[1], 0x101f0);
        assert_eq!(cpu.memory.read_u64(0x101f0).unwrap(), 0x10200);

        // stwux r4,r4,r5 (RA=RS=4): store old r4, then r4 = r4 + r5.
        let mut cpu = machine_with(&[0x7c84_296e]);
        cpu.gpr[4] = 0x10100;
        cpu.gpr[5] = 4;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[4], 0x10104);
        assert_eq!(cpu.memory.read_u32(0x10104).unwrap(), 0x10100);

        // Loads with update still reject RA=RT: lwzu r3,4(r3).
        let mut cpu = machine_with(&[0x8463_0004]);
        cpu.gpr[3] = 0x10100;
        let err = cpu.step().unwrap_err().to_string();
        assert!(err.contains("invalid form"), "{err}");
    }

    #[test]
    fn fp_status_register_bits() {
        // mtfsb0 0 clears FPSCR bit 0 (the MSB); mtfsb1 31 sets bit 31 (LSB).
        let mut cpu = machine_with(&[0xfc00_008c, 0xffe0_004c]);
        cpu.fpscr = 0x8000_0000;
        cpu.step().unwrap();
        assert_eq!(cpu.fpscr, 0);
        cpu.pc = 0x10004;
        cpu.step().unwrap();
        assert_eq!(cpu.fpscr, 1);

        // mffs f3
        let mut cpu = machine_with(&[0xfc60_048e]);
        cpu.fpscr = 0x1234_5678;
        cpu.step().unwrap();
        assert_eq!(cpu.fpr[3], 0x1234_5678);

        // mtfsf with L or W set is rejected.
        for word in [0xfffe_0d8e, 0xfdff_0d8e] {
            let mut cpu = machine_with(&[word]);
            let err = cpu.step().unwrap_err().to_string();
            assert!(err.contains("L/W"), "{err}");
        }
    }

    #[test]
    fn doubleword_rotates_and_masks() {
        // Encodings from llvm-mc for RA=2, RS=3, SH/RB=4, MB/ME=5.
        let mut cpu = machine_with(&[0x7862_2140]); // rldicl r2,r3,4,5
        cpu.gpr[3] = 0x1234_5678_9abc_def0;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[2], 0x0345_6789_abcd_ef01);

        let mut cpu = machine_with(&[0x7862_2144]); // rldicr r2,r3,4,5
        cpu.gpr[3] = 0x1234_5678_9abc_def0;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[2], 0x2000_0000_0000_0000);

        let mut cpu = machine_with(&[0x7862_2148]); // rldic r2,r3,4,5
        cpu.gpr[3] = 0x1234_5678_9abc_def0;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[2], 0x0345_6789_abcd_ef00);

        let mut cpu = machine_with(&[0x7862_214c]); // rldimi r2,r3,4,5
        cpu.gpr[3] = 0x1234_5678_9abc_def0;
        cpu.gpr[2] = u64::MAX;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[2], 0xfb45_6789_abcd_ef0f);

        let mut cpu = machine_with(&[0x7862_2150]); // rldcl r2,r3,r4,5
        cpu.gpr[3] = 0x1234_5678_9abc_def0;
        cpu.gpr[4] = 4;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[2], 0x0345_6789_abcd_ef01);

        let mut cpu = machine_with(&[0x7862_2152]); // rldcr r2,r3,r4,5
        cpu.gpr[3] = 0x1234_5678_9abc_def0;
        cpu.gpr[4] = 4;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[2], 0x2000_0000_0000_0000);

        // rldicl r2,r3,0,32: MB=32 encodes its high bit in bit 26.
        let mut cpu = machine_with(&[0x7862_0020]);
        cpu.gpr[3] = 0x1234_5678_9abc_def0;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[2], 0x0000_0000_9abc_def0);

        // Wrapping masks (MB > ME) must keep the wrapped bits, not zero them.
        let mut cpu = machine_with(&[0x7862_022a]); // rldic r2,r3,32,40
        cpu.gpr[3] = 0x1234_5678_9abc_def0;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[2], 0x9abc_def0_0034_5678);

        let mut cpu = machine_with(&[0x7862_022e]); // rldimi r2,r3,32,40
        cpu.gpr[3] = 0x1234_5678_9abc_def0;
        cpu.gpr[2] = u64::MAX;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[2], 0x9abc_def0_ff34_5678);
    }

    #[test]
    fn word_rotates_in_64_bit_mode() {
        // rlwinm r3,r4,0,29,3 (wrapping mask)
        let mut cpu = machine_with(&[0x5483_0746]);
        cpu.gpr[4] = 0xdead_beef_f234_5679;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[3], 0xf234_5679_f000_0001);

        // rlwinm r3,r4,0,0,31 clears the high-order 32 bits.
        let mut cpu = machine_with(&[0x5483_003e]);
        cpu.gpr[4] = 0xdead_beef_f234_5679;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[3], 0x0000_0000_f234_5679);

        // rlwimi r3,r4,0,24,31 preserves the high-order 32 bits of r3.
        let mut cpu = machine_with(&[0x5083_063e]);
        cpu.gpr[3] = 0xdead_beef_1111_2222;
        cpu.gpr[4] = 0xcafe_babe_f234_5679;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[3], 0xdead_beef_1111_2279);

        // rlwimi r3,r4,0,29,3 (wrapping mask) replaces the high half too.
        let mut cpu = machine_with(&[0x5083_0746]);
        cpu.gpr[3] = 0xdead_beef_1111_2222;
        cpu.gpr[4] = 0xcafe_babe_f234_5679;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[3], 0xf234_5679_f111_2221);

        // rlwnm r3,r4,r5,29,3 (wrapping mask)
        let mut cpu = machine_with(&[0x5c83_2f46]);
        cpu.gpr[4] = 0xdead_beef_1234_5678;
        cpu.gpr[5] = 4;
        cpu.step().unwrap();
        assert_eq!(cpu.gpr[3], 0x2345_6781_2000_0001);
    }
}
