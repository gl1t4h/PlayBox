//! Game execution: load `PS3_GAME/USRDIR/EBOOT.BIN` from a disc image and run
//! it on the Cell PPE interpreter with the LV2 syscall subset.
//!
//! Supported executables are plain ELF64 big-endian PowerPC64 `ET_EXEC` files
//! and plaintext SELF wrappers around an `ET_EXEC` ELF. Encrypted or
//! compressed SELF payloads, PRX/`ET_DYN` modules, SPUs and PRX/NID libraries
//! are not implemented and fail loudly. A program runs until it calls
//! `sys_process_exit`/`sys_ppu_thread_exit` or until the instruction limit is
//! reached.

use crate::disc::DiscImage;
use crate::ppc::Ppc64;
use crate::{Error, Result};
use std::path::Path;

pub const EBOOT_PATH: &str = "PS3_GAME/USRDIR/EBOOT.BIN";
/// Largest executable the launcher will load from a disc.
pub const MAX_EXECUTABLE_BYTES: usize = 64 * 1024 * 1024;
/// Default instruction limit for a launch.
pub const DEFAULT_MAX_STEPS: u64 = 50_000_000;

/// Why execution stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStop {
    /// The program exited through an LV2 syscall with this code.
    Exited(i32),
    /// The instruction limit was reached before the program exited.
    StepLimit,
}

/// Result of running one PS3 executable.
#[derive(Debug, Clone)]
pub struct RunReport {
    /// Human-readable description of the loaded executable format.
    pub executable: String,
    /// Instructions executed.
    pub steps: u64,
    /// Program counter at stop.
    pub pc: u64,
    /// Why the run stopped.
    pub stop: RunStop,
    /// Bytes written through `sys_tty_write`, decoded as UTF-8 with
    /// replacement characters for invalid sequences.
    pub tty_output: String,
}

fn hex_prefix(bytes: &[u8], n: usize) -> String {
    bytes
        .iter()
        .take(n)
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Load a PS3 executable from bytes: plain ELF or plaintext SELF.
pub fn load_executable(bytes: &[u8]) -> Result<(Ppc64, String)> {
    if bytes.starts_with(b"SCE\0") {
        let cpu = Ppc64::load_self(bytes)?;
        Ok((cpu, "plaintext SELF-wrapped ELF64 PPC64 ET_EXEC".to_string()))
    } else if bytes.starts_with(b"\x7fELF") {
        let cpu = Ppc64::load_elf(bytes)?;
        Ok((cpu, "plain ELF64 PPC64 ET_EXEC".to_string()))
    } else {
        Err(Error::Format(format!(
            "not a PS3 executable: expected SELF (SCE\\0) or ELF (\\x7fELF), first bytes [{}]",
            hex_prefix(bytes, 16)
        )))
    }
}

/// Run an executable from bytes on the Cell PPE interpreter.
pub fn run_bytes(bytes: &[u8], max_steps: u64) -> Result<RunReport> {
    let (mut cpu, executable) = load_executable(bytes)?;
    cpu.run(max_steps)?;
    let stop = match cpu.lv2.exit_code {
        Some(code) => RunStop::Exited(code),
        None => RunStop::StepLimit,
    };
    Ok(RunReport {
        executable,
        steps: cpu.instructions,
        pc: cpu.pc,
        stop,
        tty_output: String::from_utf8_lossy(&cpu.lv2.tty_output).into_owned(),
    })
}

/// Read `PS3_GAME/USRDIR/EBOOT.BIN` from a disc image and run it.
pub fn run_disc(iso: &Path, max_steps: u64) -> Result<RunReport> {
    let mut disc = DiscImage::open(iso)?;
    let (bytes, size) = disc.read_prefix(EBOOT_PATH, MAX_EXECUTABLE_BYTES + 1)?;
    if bytes.len() > MAX_EXECUTABLE_BYTES {
        return Err(Error::Unsupported(format!(
            "{EBOOT_PATH} is {size} bytes; the loader limit is {MAX_EXECUTABLE_BYTES} bytes"
        )));
    }
    run_bytes(&bytes, max_steps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        andi, build_iso, elf_from_code, hello_elf, li, lis, lwz, minimal_sfb, minimal_sfo, or, ori,
        temp_file, wrap_plain_self, B_SELF, SC,
    };

    fn boot_disc(eboot: &[u8]) -> Vec<u8> {
        let sfb = minimal_sfb();
        let sfo = minimal_sfo();
        build_iso(&[
            ("PS3_DISC.SFB", &sfb),
            ("PS3_GAME/PARAM.SFO", &sfo),
            (EBOOT_PATH, eboot),
        ])
    }

    #[test]
    fn runs_hello_elf_and_reports_tty_output_and_exit_code() {
        let elf = hello_elf(b"hello from ps3\n", 0);
        let report = run_bytes(&elf, 10_000).unwrap();
        assert_eq!(report.stop, RunStop::Exited(0));
        assert_eq!(report.tty_output, "hello from ps3\n");
        assert_eq!(report.executable, "plain ELF64 PPC64 ET_EXEC");
        assert!(report.steps >= 11, "{}", report.steps);
    }

    #[test]
    fn propagates_exit_code() {
        let elf = hello_elf(b"bye\n", 42);
        let report = run_bytes(&elf, 10_000).unwrap();
        assert_eq!(report.stop, RunStop::Exited(42));
    }

    #[test]
    fn runs_plaintext_self_wrapper() {
        let elf = hello_elf(b"from self\n", 0);
        let self_bytes = wrap_plain_self(&elf);
        let report = run_bytes(&self_bytes, 10_000).unwrap();
        assert_eq!(report.stop, RunStop::Exited(0));
        assert_eq!(report.tty_output, "from self\n");
        assert!(report.executable.contains("SELF"));
    }

    #[test]
    fn runs_hello_elf_from_a_disc_image() {
        let elf = hello_elf(b"disc run\n", 3);
        let iso = boot_disc(&elf);
        let path = temp_file("exec-disc", &iso);
        let report = run_disc(&path, 10_000).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(report.stop, RunStop::Exited(3));
        assert_eq!(report.tty_output, "disc run\n");
    }

    #[test]
    fn stops_at_the_step_limit_when_the_program_never_exits() {
        let code = [B_SELF];
        let elf = elf_from_code(&code, b"", 0x2100);
        let report = run_bytes(&elf, 50).unwrap();
        assert_eq!(report.stop, RunStop::StepLimit);
        assert_eq!(report.steps, 50);
    }

    #[test]
    fn allocates_and_frees_user_memory() {
        // sys_memory_allocate(0x10000, 0, &out) stores the address at 0x12000.
        // Then exit( free_result | (addr & 0xffff) ): 0 only if the allocation
        // is 64 KiB aligned and sys_memory_free succeeded.
        let code = [
            lis(3, 0x0001),               // size = 0x10000 (aligns to 64 KiB)
            li(4, 0),                     // flags = 0
            lis(5, 0x0001),
            ori(5, 5, 0x2000),            // r5 = 0x12000 (out pointer)
            li(11, 348),                  // SYS_MEMORY_ALLOCATE
            SC,
            lis(6, 0x0001),
            ori(6, 6, 0x2000),            // r6 = 0x12000
            lwz(7, 0, 6),                 // r7 = allocated address
            andi(8, 7, 0xffff),           // r8 = address low 16 bits
            or(3, 7, 7),                  // r3 = allocated address
            li(11, 349),                  // SYS_MEMORY_FREE
            SC,                           // r3 = free result (0 on success)
            or(3, 3, 8),                  // exit code = free result | low bits
            li(11, 3),                    // SYS_PROCESS_EXIT
            SC,
            B_SELF,
        ];
        let elf = elf_from_code(&code, b"", 0x2100);
        let report = run_bytes(&elf, 10_000).unwrap();
        assert_eq!(report.stop, RunStop::Exited(0));
    }

    #[test]
    fn memory_allocate_rejects_zero_size() {
        // sys_memory_allocate(0, 0, &out) returns CELL_EINVAL (0x80010002);
        // exit with the low bit of the result (0 expected).
        let code = [
            li(3, 0),
            li(4, 0),
            lis(5, 0x0001),
            ori(5, 5, 0x2000),
            li(11, 348),
            SC,
            andi(3, 3, 1),
            li(11, 3),
            SC,
            B_SELF,
        ];
        let elf = elf_from_code(&code, b"", 0x2100);
        let report = run_bytes(&elf, 10_000).unwrap();
        assert_eq!(report.stop, RunStop::Exited(0));
    }

    #[test]
    fn unknown_syscall_fails_loudly() {
        let code = [li(11, 999), SC, B_SELF];
        let elf = elf_from_code(&code, b"", 0x2100);
        let err = run_bytes(&elf, 100).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("LV2 syscall 999"), "{msg}");
        assert!(msg.contains("not implemented"), "{msg}");
    }

    #[test]
    fn rejects_non_executable_eboot() {
        let iso = boot_disc(b"not an executable at all");
        let path = temp_file("exec-bad", &iso);
        let err = run_disc(&path, 100).unwrap_err();
        let _ = std::fs::remove_file(&path);
        let msg = err.to_string();
        assert!(msg.contains("not a PS3 executable"), "{msg}");
    }

}
