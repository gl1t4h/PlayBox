//! LV2 syscall high-level emulation (small subset).
//!
//! PS3 system calls use the `sc` instruction with the syscall number in r11,
//! arguments in r3-r10 and the return value in r3. Error results are 32-bit
//! `CELL_E*` codes (for example `0x80010002` = CELL_EINVAL) placed in r3; the
//! PS3 kernel does not use the PowerPC Linux CR0.SO error convention.
//!
//! Implemented syscalls (numbers from psdevwiki "LV2 Functions and Syscalls"
//! and RPCS3's syscall table):
//!
//! | No. | Name | Behaviour |
//! |---|---|---|
//! | 1 | `sys_process_getpid` | returns 1 |
//! | 3, 22, 26 | process exit | records the exit code (r3) and stops the CPU |
//! | 41 | `sys_ppu_thread_exit` | direct `Lv2` call records exit code; `ppc.rs` intercepts it to end one PPU thread |
//! | 48 | `sys_ppu_thread_get_priority` | direct `Lv2` call writes the main priority for thread 1; `ppc.rs` looks up all PPU threads |
//! | 90-94, 114 | semaphore create/destroy/wait/trywait/post/get_value | in-memory semaphores; direct wait on value 0 fails loudly; `ppc.rs` intercepts 92/94 for cooperative blocking and wakeup |
//! | 141, 142 | `sys_timer_usleep`, `sys_timer_sleep` | host sleep |
//! | 169 | `sys_spu_initialize` | validates raw SPU count <= 5 and records SPU limits (no SPUs) |
//! | 144 | `sys_time_get_timezone` | writes 0 and 0 |
//! | 145 | `sys_time_get_current_time` | writes host UTC seconds and nanoseconds |
//! | 147 | `sys_time_get_timebase_frequency` | returns 79,800,000 |
//! | 149 | `sys_time_get_system_time` | returns microseconds since start |
//! | 348, 349 | `sys_memory_allocate`, `sys_memory_free` | 256 MiB virtual user pool at 0x4000_0000, 213 MiB total; flags 0/0x400 = 1 MiB, 0x200 = 64 KiB; bump allocation, free only drops the record |
//! | 352 | `sys_memory_get_user_memory_size` | writes total (213 MiB) and available user memory |
//! | 402 | `sys_tty_read` | reports 0 bytes read (no input) |
//! | 403 | `sys_tty_write` | appends the bytes to `tty_output` |
//!
//! Any other syscall fails loudly with the syscall number and arguments.
//! PPU thread create/exit, the thread-aware priority lookup and cooperative
//! semaphore blocking live in `ppc.rs`; other PPU thread syscalls (join/detach/
//! yield), filesystem, SPU, PRX and RSX syscalls are not implemented. User
//! memory is never unmapped by `sys_memory_free` (the pages stay mapped and
//! only the allocation record is removed).

use crate::ppc::Memory;
use crate::{Error, Result};
use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const PS3_TIMEBASE_HZ: u64 = 79_800_000;
/// Base of the emulated PS3 user 1M-page pool (`sys_memory_allocate`).
pub const HEAP_BASE: u64 = 0x4000_0000;
/// Virtual size of the user 1M-page pool (`HEAP_BASE..HEAP_BASE + HEAP_SIZE`).
pub const HEAP_SIZE: u64 = 256 * 1024 * 1024;
/// Total user memory reported by `sys_memory_get_user_memory_size` (213 MiB).
pub const USER_MEMORY_TOTAL: u32 = 213 * 1024 * 1024;
/// `SYS_MEMORY_PAGE_SIZE_1M` allocation flag (also the default alignment).
pub const PAGE_SIZE_1M_FLAG: u64 = 0x400;
/// `SYS_MEMORY_PAGE_SIZE_64K` allocation flag.
pub const PAGE_SIZE_64K_FLAG: u64 = 0x200;
pub const ALLOC_ALIGN_1M: u64 = 1024 * 1024;
pub const ALLOC_ALIGN_64K: u64 = 64 * 1024;
/// Cap on buffered TTY bytes to keep a runaway guest from exhausting host RAM.
pub const MAX_TTY_BYTES: usize = 4 * 1024 * 1024;
const MAX_TTY_WRITE: usize = 1024 * 1024;

pub const CELL_OK: u32 = 0;
pub const CELL_EINVAL: u32 = 0x8001_0002;
pub const CELL_ENOMEM: u32 = 0x8001_0004;
pub const CELL_ESRCH: u32 = 0x8001_0005;
pub const CELL_EDEADLK: u32 = 0x8001_0008;
pub const CELL_EPERM: u32 = 0x8001_0009;
pub const CELL_EBUSY: u32 = 0x8001_000a;
pub const CELL_EFAULT: u32 = 0x8001_000d;
pub const CELL_EALIGN: u32 = 0x8001_0010;
pub const CELL_EKRESOURCE: u32 = 0x8001_0011;

#[derive(Debug, Clone)]
struct Semaphore {
    value: i32,
    max: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SemaphoreAcquire {
    Acquired,
    Blocked,
    NotFound,
}

#[derive(Debug, Clone)]
pub struct Lv2 {
    started: Instant,
    /// Bytes written through `sys_tty_write` (channel independent).
    pub tty_output: Vec<u8>,
    /// Exit code recorded by a process/thread exit syscall.
    pub exit_code: Option<i32>,
    /// Priority reported for the main emulated thread (id 1); set from the
    /// ELF `PT_PROC_PARAM` primary_prio when present.
    pub main_thread_priority: i32,
    /// Process SDK version from `PT_PROC_PARAM` (offset `0x0c`), or `-1`
    /// when the executable has no process parameter segment.
    pub sdk_version: i32,
    heap_next: u64,
    heap_mapped: u64,
    allocations: HashMap<u64, u64>,
    semaphores: HashMap<u32, Semaphore>,
    next_sem_id: u32,
    /// First callback registered by `_sys_process_atexitspawn`.
    pub atexitspawn: Option<u64>,
    /// First callback registered by `_sys_process_at_Exitspawn`.
    pub at_exitspawn: Option<u64>,
    /// SPU limits recorded by `sys_spu_initialize`.
    pub spu_limit: u32,
    pub raw_spu_limit: u32,
    /// `cellNetCtlInit` state.
    pub netctl_init: bool,
    /// Next SPURS workload id assigned to a job chain.
    pub spurs_next_workload: u32,
}

impl Default for Lv2 {
    fn default() -> Self {
        Self::new()
    }
}

impl Lv2 {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            tty_output: Vec::new(),
            exit_code: None,
            main_thread_priority: 1000,
            sdk_version: -1,
            heap_next: HEAP_BASE,
            heap_mapped: 0,
            allocations: HashMap::new(),
            semaphores: HashMap::new(),
            next_sem_id: 0x9600_0100,
            atexitspawn: None,
            at_exitspawn: None,
            spu_limit: 6,
            raw_spu_limit: 0,
            netctl_init: false,
            spurs_next_workload: 0,
        }
    }

    /// True after a process/thread exit syscall.
    pub fn exited(&self) -> bool {
        self.exit_code.is_some()
    }

    /// Microseconds since this emulated machine started (used by
    /// `sys_time_get_system_time`, syscall 149 and its `sysPrxForUser` HLE).
    pub fn system_time_us(&self) -> u64 {
        self.started.elapsed().as_micros() as u64
    }

    /// 64-bit time base at `PS3_TIMEBASE_HZ` ticks per second.
    pub fn time_base(&self) -> u64 {
        let ns = self.started.elapsed().as_nanos();
        (ns * u128::from(PS3_TIMEBASE_HZ) / 1_000_000_000) as u64
    }

    fn cell_err(code: u32) -> Result<u64> {
        Ok(code as u64)
    }

    /// Try to take one count from a semaphore (used by the PPU thread
    /// scheduler for blocking `sys_semaphore_wait`).
    pub(crate) fn semaphore_acquire(&mut self, id: u32) -> SemaphoreAcquire {
        match self.semaphores.get_mut(&id) {
            None => SemaphoreAcquire::NotFound,
            Some(sem) if sem.value > 0 => {
                sem.value -= 1;
                SemaphoreAcquire::Acquired
            }
            Some(_) => SemaphoreAcquire::Blocked,
        }
    }

    /// True when the semaphore exists and has an available count for a
    /// woken waiter to retry its wait syscall.
    pub(crate) fn semaphore_has_value(&self, id: u32) -> bool {
        self.semaphores.get(&id).is_some_and(|sem| sem.value > 0)
    }

    /// True when all bytes of `[addr, addr + len)` are in mapped pages
    /// (`len` is at most one page here, so checking the first and last byte
    /// covers both pages a write may touch).
    fn range_mapped(memory: &Memory, addr: u64, len: u64) -> bool {
        match addr.checked_add(len - 1) {
            Some(last) => memory.is_mapped(addr) && memory.is_mapped(last),
            None => false,
        }
    }

    fn note_exit(&mut self, code: u64) -> Result<u64> {
        self.exit_code = Some(code as u32 as i32);
        Self::cell_err(CELL_OK)
    }

    /// Handle one syscall. `nr` is r11 and `args` are r3-r10.
    pub fn syscall(&mut self, memory: &mut Memory, nr: u64, args: &[u64; 8]) -> Result<u64> {
        match nr {
            // sys_process_getpid
            1 => Ok(1),
            // sys_process_exit / sys_process_exit2 / _sys_process_exit
            3 | 22 | 26 => self.note_exit(args[0]),
            // sys_ppu_thread_exit (the single emulated thread is the process)
            41 => self.note_exit(args[0]),
            // sys_ppu_thread_get_priority(thread_id, s32 *prio)
            48 => {
                if args[0] as u32 != 1 {
                    return Self::cell_err(CELL_ESRCH);
                }
                let out = args[1] as u32 as u64;
                if out == 0 || !Self::range_mapped(memory, out, 4) {
                    return Self::cell_err(CELL_EFAULT);
                }
                memory.write_u32(out, self.main_thread_priority as u32)?;
                Ok(0)
            }
            // sys_timer_usleep
            141 => {
                std::thread::sleep(Duration::from_micros(args[0] & 0xffff_ffff));
                Ok(0)
            }
            // sys_timer_sleep
            142 => {
                std::thread::sleep(Duration::from_secs(args[0] & 0xffff_ffff));
                Ok(0)
            }
            // sys_semaphore_create(sem_id*, attr*, initial_val, max_val)
            90 => {
                let sem_id_ptr = args[0] as u32 as u64;
                let attr_ptr = args[1] as u32 as u64;
                let initial = args[2] as u32 as i32;
                let max = args[3] as u32 as i32;
                if sem_id_ptr == 0 || attr_ptr == 0 || !Self::range_mapped(memory, sem_id_ptr, 4) {
                    return Self::cell_err(CELL_EFAULT);
                }
                if max <= 0 || initial < 0 || initial > max {
                    return Self::cell_err(CELL_EINVAL);
                }
                if !Self::range_mapped(memory, attr_ptr, 0x20) {
                    return Self::cell_err(CELL_EFAULT);
                }
                let protocol = memory.read_u32(attr_ptr)? & 0xf;
                if protocol != 1 && protocol != 2 {
                    return Self::cell_err(CELL_EINVAL);
                }
                let id = self.next_sem_id;
                self.next_sem_id = self.next_sem_id.wrapping_add(0x100);
                self.semaphores.insert(id, Semaphore { value: initial, max });
                memory.write_u32(sem_id_ptr, id)?;
                Ok(0)
            }
            // sys_semaphore_destroy(sem_id)
            91 => {
                let id = args[0] as u32;
                match self.semaphores.get(&id) {
                    None => Self::cell_err(CELL_ESRCH),
                    Some(sem) if sem.value < 0 => Self::cell_err(CELL_EBUSY),
                    Some(_) => {
                        self.semaphores.remove(&id);
                        Ok(0)
                    }
                }
            }
            // sys_semaphore_wait(sem_id, timeout)
            92 => {
                let id = args[0] as u32;
                let Some(sem) = self.semaphores.get_mut(&id) else {
                    return Self::cell_err(CELL_ESRCH);
                };
                if sem.value > 0 {
                    sem.value -= 1;
                    Ok(0)
                } else {
                    Err(Error::Unsupported(format!(
                        "LV2 sys_semaphore_wait would block on semaphore {id:#x} (timeout={:#x})",
                        args[1]
                    )))
                }
            }
            // sys_semaphore_trywait(sem_id)
            93 => {
                let id = args[0] as u32;
                let Some(sem) = self.semaphores.get_mut(&id) else {
                    return Self::cell_err(CELL_ESRCH);
                };
                if sem.value > 0 {
                    sem.value -= 1;
                    Ok(0)
                } else {
                    Self::cell_err(CELL_EBUSY)
                }
            }
            // sys_semaphore_post(sem_id, count)
            94 => {
                let id = args[0] as u32;
                let count = args[1] as u32 as i32;
                let Some(sem) = self.semaphores.get_mut(&id) else {
                    return Self::cell_err(CELL_ESRCH);
                };
                if count <= 0 {
                    return Self::cell_err(CELL_EINVAL);
                }
                if i64::from(sem.value) + i64::from(count) > i64::from(sem.max) {
                    return Self::cell_err(CELL_EBUSY);
                }
                sem.value += count;
                Ok(0)
            }
            // sys_semaphore_get_value(sem_id, s32 *count)
            114 => {
                let id = args[0] as u32;
                let out = args[1] as u32 as u64;
                let Some(sem) = self.semaphores.get(&id) else {
                    return Self::cell_err(CELL_ESRCH);
                };
                if out == 0 || !Self::range_mapped(memory, out, 4) {
                    return Self::cell_err(CELL_EFAULT);
                }
                memory.write_u32(out, sem.value.max(0) as u32)?;
                Ok(0)
            }
            // sys_time_get_timezone(int *timezone, int *summertime)
            144 => {
                for ptr in [args[0], args[1]] {
                    if ptr != 0 && !memory.is_mapped(ptr) {
                        return Self::cell_err(CELL_EFAULT);
                    }
                }
                if args[0] != 0 {
                    memory.write_u32(args[0], 0)?;
                }
                if args[1] != 0 {
                    memory.write_u32(args[1], 0)?;
                }
                Ok(0)
            }
            // sys_time_get_current_time(u64 *sec, u64 *nsec)
            145 => {
                if !Self::range_mapped(memory, args[0], 8)
                    || !Self::range_mapped(memory, args[1], 8)
                {
                    return Self::cell_err(CELL_EFAULT);
                }
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default();
                memory.write_u64(args[0], now.as_secs())?;
                memory.write_u64(args[1], now.subsec_nanos() as u64)?;
                Ok(0)
            }
            // sys_time_get_timebase_frequency
            147 => Ok(PS3_TIMEBASE_HZ),
            // sys_time_get_system_time: microseconds since emulation start
            149 => Ok(self.system_time_us()),
            // sys_spu_initialize(max_usable_spu, max_raw_spu)
            169 => {
                let max_raw_spu = args[1] as u32;
                if max_raw_spu > 5 {
                    return Self::cell_err(CELL_EINVAL);
                }
                self.spu_limit = 6 - max_raw_spu;
                self.raw_spu_limit = max_raw_spu;
                Ok(0)
            }
            // sys_memory_allocate(size, flags, u32 *alloc_addr)
            348 => self.memory_allocate(memory, args[0], args[1], args[2]),
            // sys_memory_free(start_addr)
            349 => {
                let addr = args[0] as u32 as u64;
                if self.allocations.remove(&addr).is_some() {
                    Ok(0)
                } else {
                    Self::cell_err(CELL_EINVAL)
                }
            }
            // sys_memory_get_user_memory_size(sys_memory_info_t *mem_info):
            // two big-endian u32 values { total_user_memory, available_user_memory }.
            352 => {
                let out = args[0] as u32 as u64;
                if out == 0 || !Self::range_mapped(memory, out, 8) {
                    return Self::cell_err(CELL_EFAULT);
                }
                let available = USER_MEMORY_TOTAL.saturating_sub(self.heap_mapped as u32);
                memory.write_u32(out, USER_MEMORY_TOTAL)?;
                memory.write_u32(out + 4, available)?;
                Ok(0)
            }
            // sys_tty_read(ch, buf, len, u32 *preadlen): no input source
            402 => {
                if args[3] != 0 {
                    if !memory.is_mapped(args[3]) {
                        return Self::cell_err(CELL_EFAULT);
                    }
                    memory.write_u32(args[3], 0)?;
                }
                Ok(0)
            }
            // sys_tty_write(ch, buf, len, u32 *pwritelen)
            403 => self.tty_write(memory, args[1], args[2], args[3]),
            other => Err(Error::Unsupported(format!(
                "LV2 syscall {other} ({other:#x}) is not implemented (r3={:#x}, r4={:#x}, r5={:#x}, r6={:#x})",
                args[0], args[1], args[2], args[3]
            ))),
        }
    }

    fn tty_write(
        &mut self,
        memory: &mut Memory,
        buf: u64,
        len: u64,
        written_ptr: u64,
    ) -> Result<u64> {
        let len = len as u32 as usize;
        if len > MAX_TTY_WRITE {
            return Self::cell_err(CELL_EINVAL);
        }
        if written_ptr != 0 && !memory.is_mapped(written_ptr) {
            return Self::cell_err(CELL_EFAULT);
        }
        if len > 0 && !memory.is_mapped(buf) {
            return Self::cell_err(CELL_EFAULT);
        }
        if self.tty_output.len() + len > MAX_TTY_BYTES {
            return Self::cell_err(CELL_ENOMEM);
        }
        let bytes = if len == 0 {
            Vec::new()
        } else {
            memory.read_bytes(buf, len)?
        };
        self.tty_output.extend_from_slice(&bytes);
        if written_ptr != 0 {
            memory.write_u32(written_ptr, len as u32)?;
        }
        Ok(0)
    }

    fn memory_allocate(
        &mut self,
        memory: &mut Memory,
        size: u64,
        flags: u64,
        out_ptr: u64,
    ) -> Result<u64> {
        let align = match flags {
            0 | PAGE_SIZE_1M_FLAG => ALLOC_ALIGN_1M,
            PAGE_SIZE_64K_FLAG => ALLOC_ALIGN_64K,
            _ => return Self::cell_err(CELL_EINVAL),
        };
        if size == 0 || size % align != 0 {
            return Self::cell_err(CELL_EALIGN);
        }
        if size > u64::from(USER_MEMORY_TOTAL) - self.heap_mapped {
            return Self::cell_err(CELL_ENOMEM);
        }
        if out_ptr != 0 && !memory.is_mapped(out_ptr) {
            return Self::cell_err(CELL_EFAULT);
        }
        let addr = self.heap_next.div_ceil(align) * align;
        let Some(next) = addr.checked_add(size) else {
            return Self::cell_err(CELL_ENOMEM);
        };
        if next > HEAP_BASE + HEAP_SIZE {
            return Self::cell_err(CELL_ENOMEM);
        }
        if memory.map_zero(addr, size).is_err() {
            return Self::cell_err(CELL_ENOMEM);
        }
        if out_ptr != 0 {
            memory.write_u32(out_ptr, addr as u32)?;
        }
        self.heap_next = next;
        self.heap_mapped += size;
        self.allocations.insert(addr, size);
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_time_returns_efault_for_null_and_unmapped_pointers() {
        let mut lv2 = Lv2::new();
        let mut memory = Memory::new();
        memory.map_zero(0x1000, 0x2000).unwrap();

        let args = [0x1000u64, 0x2000, 0, 0, 0, 0, 0, 0];
        assert_eq!(lv2.syscall(&mut memory, 145, &args).unwrap(), u64::from(CELL_OK));
        assert!(memory.read_u64(0x1000).unwrap() > 1_600_000_000);
        assert!(memory.read_u64(0x2000).unwrap() < 1_000_000_000);

        let args = [0u64, 0x2000, 0, 0, 0, 0, 0, 0];
        assert_eq!(
            lv2.syscall(&mut memory, 145, &args).unwrap(),
            u64::from(CELL_EFAULT)
        );
        let args = [0x1000u64, 0x9000, 0, 0, 0, 0, 0, 0];
        assert_eq!(
            lv2.syscall(&mut memory, 145, &args).unwrap(),
            u64::from(CELL_EFAULT)
        );
        // A pointer whose 8-byte value crosses into an unmapped page.
        let args = [0x2ffcu64, 0x2000, 0, 0, 0, 0, 0, 0];
        assert_eq!(
            lv2.syscall(&mut memory, 145, &args).unwrap(),
            u64::from(CELL_EFAULT)
        );
    }

    #[test]
    fn user_memory_size_reports_total_and_available() {
        let mut lv2 = Lv2::new();
        let mut memory = Memory::new();
        memory.map_zero(0x1000, 0x2000).unwrap();
        let args = [0x1000u64, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(lv2.syscall(&mut memory, 352, &args).unwrap(), 0);
        assert_eq!(memory.read_u32(0x1000).unwrap(), USER_MEMORY_TOTAL);
        assert_eq!(memory.read_u32(0x1004).unwrap(), USER_MEMORY_TOTAL);
        let args = [0u64, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(
            lv2.syscall(&mut memory, 352, &args).unwrap(),
            u64::from(CELL_EFAULT)
        );
        let args = [0x9000u64, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(
            lv2.syscall(&mut memory, 352, &args).unwrap(),
            u64::from(CELL_EFAULT)
        );
    }

    #[test]
    fn ppu_thread_get_priority_reports_main_thread() {
        let mut lv2 = Lv2::new();
        lv2.main_thread_priority = 0x123;
        let mut memory = Memory::new();
        memory.map_zero(0x1000, 0x1000).unwrap();
        let args = [1u64, 0x1000, 0, 0, 0, 0, 0, 0];
        assert_eq!(lv2.syscall(&mut memory, 48, &args).unwrap(), 0);
        assert_eq!(memory.read_u32(0x1000).unwrap(), 0x123);
        let args = [2u64, 0x1000, 0, 0, 0, 0, 0, 0];
        assert_eq!(
            lv2.syscall(&mut memory, 48, &args).unwrap(),
            u64::from(CELL_ESRCH)
        );
        let args = [1u64, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(
            lv2.syscall(&mut memory, 48, &args).unwrap(),
            u64::from(CELL_EFAULT)
        );
    }

    #[test]
    fn memory_allocate_honors_flags_alignment_and_user_memory_limit() {
        let mut lv2 = Lv2::new();
        let mut memory = Memory::new();
        memory.map_zero(0x1000, 0x1000).unwrap();
        let call = |lv2: &mut Lv2, memory: &mut Memory, size: u64, flags: u64| {
            let args = [size, flags, 0x1000, 0, 0, 0, 0, 0];
            lv2.syscall(memory, 348, &args).unwrap()
        };
        // 64 KiB allocation, then a 4 MiB 1M-page allocation aligned above it.
        assert_eq!(call(&mut lv2, &mut memory, 0x10000, PAGE_SIZE_64K_FLAG), 0);
        let first = memory.read_u32(0x1000).unwrap() as u64;
        assert_eq!(first, HEAP_BASE);
        assert_eq!(call(&mut lv2, &mut memory, 0x40_0000, PAGE_SIZE_1M_FLAG), 0);
        let second = memory.read_u32(0x1000).unwrap() as u64;
        assert_eq!(second, HEAP_BASE + ALLOC_ALIGN_1M);
        assert!(memory.is_mapped(second + 0x3f_ffff));
        // Bad flags, zero size and misaligned size are rejected.
        assert_eq!(
            call(&mut lv2, &mut memory, 0x10000, 0x800),
            u64::from(CELL_EINVAL)
        );
        assert_eq!(
            call(&mut lv2, &mut memory, 0, PAGE_SIZE_1M_FLAG),
            u64::from(CELL_EALIGN)
        );
        assert_eq!(
            call(&mut lv2, &mut memory, 0x10000, PAGE_SIZE_1M_FLAG),
            u64::from(CELL_EALIGN)
        );
        // A size above the 213 MiB default container is rejected before mapping.
        assert_eq!(
            call(&mut lv2, &mut memory, 0xd100000, PAGE_SIZE_1M_FLAG),
            u64::from(CELL_ENOMEM)
        );
    }

    #[test]
    fn semaphore_syscalls_track_counts_and_fail_on_blocking_wait() {
        let mut lv2 = Lv2::new();
        let mut memory = Memory::new();
        memory.map_zero(0x1000, 0x2000).unwrap();
        memory.write_u32(0x1000, 1).unwrap(); // protocol = FIFO
        let call = |lv2: &mut Lv2, memory: &mut Memory, nr: u64, a0: u64, a1: u64, a2: u64, a3: u64| {
            lv2.syscall(memory, nr, &[a0, a1, a2, a3, 0, 0, 0, 0]).unwrap()
        };
        // sys_semaphore_create(&id, &attr, initial=1, max=2)
        assert_eq!(call(&mut lv2, &mut memory, 90, 0x1100, 0x1000, 1, 2), 0);
        let id = memory.read_u32(0x1100).unwrap() as u64;
        assert_eq!(call(&mut lv2, &mut memory, 114, id, 0x1110, 0, 0), 0);
        assert_eq!(memory.read_u32(0x1110).unwrap(), 1);
        // wait decrements to 0; a second wait would block and fails loudly.
        assert_eq!(call(&mut lv2, &mut memory, 92, id, 0, 0, 0), 0);
        assert_eq!(call(&mut lv2, &mut memory, 114, id, 0x1110, 0, 0), 0);
        assert_eq!(memory.read_u32(0x1110).unwrap(), 0);
        assert_eq!(call(&mut lv2, &mut memory, 93, id, 0, 0, 0), u64::from(CELL_EBUSY));
        let err = lv2.syscall(&mut memory, 92, &[id, 0, 0, 0, 0, 0, 0, 0]).unwrap_err().to_string();
        assert!(err.contains("sys_semaphore_wait would block"), "{err}");
        // post 2, overflow rejected, destroy succeeds when count is 0.
        assert_eq!(call(&mut lv2, &mut memory, 94, id, 2, 0, 0), 0);
        assert_eq!(call(&mut lv2, &mut memory, 94, id, 1, 0, 0), u64::from(CELL_EBUSY));
        assert_eq!(call(&mut lv2, &mut memory, 92, id, 0, 0, 0), 0);
        assert_eq!(call(&mut lv2, &mut memory, 91, id, 0, 0, 0), 0);
        assert_eq!(call(&mut lv2, &mut memory, 114, id, 0x1110, 0, 0), u64::from(CELL_ESRCH));
        // bad protocol / initial range
        memory.write_u32(0x1000, 0).unwrap();
        assert_eq!(call(&mut lv2, &mut memory, 90, 0x1100, 0x1000, 1, 2), u64::from(CELL_EINVAL));
        // sys_spu_initialize records limits and rejects raw count > 5.
        assert_eq!(call(&mut lv2, &mut memory, 169, 6, 2, 0, 0), 0);
        assert_eq!((lv2.spu_limit, lv2.raw_spu_limit), (4, 2));
        assert_eq!(call(&mut lv2, &mut memory, 169, 6, 6, 0, 0), u64::from(CELL_EINVAL));
    }

    #[test]
    fn unknown_syscall_fails_loudly_with_number_and_arguments() {
        let mut lv2 = Lv2::new();
        let mut memory = Memory::new();
        let args = [1u64, 2, 3, 4, 0, 0, 0, 0];
        let err = lv2.syscall(&mut memory, 1234, &args).unwrap_err().to_string();
        assert!(err.contains("LV2 syscall 1234"), "{err}");
        assert!(err.contains("not implemented"), "{err}");
        assert!(err.contains("r3=0x1"), "{err}");
    }
}
