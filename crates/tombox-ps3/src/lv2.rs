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
//! | 41 | `sys_ppu_thread_exit` | records the exit code (r3) and stops the CPU |
//! | 141, 142 | `sys_timer_usleep`, `sys_timer_sleep` | host sleep |
//! | 144 | `sys_time_get_timezone` | writes 0 and 0 |
//! | 145 | `sys_time_get_current_time` | writes host UTC seconds and nanoseconds |
//! | 147 | `sys_time_get_timebase_frequency` | returns 79,800,000 |
//! | 149 | `sys_time_get_system_time` | returns microseconds since start |
//! | 348, 349 | `sys_memory_allocate`, `sys_memory_free` | 64 KiB-aligned user heap |
//! | 402 | `sys_tty_read` | reports 0 bytes read (no input) |
//! | 403 | `sys_tty_write` | appends the bytes to `tty_output` |
//!
//! Any other syscall fails loudly with the syscall number and arguments.
//! Threads, SPU, filesystem, PRX and RSX syscalls are not implemented. User
//! memory is never unmapped by `sys_memory_free` (the pages stay mapped and
//! only the allocation record is removed).

use crate::ppc::Memory;
use crate::{Error, Result};
use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const PS3_TIMEBASE_HZ: u64 = 79_800_000;
/// Base address of the emulated user heap used by `sys_memory_allocate`.
pub const HEAP_BASE: u64 = 0x2000_0000;
/// Maximum total bytes the user heap can map.
pub const HEAP_SIZE: u64 = 64 * 1024 * 1024;
/// PS3 user memory allocations are 64 KiB aligned.
pub const ALLOC_ALIGN: u64 = 64 * 1024;
/// Cap on buffered TTY bytes to keep a runaway guest from exhausting host RAM.
pub const MAX_TTY_BYTES: usize = 4 * 1024 * 1024;
const MAX_TTY_WRITE: usize = 1024 * 1024;

pub const CELL_OK: u32 = 0;
pub const CELL_EINVAL: u32 = 0x8001_0002;
pub const CELL_ENOMEM: u32 = 0x8001_0004;
pub const CELL_EFAULT: u32 = 0x8001_000d;

#[derive(Debug, Clone)]
pub struct Lv2 {
    started: Instant,
    /// Bytes written through `sys_tty_write` (channel independent).
    pub tty_output: Vec<u8>,
    /// Exit code recorded by a process/thread exit syscall.
    pub exit_code: Option<i32>,
    heap_next: u64,
    heap_mapped: u64,
    allocations: HashMap<u64, u64>,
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
            heap_next: HEAP_BASE,
            heap_mapped: 0,
            allocations: HashMap::new(),
        }
    }

    /// True after a process/thread exit syscall.
    pub fn exited(&self) -> bool {
        self.exit_code.is_some()
    }

    fn cell_err(code: u32) -> Result<u64> {
        Ok(code as u64)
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
            149 => Ok(self.started.elapsed().as_micros() as u64),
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
        _flags: u64,
        out_ptr: u64,
    ) -> Result<u64> {
        let size = size as u32 as u64;
        if size == 0 {
            return Self::cell_err(CELL_EINVAL);
        }
        let aligned = size.div_ceil(ALLOC_ALIGN) * ALLOC_ALIGN;
        if aligned > HEAP_SIZE - self.heap_mapped {
            return Self::cell_err(CELL_ENOMEM);
        }
        if out_ptr != 0 && !memory.is_mapped(out_ptr) {
            return Self::cell_err(CELL_EFAULT);
        }
        let addr = self.heap_next;
        let next = addr + aligned;
        if memory.map_zero(addr, aligned).is_err() {
            return Self::cell_err(CELL_ENOMEM);
        }
        if out_ptr != 0 {
            memory.write_u32(out_ptr, addr as u32)?;
        }
        self.heap_next = next;
        self.heap_mapped += aligned;
        self.allocations.insert(addr, aligned);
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
