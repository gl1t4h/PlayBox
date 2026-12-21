//! Cell SPU interpreter and the first SPURS taskset task host.
//!
//! This module implements the integer SPU instruction subset used by the
//! SPURS taskset policy and the `inflateServer` task in the tested game, plus
//! the SPU MFC channels that task uses (DMA GET/PUT, GETLLAR, PUTLLC,
//! PUTLLUC, tag updates and atomic status). The local store is a flat 256 KiB
//! byte array; SPU registers are stored in local-store byte order (word 0 is
//! the preferred word) so MFC transfers and `lqd`/`stqd` are direct byte
//! copies.
//!
//! Unsupported instructions, MFC commands and channels fail loudly with the
//! local-store PC and instruction word. Floating-point, decimal and other
//! vector operations outside this subset are not emulated.

use crate::ppc::Memory;
use crate::{Error, Result};

/// SPU local-store size in bytes.
pub const SPU_LS_SIZE: usize = 0x4_0000;
/// First local-store address available to a SPURS task.
const SPURS_TASK_TOP: u32 = 0x3000;
/// End of the task area and of the local store.
const SPURS_TASK_BOTTOM: u32 = 0x4_0000;
/// Address of the SPURS taskset context planted before a task starts.
const SPURS_CONTEXT_ADDR: usize = 0x2700;
/// SPURS taskset policy syscall entry inside the local store.
const SPURS_SYSCALL_ADDR: u32 = 0xA70;
/// `CellSpursTaskset::TaskInfo` offset and size.
const TASK_INFO_OFFSET: u64 = 0x80;
const TASK_INFO_SIZE: usize = 48;
/// Maximum instructions a single task run may execute before it must block,
/// exit or fail.
const MAX_TASK_INSTRUCTIONS: u64 = 20_000_000;

/// State of an emulated SPURS task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpuTaskState {
    Running,
    /// Blocked in the SPURS WAIT_SIGNAL or RECV_WKL_FLAG syscall.
    Blocked,
    Exited,
}

/// One SPURS task: 256 KiB local store, 128 registers and the MFC channel
/// state needed to run it until it blocks or exits.
#[derive(Debug, Clone)]
pub struct SpuTask {
    pub taskset: u64,
    pub task_id: u32,
    pub state: SpuTaskState,
    /// Next local-store instruction address.
    pub pc: u32,
    /// 128 vector registers in local-store byte order.
    pub regs: [[u8; 16]; 128],
    /// Local store.
    pub ls: Vec<u8>,
    mfc_lsa: u32,
    mfc_eah: u32,
    mfc_eal: u32,
    mfc_size: u16,
    mfc_tag: u8,
    mfc_tag_mask: u32,
    tag_stat: Option<u32>,
    atomic_stat: Option<u32>,
    reservation: Option<(u64, [u8; 128])>,
    out_mbox: Option<u32>,
    out_intr_mbox: Option<u32>,
    /// Instructions executed by this task.
    pub instructions: u64,
    /// Exit status recorded by EXIT or STOP (if any).
    pub exit_code: Option<u32>,
}

fn be16(b: &[u8; 16], off: usize) -> u16 {
    u16::from_be_bytes([b[off], b[off + 1]])
}

fn be32(b: &[u8; 16], off: usize) -> u32 {
    u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn pref(b: &[u8; 16]) -> u32 {
    be32(b, 0)
}

fn pref_h(b: &[u8; 16]) -> u16 {
    be16(b, 2)
}

fn bytes32(v: u32) -> [u8; 4] {
    v.to_be_bytes()
}

fn words(b: &[u8; 16]) -> [u32; 4] {
    [
        be32(b, 0),
        be32(b, 4),
        be32(b, 8),
        be32(b, 12),
    ]
}

fn from_words(w: [u32; 4]) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (i, v) in w.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&bytes32(*v));
    }
    out
}

fn halfs(b: &[u8; 16]) -> [u16; 8] {
    let mut out = [0u16; 8];
    for (i, h) in out.iter_mut().enumerate() {
        *h = be16(b, i * 2);
    }
    out
}

fn from_halfs(h: [u16; 8]) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (i, v) in h.iter().enumerate() {
        out[i * 2..i * 2 + 2].copy_from_slice(&v.to_be_bytes());
    }
    out
}

/// A vector with only the preferred word set (`v128::from32r`).
fn from32r(v: u32) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&bytes32(v));
    out
}

fn set_pref(b: &mut [u8; 16], v: u32) {
    b[0..4].copy_from_slice(&bytes32(v));
}

fn map_w(a: &[u8; 16], mut f: impl FnMut(u32) -> u32) -> [u8; 16] {
    let w = words(a);
    from_words([f(w[0]), f(w[1]), f(w[2]), f(w[3])])
}

fn map2_w(a: &[u8; 16], b: &[u8; 16], mut f: impl FnMut(u32, u32) -> u32) -> [u8; 16] {
    let (wa, wb) = (words(a), words(b));
    from_words([
        f(wa[0], wb[0]),
        f(wa[1], wb[1]),
        f(wa[2], wb[2]),
        f(wa[3], wb[3]),
    ])
}

fn map_h(a: &[u8; 16], mut f: impl FnMut(u16) -> u16) -> [u8; 16] {
    let h = halfs(a);
    from_halfs([
        f(h[0]),
        f(h[1]),
        f(h[2]),
        f(h[3]),
        f(h[4]),
        f(h[5]),
        f(h[6]),
        f(h[7]),
    ])
}

fn map2_h(a: &[u8; 16], b: &[u8; 16], mut f: impl FnMut(u16, u16) -> u16) -> [u8; 16] {
    let (ha, hb) = (halfs(a), halfs(b));
    from_halfs([
        f(ha[0], hb[0]),
        f(ha[1], hb[1]),
        f(ha[2], hb[2]),
        f(ha[3], hb[3]),
        f(ha[4], hb[4]),
        f(ha[5], hb[5]),
        f(ha[6], hb[6]),
        f(ha[7], hb[7]),
    ])
}

fn sign_ext16(v: u16) -> u32 {
    (v as i16 as i32) as u32
}

fn sign_ext_byte(v: u8) -> u16 {
    (v as i8 as i16) as u16
}

fn branch_target(pc: u32, imm: i32) -> u32 {
    pc.wrapping_add((imm as u32) << 2) & 0x3_fffc
}


/// `rotqby`-style byte rotate left of the 16-byte value.
fn rot_bytes(a: &[u8; 16], n: u32) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (k, slot) in out.iter_mut().enumerate() {
        *slot = a[((k as u32 + n) & 0xf) as usize];
    }
    out
}

/// `rotqmby`-style byte shift right with zero fill.
fn shr_bytes(a: &[u8; 16], n: u32) -> [u8; 16] {
    let mut out = [0u8; 16];
    if n < 16 {
        for k in n as usize..16 {
            out[k] = a[k - n as usize];
        }
    }
    out
}

/// `shlqby`-style byte shift left with zero fill.
fn shl_bytes(a: &[u8; 16], n: u32) -> [u8; 16] {
    let mut out = [0u8; 16];
    if n < 16 {
        for k in 0..(16 - n as usize) {
            out[k] = a[k + n as usize];
        }
    }
    out
}

/// Control constant used by the `cbx`/`chx`/`cwx`/`cdx` family.
fn control_constant() -> [u8; 16] {
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = 0x10 + i as u8;
    }
    out
}

fn put_u32_ls(ls: &mut [u8], off: usize, v: u32) {
    ls[off..off + 4].copy_from_slice(&v.to_be_bytes());
}

fn put_u64_ls(ls: &mut [u8], off: usize, v: u64) {
    ls[off..off + 8].copy_from_slice(&v.to_be_bytes());
}

impl SpuTask {
    /// Build a task from its `CellSpursTaskset::TaskInfo`, plant the SPURS
    /// taskset context and SPU ELF into a fresh local store, and initialize
    /// the SPU registers for the task entry point.
    pub fn from_taskset(memory: &Memory, taskset: u64, task_id: u32) -> Result<Self> {
        let info_addr = taskset
            .checked_add(TASK_INFO_OFFSET)
            .and_then(|a| a.checked_add(task_id as u64 * TASK_INFO_SIZE as u64))
            .ok_or_else(|| Error::Execution("SPU task info address overflow".into()))?;
        let info = memory.read_bytes(info_addr, TASK_INFO_SIZE).map_err(|e| {
            Error::Execution(format!(
                "SPU task {task_id}: task info at {info_addr:#x} is not readable: {e}"
            ))
        })?;
        let mut task_args = [0u8; 16];
        task_args.copy_from_slice(&info[0..16]);
        let elf_addr = u64::from_be_bytes(info[0x10..0x18].try_into().unwrap());
        let mut task_info = [0u8; TASK_INFO_SIZE];
        task_info.copy_from_slice(&info);
        let elf_field = elf_addr & !7;
        task_info[0x10..0x18].copy_from_slice(&elf_field.to_be_bytes());

        if elf_addr == 0 || elf_addr % 16 != 0 {
            return Err(Error::Execution(format!(
                "SPU task {task_id}: invalid SPU ELF address {elf_addr:#x}"
            )));
        }

        let mut ls = vec![0u8; SPU_LS_SIZE];
        // Copy the taskset header into the policy's temporary area.
        let taskset_header = memory.read_bytes(taskset, 0x80).map_err(|e| {
            Error::Execution(format!(
                "SPU task {task_id}: taskset at {taskset:#x} is not readable: {e}"
            ))
        })?;
        ls[SPURS_CONTEXT_ADDR..SPURS_CONTEXT_ADDR + 0x80].copy_from_slice(&taskset_header);
        // Copy TaskInfo (with the ELF pointer low bits masked as the policy does).
        ls[SPURS_CONTEXT_ADDR + 0x80..SPURS_CONTEXT_ADDR + 0x80 + TASK_INFO_SIZE]
            .copy_from_slice(&task_info);

        let spurs_addr = memory.read_u64(taskset + 0x60)?;
        let taskset_args = memory.read_u64(taskset + 0x68)?;
        let (entry, lowest_load) = Self::load_elf(memory, elf_addr, &mut ls, task_id)?;

        let base = SPURS_CONTEXT_ADDR;
        put_u64_ls(&mut ls, base + 0xB8, taskset); // 0x27B8 taskset pointer
        put_u32_ls(&mut ls, base + 0xC0, 0x100); // 0x27C0 kernelMgmtAddr
        put_u32_ls(&mut ls, base + 0xC4, SPURS_SYSCALL_ADDR); // 0x27C4 syscallAddr
        put_u32_ls(&mut ls, base + 0xC8, 0); // 0x27C8
        put_u32_ls(&mut ls, base + 0xCC, 0); // 0x27CC spuNum
        put_u32_ls(&mut ls, base + 0xD0, 0); // 0x27D0 dmaTagId
        put_u32_ls(&mut ls, base + 0xD4, task_id); // 0x27D4 taskId
        ls[base + 0x140..base + 0x150].copy_from_slice(b"SPURSTASK MODULE");
        put_u32_ls(&mut ls, base + 0x580, entry); // 0x2C80 savedContextLr
        put_u32_ls(&mut ls, base + 0x8B0, 0); // 0x2FB0 savedWriteTagGroupQueryMask
        put_u32_ls(&mut ls, base + 0x8B4, 0); // 0x2FB4 savedSpuWriteEventMask
        put_u32_ls(&mut ls, base + 0x8B8, 0x2700); // 0x2FB8 tasksetMgmtAddr
        put_u32_ls(&mut ls, base + 0x8BC, lowest_load); // 0x2FBC guidAddr
        put_u64_ls(&mut ls, base + 0x8C0, 0); // 0x2FC0
        put_u64_ls(&mut ls, base + 0x8C8, 0); // 0x2FC8
        put_u32_ls(&mut ls, base + 0x8D0, 0); // 0x2FD0 taskExitCode
        put_u32_ls(&mut ls, base + 0x8D4, (elf_addr & 5) as u32); // 0x2FD4

        let mut task = Self {
            taskset,
            task_id,
            state: SpuTaskState::Running,
            pc: entry,
            regs: [[0u8; 16]; 128],
            ls,
            mfc_lsa: 0,
            mfc_eah: 0,
            mfc_eal: 0,
            mfc_size: 0,
            mfc_tag: 0,
            mfc_tag_mask: 0,
            tag_stat: None,
            atomic_stat: None,
            reservation: None,
            out_mbox: None,
            out_intr_mbox: None,
            instructions: 0,
            exit_code: None,
        };
        task.regs[2] = [0u8; 16];
        task.regs[3] = task_args;
        task.regs[4][0..8].copy_from_slice(&taskset_args.to_be_bytes());
        task.regs[4][8..16].copy_from_slice(&spurs_addr.to_be_bytes());
        Ok(task)
    }

    fn load_elf(
        memory: &Memory,
        elf_addr: u64,
        ls: &mut [u8],
        task_id: u32,
    ) -> Result<(u32, u32)> {
        let hdr = memory.read_bytes(elf_addr, 52).map_err(|e| {
            Error::Execution(format!(
                "SPU task {task_id}: ELF header at {elf_addr:#x} is not readable: {e}"
            ))
        })?;
        if &hdr[0..4] != b"\x7fELF" || hdr[4] != 1 || hdr[5] != 2 {
            return Err(Error::Execution(format!(
                "SPU task {task_id}: {elf_addr:#x} is not a 32-bit big-endian ELF"
            )));
        }
        let e_type = u16::from_be_bytes([hdr[0x10], hdr[0x11]]);
        let e_machine = u16::from_be_bytes([hdr[0x12], hdr[0x13]]);
        if e_type != 2 || e_machine != 23 {
            return Err(Error::Execution(format!(
                "SPU task {task_id}: ELF at {elf_addr:#x} has type {e_type:#x} machine {e_machine:#x}, expected SPU executable"
            )));
        }
        let entry = u32::from_be_bytes([hdr[0x18], hdr[0x19], hdr[0x1a], hdr[0x1b]]);
        let phoff = u32::from_be_bytes([hdr[0x1c], hdr[0x1d], hdr[0x1e], hdr[0x1f]]) as u64;
        let phentsize = u16::from_be_bytes([hdr[0x2a], hdr[0x2b]]) as u64;
        let phnum = u16::from_be_bytes([hdr[0x2c], hdr[0x2d]]) as u64;
        if phentsize < 0x20 {
            return Err(Error::Execution(format!(
                "SPU task {task_id}: ELF program header size {phentsize:#x} is too small"
            )));
        }
        let mut lowest = SPURS_TASK_BOTTOM;
        let mut loaded = false;
        for i in 0..phnum {
            let ph_addr = elf_addr
                .checked_add(phoff)
                .and_then(|a| a.checked_add(i * phentsize))
                .ok_or_else(|| Error::Execution("SPU ELF program header address overflow".into()))?;
            let ph = memory.read_bytes(ph_addr, 0x20).map_err(|e| {
                Error::Execution(format!(
                    "SPU task {task_id}: ELF program header {i} at {ph_addr:#x} is not readable: {e}"
                ))
            })?;
            let p_type = u32::from_be_bytes([ph[0], ph[1], ph[2], ph[3]]);
            if p_type != 1 {
                continue;
            }
            let p_offset = u32::from_be_bytes([ph[4], ph[5], ph[6], ph[7]]) as u64;
            let p_vaddr = u32::from_be_bytes([ph[8], ph[9], ph[10], ph[11]]);
            let p_paddr = u32::from_be_bytes([ph[12], ph[13], ph[14], ph[15]]);
            let p_filesz = u32::from_be_bytes([ph[16], ph[17], ph[18], ph[19]]) as usize;
            let p_memsz = u32::from_be_bytes([ph[20], ph[21], ph[22], ph[23]]) as u32;
            if p_paddr >= SPURS_TASK_BOTTOM {
                break;
            }
            if p_filesz > p_memsz as usize {
                return Err(Error::Execution(format!(
                    "SPU task {task_id}: ELF segment at {p_vaddr:#x} has filesz {p_filesz:#x} > memsz {p_memsz:#x}"
                )));
            }
            let end = p_vaddr.checked_add(p_memsz).ok_or_else(|| {
                Error::Execution("SPU ELF segment address overflow".into())
            })?;
            if p_vaddr < SPURS_TASK_TOP || end > SPURS_TASK_BOTTOM {
                return Err(Error::Execution(format!(
                    "SPU task {task_id}: ELF segment {p_vaddr:#x}..{end:#x} is outside the task local store"
                )));
            }
            if p_filesz > 0 {
                let file_addr = elf_addr.checked_add(p_offset).ok_or_else(|| {
                    Error::Execution("SPU ELF segment file offset overflow".into())
                })?;
                let data = memory.read_bytes(file_addr, p_filesz).map_err(|e| {
                    Error::Execution(format!(
                        "SPU task {task_id}: ELF segment data at {file_addr:#x} (+{p_filesz:#x}) is not readable: {e}"
                    ))
                })?;
                ls[p_vaddr as usize..p_vaddr as usize + p_filesz].copy_from_slice(&data);
            }
            lowest = lowest.min(p_vaddr);
            loaded = true;
        }
        if !loaded {
            return Err(Error::Execution(format!(
                "SPU task {task_id}: ELF at {elf_addr:#x} has no loadable segment"
            )));
        }
        if entry < SPURS_TASK_TOP || entry >= SPURS_TASK_BOTTOM || entry % 4 != 0 {
            return Err(Error::Execution(format!(
                "SPU task {task_id}: ELF entry point {entry:#x} is invalid"
            )));
        }
        Ok((entry, lowest))
    }

    /// Resume a blocked task after its wait condition was signalled.
    pub fn resume(&mut self) -> Result<()> {
        if self.state != SpuTaskState::Blocked {
            return Err(Error::Execution(format!(
                "SPU task {} is not blocked (state {:?})",
                self.task_id, self.state
            )));
        }
        self.state = SpuTaskState::Running;
        set_pref(&mut self.regs[3], 0);
        self.regs[3][4..].fill(0);
        Ok(())
    }

    /// Run until the task blocks in a SPURS wait syscall, exits, or fails.
    pub fn run(&mut self, memory: &mut Memory) -> Result<()> {
        let start_instructions = self.instructions;
        while self.state == SpuTaskState::Running {
            if self.instructions - start_instructions >= MAX_TASK_INSTRUCTIONS {
                return Err(Error::Execution(format!(
                    "SPU task {} did not block or exit after {} instructions (LS PC {:#06x})",
                    self.task_id, MAX_TASK_INSTRUCTIONS, self.pc
                )));
            }
            self.step(memory)?;
            self.instructions += 1;
        }
        Ok(())
    }

    fn ls_read(&self, addr: u32) -> [u8; 16] {
        let off = (addr & 0x3_fff0) as usize;
        self.ls[off..off + 16].try_into().unwrap()
    }

    fn ls_write(&mut self, addr: u32, value: &[u8; 16]) {
        let off = (addr & 0x3_fff0) as usize;
        self.ls[off..off + 16].copy_from_slice(value);
    }

    fn step(&mut self, memory: &mut Memory) -> Result<()> {
        if self.pc == SPURS_SYSCALL_ADDR {
            return self.syscall(memory);
        }
        if self.pc < SPURS_TASK_TOP
            || self.pc >= SPURS_TASK_BOTTOM
            || self.pc % 4 != 0
        {
            return Err(Error::Execution(format!(
                "SPU task {}: PC {:#x} is outside the task local store",
                self.task_id, self.pc
            )));
        }
        let pc = self.pc;
        let off = pc as usize;
        let w = u32::from_be_bytes([
            self.ls[off],
            self.ls[off + 1],
            self.ls[off + 2],
            self.ls[off + 3],
        ]);
        let rt = (w & 0x7f) as usize;
        let ra = ((w >> 7) & 0x7f) as usize;
        let rb = ((w >> 14) & 0x7f) as usize;
        let rt4 = ((w >> 21) & 0x7f) as usize;
        let opcode = (w >> 21) & 0x7ff;
        let i7 = (w >> 14) & 0x7f;
        let i8 = (w >> 14) & 0xff;
        let si10 = (((w >> 14) & 0x3ff) as i32) << 22 >> 22;
        let i16 = (w >> 7) & 0xffff;
        let si16 = (i16 as u16 as i16) as i32;
        let i18 = (w >> 7) & 0x3ffff;
        let mut next_pc = (pc + 4) & 0x3_fffc;

        // RRR format: 4-bit major opcode in bits 28..31, RC in bits 21..27.
        match opcode & 0x780 {
            0x580 => {
                // shufb rt4, ra, rb, rc(=rt)
                let a = self.regs[ra];
                let b = self.regs[rb];
                let c = self.regs[rt];
                let mut out = [0u8; 16];
                for k in 0..16 {
                    let ctrl = c[k];
                    if ctrl & 0x80 == 0 {
                        let idx = ((!ctrl) & 0x1f) as usize;
                        out[k] = if idx < 16 { b[15 - idx] } else { a[31 - idx] };
                    } else if ctrl & 0xe0 == 0xc0 {
                        out[k] = 0xff;
                    } else if ctrl & 0xc0 == 0xc0 {
                        out[k] = 0x80;
                    } else {
                        out[k] = 0x00;
                    }
                }
                self.regs[rt4] = out;
                self.pc = next_pc;
                return Ok(());
            }
            0x400 => {
                // selb rt4, ra, rb, rc(=rt)
                let a = self.regs[ra];
                let b = self.regs[rb];
                let c = self.regs[rt];
                let mut out = [0u8; 16];
                for k in 0..16 {
                    out[k] = (c[k] & b[k]) | (!c[k] & a[k]);
                }
                self.regs[rt4] = out;
                self.pc = next_pc;
                return Ok(());
            }
            _ => {}
        }

        // LBT/LBTI hint instructions and RI18.
        match opcode & 0x7f0 {
            0x80 | 0x90 => {
                // hbra / hbrr: branch hints are no-ops.
                self.pc = next_pc;
                return Ok(());
            }
            0x210 => {
                // ila rt, i18
                self.regs[rt] = from_words([i18; 4]);
                self.pc = next_pc;
                return Ok(());
            }
            _ => {}
        }
        if opcode == 0x1ac {
            // hbr: branch hint is a no-op.
            self.pc = next_pc;
            return Ok(());
        }

        // RI10 format.
        match opcode & 0x7f8 {
            0x120 => {
                // stqd rt, si10(ra)
                let addr = pref(&self.regs[ra])
                    .wrapping_add((si10 as u32) << 4)
                    & 0x3_fff0;
                let value = self.regs[rt];
                self.ls_write(addr, &value);
                self.pc = next_pc;
                return Ok(());
            }
            0x1a0 => {
                // lqd rt, si10(ra)
                let addr = pref(&self.regs[ra])
                    .wrapping_add((si10 as u32) << 4)
                    & 0x3_fff0;
                self.regs[rt] = self.ls_read(addr);
                self.pc = next_pc;
                return Ok(());
            }
            0x0e0 => {
                // ai rt, ra, si10
                self.regs[rt] = map_w(&self.regs[ra], |v| v.wrapping_add(si10 as u32));
            }
            0x0e8 => {
                // ahi rt, ra, si10
                let imm = si10 as i16 as u16;
                self.regs[rt] = map_h(&self.regs[ra], |v| v.wrapping_add(imm));
            }
            0x060 => {
                // sfi rt, ra, si10
                self.regs[rt] = map_w(&self.regs[ra], |v| (si10 as u32).wrapping_sub(v));
            }
            0x0a0 => {
                // andi
                self.regs[rt] = map_w(&self.regs[ra], |v| v & si10 as u32);
            }
            0x0a8 => {
                // andhi
                let imm = si10 as i16 as u16;
                self.regs[rt] = map_h(&self.regs[ra], |v| v & imm);
            }
            0x0b0 => {
                // andbi
                let imm = i8 as u8;
                let mut out = self.regs[ra];
                for b in out.iter_mut() {
                    *b &= imm;
                }
                self.regs[rt] = out;
            }
            0x020 => {
                // ori
                self.regs[rt] = map_w(&self.regs[ra], |v| v | si10 as u32);
            }
            0x220 => {
                // xori
                self.regs[rt] = map_w(&self.regs[ra], |v| v ^ si10 as u32);
            }
            0x3e0 => {
                // ceqi
                self.regs[rt] = map_w(&self.regs[ra], |v| {
                    if v == si10 as u32 { 0xffff_ffff } else { 0 }
                });
            }
            0x3e8 => {
                // ceqhi
                let imm = si10 as i16 as u16;
                self.regs[rt] = map_h(&self.regs[ra], |v| {
                    if v == imm { 0xffff } else { 0 }
                });
            }
            0x3f0 => {
                // ceqbi
                let imm = i8 as u8;
                let a = self.regs[ra];
                let mut out = [0u8; 16];
                for k in 0..16 {
                    out[k] = if a[k] == imm { 0xff } else { 0 };
                }
                self.regs[rt] = out;
            }
            0x260 => {
                // cgti
                let imm = si10;
                self.regs[rt] = map_w(&self.regs[ra], |v| {
                    if (v as i32) > imm { 0xffff_ffff } else { 0 }
                });
            }
            0x268 => {
                // cgthi
                let imm = si10 as i16;
                self.regs[rt] = map_h(&self.regs[ra], |v| {
                    if (v as i16) > imm { 0xffff } else { 0 }
                });
            }
            0x270 => {
                // cgtbi
                let imm = i8 as u8 as i8;
                let a = self.regs[ra];
                let mut out = [0u8; 16];
                for k in 0..16 {
                    out[k] = if (a[k] as i8) > imm { 0xff } else { 0 };
                }
                self.regs[rt] = out;
            }
            0x2e0 => {
                // clgti (unsigned compare with sign-extended si10)
                let imm = si10 as u32;
                self.regs[rt] = map_w(&self.regs[ra], |v| {
                    if v > imm { 0xffff_ffff } else { 0 }
                });
            }
            0x2e8 => {
                // clgthi (unsigned halfword compare)
                let imm = si10 as u32 as u16;
                self.regs[rt] = map_h(&self.regs[ra], |v| {
                    if v > imm { 0xffff } else { 0 }
                });
            }
            0x2f0 => {
                // clgtbi (unsigned byte compare)
                let imm = i8 as u8;
                let a = self.regs[ra];
                let mut out = [0u8; 16];
                for k in 0..16 {
                    out[k] = if a[k] > imm { 0xff } else { 0 };
                }
                self.regs[rt] = out;
            }
            0x3f8 => {
                // heqi
                if pref(&self.regs[ra]) as i32 == si10 {
                    return Err(Error::Execution(format!(
                        "SPU task {} halted by heqi at LS PC {pc:#06x} (r{ra}={:#x})",
                        self.task_id,
                        pref(&self.regs[ra])
                    )));
                }
            }
            0x030 => {
                // orbi
                let imm = i8 as u8;
                let a = self.regs[ra];
                let mut out = a;
                for b in out.iter_mut() {
                    *b |= imm;
                }
                self.regs[rt] = out;
            }
            0x230 => {
                // xorbi
                let imm = i8 as u8;
                let a = self.regs[ra];
                let mut out = a;
                for b in out.iter_mut() {
                    *b ^= imm;
                }
                self.regs[rt] = out;
            }
            _ => {}
        }

        // RI16 format.
        match opcode & 0x7fc {
            0x204 => {
                // il rt, si16
                self.regs[rt] = from_words([si16 as u32; 4]);
                self.pc = next_pc;
                return Ok(());
            }
            0x20c => {
                // ilh rt, i16
                self.regs[rt] = from_halfs([i16 as u16; 8]);
                self.pc = next_pc;
                return Ok(());
            }
            0x208 => {
                // ilhu rt, i16
                self.regs[rt] = from_words([((i16 as u32) << 16); 4]);
                self.pc = next_pc;
                return Ok(());
            }
            0x304 => {
                // iohl rt, i16
                let old = words(&self.regs[rt]);
                let imm = i16;
                self.regs[rt] = from_words([
                    old[0] | imm,
                    old[1] | imm,
                    old[2] | imm,
                    old[3] | imm,
                ]);
                self.pc = next_pc;
                return Ok(());
            }
            0x194 => {
                // fsmbi rt, i16
                let mut out = [0u8; 16];
                for k in 0..16 {
                    if (i16 >> (15 - k)) & 1 != 0 {
                        out[k] = 0xff;
                    }
                }
                self.regs[rt] = out;
                self.pc = next_pc;
                return Ok(());
            }
            0x184 => {
                // lqa rt, i16
                let addr = ((i16 as u32) << 2) & 0x3_fff0;
                self.regs[rt] = self.ls_read(addr);
                self.pc = next_pc;
                return Ok(());
            }
            0x104 => {
                // stqa rt, i16
                let addr = ((i16 as u32) << 2) & 0x3_fff0;
                let value = self.regs[rt];
                self.ls_write(addr, &value);
                self.pc = next_pc;
                return Ok(());
            }
            0x19c => {
                // lqr rt, i16
                let addr = branch_target(pc, si16) & 0x3_fff0;
                self.regs[rt] = self.ls_read(addr);
                self.pc = next_pc;
                return Ok(());
            }
            0x11c => {
                // stqr rt, i16
                let addr = branch_target(pc, si16) & 0x3_fff0;
                let value = self.regs[rt];
                self.ls_write(addr, &value);
                self.pc = next_pc;
                return Ok(());
            }
            0x190 => {
                // br i16
                next_pc = branch_target(pc, si16);
            }
            0x100 => {
                // brz rt, i16
                if pref(&self.regs[rt]) == 0 {
                    next_pc = branch_target(pc, si16);
                }
            }
            0x108 => {
                // brnz rt, i16
                if pref(&self.regs[rt]) != 0 {
                    next_pc = branch_target(pc, si16);
                }
            }
            0x110 => {
                // brhz rt, i16
                if pref_h(&self.regs[rt]) == 0 {
                    next_pc = branch_target(pc, si16);
                }
            }
            0x118 => {
                // brhnz rt, i16
                if pref_h(&self.regs[rt]) != 0 {
                    next_pc = branch_target(pc, si16);
                }
            }
            0x198 => {
                // brsl rt, i16
                self.regs[rt] = from32r((pc + 4) & 0x3_fffc);
                next_pc = branch_target(pc, si16);
            }
            _ => {}
        }

        // RR format.
        match opcode {
            0x000 => {
                // stop
                self.state = SpuTaskState::Exited;
                self.exit_code = Some(w & 0x3fff);
                self.pc = next_pc;
                return Ok(());
            }
            0x001 | 0x201 | 0x003 => {
                // lnop, nop, dsync
            }
            0x0c0 => {
                // a
                self.regs[rt] = map2_w(&self.regs[ra], &self.regs[rb], |x, y| {
                    x.wrapping_add(y)
                });
            }
            0x0c8 => {
                // ah
                self.regs[rt] = map2_h(&self.regs[ra], &self.regs[rb], |x, y| {
                    x.wrapping_add(y)
                });
            }
            0x040 => {
                // sf rt, ra, rb = rb - ra
                self.regs[rt] = map2_w(&self.regs[rb], &self.regs[ra], |x, y| {
                    x.wrapping_sub(y)
                });
            }
            0x041 => {
                // or
                self.regs[rt] = map2_w(&self.regs[ra], &self.regs[rb], |x, y| x | y);
            }
            0x0c1 => {
                // and
                self.regs[rt] = map2_w(&self.regs[ra], &self.regs[rb], |x, y| x & y);
            }
            0x049 => {
                // nor
                self.regs[rt] = map2_w(&self.regs[ra], &self.regs[rb], |x, y| !(x | y));
            }
            0x241 => {
                // xor
                self.regs[rt] = map2_w(&self.regs[ra], &self.regs[rb], |x, y| x ^ y);
            }
            0x2c1 => {
                // andc: ra & ~rb
                self.regs[rt] = map2_w(&self.regs[ra], &self.regs[rb], |x, y| x & !y);
            }
            0x0c2 => {
                // cg
                self.regs[rt] = map2_w(&self.regs[ra], &self.regs[rb], |x, y| {
                    (((x as u64) + (y as u64)) >> 32) as u32
                });
            }
            0x340 => {
                // addx: ra + rb + (old rt & 1)
                let a = self.regs[ra];
                let b = self.regs[rb];
                let old = self.regs[rt];
                self.regs[rt] = map2_w(&a, &b, |x, y| x.wrapping_add(y));
                let mut out = words(&self.regs[rt]);
                let oldw = words(&old);
                for i in 0..4 {
                    out[i] = out[i].wrapping_add(oldw[i] & 1);
                }
                self.regs[rt] = from_words(out);
            }
            0x2c0 => {
                // clgt
                self.regs[rt] = map2_w(&self.regs[ra], &self.regs[rb], |x, y| {
                    if x > y { 0xffff_ffff } else { 0 }
                });
            }
            0x3c0 => {
                // ceq
                self.regs[rt] = map2_w(&self.regs[ra], &self.regs[rb], |x, y| {
                    if x == y { 0xffff_ffff } else { 0 }
                });
            }
            0x3c8 => {
                // ceqh
                self.regs[rt] = map2_h(&self.regs[ra], &self.regs[rb], |x, y| {
                    if x == y { 0xffff } else { 0 }
                });
            }
            0x240 => {
                // cgt
                self.regs[rt] = map2_w(&self.regs[ra], &self.regs[rb], |x, y| {
                    if (x as i32) > (y as i32) { 0xffff_ffff } else { 0 }
                });
            }
            0x3c5 => {
                // mpyh: (RA high16 * RB low16) low16 goes to RT high16
                self.regs[rt] = map2_w(&self.regs[ra], &self.regs[rb], |x, y| {
                    let a = (x >> 16) as u16 as u32;
                    let b = (y & 0xffff) as u16 as u32;
                    (a.wrapping_mul(b) & 0xffff) << 16
                });
            }
            0x3cc => {
                // mpyu: unsigned low16 * low16, full 32-bit result
                self.regs[rt] = map2_w(&self.regs[ra], &self.regs[rb], |x, y| {
                    (x & 0xffff).wrapping_mul(y & 0xffff)
                });
            }
            0x2a6 => {
                // xswd
                let w = words(&self.regs[ra]);
                let hi = |v: u32| if v & 0x8000_0000 != 0 { 0xffff_ffff } else { 0 };
                self.regs[rt] = from_words([hi(w[1]), w[1], hi(w[3]), w[3]]);
            }
            0x2ae => {
                // xshw
                self.regs[rt] = map_w(&self.regs[ra], |v| sign_ext16(v as u16));
            }
            0x2b6 => {
                // xsbh
                self.regs[rt] = map_h(&self.regs[ra], |v| sign_ext_byte(v as u8));
            }
            0x2a5 => {
                // clz
                self.regs[rt] = map_w(&self.regs[ra], |v| v.leading_zeros());
            }
            0x059 => {
                // rotm
                self.regs[rt] = map2_w(&self.regs[ra], &self.regs[rb], |a, b| {
                    let sh = (0u32.wrapping_sub(b)) & 0x3f;
                    ((a as u64) >> sh) as u32
                });
            }
            0x05a => {
                // rotma
                self.regs[rt] = map2_w(&self.regs[ra], &self.regs[rb], |a, b| {
                    let sh = (0u32.wrapping_sub(b)) & 0x3f;
                    (((a as i32 as i64) >> sh) as i32) as u32
                });
            }
            0x05b => {
                // shl
                self.regs[rt] = map2_w(&self.regs[ra], &self.regs[rb], |a, b| {
                    ((a as u64) << (b & 0x3f)) as u32
                });
            }
            0x1dc => {
                // rotqby
                let n = pref(&self.regs[rb]) & 0xf;
                self.regs[rt] = rot_bytes(&self.regs[ra], n);
            }
            0x1cc => {
                // rotqbybi
                let n = (pref(&self.regs[rb]) >> 3) & 0xf;
                self.regs[rt] = rot_bytes(&self.regs[ra], n);
            }
            0x1dd => {
                // rotqmby
                let o = (0u32.wrapping_sub(pref(&self.regs[rb]))) & 0x1f;
                self.regs[rt] = shr_bytes(&self.regs[ra], o);
            }
            0x1cd => {
                // rotqmbybi
                let o = (0u32.wrapping_sub(pref(&self.regs[rb]) >> 3)) & 0x1f;
                self.regs[rt] = shr_bytes(&self.regs[ra], o);
            }
            0x1df => {
                // shlqby
                let s = pref(&self.regs[rb]) & 0x1f;
                self.regs[rt] = shl_bytes(&self.regs[ra], s);
            }
            0x1cf => {
                // shlqbybi
                let s = (pref(&self.regs[rb]) >> 3) & 0x1f;
                self.regs[rt] = shl_bytes(&self.regs[ra], s);
            }
            0x1d8 => {
                // rotqbi
                let n = pref(&self.regs[rb]) & 7;
                let v = u128::from_be_bytes(self.regs[ra]).rotate_left(n);
                self.regs[rt] = v.to_be_bytes();
            }
            0x1d9 => {
                // rotqmbi
                let n = (0u32.wrapping_sub(pref(&self.regs[rb]))) & 7;
                let v = u128::from_be_bytes(self.regs[ra]) >> n;
                self.regs[rt] = v.to_be_bytes();
            }
            0x1db => {
                // shlqbi
                let n = pref(&self.regs[rb]) & 7;
                let v = u128::from_be_bytes(self.regs[ra]) << n;
                self.regs[rt] = v.to_be_bytes();
            }
            0x1d4 | 0x1d5 | 0x1d6 | 0x1d7 => {
                // cbx/chx/cwx/cdx
                let sel = pref(&self.regs[ra]).wrapping_add(pref(&self.regs[rb]));
                let mut out = control_constant();
                match opcode {
                    0x1d4 => out[(sel & 0xf) as usize] = 0x03,
                    0x1d5 => {
                        let idx = (sel & 0xe) as usize;
                        out[idx..idx + 2].copy_from_slice(&[0x02, 0x03]);
                    }
                    0x1d6 => {
                        let idx = (sel & 0xc) as usize;
                        out[idx..idx + 4].copy_from_slice(&[0x00, 0x01, 0x02, 0x03]);
                    }
                    _ => {
                        let idx = (sel & 0x8) as usize;
                        out[idx..idx + 8]
                            .copy_from_slice(&[0, 1, 2, 3, 4, 5, 6, 7]);
                    }
                }
                self.regs[rt] = out;
            }
            0x1b4 => {
                // fsm
                let p = pref(&self.regs[ra]);
                let mut w = [0u32; 4];
                for j in 0..4 {
                    if p & (1 << (3 - j)) != 0 {
                        w[j] = 0xffff_ffff;
                    }
                }
                self.regs[rt] = from_words(w);
            }
            0x1b5 => {
                // fsmh
                let p = pref_h(&self.regs[ra]);
                let mut h = [0u16; 8];
                for k in 0..8 {
                    if p & (1 << (7 - k)) != 0 {
                        h[k] = 0xffff;
                    }
                }
                self.regs[rt] = from_halfs(h);
            }
            0x1b0 => {
                // gb
                let w = words(&self.regs[ra]);
                let mut m = 0u32;
                for j in 0..4 {
                    if w[j] & 1 != 0 {
                        m |= 1 << (3 - j);
                    }
                }
                self.regs[rt] = from32r(m);
            }
            0x1b1 => {
                // gbh
                let h = halfs(&self.regs[ra]);
                let mut m = 0u32;
                for k in 0..8 {
                    if h[k] & 1 != 0 {
                        m |= 1 << (7 - k);
                    }
                }
                self.regs[rt] = from32r(m);
            }
            0x1f0 => {
                // orx
                let w = words(&self.regs[ra]);
                self.regs[rt] = from32r(w[0] | w[1] | w[2] | w[3]);
            }
            0x1c4 => {
                // lqx
                let addr = pref(&self.regs[ra]).wrapping_add(pref(&self.regs[rb])) & 0x3_fff0;
                self.regs[rt] = self.ls_read(addr);
            }
            0x144 => {
                // stqx
                let addr = pref(&self.regs[ra]).wrapping_add(pref(&self.regs[rb])) & 0x3_fff0;
                let value = self.regs[rt];
                self.ls_write(addr, &value);
            }
            0x10d => {
                // wrch: channel = ra, value = preferred word of rt
                let channel = ra as u32;
                let value = pref(&self.regs[rt]);
                self.write_channel(memory, channel, value, pc)?;
            }
            0x00d => {
                // rdch
                let channel = ra as u32;
                let value = self.read_channel(channel, pc)?;
                self.regs[rt] = from32r(value);
            }
            0x00f => {
                // rchcnt
                let channel = ra as u32;
                let count = match channel {
                    24 => self.tag_stat.is_some() as u32,
                    27 => self.atomic_stat.is_some() as u32,
                    _ => {
                        return Err(Error::Unsupported(format!(
                            "SPU rchcnt channel {channel} at LS PC {pc:#06x} is not implemented"
                        )))
                    }
                };
                self.regs[rt] = from32r(count);
            }
            0x1a8 => {
                // bi ra
                next_pc = pref(&self.regs[ra]) & 0x3_fffc;
            }
            0x1a9 => {
                // bisl rt, ra
                let target = pref(&self.regs[ra]) & 0x3_fffc;
                self.regs[rt] = from32r(next_pc);
                next_pc = target;
            }
            0x1ab => {
                // bisled rt, ra: no external event pending, so do not branch
                self.regs[rt] = from32r(next_pc);
            }
            0x128 => {
                // biz rt, ra
                if pref(&self.regs[rt]) == 0 {
                    next_pc = pref(&self.regs[ra]) & 0x3_fffc;
                }
            }
            0x129 => {
                // binz rt, ra
                if pref(&self.regs[rt]) != 0 {
                    next_pc = pref(&self.regs[ra]) & 0x3_fffc;
                }
            }
            0x12a => {
                // bihz rt, ra
                if pref_h(&self.regs[rt]) == 0 {
                    next_pc = pref(&self.regs[ra]) & 0x3_fffc;
                }
            }
            0x12b => {
                // bihnz rt, ra
                if pref_h(&self.regs[rt]) != 0 {
                    next_pc = pref(&self.regs[ra]) & 0x3_fffc;
                }
            }
            0x258 => {
                // hgt
                if (pref(&self.regs[ra]) as i32) > (pref(&self.regs[rb]) as i32) {
                    return Err(Error::Execution(format!(
                        "SPU task {} halted by hgt at LS PC {pc:#06x}",
                        self.task_id
                    )));
                }
            }
            0x3d8 => {
                // heq
                if (pref(&self.regs[ra]) as i32) == (pref(&self.regs[rb]) as i32) {
                    return Err(Error::Execution(format!(
                        "SPU task {} halted by heq at LS PC {pc:#06x}",
                        self.task_id
                    )));
                }
            }
            _ => {}
        }

        // RI7 format.
        match opcode {
            0x1ff => {
                // shlqbyi rt, ra, i7
                self.regs[rt] = shl_bytes(&self.regs[ra], i7 & 0x1f);
            }
            0x1fc => {
                // rotqbyi rt, ra, i7
                self.regs[rt] = rot_bytes(&self.regs[ra], i7 & 0xf);
            }
            0x1fd => {
                // rotqmbyi rt, ra, i7
                let o = (0u32.wrapping_sub(i7)) & 0x1f;
                self.regs[rt] = shr_bytes(&self.regs[ra], o);
            }
            0x1f9 => {
                // rotqmbii rt, ra, i7
                let n = (0u32.wrapping_sub(i7)) & 7;
                let v = u128::from_be_bytes(self.regs[ra]) >> n;
                self.regs[rt] = v.to_be_bytes();
            }
            0x1f8 => {
                // rotqbii rt, ra, i7
                let n = i7 & 7;
                let v = u128::from_be_bytes(self.regs[ra]).rotate_left(n);
                self.regs[rt] = v.to_be_bytes();
            }
            0x1fa => {
                // shlqbii rt, ra, i7
                let n = i7 & 7;
                let v = u128::from_be_bytes(self.regs[ra]) << n;
                self.regs[rt] = v.to_be_bytes();
            }
            0x07b => {
                // shli rt, ra, i7
                let sh = i7 & 0x3f;
                self.regs[rt] = map_w(&self.regs[ra], |v| ((v as u64) << sh) as u32);
            }
            0x07a => {
                // rotmai rt, ra, i7
                let sh = (0u32.wrapping_sub(i7)) & 0x3f;
                self.regs[rt] = map_w(&self.regs[ra], |v| {
                    (((v as i32 as i64) >> sh) as i32) as u32
                });
            }
            0x079 => {
                // rotmi rt, ra, i7
                let sh = (0u32.wrapping_sub(i7)) & 0x3f;
                self.regs[rt] = map_w(&self.regs[ra], |v| ((v as u64) >> sh) as u32);
            }
            0x07f => {
                // shlhi rt, ra, i7
                let sh = i7 & 0x1f;
                self.regs[rt] = map_h(&self.regs[ra], |v| {
                    ((v as u32) << sh) as u16
                });
            }
            0x07d => {
                // rothmi rt, ra, i7
                let sh = (0u32.wrapping_sub(i7)) & 0x1f;
                self.regs[rt] = map_h(&self.regs[ra], |v| {
                    ((v as u32) >> sh) as u16
                });
            }
            0x1f4 | 0x1f5 | 0x1f6 | 0x1f7 => {
                // cbd/chd/cwd/cdd
                let sel = pref(&self.regs[ra]).wrapping_add(i7);
                let mut out = control_constant();
                match opcode {
                    0x1f4 => out[(sel & 0xf) as usize] = 0x03,
                    0x1f5 => {
                        let idx = (sel & 0xe) as usize;
                        out[idx..idx + 2].copy_from_slice(&[0x02, 0x03]);
                    }
                    0x1f6 => {
                        let idx = (sel & 0xc) as usize;
                        out[idx..idx + 4].copy_from_slice(&[0x00, 0x01, 0x02, 0x03]);
                    }
                    _ => {
                        let idx = (sel & 0x8) as usize;
                        out[idx..idx + 8]
                            .copy_from_slice(&[0, 1, 2, 3, 4, 5, 6, 7]);
                    }
                }
                self.regs[rt] = out;
            }
            _ => {}
        }

        if next_pc == (pc + 4) & 0x3_fffc {
            // Fallback: detect instructions that no arm above handled by
            // checking whether PC was not changed and the opcode is not one
            // of the handled classes. Handled instructions always set either
            // regs or next_pc; this check is replaced by the explicit default
            // below using a success flag.
        }
        self.pc = next_pc;

        // Check for an instruction that matched none of the arms above.
        // Every supported opcode pattern appears in the matches above; if PC
        // is unchanged and no state transition happened we still need to
        // distinguish a real no-op from an unknown instruction, so decode
        // again below only for unknown detection.
        if self.is_unknown(opcode) {
            return Err(Error::Unsupported(format!(
                "SPU instruction {w:#010x} (opcode {opcode:#05x}) at LS PC {pc:#06x} in task {} is not implemented",
                self.task_id
            )));
        }
        Ok(())
    }

    fn is_unknown(&self, opcode: u32) -> bool {
        if matches!(opcode & 0x780, 0x580 | 0x400) {
            return false;
        }
        if matches!(opcode & 0x7f0, 0x80 | 0x90 | 0x210) || opcode == 0x1ac {
            return false;
        }
        if matches!(
            opcode & 0x7f8,
            0x120
                | 0x1a0
                | 0x0e0
                | 0x0e8
                | 0x060
                | 0x0a0
                | 0x0a8
                | 0x0b0
                | 0x020
                | 0x220
                | 0x3e0
                | 0x3e8
                | 0x3f0
                | 0x260
                | 0x268
                | 0x270
                | 0x2e0
                | 0x2e8
                | 0x2f0
                | 0x3f8
                | 0x030
                | 0x230
        ) {
            return false;
        }
        if matches!(
            opcode & 0x7fc,
            0x204
                | 0x20c
                | 0x208
                | 0x304
                | 0x194
                | 0x184
                | 0x104
                | 0x19c
                | 0x11c
                | 0x190
                | 0x100
                | 0x108
                | 0x110
                | 0x118
                | 0x198
        ) {
            return false;
        }
        if matches!(
            opcode,
            0x000
                | 0x001
                | 0x201
                | 0x003
                | 0x0c0
                | 0x0c8
                | 0x040
                | 0x041
                | 0x0c1
                | 0x049
                | 0x241
                | 0x2c1
                | 0x0c2
                | 0x340
                | 0x2c0
                | 0x3c0
                | 0x3c8
                | 0x240
                | 0x3c5
                | 0x3cc
                | 0x2a6
                | 0x2ae
                | 0x2b6
                | 0x2a5
                | 0x059
                | 0x05a
                | 0x05b
                | 0x1dc
                | 0x1cc
                | 0x1dd
                | 0x1cd
                | 0x1df
                | 0x1cf
                | 0x1d8
                | 0x1d9
                | 0x1db
                | 0x1d4
                | 0x1d5
                | 0x1d6
                | 0x1d7
                | 0x1b4
                | 0x1b5
                | 0x1b0
                | 0x1b1
                | 0x1f0
                | 0x1c4
                | 0x144
                | 0x10d
                | 0x00d
                | 0x00f
                | 0x1a8
                | 0x1a9
                | 0x1ab
                | 0x128
                | 0x129
                | 0x12a
                | 0x12b
                | 0x258
                | 0x3d8
        ) {
            return false;
        }
        if matches!(
            opcode,
            0x1ff
                | 0x1fc
                | 0x1fd
                | 0x1f9
                | 0x1f8
                | 0x1fa
                | 0x07b
                | 0x07a
                | 0x079
                | 0x07f
                | 0x07d
                | 0x1f4
                | 0x1f5
                | 0x1f6
                | 0x1f7
        ) {
            return false;
        }
        true
    }

    fn syscall(&mut self, memory: &mut Memory) -> Result<()> {
        let num = pref(&self.regs[3]);
        let arg = pref(&self.regs[4]);
        let ret = pref(&self.regs[0]) & 0x3_fffc;
        let _ = arg;
        match num & 0xf {
            0 => {
                // EXIT
                self.exit_code = Some(u32::from_be_bytes([
                    self.ls[0x2fd0],
                    self.ls[0x2fd1],
                    self.ls[0x2fd2],
                    self.ls[0x2fd3],
                ]));
                self.state = SpuTaskState::Exited;
                self.pc = ret;
            }
            1 => {
                // YIELD: no other task is runnable in the single-task model.
                set_pref(&mut self.regs[3], 0);
                self.pc = ret;
            }
            2 => {
                // WAIT_SIGNAL: consume the task's pending signal or block.
                let word = self.task_id / 32;
                let mask = 0x8000_0000u32 >> (self.task_id % 32);
                let addr = self.taskset + 0x40 + word as u64 * 4;
                let bits = memory.read_u32(addr)?;
                if bits & mask != 0 {
                    memory.write_u32(addr, bits & !mask)?;
                    set_pref(&mut self.regs[3], 0);
                    self.pc = ret;
                } else {
                    self.state = SpuTaskState::Blocked;
                    self.pc = ret;
                }
            }
            3 => {
                // POLL: no other task or workload is ready.
                set_pref(&mut self.regs[3], 0);
                self.pc = ret;
            }
            4 => {
                // RECV_WKL_FLAG: block until the PPU signals a workload flag.
                self.state = SpuTaskState::Blocked;
                self.pc = ret;
            }
            _ => {
                return Err(Error::Unsupported(format!(
                    "SPU task {} SPURS syscall {num:#x} at LS PC {:#06x} is not implemented",
                    self.task_id, self.pc
                )))
            }
        }
        Ok(())
    }

    fn write_channel(
        &mut self,
        memory: &mut Memory,
        channel: u32,
        value: u32,
        pc: u32,
    ) -> Result<()> {
        match channel {
            16 => self.mfc_lsa = value & 0x3_ffff,
            17 => self.mfc_eah = value,
            18 => self.mfc_eal = value,
            19 => self.mfc_size = (value & 0x7fff) as u16,
            20 => self.mfc_tag = (value & 0x1f) as u8,
            21 => {
                let cmd = (value & 0xff) as u8;
                self.mfc_command(memory, cmd, pc)?;
            }
            22 => self.mfc_tag_mask = value,
            23 => match value {
                0 | 1 | 2 => {
                    // All issued MFC transfers complete synchronously in this
                    // model, so every tag in the query mask is complete.
                    self.tag_stat = Some(self.mfc_tag_mask);
                }
                _ => {
                    return Err(Error::Unsupported(format!(
                        "SPU MFC_WrTagUpdate value {value:#x} at LS PC {pc:#06x} is not implemented"
                    )))
                }
            },
            24 => {
                return Err(Error::Execution(format!(
                    "SPU task {}: write to read-only MFC_RdTagStat channel at LS PC {pc:#06x}",
                    self.task_id
                )))
            }
            27 => {
                return Err(Error::Execution(format!(
                    "SPU task {}: write to read-only MFC_RdAtomicStat channel at LS PC {pc:#06x}",
                    self.task_id
                )))
            }
            28 => self.out_mbox = Some(value),
            30 => self.out_intr_mbox = Some(value),
            _ => {
                return Err(Error::Unsupported(format!(
                    "SPU task {} wrch channel {channel} (value {value:#x}) at LS PC {pc:#06x} is not implemented",
                    self.task_id
                )))
            }
        }
        Ok(())
    }

    fn read_channel(&mut self, channel: u32, pc: u32) -> Result<u32> {
        match channel {
            24 => self.tag_stat.take().ok_or_else(|| {
                Error::Execution(format!(
                    "SPU task {}: rdch MFC_RdTagStat at LS PC {pc:#06x} has no completed tag status",
                    self.task_id
                ))
            }),
            27 => self.atomic_stat.take().ok_or_else(|| {
                Error::Execution(format!(
                    "SPU task {}: rdch MFC_RdAtomicStat at LS PC {pc:#06x} has no atomic status",
                    self.task_id
                ))
            }),
            _ => Err(Error::Unsupported(format!(
                "SPU task {} rdch channel {channel} at LS PC {pc:#06x} is not implemented",
                self.task_id
            ))),
        }
    }

    fn mfc_command(&mut self, memory: &mut Memory, cmd: u8, pc: u32) -> Result<()> {
        let lsa = (self.mfc_lsa & 0x3_ffff) as usize;
        let ea = ((self.mfc_eah as u64) << 32) | self.mfc_eal as u64;
        let size = self.mfc_size as usize;
        match cmd {
            0x40 | 0x44 => {
                // GET / GETL
                if lsa + size > SPU_LS_SIZE {
                    return Err(Error::Execution(format!(
                        "SPU task {} MFC GET at LS PC {pc:#06x}: LSA {lsa:#x} + size {size:#x} exceeds local store",
                        self.task_id
                    )));
                }
                let data = memory.read_bytes(ea, size).map_err(|e| {
                    Error::Execution(format!(
                        "SPU task {} MFC GET from EA {ea:#x} size {size:#x} at LS PC {pc:#06x}: {e}",
                        self.task_id
                    ))
                })?;
                self.ls[lsa..lsa + size].copy_from_slice(&data);
            }
            0x20 | 0x24 => {
                // PUT / PUTL
                if lsa + size > SPU_LS_SIZE {
                    return Err(Error::Execution(format!(
                        "SPU task {} MFC PUT at LS PC {pc:#06x}: LSA {lsa:#x} + size {size:#x} exceeds local store",
                        self.task_id
                    )));
                }
                let data = self.ls[lsa..lsa + size].to_vec();
                memory.write_bytes(ea, &data).map_err(|e| {
                    Error::Execution(format!(
                        "SPU task {} MFC PUT to EA {ea:#x} size {size:#x} at LS PC {pc:#06x}: {e}",
                        self.task_id
                    ))
                })?;
            }
            0xd0 => {
                // GETLLAR
                let ea_aligned = ea & !0x7f;
                let lsa_aligned = lsa & 0x3_ff80;
                let data = memory.read_bytes(ea_aligned, 128).map_err(|e| {
                    Error::Execution(format!(
                        "SPU task {} MFC GETLLAR from EA {ea_aligned:#x} at LS PC {pc:#06x}: {e}",
                        self.task_id
                    ))
                })?;
                self.ls[lsa_aligned..lsa_aligned + 128].copy_from_slice(&data);
                let mut reserved = [0u8; 128];
                reserved.copy_from_slice(&data);
                self.reservation = Some((ea_aligned, reserved));
                self.atomic_stat = Some(4);
            }
            0xb4 => {
                // PUTLLC
                let ea_aligned = ea & !0x7f;
                let lsa_aligned = lsa & 0x3_ff80;
                let reserved_ok = match &self.reservation {
                    Some((r_ea, r_data)) => {
                        *r_ea == ea_aligned
                            && memory
                                .read_bytes(ea_aligned, 128)
                                .map(|cur| cur == r_data[..])
                                .unwrap_or(false)
                    }
                    None => false,
                };
                if reserved_ok {
                    let data = self.ls[lsa_aligned..lsa_aligned + 128].to_vec();
                    memory.write_bytes(ea_aligned, &data)?;
                    self.atomic_stat = Some(0);
                } else {
                    self.atomic_stat = Some(1);
                }
                self.reservation = None;
            }
            0xb0 | 0xb8 => {
                // PUTLLUC / PUTQLLUC
                let ea_aligned = ea & !0x7f;
                let lsa_aligned = lsa & 0x3_ff80;
                let data = self.ls[lsa_aligned..lsa_aligned + 128].to_vec();
                memory.write_bytes(ea_aligned, &data).map_err(|e| {
                    Error::Execution(format!(
                        "SPU task {} MFC PUTLLUC to EA {ea_aligned:#x} at LS PC {pc:#06x}: {e}",
                        self.task_id
                    ))
                })?;
                self.atomic_stat = Some(2);
                self.reservation = None;
            }
            _ => {
                return Err(Error::Unsupported(format!(
                    "SPU task {} MFC command {cmd:#04x} at LS PC {pc:#06x} is not implemented",
                    self.task_id
                )))
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_task() -> SpuTask {
        SpuTask {
            taskset: 0,
            task_id: 0,
            state: SpuTaskState::Running,
            pc: 0x3040,
            regs: [[0u8; 16]; 128],
            ls: vec![0u8; SPU_LS_SIZE],
            mfc_lsa: 0,
            mfc_eah: 0,
            mfc_eal: 0,
            mfc_size: 0,
            mfc_tag: 0,
            mfc_tag_mask: 0,
            tag_stat: None,
            atomic_stat: None,
            reservation: None,
            out_mbox: None,
            out_intr_mbox: None,
            instructions: 0,
            exit_code: None,
        }
    }

    fn write_insn(task: &mut SpuTask, word: u32) {
        task.ls[0x3040..0x3044].copy_from_slice(&word.to_be_bytes());
    }

    #[test]
    fn andc_uses_ra_and_not_rb() {
        let mut task = test_task();
        let word = (0x2c1u32 << 21) | (3 << 14) | (2 << 7) | 1;
        write_insn(&mut task, word);
        task.regs[2] = from_words([0x0f0f_0f0f; 4]);
        task.regs[3] = from_words([0x00ff_00ff; 4]);
        task.step(&mut Memory::new()).unwrap();
        assert_eq!(task.regs[1], from_words([0x0f00_0f00; 4]));
    }

    #[test]
    fn shufb_selects_bytes_and_special_values() {
        let mut task = test_task();
        // shufb rt4=1, ra=2, rb=3, rc=4
        let word = ((0x580u32 | 1) << 21) | (3 << 14) | (2 << 7) | 4;
        write_insn(&mut task, word);
        for i in 0..16 {
            task.regs[2][i] = 0xa0 + i as u8;
            task.regs[3][i] = 0xb0 + i as u8;
        }
        task.regs[4][..10]
            .copy_from_slice(&[0x00, 0x0f, 0x10, 0x1f, 0x80, 0xbf, 0xc0, 0xdf, 0xe0, 0xff]);
        task.step(&mut Memory::new()).unwrap();
        assert_eq!(
            &task.regs[1][..10],
            &[0xa0, 0xaf, 0xb0, 0xbf, 0x00, 0x00, 0xff, 0xff, 0x80, 0x80]
        );
    }

    #[test]
    fn putllc_checks_the_reservation_snapshot() {
        let mut memory = Memory::new();
        memory.map_zero(0x20_0000, 0x1000).unwrap();
        let original: Vec<u8> = (0..128).map(|i| i as u8).collect();
        memory.write_bytes(0x20_0000, &original).unwrap();

        let mut task = test_task();
        for i in 0..128 {
            task.ls[0x80 + i] = (i as u8) ^ 0xff;
        }
        task.mfc_lsa = 0x80;
        task.mfc_eal = 0x20_0000;
        task.mfc_size = 128;
        task.mfc_command(&mut memory, 0xd0, 0x3040).unwrap();
        assert_eq!(task.atomic_stat, Some(4));
        task.mfc_command(&mut memory, 0xb4, 0x3040).unwrap();
        assert_eq!(task.atomic_stat, Some(0));
        assert_eq!(
            memory.read_bytes(0x20_0000, 128).unwrap(),
            task.ls[0x80..0x100].to_vec()
        );

        let mut task = test_task();
        task.mfc_lsa = 0x80;
        task.mfc_eal = 0x20_0000;
        task.mfc_size = 128;
        task.ls[0x80] = 0x11;
        task.mfc_command(&mut memory, 0xd0, 0x3040).unwrap();
        memory.write_u8(0x20_0000, 0x99).unwrap();
        task.ls[0x80] = 0x22;
        task.mfc_command(&mut memory, 0xb4, 0x3040).unwrap();
        assert_eq!(task.atomic_stat, Some(1));
        assert_eq!(memory.read_u8(0x20_0000).unwrap(), 0x99);
    }

    #[test]
    fn from_taskset_plants_context_and_registers() {
        let mut memory = Memory::new();
        memory.map_zero(0x20_0000, 0x1000).unwrap();
        memory.map_zero(0x30_0000, 0x1000).unwrap();
        let taskset = 0x30_0000u64;
        let elf = 0x20_0000u64;
        let spurs = 0x1939_b80u64;
        let args = 0x195_b380u64;
        memory.write_u64(taskset + 0x60, spurs).unwrap();
        memory.write_u64(taskset + 0x68, args).unwrap();
        let mut info = [0u8; 48];
        for (i, b) in info[..16].iter_mut().enumerate() {
            *b = 0x10 + i as u8;
        }
        info[0x10..0x18].copy_from_slice(&elf.to_be_bytes());
        info[0x18..0x20].copy_from_slice(&0x4005_9680u64.to_be_bytes());
        info[0x20..0x24].copy_from_slice(&[0x00, 0x00, 0x0f, 0xff]);
        memory.write_bytes(taskset + 0x80, &info).unwrap();

        let mut elf_bytes = vec![0u8; 0x100];
        elf_bytes[..4].copy_from_slice(b"\x7fELF");
        elf_bytes[4] = 1;
        elf_bytes[5] = 2;
        elf_bytes[0x10..0x12].copy_from_slice(&2u16.to_be_bytes());
        elf_bytes[0x12..0x14].copy_from_slice(&23u16.to_be_bytes());
        elf_bytes[0x18..0x1c].copy_from_slice(&0x3040u32.to_be_bytes());
        elf_bytes[0x1c..0x20].copy_from_slice(&52u32.to_be_bytes());
        elf_bytes[0x2a..0x2c].copy_from_slice(&32u16.to_be_bytes());
        elf_bytes[0x2c..0x2e].copy_from_slice(&1u16.to_be_bytes());
        let ph = &mut elf_bytes[52..84];
        ph[0..4].copy_from_slice(&1u32.to_be_bytes());
        ph[4..8].copy_from_slice(&0x80u32.to_be_bytes());
        ph[8..12].copy_from_slice(&0x3000u32.to_be_bytes());
        ph[16..20].copy_from_slice(&4u32.to_be_bytes());
        ph[20..24].copy_from_slice(&4u32.to_be_bytes());
        elf_bytes[0x80..0x84].copy_from_slice(&[0xde, 0xad, 0xbe, 0xef]);
        memory.write_bytes(elf, &elf_bytes).unwrap();

        let task = SpuTask::from_taskset(&memory, taskset, 0).unwrap();
        assert_eq!(task.pc, 0x3040);
        assert_eq!(&task.ls[0x3000..0x3004], &[0xde, 0xad, 0xbe, 0xef]);
        assert_eq!(&task.regs[3], &info[..16]);
        assert_eq!(&task.regs[4][..8], &args.to_be_bytes());
        assert_eq!(&task.regs[4][8..], &spurs.to_be_bytes());
        let u32_at = |off: usize| u32::from_be_bytes(task.ls[off..off + 4].try_into().unwrap());
        let u64_at = |off: usize| u64::from_be_bytes(task.ls[off..off + 8].try_into().unwrap());
        assert_eq!(u64_at(0x2760), spurs);
        assert_eq!(u64_at(0x2768), args);
        assert_eq!(u32_at(0x2798), 0);
        assert_eq!(u32_at(0x279c), 0x4005_9680);
        assert_eq!(u64_at(0x27b8), taskset);
        assert_eq!(u32_at(0x27c4), SPURS_SYSCALL_ADDR);
        assert_eq!(u32_at(0x2c80), 0x3040);
        assert_eq!(u32_at(0x2fb0), 0);
        assert_eq!(u32_at(0x2fb4), 0);
        assert_eq!(u32_at(0x2fb8), 0x2700);
        assert_eq!(u32_at(0x2fbc), 0x3000);
        assert_eq!(u64_at(0x2fc0), 0);
        assert_eq!(u64_at(0x2fc8), 0);
        assert_eq!(u32_at(0x2fd0), 0);
        assert_eq!(u32_at(0x2fd4), 0);
    }
}
