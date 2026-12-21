//! Game execution: load `PS3_GAME/USRDIR/EBOOT.BIN` from a disc image and run
//! it on the Cell PPE interpreter with the LV2 syscall subset.
//!
//! Supported executables are plain ELF64 big-endian PowerPC64 `ET_EXEC` files
//! and SELF wrappers around an `ET_EXEC` ELF. Retail SELF segments are
//! decrypted (AES-128-CTR, built-in APP loader key revision `0x0001`) and
//! zlib-compressed segments are inflated; debug SELF payloads are read as
//! stored. PS3 `ET_EXEC` import tables (`PT_PROC_PRX_PARAM`/libstub) are parsed
//! and their slots are bound to HLE descriptors; a small HLE subset handles
//! `sysPrxForUser` TLS/lwmutex/time/thread-id/thread-create/thread-exit/atexit
//! handlers, `sys_net_initialize_network_ex`, `cellNetCtlInit`/`Term`/`GetState`,
//! `cellSysmodule`, `cellSysutilRegisterCallback`, `cellVideoOutGetState`
//! (modeled primary output state; default 720p 16:9, updated by a successful
//! `cellVideoOutConfigure`), `cellVideoOutGetResolution` (resolution ID to
//! big-endian width/height lookup), `cellVideoOutGetResolutionAvailability`
//! (boolean availability for the modeled primary 720p 16:9 mode),
//! `cellVideoOutConfigure` (validates the configuration, records
//! resolution/format/aspect/pitch and sets the requested VSYNC boolean),
//! `cellGcmSys`
//! `cellGcmInit2_xB70B4AD3` (RSX local-memory path only),
//! `cellGcmMapEaIoAddress` (minimal 1 MiB EA/IO page map recording),
//! `cellGcmGetConfiguration` (copies the recorded config to guest memory),
//! `cellGcmGetControlRegister` (returns the modeled control-register
//! address), `cellGcmGetLabelAddress` (returns a mapped synthetic label slot),
//! `cellGcmSetFlipMode` (records the requested VSYNC boolean only),
//! `cellGcmSetDisplayBuffer` (records up to eight display-buffer slots and
//! their count after init) and `cellGcmAddressToOffset` (maps local-memory
//! addresses or 1 MiB EA-to-IO page table entries to RSX offsets;
//! `CELL_GCM_ERROR_FAILURE` for unmapped/out-of-range pages), `cellVideoOutSetGamma`, a
//! minimal `sys_fs` subset
//! (`cellFsStat`/`cellFsOpen`/`cellFsLseek`/`cellFsRead` with a root/
//! device-root VFS and read-only `/dev_bdvd` descriptors from an attached
//! disc), a minimal `cellSpurs` subset
//! (attribute/initialize, job-chain attribute/create, job-guard initialize,
//! taskset create, event-flag initialize/attach/set/wait/try-wait, task LS
//! patterns and create-task execution on the SPU interpreter) and all 38 public `cellSync`
//! exports plus the four hidden `_cellSyncLFQueue...2` NIDs (LFQueue ANY2ANY
//! low-level push/pop is implemented and fails loudly only when it would
//! block; blocking waits and waiter callbacks fail loudly); any other import
//! fails loudly with its library, NID and stub address.
//! The PPE interpreter supports cooperative round-robin PPU threads with
//! per-thread saved state, stack and TLS; thread create/exit, thread-aware
//! priority lookup and blocking semaphore/lwmutex waits are handled there.
//! SPU execution runs one SPURS task at a time on the SPU interpreter subset.
//! Unsupported SELF keys, PRX/`ET_DYN` modules, interrupted threads and other
//! PRX/NID libraries are not implemented and fail loudly.
//! A program or the main PPU thread runs until it calls
//! `sys_process_exit`/`sys_ppu_thread_exit` or until the instruction limit is
//! reached.

use crate::disc::{DiscImage, DiscKey};
use crate::ppc::Ppc64;
use crate::self_file::SelfFile;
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

/// Load a PS3 executable from bytes: plain ELF or SELF (plaintext or
/// encrypted/decompressed).
pub fn load_executable(bytes: &[u8]) -> Result<(Ppc64, String)> {
    if bytes.starts_with(b"SCE\0") {
        let s = SelfFile::parse(bytes)?;
        let payload = s.load_payload(bytes)?;
        let cpu = Ppc64::load_self_payload(&s, &payload)?;
        let description = match &payload.metadata {
            Some(_) => format!(
                "SELF-wrapped ELF64 PPC64 ET_EXEC ({} encrypted segment(s) decrypted, {} zlib-compressed segment(s) inflated)",
                payload.encrypted_segments_decrypted, payload.compressed_segments_inflated
            ),
            None if payload.compressed_segments_inflated > 0 => format!(
                "plaintext SELF-wrapped ELF64 PPC64 ET_EXEC ({} zlib-compressed segment(s) inflated)",
                payload.compressed_segments_inflated
            ),
            None => "plaintext SELF-wrapped ELF64 PPC64 ET_EXEC".to_string(),
        };
        Ok((cpu, description))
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
    let (cpu, executable) = load_executable(bytes)?;
    finish_run(cpu, executable, max_steps)
}

fn finish_run(mut cpu: Ppc64, executable: String, max_steps: u64) -> Result<RunReport> {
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

/// Read `PS3_GAME/USRDIR/EBOOT.BIN` from a disc image and run it, reading
/// encrypted disc sectors as stored.
pub fn run_disc(iso: &Path, max_steps: u64) -> Result<RunReport> {
    run_disc_with_key(iso, None, max_steps)
}

/// Read `PS3_GAME/USRDIR/EBOOT.BIN` from a disc image and run it, decrypting
/// encrypted disc sectors with `key` when supplied.
pub fn run_disc_with_key(
    iso: &Path,
    key: Option<&DiscKey>,
    max_steps: u64,
) -> Result<RunReport> {
    let mut disc = DiscImage::open_with_key(iso, key)?;
    let (bytes, size) = disc.read_prefix(EBOOT_PATH, MAX_EXECUTABLE_BYTES + 1)?;
    if bytes.len() > MAX_EXECUTABLE_BYTES {
        return Err(Error::Unsupported(format!(
            "{EBOOT_PATH} is {size} bytes; the loader limit is {MAX_EXECUTABLE_BYTES} bytes"
        )));
    }
    let (mut cpu, executable) = load_executable(&bytes)?;
    cpu.set_disc_image(disc);
    finish_run(cpu, executable, max_steps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::imports::{
        HLE_CODE_BASE, HLE_DESCRIPTOR_BASE, NID_CELL_SPURS_ATTRIBUTE_INITIALIZE,
        NID_CELL_SPURS_ATTRIBUTE_SET_NAME_PREFIX,
        NID_CELL_SPURS_ATTRIBUTE_SET_SPU_THREAD_GROUP_TYPE,
        NID_CELL_SPURS_INITIALIZE_WITH_ATTRIBUTE, NID_CELL_SYNC_BARRIER_INITIALIZE,
        NID_CELL_SYNC_BARRIER_NOTIFY, NID_CELL_SYNC_BARRIER_TRY_NOTIFY,
        NID_CELL_SYNC_BARRIER_TRY_WAIT, NID_CELL_SYNC_BARRIER_WAIT,
        NID_CELL_SYNC_LFQUEUE_ATTACH_LV2_EVENT_QUEUE,
        NID_CELL_SYNC_LFQUEUE_CLEAR, NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER,
        NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER2, NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER,
        NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER2, NID_CELL_SYNC_LFQUEUE_DETACH_LV2_EVENT_QUEUE,
        NID_CELL_SYNC_LFQUEUE_DEPTH, NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER2,
        NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2,
        NID_CELL_SYNC_LFQUEUE_GET_DIRECTION, NID_CELL_SYNC_LFQUEUE_GET_ENTRY_SIZE,
        NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER, NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER,
        NID_CELL_SYNC_LFQUEUE_GET_SIGNAL_ADDRESS, NID_CELL_SYNC_LFQUEUE_INITIALIZE,
        NID_CELL_SYNC_LFQUEUE_POP_BODY, NID_CELL_SYNC_LFQUEUE_PUSH_BODY,
        NID_CELL_SYNC_LFQUEUE_SIZE, NID_CELL_SYNC_MUTEX_INITIALIZE, NID_CELL_SYNC_MUTEX_LOCK,
        NID_CELL_SYNC_MUTEX_TRYLOCK, NID_CELL_SYNC_MUTEX_UNLOCK,
        NID_CELL_SYNC_QUEUE_CLEAR, NID_CELL_SYNC_QUEUE_INITIALIZE, NID_CELL_SYNC_QUEUE_PEEK,
        NID_CELL_SYNC_QUEUE_POP, NID_CELL_SYNC_QUEUE_PUSH, NID_CELL_SYNC_QUEUE_SIZE,
        NID_CELL_SYNC_QUEUE_TRY_PEEK, NID_CELL_SYNC_QUEUE_TRY_POP, NID_CELL_SYNC_QUEUE_TRY_PUSH,
        NID_CELL_SYNC_RWM_INITIALIZE, NID_CELL_SYNC_RWM_READ, NID_CELL_SYNC_RWM_TRY_READ,
        NID_CELL_SYNC_RWM_TRY_WRITE, NID_CELL_SYNC_RWM_WRITE, NID_CELL_SYSMODULE_IS_LOADED,
        NID_CELL_SPURS_EVENT_FLAG_INITIALIZE, NID_CELL_SPURS_EVENT_FLAG_SET,
        NID_CELL_SPURS_EVENT_FLAG_TRY_WAIT, NID_CELL_SPURS_EVENT_FLAG_WAIT,
        NID_CELL_SPURS_JOB_GUARD_INITIALIZE, NID_CELL_SPURS_JOB_GUARD_RESET,
        NID_CELL_SPURS_RUN_JOB_CHAIN,
        NID_CELL_SYSUTIL_REGISTER_CALLBACK, NID_CELL_SYSUTIL_VIDEO_OUT_GET_STATE,
        NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION,
        NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION_AVAILABILITY,
        NID_CELL_SYSUTIL_VIDEO_OUT_CONFIGURE,
        NID_CELL_GCM_GET_CONFIGURATION,
        NID_CELL_GCM_GET_CONTROL_REGISTER, NID_CELL_GCM_GET_LABEL_ADDRESS,
        NID_CELL_GCM_INIT2_X_B70B4AD3, NID_CELL_GCM_MAP_EA_IO_ADDRESS,
        NID_CELL_GCM_SET_DISPLAY_BUFFER, NID_CELL_GCM_SET_FLIP_MODE,
        NID_CELL_GCM_ADDRESS_TO_OFFSET,
        NID_CELL_SYSMODULE_LOAD,
        NID_CELL_SYSMODULE_UNLOAD, NID_SYS_INITIALIZE_TLS,
        NID_SYS_LWMUTEX_CREATE, NID_SYS_LWMUTEX_DESTROY, NID_SYS_LWMUTEX_LOCK,
        NID_SYS_LWMUTEX_TRYLOCK, NID_SYS_LWMUTEX_UNLOCK, NID_SYS_PPU_THREAD_CREATE,
        NID_SYS_PPU_THREAD_EXIT, NID_SYS_PPU_THREAD_GET_ID, NID_CELL_FS_LSEEK, NID_CELL_FS_OPEN,
        NID_CELL_FS_READ, NID_CELL_FS_STAT,
    };
    use crate::ppc::{
        CellGcmConfig, CellGcmDisplayInfo, CellGcmState, CellVideoOutConfig, Memory,
        TLS_AREA_BASE,
    };
    use crate::test_support::{
        andi, bl_to, build_iso, elf_from_code, encrypt_disc_range, hello_elf, li, lis, lwz,
        minimal_sfb, minimal_sfo, or, ori, prx_process_elf, temp_file, wrap_encrypted_self,
        PRX_DATA_BASE,
        wrap_plain_self, B_SELF, PRX_ATTR_ADDR, PRX_MUTEX_ADDR, PRX_OUT_ADDR, PRX_PRIMARY_PRIO,
        PRX_SCRATCH_ADDR, PRX_SLOT_TABLE_VADDR, PRX_SPURS_ATTR_ADDR, PRX_STUB_BASE,
        PRX_TLS_FILESZ, PRX_TLS_MEMSZ, PRX_TLS_VALUE, PRX_TLS_VADDR, SC,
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
    fn runs_encrypted_and_compressed_self_wrappers() {
        for compress in [false, true] {
            let elf = hello_elf(b"from encrypted self\n", 7);
            let self_bytes = wrap_encrypted_self(&elf, compress);
            let report = run_bytes(&self_bytes, 10_000).unwrap();
            assert_eq!(report.stop, RunStop::Exited(7));
            assert_eq!(report.tty_output, "from encrypted self\n");
            assert!(
                report.executable.contains("1 encrypted segment(s) decrypted"),
                "{}",
                report.executable
            );
            assert_eq!(
                report.executable.contains("1 zlib-compressed segment(s) inflated"),
                compress,
                "{}",
                report.executable
            );
        }
    }

    struct Sector0Fixture {
        count: u32,
        bounds: Vec<u32>,
    }

    fn sector0_bytes(f: &Sector0Fixture) -> Vec<u8> {
        let mut sec0 = vec![0u8; 2048];
        sec0[0..4].copy_from_slice(&f.count.to_be_bytes());
        for (i, b) in f.bounds.iter().enumerate() {
            sec0[12 + i * 4..16 + i * 4].copy_from_slice(&b.to_be_bytes());
        }
        sec0
    }

    #[test]
    fn resolves_ps3_opd_entry_descriptor_in_a_non_executable_segment() {
        // Program exits with code 5; the OPD descriptor at 0x11000 holds the
        // code address 0x10000 and TOC value 0x11000.
        let code = [li(3, 5), li(11, 3), SC, B_SELF];
        let mut desc = Vec::new();
        desc.extend_from_slice(&0x10000u32.to_be_bytes());
        desc.extend_from_slice(&0x11000u32.to_be_bytes());
        let mut elf = elf_from_code(&code, &desc, 0x2000);
        elf[24..32].copy_from_slice(&0x11000u64.to_be_bytes()); // e_entry = OPD
        elf[68..72].copy_from_slice(&6u32.to_be_bytes()); // PF_R | PF_W (no PF_X)

        let (cpu, _) = load_executable(&elf).unwrap();
        assert_eq!(cpu.pc, 0x10000);
        assert_eq!(cpu.gpr[2], 0x11000);
        let report = run_bytes(&elf, 100).unwrap();
        assert_eq!(report.stop, RunStop::Exited(5));

        let wrapped = wrap_encrypted_self(&elf, true);
        let (cpu, _) = load_executable(&wrapped).unwrap();
        assert_eq!(cpu.pc, 0x10000);
        assert_eq!(cpu.gpr[2], 0x11000);
        let report = run_bytes(&wrapped, 100).unwrap();
        assert_eq!(report.stop, RunStop::Exited(5));
    }

    #[test]
    fn runs_encrypted_self_eboot_from_an_encrypted_disc_with_key() {
        let sfb = minimal_sfb();
        let sfo = minimal_sfo();
        let elf = hello_elf(b"disc key self\n", 6);
        let eboot = wrap_encrypted_self(&elf, true);
        let eboot_sectors = eboot.len().div_ceil(2048) as u32;
        let pad = vec![0u8; 2 * 2048];
        let mut img = build_iso(&[
            ("PS3_DISC.SFB", &sfb),
            ("PS3_GAME/PARAM.SFO", &sfo),
            (EBOOT_PATH, &eboot),
            ("PS3_GAME/USRDIR/PAD.BIN", &pad),
        ]);
        let total = (img.len() / 2048) as u32;
        assert_eq!(total, 25 + eboot_sectors + 2, "test image layout changed");
        let key_bytes = [0x33u8; 16];
        let eboot_end = 25 + eboot_sectors;
        encrypt_disc_range(&mut img, &key_bytes, 25, eboot_end as u64);
        img[..2048].copy_from_slice(&sector0_bytes(&Sector0Fixture {
            count: 2,
            bounds: vec![25, eboot_end, total - 1],
        }));
        let path = temp_file("exec-disc-key-self", &img);
        let key = DiscKey::from_bytes(key_bytes);
        let report = run_disc_with_key(&path, Some(&key), 10_000).unwrap();
        assert_eq!(report.stop, RunStop::Exited(6));
        assert_eq!(report.tty_output, "disc key self\n");
        assert!(
            report.executable.contains("1 encrypted segment(s) decrypted"),
            "{}",
            report.executable
        );
        let err = run_disc(&path, 10_000).unwrap_err().to_string();
        let _ = std::fs::remove_file(&path);
        assert!(
            err.contains("not a PS3 executable") || err.contains("SELF"),
            "{err}"
        );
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
        // sys_memory_allocate(0x10000, 0x200, &out) (64 KiB page) stores the
        // address at 0x12000. Then exit( free_result | (addr & 0xffff) ): 0
        // only if the allocation is 64 KiB aligned and sys_memory_free succeeded.
        let code = [
            lis(3, 0x0001),               // size = 0x10000
            li(4, 0x200),                 // flags = SYS_MEMORY_PAGE_SIZE_64K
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
        // sys_memory_allocate(0, 0, &out) returns a CELL_E* error;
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
    fn loads_ps3_process_entry_imports_and_runs_tls_hle() {
        let mut code = Vec::new();
        code.push(li(3, 1)); // main_thread_id (unused by HLE)
        code.push(lis(4, 0x0001));
        code.push(ori(4, 4, 0x1000)); // r4 = PT_TLS template 0x11000
        code.push(li(5, PRX_TLS_FILESZ as i16));
        code.push(li(6, PRX_TLS_MEMSZ as i16));
        let pc = 0x10000 + code.len() as u32 * 4;
        code.push(bl_to(pc, PRX_STUB_BASE as u32));
        code.push(li(3, 0));
        code.push(li(11, 3)); // SYS_PROCESS_EXIT
        code.push(SC);
        code.push(B_SELF);
        let elf = prx_process_elf(
            &code,
            "sysPrxForUser",
            &[NID_SYS_INITIALIZE_TLS, 0xdead_beef],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();

        // PS3 process-entry ABI: argc/argv/envp/envc, TLS descriptor, page size.
        let sp = 0x7fff_0000 - 0xD0;
        assert_eq!(cpu.gpr[1], sp);
        assert_eq!(cpu.gpr[3], 1);
        assert_eq!(cpu.gpr[4], sp + 0x80);
        assert_eq!(cpu.gpr[5], sp + 0x90);
        assert_eq!(cpu.gpr[6], 0);
        assert_eq!(cpu.gpr[7], 1);
        assert_eq!(cpu.gpr[8], PRX_TLS_VADDR);
        assert_eq!(cpu.gpr[9], PRX_TLS_FILESZ);
        assert_eq!(cpu.gpr[10], PRX_TLS_MEMSZ);
        assert_eq!(cpu.gpr[12], 0x10_0000);
        assert_eq!(cpu.lv2.main_thread_priority, PRX_PRIMARY_PRIO);
        let argv = cpu.gpr[4];
        assert_eq!(cpu.memory.read_u64(argv).unwrap(), argv + 0x20);
        assert_eq!(cpu.memory.read_u64(argv + 8).unwrap(), 0);
        assert_eq!(cpu.memory.read_u64(argv + 0x10).unwrap(), 0);
        let argv0 = cpu.memory.read_bytes(argv + 0x20, 36).unwrap();
        assert_eq!(&argv0, b"/dev_bdvd/PS3_GAME/USRDIR/EBOOT.BIN\0");

        // Import slots now point at HLE {code, toc} descriptors.
        assert_eq!(
            cpu.memory.read_u32(PRX_SLOT_TABLE_VADDR).unwrap() as u64,
            HLE_DESCRIPTOR_BASE
        );
        assert_eq!(
            cpu.memory.read_u32(PRX_SLOT_TABLE_VADDR + 4).unwrap() as u64,
            HLE_DESCRIPTOR_BASE + 8
        );
        assert_eq!(
            cpu.memory.read_u32(HLE_DESCRIPTOR_BASE).unwrap() as u64,
            HLE_CODE_BASE
        );
        assert_eq!(cpu.memory.read_u32(HLE_DESCRIPTOR_BASE + 4).unwrap(), 0);
        assert_eq!(
            cpu.memory.read_u32(HLE_DESCRIPTOR_BASE + 8).unwrap() as u64,
            HLE_CODE_BASE + 4
        );

        cpu.run(1000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.gpr[13], TLS_AREA_BASE + 0x7000);
        assert_eq!(cpu.memory.read_u64(TLS_AREA_BASE).unwrap(), PRX_TLS_VALUE);
        for off in PRX_TLS_FILESZ..PRX_TLS_MEMSZ {
            assert_eq!(cpu.memory.read_u8(TLS_AREA_BASE + off).unwrap(), 0);
        }
    }

    #[test]
    fn unknown_prx_import_fails_loudly() {
        let mut code = vec![li(3, 0)];
        let pc = 0x10000 + code.len() as u32 * 4;
        code.push(bl_to(pc, PRX_STUB_BASE as u32));
        code.push(li(11, 3));
        code.push(SC);
        code.push(B_SELF);
        let elf = prx_process_elf(&code, "cellSpurs", &[0xdead_beef]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let err = cpu.run(100).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellSpurs"), "{msg}");
        assert!(msg.contains("0xdeadbeef"), "{msg}");
        assert!(msg.contains("not implemented"), "{msg}");
        assert!(msg.contains("0x11220"), "{msg}");
        assert_eq!(cpu.pc, HLE_CODE_BASE);
    }

    #[test]
    fn hle_cell_spurs_attribute_and_initialize_with_attribute() {
        let mut code = Vec::new();
        let call = |code: &mut Vec<u32>, idx: u32| {
            let pc = 0x10000 + code.len() as u32 * 4;
            code.push(bl_to(pc, PRX_STUB_BASE as u32 + idx * 0x20));
        };
        code.push(li(20, 0));
        // _cellSpursAttributeInitialize(attr, revision=2, sdkVersion=0x210001,
        // nSpus=5, spuPriority=200, ppuPriority=2016, exitIfNoWork=0)
        code.extend([lis(3, 1), ori(3, 3, 0x1400)]);
        code.push(li(4, 2));
        code.extend([lis(5, 0x0021), ori(5, 5, 1)]);
        code.push(li(6, 5));
        code.push(li(7, 200));
        code.push(li(8, 2016));
        code.push(li(9, 0));
        call(&mut code, 0);
        code.push(or(20, 20, 3));
        // cellSpursAttributeSetSpuThreadGroupType(attr, 0x18)
        code.extend([lis(3, 1), ori(3, 3, 0x1400)]);
        code.push(li(4, 0x18));
        call(&mut code, 2);
        code.push(or(20, 20, 3));
        // cellSpursAttributeSetNamePrefix(attr, prefix, 7)
        code.extend([lis(3, 1), ori(3, 3, 0x1400)]);
        code.extend([lis(4, 1), ori(4, 4, 0x1060)]);
        code.push(li(5, 7));
        call(&mut code, 1);
        code.push(or(20, 20, 3));
        // sys_memory_allocate(0x10000, 0x200, &out) (64 KiB page)
        code.push(lis(3, 1));
        code.push(li(4, 0x200));
        code.extend([
            lis(5, (PRX_OUT_ADDR >> 16) as u16),
            ori(5, 5, (PRX_OUT_ADDR & 0xffff) as u16),
        ]);
        code.push(li(11, 348));
        code.push(SC);
        // cellSpursInitializeWithAttribute(allocated_block, attr)
        code.extend([
            lis(5, (PRX_OUT_ADDR >> 16) as u16),
            ori(5, 5, (PRX_OUT_ADDR & 0xffff) as u16),
        ]);
        code.push(lwz(3, 0, 5));
        code.extend([lis(4, 1), ori(4, 4, 0x1400)]);
        call(&mut code, 3);
        code.push(or(20, 20, 3));
        code.push(or(3, 20, 20));
        code.extend([li(11, 3), SC, B_SELF]);
        let nids = [
            NID_CELL_SPURS_ATTRIBUTE_INITIALIZE,
            NID_CELL_SPURS_ATTRIBUTE_SET_NAME_PREFIX,
            NID_CELL_SPURS_ATTRIBUTE_SET_SPU_THREAD_GROUP_TYPE,
            NID_CELL_SPURS_INITIALIZE_WITH_ATTRIBUTE,
        ];
        let elf = prx_process_elf(&code, "cellSpurs", &nids);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_bytes(PRX_SCRATCH_ADDR, b"GTASPUR").unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));

        let attr = PRX_SPURS_ATTR_ADDR;
        assert_eq!(cpu.memory.read_u32(attr).unwrap(), 2);
        assert_eq!(cpu.memory.read_u32(attr + 4).unwrap(), 0x210001);
        assert_eq!(cpu.memory.read_u32(attr + 8).unwrap(), 5);
        assert_eq!(cpu.memory.read_u32(attr + 0xc).unwrap(), 200);
        assert_eq!(cpu.memory.read_u32(attr + 0x10).unwrap(), 2016);
        assert_eq!(cpu.memory.read_u8(attr + 0x14).unwrap(), 0);
        assert_eq!(
            cpu.memory.read_bytes(attr + 0x15, 7).unwrap(),
            b"GTASPUR"
        );
        assert_eq!(cpu.memory.read_u32(attr + 0x24).unwrap(), 7);
        assert_eq!(cpu.memory.read_u32(attr + 0x28).unwrap(), 0x2000_0000);
        assert_eq!(cpu.memory.read_u8(attr + 0x1fc).unwrap(), 0);

        let spurs = crate::lv2::HEAP_BASE;
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap() as u64, spurs);
        assert_eq!(cpu.memory.read_u32(spurs + 0xda0).unwrap(), 2);
        assert_eq!(cpu.memory.read_u32(spurs + 0xda4).unwrap(), 0x210001);
        assert_eq!(cpu.memory.read_u32(spurs + 0xd80).unwrap(), 0x2000_0000);
        assert_eq!(cpu.memory.read_u8(spurs + 0xd9b).unwrap(), 7);
        assert_eq!(
            cpu.memory.read_bytes(spurs + 0xd8c, 7).unwrap(),
            b"GTASPUR"
        );
        assert_eq!(cpu.memory.read_u8(spurs + 0x76).unwrap(), 5);
        assert_eq!(cpu.memory.read_u32(spurs + 0xd84).unwrap(), 200);
        assert_eq!(cpu.memory.read_u32(spurs + 0xd88).unwrap(), 2016);
        assert_eq!(cpu.memory.read_u8(spurs + 0x74).unwrap(), 0);
        assert_eq!(cpu.memory.read_u32(spurs + 0xb0).unwrap(), 0xffff);
        assert_eq!(
            cpu.memory.read_u64(spurs + 0xd20).unwrap(),
            0x0000_0000_ffff_ffff
        );
        assert_eq!(
            cpu.memory.read_u64(spurs + 0xd28).unwrap(),
            0x0000_0000_ffff_ffff
        );
        assert_eq!(cpu.memory.read_u8(spurs + 0x77).unwrap(), 0xff);
        assert_eq!(cpu.memory.read_u32(spurs + 0x6c).unwrap(), 0xffff_ffff);
        assert_eq!(cpu.memory.read_u64(spurs + 0xd00).unwrap(), 0x100);
        assert_eq!(cpu.memory.read_u32(spurs + 0xd10).unwrap(), 0x2200);
        assert_eq!(cpu.memory.read_u8(spurs + 0xd14).unwrap(), 0xff);
        assert_eq!(
            cpu.memory.read_bytes(spurs + 0xc0, 8).unwrap(),
            [0xff; 8]
        );
        assert_eq!(cpu.memory.read_u32(spurs + 0x988).unwrap(), 0xffff_ffff);
        assert_eq!(cpu.memory.read_u32(spurs + 0x98c).unwrap(), 0xffff_ffff);
        assert_eq!(cpu.memory.read_u64(spurs + 0x990).unwrap(), 0);
        assert_eq!(cpu.memory.read_u8(spurs + 0xd68).unwrap(), 1);
        assert_eq!(cpu.memory.read_u64(spurs + 0x900).unwrap(), 0);
        assert_eq!(cpu.memory.read_u32(spurs + 0xd70).unwrap(), 0);
        assert_eq!(cpu.memory.read_u32(spurs + 0xd74).unwrap(), 0x818);
        assert_eq!(cpu.memory.read_u32(spurs + 0xf08).unwrap(), 3);
        assert_eq!(cpu.memory.read_u8(spurs + 0x1f0c).unwrap(), 0);
    }

    #[test]
    fn hle_cell_spurs_initialize_reports_errors_and_unmapped_pointers() {
        fn load_const(code: &mut Vec<u32>, reg: u32, value: u32) {
            if value == 0 {
                code.push(li(reg, 0));
            } else {
                code.extend([
                    lis(reg, (value >> 16) as u16),
                    ori(reg, reg, (value & 0xffff) as u16),
                ]);
            }
        }
        let make = |spurs: u32, attr: u32| -> Vec<u8> {
            let mut code = Vec::new();
            load_const(&mut code, 3, spurs);
            load_const(&mut code, 4, attr);
            let pc = 0x10000 + code.len() as u32 * 4;
            code.push(bl_to(pc, PRX_STUB_BASE as u32));
            code.extend([li(11, 3), SC, B_SELF]);
            prx_process_elf(&code, "cellSpurs", &[NID_CELL_SPURS_INITIALIZE_WITH_ATTRIBUTE])
        };
        let run = |elf: &[u8], edit: fn(&mut Ppc64)| -> std::result::Result<i32, Error> {
            let (mut cpu, _) = load_executable(elf).unwrap();
            edit(&mut cpu);
            cpu.run(5000).unwrap();
            Ok(cpu.lv2.exit_code.unwrap())
        };
        let attr = PRX_SPURS_ATTR_ADDR as u32;
        let spurs = 0x10000u32;

        assert_eq!(
            run(&make(spurs, 0), |_| {}).unwrap(),
            0x8041_0711u32 as i32
        );
        assert_eq!(
            run(&make(spurs, attr + 4), |_| {}).unwrap(),
            0x8041_0710u32 as i32
        );
        assert_eq!(
            run(&make(spurs, attr), |cpu| cpu
                .memory
                .write_u32(PRX_SPURS_ATTR_ADDR, 3)
                .unwrap())
            .unwrap(),
            0x8041_0702u32 as i32
        );
        assert_eq!(
            run(&make(spurs, attr), |cpu| cpu
                .memory
                .write_u32(PRX_SPURS_ATTR_ADDR + 0x24, 16)
                .unwrap())
            .unwrap(),
            0x8041_0702u32 as i32
        );
        assert_eq!(
            run(&make(spurs, attr), |cpu| cpu
                .memory
                .write_u32(PRX_SPURS_ATTR_ADDR + 8, 9)
                .unwrap())
            .unwrap(),
            0x8041_0702u32 as i32
        );
        assert_eq!(
            run(&make(0, attr), |_| {}).unwrap(),
            0x8041_0711u32 as i32
        );
        assert_eq!(
            run(&make(0x10040, attr), |_| {}).unwrap(),
            0x8041_0710u32 as i32
        );
        let elf = make(0x3000_0000, attr);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(PRX_SPURS_ATTR_ADDR + 8, 1).unwrap();
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellSpursInitializeWithAttribute"), "{msg}");
        assert!(msg.contains("not mapped"), "{msg}");
    }

    #[test]
    fn hle_cell_sync_mutex_initialize_clears_counter_and_reports_errors() {
        let make = |ptr: u32| -> Vec<u8> {
            let mut code = Vec::new();
            if ptr == 0 {
                code.push(li(3, 0));
            } else {
                code.extend([
                    lis(3, (ptr >> 16) as u16),
                    ori(3, 3, (ptr & 0xffff) as u16),
                ]);
            }
            let pc = 0x10000 + code.len() as u32 * 4;
            code.push(bl_to(pc, PRX_STUB_BASE as u32));
            code.extend([li(11, 3), SC, B_SELF]);
            prx_process_elf(&code, "cellSync", &[NID_CELL_SYNC_MUTEX_INITIALIZE])
        };
        let run = |ptr: u32| {
            let elf = make(ptr);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.memory
                .write_u32(PRX_MUTEX_ADDR, 0x1234_5678)
                .unwrap();
            cpu.run(5000).unwrap();
            (cpu.lv2.exit_code.unwrap(), cpu)
        };

        // Null pointer: CELL_SYNC_ERROR_NULL_POINTER.
        let (exit, cpu) = run(0);
        assert_eq!(exit, 0x8041_0111u32 as i32);
        assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR).unwrap(), 0x1234_5678);

        // Misaligned pointer: CELL_SYNC_ERROR_ALIGN, counter untouched.
        let (exit, cpu) = run(PRX_MUTEX_ADDR as u32 + 2);
        assert_eq!(exit, 0x8041_0110u32 as i32);
        assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR).unwrap(), 0x1234_5678);

        // Aligned pointer: CELL_OK and the {rel, acq} counter pair is zeroed.
        let (exit, cpu) = run(PRX_MUTEX_ADDR as u32);
        assert_eq!(exit, 0);
        assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR).unwrap(), 0);

        // Unmapped aligned pointer fails loudly.
        let elf = make(0x3000_0000);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellSyncMutexInitialize"), "{msg}");
        assert!(msg.contains("not mapped"), "{msg}");
    }

    const SYNC_BARRIER_ADDR: u64 = 0x11030;
    const SYNC_RWM_ADDR: u64 = 0x11080;
    const SYNC_QUEUE_ADDR: u64 = 0x110c0;
    const SYNC_LFQ_ADDR: u64 = 0x11700;
    const SYNC_BUF_ADDR: u64 = 0x11800;
    const SYNC_SRC_ADDR: u64 = 0x11900;
    const SYNC_DST_ADDR: u64 = 0x11980;
    const SYNC_OUT_ADDR: u64 = 0x11f10;

    fn load_imm(code: &mut Vec<u32>, reg: u32, value: u32) {
        code.push(lis(reg, (value >> 16) as u16));
        code.push(ori(reg, reg, (value & 0xffff) as u16));
    }

    fn load_args(code: &mut Vec<u32>, args: &[(u32, u32)]) {
        for &(reg, value) in args {
            load_imm(code, reg, value);
        }
    }

    fn call_import(code: &mut Vec<u32>, idx: u32) {
        let pc = 0x10000 + code.len() as u32 * 4;
        code.push(bl_to(pc, PRX_STUB_BASE as u32 + idx * 0x20));
    }

    fn exit_r3(code: &mut Vec<u32>) {
        code.extend([li(11, 3), SC, B_SELF]);
    }

    fn call_elf(nid: u32, args: &[(u32, u32)]) -> Vec<u8> {
        let mut code = Vec::new();
        load_args(&mut code, args);
        call_import(&mut code, 0);
        exit_r3(&mut code);
        prx_process_elf(&code, "cellSync", &[nid])
    }

    fn fill_pattern(mem: &mut Memory, addr: u64, len: usize, seed: u8) {
        let data: Vec<u8> = (0..len)
            .map(|i| (i as u8).wrapping_mul(3).wrapping_add(seed))
            .collect();
        mem.write_bytes(addr, &data).unwrap();
    }

    fn seed_queue(
        mem: &mut Memory,
        queue: u64,
        size: u32,
        depth: u32,
        buffer: u64,
        next: u32,
        count: u32,
        pop: u8,
        push: u8,
    ) {
        mem.write_u32(queue, ((pop as u32) << 24) | (next & 0x00ff_ffff))
            .unwrap();
        mem.write_u32(queue + 4, ((push as u32) << 24) | (count & 0x00ff_ffff))
            .unwrap();
        mem.write_u32(queue + 8, size).unwrap();
        mem.write_u32(queue + 12, depth).unwrap();
        mem.write_u64(queue + 16, buffer).unwrap();
    }

    #[allow(clippy::too_many_arguments)]
    fn seed_lfq(
        mem: &mut Memory,
        queue: u64,
        direction: u32,
        depth: u32,
        size: u32,
        buffer: u64,
        pop1: [u16; 4],
        push1: [u16; 4],
        push2: u16,
        pop2: u16,
        hs1: [u16; 15],
        hs2: [u16; 15],
        ea_signal: u64,
        init: i32,
    ) {
        for (i, v) in pop1.iter().enumerate() {
            mem.write_u16(queue + i as u64 * 2, *v).unwrap();
        }
        for (i, v) in push1.iter().enumerate() {
            mem.write_u16(queue + 8 + i as u64 * 2, *v).unwrap();
        }
        mem.write_u32(queue + 0x10, size).unwrap();
        mem.write_u32(queue + 0x14, depth).unwrap();
        mem.write_u64(queue + 0x18, buffer).unwrap();
        mem.write_bytes(queue + 0x20, &[0xff, 0xff, 0xff, 0xff])
            .unwrap();
        mem.write_u32(queue + 0x24, direction).unwrap();
        mem.write_u32(queue + 0x28, 0).unwrap();
        mem.write_u32(queue + 0x2c, init as u32).unwrap();
        mem.write_u16(queue + 0x30, push2).unwrap();
        for (i, v) in hs1.iter().enumerate() {
            mem.write_u16(queue + 0x32 + i as u64 * 2, *v).unwrap();
        }
        mem.write_u16(queue + 0x50, pop2).unwrap();
        for (i, v) in hs2.iter().enumerate() {
            mem.write_u16(queue + 0x52 + i as u64 * 2, *v).unwrap();
        }
        mem.write_u64(queue + 0x70, ea_signal).unwrap();
        mem.write_u32(queue + 0x78, 0).unwrap();
        mem.write_u32(queue + 0x7c, 0).unwrap();
    }

    #[test]
    fn hle_cell_sync_mutex_lock_trylock_unlock_and_errors() {
        let mut code = Vec::new();
        load_imm(&mut code, 3, PRX_MUTEX_ADDR as u32);
        call_import(&mut code, 0); // Initialize
        for idx in [1u32, 2, 3, 2, 3] {
            load_imm(&mut code, 3, PRX_MUTEX_ADDR as u32);
            call_import(&mut code, idx); // Lock, TryLock, Unlock, TryLock, Unlock
        }
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellSync",
            &[
                NID_CELL_SYNC_MUTEX_INITIALIZE,
                NID_CELL_SYNC_MUTEX_LOCK,
                NID_CELL_SYNC_MUTEX_TRYLOCK,
                NID_CELL_SYNC_MUTEX_UNLOCK,
            ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR).unwrap(), 0x0002_0002);

        // A held mutex makes TryLock return BUSY and leaves it unchanged.
        let elf = call_elf(
            NID_CELL_SYNC_MUTEX_TRYLOCK,
            &[(3, PRX_MUTEX_ADDR as u32)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(PRX_MUTEX_ADDR, 1).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_010a_u32 as i32));
        assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR).unwrap(), 1);

        // Blocking Lock on a held mutex fails loudly instead of spinning.
        let elf = call_elf(NID_CELL_SYNC_MUTEX_LOCK, &[(3, PRX_MUTEX_ADDR as u32)]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(PRX_MUTEX_ADDR, 1).unwrap();
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellSyncMutexLock") && msg.contains("held"), "{msg}");
        assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR).unwrap(), 1);

        let elf = call_elf(NID_CELL_SYNC_MUTEX_UNLOCK, &[(3, 0)]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0111_u32 as i32));

        let elf = call_elf(
            NID_CELL_SYNC_MUTEX_TRYLOCK,
            &[(3, PRX_MUTEX_ADDR as u32 + 2)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0110_u32 as i32));

        let elf = call_elf(NID_CELL_SYNC_MUTEX_LOCK, &[(3, 0x3000_0000)]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let err = cpu.run(5000).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("cellSyncMutexLock") && msg.contains("not mapped"), "{msg}");
    }

    #[test]
    fn hle_cell_sync_barrier_notify_wait_and_errors() {
        let mut code = Vec::new();
        load_args(&mut code, &[(3, SYNC_BARRIER_ADDR as u32), (4, 2)]);
        call_import(&mut code, 0); // Initialize
        for idx in [4u32, 2, 2, 2, 4, 4, 4] {
            load_imm(&mut code, 3, SYNC_BARRIER_ADDR as u32);
            call_import(&mut code, idx);
        }
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellSync",
            &[
                NID_CELL_SYNC_BARRIER_INITIALIZE,
                NID_CELL_SYNC_BARRIER_NOTIFY,
                NID_CELL_SYNC_BARRIER_TRY_NOTIFY,
                NID_CELL_SYNC_BARRIER_WAIT,
                NID_CELL_SYNC_BARRIER_TRY_WAIT,
            ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(5000).unwrap();
        // Last TryWait is BUSY; value/count ended reset at {0, 2}.
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_010a_u32 as i32));
        assert_eq!(cpu.memory.read_u32(SYNC_BARRIER_ADDR).unwrap(), 2);

        // Each transition changes the value/count word as expected.
        for (nid, before, after) in [
            (NID_CELL_SYNC_BARRIER_TRY_NOTIFY, 2u32, 0x0001_0002u32),
            (NID_CELL_SYNC_BARRIER_TRY_NOTIFY, 0x0001_0002u32, 0x8002_0002u32),
            (NID_CELL_SYNC_BARRIER_TRY_WAIT, 0x8002_0002u32, 0x8001_0002u32),
            (NID_CELL_SYNC_BARRIER_TRY_WAIT, 0x8001_0002u32, 2u32),
        ] {
            let elf = call_elf(nid, &[(3, SYNC_BARRIER_ADDR as u32)]);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.memory.write_u32(SYNC_BARRIER_ADDR, before).unwrap();
            cpu.run(5000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(0));
            assert_eq!(cpu.memory.read_u32(SYNC_BARRIER_ADDR).unwrap(), after);
        }
        let elf = call_elf(NID_CELL_SYNC_BARRIER_TRY_NOTIFY, &[(3, SYNC_BARRIER_ADDR as u32)]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(SYNC_BARRIER_ADDR, 0x8002_0002).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_010a_u32 as i32));
        assert_eq!(cpu.memory.read_u32(SYNC_BARRIER_ADDR).unwrap(), 0x8002_0002);

        let elf = call_elf(
            NID_CELL_SYNC_BARRIER_INITIALIZE,
            &[(3, SYNC_BARRIER_ADDR as u32), (4, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0102_u32 as i32));
        let elf = call_elf(
            NID_CELL_SYNC_BARRIER_INITIALIZE,
            &[(3, SYNC_BARRIER_ADDR as u32), (4, 32768)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0102_u32 as i32));
        let elf = call_elf(NID_CELL_SYNC_BARRIER_INITIALIZE, &[(3, 0), (4, 1)]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0111_u32 as i32));
        let elf = call_elf(
            NID_CELL_SYNC_BARRIER_INITIALIZE,
            &[(3, SYNC_BARRIER_ADDR as u32 + 2), (4, 1)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0110_u32 as i32));

        // Blocking Wait on an un-notified barrier and Notify on a full one.
        let elf = call_elf(NID_CELL_SYNC_BARRIER_WAIT, &[(3, SYNC_BARRIER_ADDR as u32)]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(SYNC_BARRIER_ADDR, 2).unwrap();
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        assert!(err.to_string().contains("cellSyncBarrierWait"), "{err}");

        let elf = call_elf(NID_CELL_SYNC_BARRIER_NOTIFY, &[(3, SYNC_BARRIER_ADDR as u32)]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(SYNC_BARRIER_ADDR, 0x8000_0002).unwrap();
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        assert!(err.to_string().contains("cellSyncBarrierNotify"), "{err}");
    }

    #[test]
    fn hle_cell_sync_rwm_read_write_and_errors() {
        let src2 = SYNC_SRC_ADDR + 0x100;
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, SYNC_RWM_ADDR as u32),
                (4, SYNC_BUF_ADDR as u32),
                (5, 0x80),
            ],
        );
        call_import(&mut code, 0); // Initialize
        load_args(&mut code, &[(3, SYNC_RWM_ADDR as u32), (4, SYNC_SRC_ADDR as u32)]);
        call_import(&mut code, 4); // TryWrite
        load_args(&mut code, &[(3, SYNC_RWM_ADDR as u32), (4, SYNC_DST_ADDR as u32)]);
        call_import(&mut code, 1); // Read
        load_args(&mut code, &[(3, SYNC_RWM_ADDR as u32), (4, src2 as u32)]);
        call_import(&mut code, 3); // Write
        load_args(&mut code, &[(3, SYNC_RWM_ADDR as u32), (4, SYNC_DST_ADDR as u32)]);
        call_import(&mut code, 2); // TryRead
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellSync",
            &[
                NID_CELL_SYNC_RWM_INITIALIZE,
                NID_CELL_SYNC_RWM_READ,
                NID_CELL_SYNC_RWM_TRY_READ,
                NID_CELL_SYNC_RWM_WRITE,
                NID_CELL_SYNC_RWM_TRY_WRITE,
            ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        fill_pattern(&mut cpu.memory, SYNC_SRC_ADDR, 0x80, 1);
        fill_pattern(&mut cpu.memory, src2, 0x80, 7);
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        let expected: Vec<u8> = (0..0x80)
            .map(|i| (i as u8).wrapping_mul(3).wrapping_add(7))
            .collect();
        assert_eq!(
            cpu.memory.read_bytes(SYNC_BUF_ADDR, 0x80).unwrap(),
            expected
        );
        assert_eq!(
            cpu.memory.read_bytes(SYNC_DST_ADDR, 0x80).unwrap(),
            expected
        );
        assert_eq!(cpu.memory.read_u32(SYNC_RWM_ADDR).unwrap(), 0);
        assert_eq!(cpu.memory.read_u32(SYNC_RWM_ADDR + 4).unwrap(), 0x80);
        assert_eq!(
            cpu.memory.read_u64(SYNC_RWM_ADDR + 8).unwrap(),
            SYNC_BUF_ADDR
        );

        // Active writer blocks TryRead (BUSY) and blocking Read (loud).
        for (nid, args, expect_err) in [
            (
                NID_CELL_SYNC_RWM_TRY_READ,
                vec![(3, SYNC_RWM_ADDR as u32), (4, SYNC_DST_ADDR as u32)],
                false,
            ),
            (
                NID_CELL_SYNC_RWM_READ,
                vec![(3, SYNC_RWM_ADDR as u32), (4, SYNC_DST_ADDR as u32)],
                true,
            ),
        ] {
            let elf = call_elf(nid, &args);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.memory.write_u32(SYNC_RWM_ADDR, 1).unwrap();
            cpu.memory.write_u32(SYNC_RWM_ADDR + 4, 0x80).unwrap();
            cpu.memory.write_u64(SYNC_RWM_ADDR + 8, SYNC_BUF_ADDR).unwrap();
            if expect_err {
                let err = cpu.run(5000).unwrap_err();
                assert!(matches!(err, Error::Unsupported(_)), "{err}");
                assert!(err.to_string().contains("cellSyncRwmRead"), "{err}");
            } else {
                cpu.run(5000).unwrap();
                assert_eq!(cpu.lv2.exit_code, Some(0x8041_010a_u32 as i32));
            }
        }

        // Active readers block TryWrite (BUSY) and blocking Write (loud).
        for (nid, args, expect_err) in [
            (
                NID_CELL_SYNC_RWM_TRY_WRITE,
                vec![(3, SYNC_RWM_ADDR as u32), (4, SYNC_SRC_ADDR as u32)],
                false,
            ),
            (
                NID_CELL_SYNC_RWM_WRITE,
                vec![(3, SYNC_RWM_ADDR as u32), (4, SYNC_SRC_ADDR as u32)],
                true,
            ),
        ] {
            let elf = call_elf(nid, &args);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.memory.write_u32(SYNC_RWM_ADDR, 0x0001_0000).unwrap();
            cpu.memory.write_u32(SYNC_RWM_ADDR + 4, 0x80).unwrap();
            cpu.memory.write_u64(SYNC_RWM_ADDR + 8, SYNC_BUF_ADDR).unwrap();
            if expect_err {
                let err = cpu.run(5000).unwrap_err();
                assert!(matches!(err, Error::Unsupported(_)), "{err}");
                assert!(err.to_string().contains("cellSyncRwmWrite"), "{err}");
            } else {
                cpu.run(5000).unwrap();
                assert_eq!(cpu.lv2.exit_code, Some(0x8041_010a_u32 as i32));
            }
        }

        // A copy failure returns loudly and leaves the control word unchanged.
        let elf = call_elf(
            NID_CELL_SYNC_RWM_READ,
            &[(3, SYNC_RWM_ADDR as u32), (4, 0x3000_0000)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(SYNC_RWM_ADDR, 0).unwrap();
        cpu.memory.write_u32(SYNC_RWM_ADDR + 4, 0x80).unwrap();
        cpu.memory.write_u64(SYNC_RWM_ADDR + 8, SYNC_BUF_ADDR).unwrap();
        let err = cpu.run(5000).unwrap_err();
        assert!(err.to_string().contains("not mapped"), "{err}");
        assert_eq!(cpu.memory.read_u32(SYNC_RWM_ADDR).unwrap(), 0);

        let elf = call_elf(
            NID_CELL_SYNC_RWM_TRY_WRITE,
            &[(3, SYNC_RWM_ADDR as u32), (4, 0x3000_0000)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(SYNC_RWM_ADDR, 0).unwrap();
        cpu.memory.write_u32(SYNC_RWM_ADDR + 4, 0x80).unwrap();
        cpu.memory.write_u64(SYNC_RWM_ADDR + 8, SYNC_BUF_ADDR).unwrap();
        let err = cpu.run(5000).unwrap_err();
        assert!(err.to_string().contains("not mapped"), "{err}");
        assert_eq!(cpu.memory.read_u32(SYNC_RWM_ADDR).unwrap(), 0);

        for (args, expected) in [
            (
                vec![
                    (3, 0u32),
                    (4, SYNC_BUF_ADDR as u32),
                    (5, 0x80),
                ],
                0x8041_0111u32 as i32,
            ),
            (
                vec![
                    (3, SYNC_RWM_ADDR as u32),
                    (4, 0u32),
                    (5, 0x80),
                ],
                0x8041_0111u32 as i32,
            ),
            (
                vec![
                    (3, SYNC_RWM_ADDR as u32),
                    (4, SYNC_BUF_ADDR as u32 + 0x40),
                    (5, 0x80),
                ],
                0x8041_0110u32 as i32,
            ),
            (
                vec![
                    (3, SYNC_RWM_ADDR as u32),
                    (4, SYNC_BUF_ADDR as u32),
                    (5, 100),
                ],
                0x8041_0102u32 as i32,
            ),
            (
                vec![
                    (3, SYNC_RWM_ADDR as u32),
                    (4, SYNC_BUF_ADDR as u32),
                    (5, 0x4080),
                ],
                0x8041_0102u32 as i32,
            ),
        ] {
            let elf = call_elf(NID_CELL_SYNC_RWM_INITIALIZE, &args);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.run(5000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(expected));
        }
    }

    #[test]
    fn hle_cell_sync_queue_push_pop_peek_and_errors() {
        let queue = SYNC_QUEUE_ADDR as u32;
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, queue),
                (4, SYNC_BUF_ADDR as u32),
                (5, 16),
                (6, 2),
            ],
        );
        call_import(&mut code, 0); // Initialize
        for (idx, ptr) in [(2u32, SYNC_DST_ADDR), (3, SYNC_DST_ADDR)] {
            load_args(&mut code, &[(3, queue), (4, ptr as u32)]);
            call_import(&mut code, idx); // TryPop/TryPeek on empty queue -> BUSY
        }
        load_args(
            &mut code,
            &[(3, queue), (4, SYNC_SRC_ADDR as u32)],
        );
        call_import(&mut code, 1); // TryPush src1
        load_args(&mut code, &[(3, queue), (4, SYNC_DST_ADDR as u32)]);
        call_import(&mut code, 4); // Peek
        load_args(
            &mut code,
            &[(3, queue), (4, SYNC_SRC_ADDR as u32 + 16)],
        );
        call_import(&mut code, 1); // TryPush src2
        load_args(&mut code, &[(3, queue), (4, SYNC_DST_ADDR as u32)]);
        call_import(&mut code, 3); // TryPeek
        load_args(&mut code, &[(3, queue), (4, SYNC_DST_ADDR as u32)]);
        call_import(&mut code, 2); // TryPop
        load_args(&mut code, &[(3, queue), (4, SYNC_DST_ADDR as u32)]);
        call_import(&mut code, 5); // Pop
        load_args(
            &mut code,
            &[(3, queue), (4, SYNC_SRC_ADDR as u32 + 32)],
        );
        call_import(&mut code, 6); // Push
        load_args(
            &mut code,
            &[(3, queue), (4, SYNC_SRC_ADDR as u32 + 48)],
        );
        call_import(&mut code, 1); // TryPush src4
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellSync",
            &[
                NID_CELL_SYNC_QUEUE_INITIALIZE,
                NID_CELL_SYNC_QUEUE_TRY_PUSH,
                NID_CELL_SYNC_QUEUE_TRY_POP,
                NID_CELL_SYNC_QUEUE_TRY_PEEK,
                NID_CELL_SYNC_QUEUE_PEEK,
                NID_CELL_SYNC_QUEUE_POP,
                NID_CELL_SYNC_QUEUE_PUSH,
            ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        for (i, seed) in [1u8, 2, 3, 4].iter().enumerate() {
            fill_pattern(&mut cpu.memory, SYNC_SRC_ADDR + i as u64 * 16, 16, *seed);
        }
        cpu.run(8000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        let expect_slot = |seed: u8| -> Vec<u8> {
            (0..16u8)
                .map(|i| i.wrapping_mul(3).wrapping_add(seed))
                .collect()
        };
        assert_eq!(
            cpu.memory.read_bytes(SYNC_BUF_ADDR, 16).unwrap(),
            expect_slot(3)
        );
        assert_eq!(
            cpu.memory.read_bytes(SYNC_BUF_ADDR + 16, 16).unwrap(),
            expect_slot(4)
        );
        assert_eq!(cpu.memory.read_u32(SYNC_QUEUE_ADDR).unwrap(), 0);
        assert_eq!(cpu.memory.read_u32(SYNC_QUEUE_ADDR + 4).unwrap(), 2);

        // QueueSize returns the count in r3 directly.
        let elf = call_elf(NID_CELL_SYNC_QUEUE_SIZE, &[(3, queue)]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_queue(
            &mut cpu.memory,
            SYNC_QUEUE_ADDR,
            16,
            2,
            SYNC_BUF_ADDR,
            1,
            1,
            0,
            0,
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(1));

        // Clear resets the control words and keeps the rest of the struct.
        let elf = call_elf(NID_CELL_SYNC_QUEUE_CLEAR, &[(3, queue)]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_queue(
            &mut cpu.memory,
            SYNC_QUEUE_ADDR,
            16,
            2,
            SYNC_BUF_ADDR,
            1,
            1,
            0,
            0,
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(SYNC_QUEUE_ADDR).unwrap(), 0);
        assert_eq!(cpu.memory.read_u32(SYNC_QUEUE_ADDR + 4).unwrap(), 0);
        assert_eq!(cpu.memory.read_u32(SYNC_QUEUE_ADDR + 8).unwrap(), 16);
        assert_eq!(cpu.memory.read_u32(SYNC_QUEUE_ADDR + 12).unwrap(), 2);
        assert_eq!(
            cpu.memory.read_u64(SYNC_QUEUE_ADDR + 16).unwrap(),
            SYNC_BUF_ADDR
        );

        // Clear with an in-progress flag fails loudly.
        let elf = call_elf(NID_CELL_SYNC_QUEUE_CLEAR, &[(3, queue)]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_queue(
            &mut cpu.memory,
            SYNC_QUEUE_ADDR,
            16,
            2,
            SYNC_BUF_ADDR,
            1,
            1,
            1,
            0,
        );
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        assert!(err.to_string().contains("cellSyncQueueClear"), "{err}");

        // Blocking push/pop/peek fail loudly when they would wait.
        for (nid, second, seed_count, pop, msg_part) in [
            (
                NID_CELL_SYNC_QUEUE_PUSH,
                SYNC_SRC_ADDR as u32,
                2u32,
                0u8,
                "cellSyncQueuePush",
            ),
            (
                NID_CELL_SYNC_QUEUE_POP,
                SYNC_DST_ADDR as u32,
                0u32,
                0u8,
                "cellSyncQueuePop",
            ),
            (
                NID_CELL_SYNC_QUEUE_PEEK,
                SYNC_DST_ADDR as u32,
                0u32,
                0u8,
                "cellSyncQueuePeek",
            ),
        ] {
            let elf = call_elf(nid, &[(3, queue), (4, second)]);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            seed_queue(
                &mut cpu.memory,
                SYNC_QUEUE_ADDR,
                16,
                2,
                SYNC_BUF_ADDR,
                0,
                seed_count,
                pop,
                0,
            );
            let err = cpu.run(5000).unwrap_err();
            assert!(matches!(err, Error::Unsupported(_)), "{err}");
            assert!(err.to_string().contains(msg_part), "{err}");
        }

        // Invalid cached pointers fail loudly in check_depth.
        let elf = call_elf(NID_CELL_SYNC_QUEUE_SIZE, &[(3, queue)]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_queue(
            &mut cpu.memory,
            SYNC_QUEUE_ADDR,
            16,
            2,
            SYNC_BUF_ADDR,
            0,
            3,
            0,
            0,
        );
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        assert!(err.to_string().contains("invalid queue pointers"), "{err}");

        for (args, expected) in [
            (
                vec![(3, 0u32), (4, SYNC_BUF_ADDR as u32), (5, 16), (6, 2)],
                0x8041_0111u32 as i32,
            ),
            (
                vec![(3, queue), (4, 0u32), (5, 16), (6, 2)],
                0x8041_0111u32 as i32,
            ),
            (
                vec![(3, queue + 4), (4, SYNC_BUF_ADDR as u32), (5, 16), (6, 2)],
                0x8041_0110u32 as i32,
            ),
            (
                vec![(3, queue), (4, SYNC_BUF_ADDR as u32 + 8), (5, 16), (6, 2)],
                0x8041_0110u32 as i32,
            ),
            (
                vec![(3, queue), (4, SYNC_BUF_ADDR as u32), (5, 15), (6, 2)],
                0x8041_0102u32 as i32,
            ),
            (
                vec![(3, queue), (4, SYNC_BUF_ADDR as u32), (5, 16), (6, 0)],
                0x8041_0102u32 as i32,
            ),
        ] {
            let elf = call_elf(NID_CELL_SYNC_QUEUE_INITIALIZE, &args);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.run(5000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(expected));
        }
    }

    fn seed_lfq_basic(
        mem: &mut Memory,
        direction: u32,
        depth: u32,
        pop1: [u16; 4],
        push1: [u16; 4],
    ) {
        seed_lfq(
            mem,
            SYNC_LFQ_ADDR,
            direction,
            depth,
            16,
            SYNC_BUF_ADDR,
            pop1,
            push1,
            0,
            0,
            [0; 15],
            [0; 15],
            SYNC_OUT_ADDR,
            0,
        );
    }

    #[test]
    fn hle_cell_sync_lfqueue_initialize_queries_and_errors() {
        let queue = SYNC_LFQ_ADDR as u32;
        let buf = SYNC_BUF_ADDR as u32;
        let out = SYNC_OUT_ADDR as u32;
        let init_args = [
            (3, queue),
            (4, buf),
            (5, 16),
            (6, 4),
            (7, 2),
            (8, out),
        ];

        // PPU->SPU initialization.
        let elf = call_elf(NID_CELL_SYNC_LFQUEUE_INITIALIZE, &init_args);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u64(SYNC_LFQ_ADDR).unwrap(), 0);
        assert_eq!(cpu.memory.read_u64(SYNC_LFQ_ADDR + 8).unwrap(), 0);
        assert_eq!(cpu.memory.read_u32(SYNC_LFQ_ADDR + 0x10).unwrap(), 16);
        assert_eq!(cpu.memory.read_u32(SYNC_LFQ_ADDR + 0x14).unwrap(), 4);
        assert_eq!(
            cpu.memory.read_u64(SYNC_LFQ_ADDR + 0x18).unwrap(),
            SYNC_BUF_ADDR
        );
        assert_eq!(
            cpu.memory.read_bytes(SYNC_LFQ_ADDR + 0x20, 4).unwrap(),
            vec![0xff; 4]
        );
        assert_eq!(cpu.memory.read_u32(SYNC_LFQ_ADDR + 0x24).unwrap(), 2);
        assert_eq!(cpu.memory.read_u32(SYNC_LFQ_ADDR + 0x28).unwrap(), 0);
        assert_eq!(cpu.memory.read_u32(SYNC_LFQ_ADDR + 0x2c).unwrap(), 0);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 0x30).unwrap(), 0);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 0x50).unwrap(), 0);
        assert_eq!(
            cpu.memory.read_u64(SYNC_LFQ_ADDR + 0x70).unwrap(),
            SYNC_OUT_ADDR
        );
        assert_eq!(cpu.memory.read_u32(SYNC_LFQ_ADDR + 0x78).unwrap(), 0);
        assert_eq!(cpu.memory.read_u32(SYNC_LFQ_ADDR + 0x7c).unwrap(), 0);
        assert!(cpu
            .memory
            .read_bytes(SYNC_LFQ_ADDR + 0x32, 30)
            .unwrap()
            .iter()
            .all(|&b| b == 0));
        assert!(cpu
            .memory
            .read_bytes(SYNC_LFQ_ADDR + 0x52, 30)
            .unwrap()
            .iter()
            .all(|&b| b == 0));

        // ANY2ANY initialization sets the marker bit, ports, v1 and pack words.
        let mut any_args = init_args;
        any_args[4] = (7, 3);
        let elf = call_elf(NID_CELL_SYNC_LFQUEUE_INITIALIZE, &any_args);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u64(SYNC_LFQ_ADDR).unwrap(), 0);
        assert_eq!(cpu.memory.read_u64(SYNC_LFQ_ADDR + 8).unwrap(), 0);
        assert_eq!(
            cpu.memory.read_u64(SYNC_LFQ_ADDR + 0x18).unwrap(),
            SYNC_BUF_ADDR | 1
        );
        assert_eq!(
            cpu.memory.read_bytes(SYNC_LFQ_ADDR + 0x20, 4).unwrap(),
            vec![0xff, 0xff, 0, 0]
        );
        assert_eq!(cpu.memory.read_u32(SYNC_LFQ_ADDR + 0x28).unwrap(), 0xffff_ffff);
        assert_eq!(cpu.memory.read_u32(SYNC_LFQ_ADDR + 0x2c).unwrap(), 0);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 0x30).unwrap(), 0xffff);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 0x50).unwrap(), 0xffff);

        // Query sequence + Clear.
        let mut code = Vec::new();
        load_args(&mut code, &init_args);
        call_import(&mut code, 0); // Initialize
        for (idx, off) in [(5u32, 0u32), (4, 4), (3, 8), (2, 12), (6, 16)] {
            load_args(
                &mut code,
                &[(3, queue), (4, out + off)],
            );
            call_import(&mut code, idx);
        }
        load_imm(&mut code, 3, queue);
        call_import(&mut code, 1); // Clear
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellSync",
            &[
                NID_CELL_SYNC_LFQUEUE_INITIALIZE,
                NID_CELL_SYNC_LFQUEUE_CLEAR,
                NID_CELL_SYNC_LFQUEUE_SIZE,
                NID_CELL_SYNC_LFQUEUE_DEPTH,
                NID_CELL_SYNC_LFQUEUE_GET_DIRECTION,
                NID_CELL_SYNC_LFQUEUE_GET_ENTRY_SIZE,
                NID_CELL_SYNC_LFQUEUE_GET_SIGNAL_ADDRESS,
            ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(8000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR).unwrap(), 16);
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR + 4).unwrap(), 2);
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR + 8).unwrap(), 4);
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR + 12).unwrap(), 0);
        assert_eq!(
            cpu.memory.read_u32(SYNC_OUT_ADDR + 16).unwrap(),
            SYNC_OUT_ADDR as u32
        );

        // QueueSize wraps around the ring: push_h5=1, pop_h1=3, depth=4 -> 6.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_SIZE,
            &[(3, queue), (4, out)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq(
            &mut cpu.memory,
            SYNC_LFQ_ADDR,
            2,
            4,
            16,
            SYNC_BUF_ADDR,
            [3, 0, 0, 0],
            [1, 0, 0, 0],
            0,
            0,
            [0; 15],
            [0; 15],
            SYNC_OUT_ADDR,
            0,
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR).unwrap(), 6);

        // GetSignalAddress returns the low 32 bits of m_eaSignal.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_GET_SIGNAL_ADDRESS,
            &[(3, queue), (4, out)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq(
            &mut cpu.memory,
            SYNC_LFQ_ADDR,
            2,
            4,
            16,
            SYNC_BUF_ADDR,
            [0; 4],
            [0; 4],
            0,
            0,
            [0; 15],
            [0; 15],
            0x1234_5678_9abc_def0,
            0,
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR).unwrap(), 0x9abc_def0);

        // Clear copies all of push1 into pop1 when the pointers are consistent.
        let elf = call_elf(NID_CELL_SYNC_LFQUEUE_CLEAR, &[(3, queue)]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq(
            &mut cpu.memory,
            SYNC_LFQ_ADDR,
            2,
            4,
            16,
            SYNC_BUF_ADDR,
            [0, 1, 2, 0],
            [3, 4, 5, 3],
            0,
            0,
            [0; 15],
            [0; 15],
            SYNC_OUT_ADDR,
            0,
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        for (off, value) in [(0u64, 3u16), (2, 4), (4, 5), (6, 3)] {
            assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + off).unwrap(), value);
        }

        // Clear reports BUSY when the cached ring pointers are inconsistent.
        let elf = call_elf(NID_CELL_SYNC_LFQUEUE_CLEAR, &[(3, queue)]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq(
            &mut cpu.memory,
            SYNC_LFQ_ADDR,
            2,
            4,
            16,
            SYNC_BUF_ADDR,
            [1, 0, 0, 2],
            [1, 0, 0, 1],
            0,
            0,
            [0; 15],
            [0; 15],
            SYNC_OUT_ADDR,
            0,
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_010a_u32 as i32));

        for (args, expected) in [
            (vec![(3, 0u32), (4, buf), (5, 16), (6, 4), (7, 2)], 0x8041_0111u32 as i32),
            (vec![(3, queue), (4, 0u32), (5, 16), (6, 4), (7, 2)], 0x8041_0111u32 as i32),
            (vec![(3, queue), (4, buf), (5, 20), (6, 4), (7, 2)], 0x8041_0102u32 as i32),
            (vec![(3, queue), (4, buf), (5, 0x4010), (6, 4), (7, 2)], 0x8041_0102u32 as i32),
            (vec![(3, queue), (4, buf), (5, 16), (6, 0), (7, 2)], 0x8041_0102u32 as i32),
            (vec![(3, queue), (4, buf), (5, 16), (6, 0x8000), (7, 2)], 0x8041_0102u32 as i32),
            (vec![(3, queue), (4, buf), (5, 16), (6, 4), (7, 4)], 0x8041_0102u32 as i32),
            (vec![(3, queue + 0x40), (4, buf), (5, 16), (6, 4), (7, 2)], 0x8041_0110u32 as i32),
            (vec![(3, queue), (4, buf + 8), (5, 16), (6, 4), (7, 2)], 0x8041_0110u32 as i32),
        ] {
            let elf = call_elf(NID_CELL_SYNC_LFQUEUE_INITIALIZE, &args);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.run(5000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(expected));
        }

        // SDK > 0x17ffff requires an all-zero queue and rejects init != 0/2.
        let elf = call_elf(NID_CELL_SYNC_LFQUEUE_INITIALIZE, &init_args);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u8(SYNC_LFQ_ADDR, 1).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_010f_u32 as i32));

        let elf = call_elf(NID_CELL_SYNC_LFQUEUE_INITIALIZE, &init_args);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq(
            &mut cpu.memory,
            SYNC_LFQ_ADDR,
            2,
            4,
            16,
            SYNC_BUF_ADDR,
            [0; 4],
            [0; 4],
            0,
            0,
            [0; 15],
            [0; 15],
            SYNC_OUT_ADDR,
            1,
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_010f_u32 as i32));

        // init == 2 validates the existing queue without re-initializing it.
        let elf = call_elf(NID_CELL_SYNC_LFQUEUE_INITIALIZE, &init_args);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let mut hs1 = [0u16; 15];
        hs1[0] = 0x1234;
        seed_lfq(
            &mut cpu.memory,
            SYNC_LFQ_ADDR,
            2,
            4,
            16,
            SYNC_BUF_ADDR,
            [0; 4],
            [0; 4],
            0,
            0,
            hs1,
            [0; 15],
            SYNC_OUT_ADDR,
            2,
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(SYNC_LFQ_ADDR + 0x2c).unwrap(), 2);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 0x32).unwrap(), 0x1234);

        let elf = call_elf(NID_CELL_SYNC_LFQUEUE_INITIALIZE, &init_args);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq(
            &mut cpu.memory,
            SYNC_LFQ_ADDR,
            2,
            4,
            32,
            SYNC_BUF_ADDR,
            [0; 4],
            [0; 4],
            0,
            0,
            [0; 15],
            [0; 15],
            SYNC_OUT_ADDR,
            2,
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0102_u32 as i32));

        // An older SDK skips the all-zero requirement.
        let mut elf = call_elf(NID_CELL_SYNC_LFQUEUE_INITIALIZE, &init_args);
        elf[0x210c..0x2110].copy_from_slice(&0x0010_0001u32.to_be_bytes());
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u8(SYNC_LFQ_ADDR, 1).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
    }

    #[test]
    fn hle_cell_sync_lfqueue_low_level_push_pop_and_errors() {
        let queue = SYNC_LFQ_ADDR as u32;
        let src = SYNC_SRC_ADDR as u32;
        let dst = SYNC_DST_ADDR as u32;
        let out = SYNC_OUT_ADDR as u32;
        let lfq_nids = [
            NID_CELL_SYNC_LFQUEUE_ATTACH_LV2_EVENT_QUEUE,
            NID_CELL_SYNC_LFQUEUE_DETACH_LV2_EVENT_QUEUE,
            NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER,
            NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER,
            NID_CELL_SYNC_LFQUEUE_PUSH_BODY,
            NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER,
            NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER,
            NID_CELL_SYNC_LFQUEUE_POP_BODY,
        ];

        // Attach/Detach with num == 0 succeed; null queue and num > 0 fail.
        for nid in [
            NID_CELL_SYNC_LFQUEUE_ATTACH_LV2_EVENT_QUEUE,
            NID_CELL_SYNC_LFQUEUE_DETACH_LV2_EVENT_QUEUE,
        ] {
            let elf = call_elf(nid, &[(3, 0), (4, 0), (5, queue)]);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.run(5000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(0));
            let elf = call_elf(nid, &[(3, 0), (4, 0), (5, 0)]);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.run(5000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(0x8041_0111_u32 as i32));
            let elf = call_elf(nid, &[(3, out), (4, 1), (5, queue)]);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            let err = cpu.run(5000).unwrap_err();
            assert!(matches!(err, Error::Unsupported(_)), "{err}");
            assert!(err.to_string().contains("Lv2EventQueue"), "{err}");
        }

        // GetPushPointer + CompletePushPointer + PushBody on a PPU2SPU queue.
        let mut code = Vec::new();
        load_args(&mut code, &[(3, queue), (4, out), (5, 0), (6, 0)]);
        call_import(&mut code, 2);
        load_args(&mut code, &[(3, queue), (4, 0), (5, 0)]);
        call_import(&mut code, 3);
        load_args(&mut code, &[(3, queue), (4, src), (5, 0)]);
        call_import(&mut code, 4);
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "cellSync", &lfq_nids);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_basic(&mut cpu.memory, 2, 4, [0; 4], [0; 4]);
        fill_pattern(&mut cpu.memory, SYNC_SRC_ADDR, 16, 5);
        cpu.run(8000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR).unwrap(), 0);
        for (off, value) in [(8u64, 2u16), (10, 0), (12, 0), (14, 2)] {
            assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + off).unwrap(), value);
        }
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 0x30).unwrap(), 0);
        let pushed: Vec<u8> = (0..16u8)
            .map(|i| i.wrapping_mul(3).wrapping_add(5))
            .collect();
        assert_eq!(
            cpu.memory.read_bytes(SYNC_BUF_ADDR + 16, 16).unwrap(),
            pushed
        );

        // GetPopPointer + CompletePopPointer + PopBody on an SPU2PPU queue.
        let mut code = Vec::new();
        load_args(&mut code, &[(3, queue), (4, out + 4), (5, 0), (6, 0), (7, 0)]);
        call_import(&mut code, 5);
        load_args(&mut code, &[(3, queue), (4, 0), (5, 0), (6, 0)]);
        call_import(&mut code, 6);
        load_args(&mut code, &[(3, queue), (4, dst), (5, 0)]);
        call_import(&mut code, 7);
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "cellSync", &lfq_nids);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_basic(&mut cpu.memory, 1, 4, [0; 4], [2, 0, 0, 2]);
        fill_pattern(&mut cpu.memory, SYNC_BUF_ADDR, 16, 11);
        fill_pattern(&mut cpu.memory, SYNC_BUF_ADDR + 16, 16, 22);
        cpu.run(8000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR + 4).unwrap(), 0);
        for (off, value) in [(0u64, 2u16), (2, 0), (4, 0), (6, 2)] {
            assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + off).unwrap(), value);
        }
        let popped: Vec<u8> = (0..16u8)
            .map(|i| i.wrapping_mul(3).wrapping_add(22))
            .collect();
        assert_eq!(cpu.memory.read_bytes(SYNC_DST_ADDR, 16).unwrap(), popped);

        // Wrong-direction pointer functions return PERM.
        for (nid, args, direction) in [
            (
                NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER,
                vec![(3, queue), (4, out), (5, 0), (6, 0)],
                1u32,
            ),
            (
                NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER,
                vec![(3, queue), (4, out), (5, 0), (6, 0), (7, 0)],
                2u32,
            ),
            (
                NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER,
                vec![(3, queue), (4, 0), (5, 0)],
                1u32,
            ),
            (
                NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER,
                vec![(3, queue), (4, 0), (5, 0), (6, 0)],
                2u32,
            ),
        ] {
            let elf = call_elf(nid, &args);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            seed_lfq_basic(&mut cpu.memory, direction, 4, [0; 4], [0; 4]);
            cpu.run(5000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(0x8041_0109_u32 as i32));
        }

        // The hidden ANY2ANY ...2 helpers return PERM on non-ANY2ANY queues.
        for (nid, args, direction) in [
            (
                NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2,
                vec![(3, queue), (4, out), (5, 0), (6, 0)],
                2u32,
            ),
            (
                NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER2,
                vec![(3, queue), (4, 0), (5, 0)],
                2u32,
            ),
            (
                NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER2,
                vec![(3, queue), (4, out), (5, 0), (6, 0)],
                1u32,
            ),
            (
                NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER2,
                vec![(3, queue), (4, 0), (5, 0), (6, 0)],
                1u32,
            ),
        ] {
            let elf = call_elf(nid, &args);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            seed_lfq_basic(&mut cpu.memory, direction, 4, [0; 4], [0; 4]);
            cpu.run(5000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(0x8041_0109_u32 as i32));
        }

        // Blocking bodies fail loudly instead of spinning.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_PUSH_BODY,
            &[(3, queue), (4, src), (5, 1)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_basic(&mut cpu.memory, 2, 4, [4, 0, 0, 0], [0; 4]);
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("PushBody") && msg.contains("blocking push"), "{msg}");

        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_POP_BODY,
            &[(3, queue), (4, dst), (5, 1)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_basic(&mut cpu.memory, 1, 4, [0; 4], [0; 4]);
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("PopBody") && msg.contains("blocking pop"), "{msg}");

        // Non-blocking GetPushPointer on a full ring returns AGAIN.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER,
            &[(3, queue), (4, out), (5, 0), (6, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_basic(&mut cpu.memory, 2, 4, [4, 0, 0, 0], [0; 4]);
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0101_u32 as i32));

        // Blocking event-queue mode on an unattached queue returns STAT.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER,
            &[(3, queue), (4, out), (5, 1), (6, 1)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_basic(&mut cpu.memory, 2, 4, [0; 4], [0; 4]);
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_010f_u32 as i32));

        // Null/misaligned arguments.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER,
            &[(3, 0), (4, out), (5, 0), (6, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0111_u32 as i32));

        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER,
            &[(3, queue + 0x40), (4, out), (5, 0), (6, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0110_u32 as i32));

        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_PUSH_BODY,
            &[(3, queue), (4, src + 8), (5, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0110_u32 as i32));
    }

    #[test]
    fn hle_cell_sync_lfqueue_pointer_wrap_and_handshake_errors() {
        let queue = SYNC_LFQ_ADDR as u32;
        let out = SYNC_OUT_ADDR as u32;

        // GetPushPointer wraps m_h8 at depth*2.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER,
            &[(3, queue), (4, out), (5, 0), (6, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_basic(&mut cpu.memory, 2, 3, [3, 0, 0, 0], [0, 0, 0, 5]);
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR).unwrap(), 5);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 0xe).unwrap(), 0);

        // GetPopPointer treats m_h4 as s16 (negative pointer preserved).
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER,
            &[(3, queue), (4, out), (5, 0), (6, 0), (7, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_basic(&mut cpu.memory, 1, 4, [0, 0, 0, 0xfffe], [1, 0, 0, 1]);
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR).unwrap(), 0xffff_fffe);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 6).unwrap(), 0xffff);

        // Handshake pack fields 30/31 normalize to index 15/16: loud error, no panic.
        let bad_pack = 0x7bdd;
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER,
            &[(3, queue), (4, 0), (5, 1)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq(
            &mut cpu.memory,
            SYNC_LFQ_ADDR,
            2,
            4,
            16,
            SYNC_BUF_ADDR,
            [0; 4],
            [0; 4],
            bad_pack,
            0,
            [0; 15],
            [0; 15],
            SYNC_OUT_ADDR,
            0,
        );
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(
            msg.contains("push handshake index 15 out of range"),
            "{msg}"
        );
        assert_eq!(
            cpu.memory.read_u16(SYNC_LFQ_ADDR + 0x30).unwrap(),
            bad_pack
        );
        assert_eq!(cpu.memory.read_u64(SYNC_LFQ_ADDR + 8).unwrap(), 0);

        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER,
            &[(3, queue), (4, 0), (5, 1), (6, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq(
            &mut cpu.memory,
            SYNC_LFQ_ADDR,
            1,
            4,
            16,
            SYNC_BUF_ADDR,
            [0; 4],
            [0; 4],
            0,
            bad_pack,
            [0; 15],
            [0; 15],
            SYNC_OUT_ADDR,
            0,
        );
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(
            msg.contains("pop handshake index 15 out of range"),
            "{msg}"
        );
        assert_eq!(
            cpu.memory.read_u16(SYNC_LFQ_ADDR + 0x50).unwrap(),
            bad_pack
        );
        assert_eq!(cpu.memory.read_u64(SYNC_LFQ_ADDR).unwrap(), 0);

        // A waiter hit reports loudly without storing push2/push1 or pop2/pop1.
        let waiter_pack = 0x3dee;
        let mut hs1 = [0u16; 15];
        hs1[0] = 0x1234;
        for (nid, direction, signal, expect_unsupported) in [
            (NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER, 2u32, 0u32, false),
            (NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER, 2u32, 0x1000u32, true),
        ] {
            let elf = call_elf(nid, &[(3, queue), (4, 0), (5, signal)]);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            seed_lfq(
                &mut cpu.memory,
                SYNC_LFQ_ADDR,
                direction,
                4,
                16,
                SYNC_BUF_ADDR,
                [0; 4],
                [0; 4],
                waiter_pack,
                0,
                hs1,
                [0; 15],
                SYNC_OUT_ADDR,
                0,
            );
            let err = cpu.run(5000).unwrap_err();
            if expect_unsupported {
                assert!(matches!(err, Error::Unsupported(_)), "{err}");
                assert!(err.to_string().contains("waking LFQueue waiter"), "{err}");
            } else {
                assert!(matches!(err, Error::Execution(_)), "{err}");
                assert!(err.to_string().contains("fpSendSignal"), "{err}");
            }
            assert_eq!(
                cpu.memory.read_u16(SYNC_LFQ_ADDR + 0x30).unwrap(),
                waiter_pack
            );
            assert_eq!(cpu.memory.read_u64(SYNC_LFQ_ADDR + 8).unwrap(), 0);
        }

        let mut hs2 = [0u16; 15];
        hs2[0] = 0x5678;
        for (nid, direction, signal, expect_unsupported) in [
            (NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER, 1u32, 0u32, false),
            (NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER, 1u32, 0x1000u32, true),
        ] {
            let elf = call_elf(nid, &[(3, queue), (4, 0), (5, signal), (6, 0)]);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            seed_lfq(
                &mut cpu.memory,
                SYNC_LFQ_ADDR,
                direction,
                4,
                16,
                SYNC_BUF_ADDR,
                [0; 4],
                [0; 4],
                0,
                waiter_pack,
                [0; 15],
                hs2,
                SYNC_OUT_ADDR,
                0,
            );
            let err = cpu.run(5000).unwrap_err();
            if expect_unsupported {
                assert!(matches!(err, Error::Unsupported(_)), "{err}");
                assert!(err.to_string().contains("waking LFQueue waiter"), "{err}");
            } else {
                assert!(matches!(err, Error::Execution(_)), "{err}");
                assert!(err.to_string().contains("fpSendSignal"), "{err}");
            }
            assert_eq!(
                cpu.memory.read_u16(SYNC_LFQ_ADDR + 0x50).unwrap(),
                waiter_pack
            );
            assert_eq!(cpu.memory.read_u64(SYNC_LFQ_ADDR).unwrap(), 0);
        }
    }

    fn seed_lfq_any(
        mem: &mut Memory,
        depth: u32,
        pop1: [u16; 4],
        push1: [u16; 4],
        hs1: [u16; 15],
        hs2: [u16; 15],
    ) {
        seed_lfq(
            mem,
            SYNC_LFQ_ADDR,
            3,
            depth,
            16,
            SYNC_BUF_ADDR | 1,
            pop1,
            push1,
            0,
            0,
            hs1,
            hs2,
            SYNC_OUT_ADDR,
            0,
        );
    }

    fn lfq_lanes(end: u16, gone: u16, wake: u16) -> u16 {
        (end & 31) | ((gone & 31) << 5) | ((wake & 31) << 10)
    }

    #[test]
    fn hle_cell_sync_lfqueue_any2any_roundtrip_and_hidden_nids() {
        let queue = SYNC_LFQ_ADDR as u32;
        let src = SYNC_SRC_ADDR as u32;
        let dst = SYNC_DST_ADDR as u32;
        let out = SYNC_OUT_ADDR as u32;

        // PushBody + PopBody try path copies through an ANY2ANY queue.
        let mut code = Vec::new();
        load_args(&mut code, &[(3, queue), (4, src), (5, 0)]);
        call_import(&mut code, 0);
        load_args(&mut code, &[(3, queue), (4, dst), (5, 0)]);
        call_import(&mut code, 1);
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellSync",
            &[
                NID_CELL_SYNC_LFQUEUE_PUSH_BODY,
                NID_CELL_SYNC_LFQUEUE_POP_BODY,
            ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(
            &mut cpu.memory,
            4,
            [0; 4],
            [0; 4],
            [0; 15],
            [0; 15],
        );
        fill_pattern(&mut cpu.memory, SYNC_SRC_ADDR, 16, 41);
        cpu.run(8000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        let pushed: Vec<u8> = (0..16u8)
            .map(|i| i.wrapping_mul(3).wrapping_add(41))
            .collect();
        assert_eq!(
            cpu.memory.read_bytes(SYNC_DST_ADDR, 16).unwrap(),
            pushed
        );
        assert_eq!(cpu.memory.read_bytes(SYNC_BUF_ADDR, 16).unwrap(), pushed);
        for (off, value) in [
            (0u64, 1u16),
            (2, 0),
            (4, 0),
            (6, 1),
            (8, 1),
            (10, 0),
            (12, 0),
            (14, 1),
        ] {
            assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + off).unwrap(), value);
        }

        // The four hidden ...2 NIDs drive reserve + complete without failing.
        let mut code = Vec::new();
        load_args(&mut code, &[(3, queue), (4, out), (5, 0), (6, 0)]);
        call_import(&mut code, 0);
        load_args(&mut code, &[(3, queue), (4, 0), (5, 0)]);
        call_import(&mut code, 1);
        load_args(&mut code, &[(3, queue), (4, out + 4), (5, 0), (6, 0)]);
        call_import(&mut code, 2);
        load_args(&mut code, &[(3, queue), (4, 0), (5, 0), (6, 0)]);
        call_import(&mut code, 3);
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellSync",
            &[
                NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2,
                NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER2,
                NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER2,
                NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER2,
            ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(
            &mut cpu.memory,
            4,
            [0; 4],
            [0; 4],
            [0; 15],
            [0; 15],
        );
        cpu.run(8000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR).unwrap(), 0);
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR + 4).unwrap(), 0);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR).unwrap(), 1);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 6).unwrap(), 1);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 8).unwrap(), 1);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 14).unwrap(), 1);

        // TryPush on a full ANY2ANY queue returns AGAIN without copying.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_PUSH_BODY,
            &[(3, queue), (4, src), (5, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(
            &mut cpu.memory,
            2,
            [0; 4],
            [2, 0, 0, 2],
            [0; 15],
            [0; 15],
        );
        fill_pattern(&mut cpu.memory, SYNC_SRC_ADDR, 16, 7);
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0101_u32 as i32));
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 14).unwrap(), 2);
        assert!(cpu
            .memory
            .read_bytes(SYNC_BUF_ADDR, 16)
            .unwrap()
            .iter()
            .all(|&b| b == 0));

        // TryPop on an empty ANY2ANY queue returns AGAIN without copying.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_POP_BODY,
            &[(3, queue), (4, dst), (5, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(
            &mut cpu.memory,
            2,
            [0; 4],
            [0; 4],
            [0; 15],
            [0; 15],
        );
        cpu.memory.write_bytes(SYNC_DST_ADDR, &[0xaa; 16]).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0101_u32 as i32));
        assert!(cpu
            .memory
            .read_bytes(SYNC_DST_ADDR, 16)
            .unwrap()
            .iter()
            .all(|&b| b == 0xaa));
    }

    #[test]
    fn hle_cell_sync_lfqueue_any2any_out_of_order_commit_and_wrap() {
        let queue = SYNC_LFQ_ADDR as u32;
        let out = SYNC_OUT_ADDR as u32;

        // Two reservations both succeed; the third returns AGAIN on depth 2.
        let mut code = Vec::new();
        for off in [0u32, 4, 8] {
            load_args(&mut code, &[(3, queue), (4, out + off), (5, 0), (6, 0)]);
            call_import(&mut code, 0);
        }
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "cellSync", &[NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(
            &mut cpu.memory,
            2,
            [0; 4],
            [0; 4],
            [0; 15],
            [0; 15],
        );
        cpu.run(8000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0101_u32 as i32));
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR).unwrap(), 0);
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR + 4).unwrap(), 1);
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR + 8).unwrap(), 0);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 14).unwrap(), 2);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 8).unwrap(), 0);

        // Completing position 1 first sets its bitmap bit but does not retire.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER2,
            &[(3, queue), (4, 1), (5, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(
            &mut cpu.memory,
            2,
            [0; 4],
            [0, 0, 0, 2],
            [0; 15],
            [0; 15],
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 8).unwrap(), 0);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 10).unwrap(), 0x4000);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 14).unwrap(), 2);

        // Completing position 0 then retires both positions and clears the mask.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER2,
            &[(3, queue), (4, 0), (5, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(
            &mut cpu.memory,
            2,
            [0; 4],
            [0, 0x4000, 0, 2],
            [0; 15],
            [0; 15],
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 8).unwrap(), 2);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 10).unwrap(), 0);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 14).unwrap(), 2);

        // Pop reservations exhaust the two committed entries and then return AGAIN.
        let mut code = Vec::new();
        for off in [0u32, 4, 8] {
            load_args(&mut code, &[(3, queue), (4, out + off), (5, 0), (6, 0)]);
            call_import(&mut code, 0);
        }
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "cellSync", &[NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER2]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(
            &mut cpu.memory,
            2,
            [0; 4],
            [2, 0, 0, 2],
            [0; 15],
            [0; 15],
        );
        cpu.run(8000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0101_u32 as i32));
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR).unwrap(), 0);
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR + 4).unwrap(), 1);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 6).unwrap(), 2);

        // CompletePop out of order: position 1 sets its bit, then 0 retires both.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER2,
            &[(3, queue), (4, 1), (5, 0), (6, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(
            &mut cpu.memory,
            2,
            [0, 0, 0, 2],
            [2, 0, 0, 2],
            [0; 15],
            [0; 15],
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR).unwrap(), 0);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 2).unwrap(), 0x4000);

        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER2,
            &[(3, queue), (4, 0), (5, 0), (6, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(
            &mut cpu.memory,
            2,
            [0, 0x4000, 0, 2],
            [2, 0, 0, 2],
            [0; 15],
            [0; 15],
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR).unwrap(), 2);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 2).unwrap(), 0);

        // Depth 3 spans 6 positions: push tail 5 wraps to 0 and retires to head 0.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2,
            &[(3, queue), (4, out), (5, 0), (6, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(
            &mut cpu.memory,
            3,
            [3, 0, 0, 3],
            [5, 0, 0, 5],
            [0; 15],
            [0; 15],
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR).unwrap(), 5);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 14).unwrap(), 0);

        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER2,
            &[(3, queue), (4, 5), (5, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(
            &mut cpu.memory,
            3,
            [0; 4],
            [5, 0, 0, 0],
            [0; 15],
            [0; 15],
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 8).unwrap(), 0);

        // Pop tail 5 wraps to 0 and completes to pop head 0.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER2,
            &[(3, queue), (4, out), (5, 0), (6, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(
            &mut cpu.memory,
            3,
            [5, 0, 0, 5],
            [0, 0, 0, 0],
            [0; 15],
            [0; 15],
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR).unwrap(), 5);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 6).unwrap(), 0);

        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER2,
            &[(3, queue), (4, 5), (5, 0), (6, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(
            &mut cpu.memory,
            3,
            [5, 0, 0, 0],
            [0; 4],
            [0; 15],
            [0; 15],
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR).unwrap(), 0);
    }

    #[test]
    fn hle_cell_sync_lfqueue_any2any_wait_lanes_and_blocking_limits() {
        let queue = SYNC_LFQ_ADDR as u32;
        let out = SYNC_OUT_ADDR as u32;
        let sentinel = 0x55aa_55aa_u32;

        let run_get = |nid: u32,
                       seed: &dyn Fn(&mut Memory),
                       args: &[(u32, u32)],
                       attach: Option<usize>|
         -> crate::Result<Ppc64> {
            let elf = call_elf(nid, args);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            seed(&mut cpu.memory);
            cpu.memory.write_u32(SYNC_OUT_ADDR, sentinel).unwrap();
            if let Some(byte) = attach {
                cpu.memory.write_u8(SYNC_LFQ_ADDR + byte as u64, 0).unwrap();
            }
            cpu.run(5000)?;
            Ok(cpu)
        };

        // A waiting push waiter holds back a new push even with room.
        let wait_seed = |mem: &mut Memory| {
            seed_lfq_any(
                mem,
                4,
                [0; 4],
                [0, 0, lfq_lanes(1, 0, 0), 0],
                [0; 15],
                [0; 15],
            );
        };
        let args = [(3, queue), (4, out), (5, 0), (6, 0)];
        let cpu = run_get(NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2, &wait_seed, &args, None).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0101_u32 as i32));
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR).unwrap(), sentinel);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 14).unwrap(), 0);

        let blocking_args = [(3, queue), (4, out), (5, 1), (6, 0)];
        let elf = call_elf(NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2, &blocking_args);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        wait_seed(&mut cpu.memory);
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        assert!(
            err.to_string().contains("ANY2ANY push") && err.to_string().contains("blocking waits"),
            "{err}"
        );
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 14).unwrap(), 0);

        // Blocking event-queue mode on an unattached ANY2ANY queue: STAT.
        let ev_args = [(3, queue), (4, out), (5, 1), (6, 1)];
        let cpu = run_get(NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2, &wait_seed, &ev_args, None).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_010f_u32 as i32));
        // Attached push side: it would block, which fails loudly.
        let elf = call_elf(NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2, &ev_args);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        wait_seed(&mut cpu.memory);
        cpu.memory.write_u8(SYNC_LFQ_ADDR + 0x21, 0).unwrap();
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        assert!(err.to_string().contains("ANY2ANY push"), "{err}");

        // A full 15-entry waiter lane returns AGAIN even for a blocking call.
        let full_ring_seed = |mem: &mut Memory| {
            seed_lfq_any(
                mem,
                4,
                [0; 4],
                [0, 0, lfq_lanes(15, 0, 0), 0],
                [0; 15],
                [0; 15],
            );
        };
        let cpu = run_get(NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2, &full_ring_seed, &ev_args, None).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0101_u32 as i32));
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR).unwrap(), sentinel);

        // Full queue without waiters: non-blocking AGAIN, blocking loud/STAT.
        let full_seed = |mem: &mut Memory| {
            seed_lfq_any(mem, 4, [0; 4], [0, 0, 0, 4], [0; 15], [0; 15]);
        };
        let cpu = run_get(NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2, &full_seed, &args, None).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0101_u32 as i32));
        let elf = call_elf(NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2, &blocking_args);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        full_seed(&mut cpu.memory);
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        let cpu = run_get(NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2, &full_seed, &ev_args, None).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_010f_u32 as i32));

        // Mirror checks on the pop side.
        let pop_wait_seed = |mem: &mut Memory| {
            seed_lfq_any(
                mem,
                4,
                [0, 0, lfq_lanes(1, 0, 0), 0],
                [2, 0, 0, 2],
                [0; 15],
                [0; 15],
            );
        };
        let cpu = run_get(NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER2, &pop_wait_seed, &args, None).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0101_u32 as i32));
        assert_eq!(cpu.memory.read_u32(SYNC_OUT_ADDR).unwrap(), sentinel);
        let elf = call_elf(NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER2, &blocking_args);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        pop_wait_seed(&mut cpu.memory);
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        assert!(
            err.to_string().contains("ANY2ANY pop") && err.to_string().contains("blocking waits"),
            "{err}"
        );
        let cpu = run_get(NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER2, &pop_wait_seed, &ev_args, None).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_010f_u32 as i32));
        let full_pop_seed = |mem: &mut Memory| {
            seed_lfq_any(
                mem,
                4,
                [0, 0, lfq_lanes(15, 0, 0), 0],
                [2, 0, 0, 2],
                [0; 15],
                [0; 15],
            );
        };
        let cpu = run_get(NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER2, &full_pop_seed, &ev_args, None).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_0101_u32 as i32));
        let empty_seed = |mem: &mut Memory| {
            seed_lfq_any(mem, 4, [0; 4], [0; 4], [0; 15], [0; 15]);
        };
        let elf = call_elf(NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER2, &blocking_args);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        empty_seed(&mut cpu.memory);
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        assert!(err.to_string().contains("ANY2ANY pop"), "{err}");
        let cpu = run_get(NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER2, &empty_seed, &ev_args, None).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_010f_u32 as i32));

        // Wait-lane fields of 30/31 are rejected loudly with no mutation.
        let bad_lane_seed = |mem: &mut Memory| {
            seed_lfq_any(mem, 4, [0; 4], [0, 0, 30, 0], [0; 15], [0; 15]);
        };
        let elf = call_elf(NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2, &args);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        bad_lane_seed(&mut cpu.memory);
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        assert!(err.to_string().contains("wait-lane index out of range"), "{err}");
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 12).unwrap(), 30);
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 14).unwrap(), 0);
    }

    #[test]
    fn hle_cell_sync_lfqueue_any2any_waiter_wakeups_fail_loudly() {
        let queue = SYNC_LFQ_ADDR as u32;
        let mut hs1 = [0u16; 15];
        hs1[0] = 0x1234;

        // CompletePushPointer2 must wake a waiting pop waiter: loud, no store.
        for (fp, expect_unsupported) in [(0u32, false), (0x1000u32, true)] {
            let elf = call_elf(
                NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER2,
                &[(3, queue), (4, 0), (5, fp)],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            seed_lfq_any(
                &mut cpu.memory,
                4,
                [0, 0, lfq_lanes(1, 0, 0), 0],
                [0, 0, 0, 1],
                hs1,
                [0; 15],
            );
            let err = cpu.run(5000).unwrap_err();
            if expect_unsupported {
                assert!(matches!(err, Error::Unsupported(_)), "{err}");
                assert!(err.to_string().contains("LFQueue waiter"), "{err}");
                assert!(err.to_string().contains("waking 1"), "{err}");
            } else {
                assert!(matches!(err, Error::Execution(_)), "{err}");
                assert!(err.to_string().contains("fpSendSignal"), "{err}");
            }
            assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 8).unwrap(), 0);
            assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 10).unwrap(), 0);
            assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 14).unwrap(), 1);
            assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 4).unwrap(), 1);
            assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 0x32).unwrap(), 0x1234);
        }

        // CompletePopPointer2 must wake a waiting push waiter unless noQueueFull.
        let mut hs2 = [0u16; 15];
        hs2[0] = 0x2345;
        for (fp, no_queue_full, expect_unsupported) in
            [(0u32, 0u32, false), (0x1000u32, 0u32, true), (0u32, 1u32, false)]
        {
            let elf = call_elf(
                NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER2,
                &[(3, queue), (4, 0), (5, fp), (6, no_queue_full)],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            seed_lfq_any(
                &mut cpu.memory,
                4,
                [0, 0, 0, 1],
                [1, 0, lfq_lanes(1, 0, 0), 1],
                [0; 15],
                hs2,
            );
            if no_queue_full != 0 {
                cpu.run(5000).unwrap();
                assert_eq!(cpu.lv2.exit_code, Some(0));
                assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR).unwrap(), 1);
                assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 2).unwrap(), 0);
                assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 12).unwrap(), 1);
                assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 0x52).unwrap(), 0x2345);
            } else {
                let err = cpu.run(5000).unwrap_err();
                if expect_unsupported {
                    assert!(matches!(err, Error::Unsupported(_)), "{err}");
                    assert!(err.to_string().contains("waking 1"), "{err}");
                } else {
                    assert!(matches!(err, Error::Execution(_)), "{err}");
                    assert!(err.to_string().contains("fpSendSignal"), "{err}");
                }
                assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR).unwrap(), 0);
                assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 2).unwrap(), 0);
                assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 6).unwrap(), 1);
                assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 12).unwrap(), 1);
                assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 0x52).unwrap(), 0x2345);
            }
        }
    }

    #[test]
    fn hle_cell_sync_lfqueue_any2any_helper_argument_and_pointer_errors() {
        let queue = SYNC_LFQ_ADDR as u32;
        let out = SYNC_OUT_ADDR as u32;

        for nid in [
            NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2,
            NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER2,
        ] {
            for (args, expected) in [
                (vec![(3, 0u32), (4, out), (5, 0), (6, 0)], 0x8041_0111u32 as i32),
                (vec![(3, queue), (4, 0u32), (5, 0), (6, 0)], 0x8041_0111u32 as i32),
                (
                    vec![(3, queue + 0x40), (4, out), (5, 0), (6, 0)],
                    0x8041_0110u32 as i32,
                ),
            ] {
                let elf = call_elf(nid, &args);
                let (mut cpu, _) = load_executable(&elf).unwrap();
                cpu.run(5000).unwrap();
                assert_eq!(cpu.lv2.exit_code, Some(expected));
            }
            let elf = call_elf(
                nid,
                &[(3, queue), (4, 0x3000_0000u32), (5, 0), (6, 0)],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            let err = cpu.run(5000).unwrap_err();
            assert!(matches!(err, Error::Execution(_)), "{err}");
            assert!(err.to_string().contains("not mapped"), "{err}");
        }

        for (nid, args) in [
            (
                NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER2,
                vec![(3, 0u32), (4, 0u32), (5, 0)],
            ),
            (
                NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER2,
                vec![(3, 0u32), (4, 0u32), (5, 0), (6, 0)],
            ),
        ] {
            let elf = call_elf(nid, &args);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.run(5000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(0x8041_0111_u32 as i32));
            let mut bad = vec![(3, queue + 0x40)];
            bad.extend_from_slice(&args[1..]);
            let elf = call_elf(nid, &bad);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.run(5000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(0x8041_0110_u32 as i32));
        }

        // Pointers outside the ring or the 16-entry completion window fail loudly.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER2,
            &[(3, queue), (4, 8), (5, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(&mut cpu.memory, 4, [0; 4], [0; 4], [0; 15], [0; 15]);
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        assert!(err.to_string().contains("out of range"), "{err}");
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 10).unwrap(), 0);

        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER2,
            &[(3, queue), (4, 16), (5, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(&mut cpu.memory, 16, [0; 4], [0; 4], [0; 15], [0; 15]);
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        assert!(err.to_string().contains("16-entry completion window"), "{err}");
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 10).unwrap(), 0);

        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER2,
            &[(3, queue), (4, 8), (5, 0), (6, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(&mut cpu.memory, 4, [0; 4], [0; 4], [0; 15], [0; 15]);
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        assert!(err.to_string().contains("out of range"), "{err}");
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 2).unwrap(), 0);

        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER2,
            &[(3, queue), (4, 16), (5, 0), (6, 0)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(&mut cpu.memory, 16, [0; 4], [0; 4], [0; 15], [0; 15]);
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        assert!(err.to_string().contains("16-entry completion window"), "{err}");
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 2).unwrap(), 0);
    }

    fn lwmutex_code(ops: &[u64]) -> Vec<u8> {
        let mut code = Vec::new();
        let call = |code: &mut Vec<u32>, stub_idx: u32| {
            let pc = 0x10000 + code.len() as u32 * 4;
            code.push(bl_to(pc, PRX_STUB_BASE as u32 + stub_idx * 0x20));
        };
        for &op in ops {
            match op {
                0 => {
                    // create(lwm, attr)
                    code.extend([lis(3, 1), ori(3, 3, 0x1020)]);
                    code.extend([lis(4, 1), ori(4, 4, 0x1040)]);
                    call(&mut code, 0);
                }
                1 => {
                    // lock(lwm)
                    code.extend([lis(3, 1), ori(3, 3, 0x1020)]);
                    call(&mut code, 1);
                }
                2 => {
                    // unlock(lwm)
                    code.extend([lis(3, 1), ori(3, 3, 0x1020)]);
                    call(&mut code, 2);
                }
                3 => {
                    // destroy(lwm)
                    code.extend([lis(3, 1), ori(3, 3, 0x1020)]);
                    call(&mut code, 3);
                }
                _ => {
                    // trylock(lwm)
                    code.extend([lis(3, 1), ori(3, 3, 0x1020)]);
                    call(&mut code, 4);
                }
            }
        }
        code.extend([li(3, 0), li(11, 3), SC, B_SELF]);
        prx_process_elf(
            &code,
            "sysPrxForUser",
            &[
                NID_SYS_LWMUTEX_CREATE,
                NID_SYS_LWMUTEX_LOCK,
                NID_SYS_LWMUTEX_UNLOCK,
                NID_SYS_LWMUTEX_DESTROY,
                NID_SYS_LWMUTEX_TRYLOCK,
            ],
        )
    }

    #[test]
    fn hle_lwmutex_create_lock_unlock_and_destroy() {
        // Protocol SYS_SYNC_PRIORITY (2), recursive attribute SYS_SYNC_RECURSIVE (0x10).
        let elf = lwmutex_code(&[0, 1]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(PRX_ATTR_ADDR, 2).unwrap();
        cpu.memory.write_u32(PRX_ATTR_ADDR + 4, 0x10).unwrap();
        cpu.run(1000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR).unwrap(), 1); // owner
        assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR + 4).unwrap(), 0); // waiter
        assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR + 8).unwrap(), 0x12); // attribute
        assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR + 0xc).unwrap(), 0); // recursive_count

        // Recursive lock increments recursive_count; unlock releases at zero.
        let elf = lwmutex_code(&[0, 1, 1]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(PRX_ATTR_ADDR, 2).unwrap();
        cpu.memory.write_u32(PRX_ATTR_ADDR + 4, 0x10).unwrap();
        cpu.run(1000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR + 8).unwrap(), 0x12);
        assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR + 0xc).unwrap(), 1);

        let elf = lwmutex_code(&[0, 1, 2]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(PRX_ATTR_ADDR, 2).unwrap();
        cpu.memory.write_u32(PRX_ATTR_ADDR + 4, 0x10).unwrap();
        cpu.run(1000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR).unwrap(), 0xffff_ffff);
        assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR + 0xc).unwrap(), 0);

        let elf = lwmutex_code(&[0, 1, 2, 3]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(PRX_ATTR_ADDR, 1).unwrap();
        cpu.memory.write_u32(PRX_ATTR_ADDR + 4, 0x20).unwrap();
        cpu.run(1000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        for off in [0u64, 4, 8, 0xc, 0x10, 0x14] {
            assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR + off).unwrap(), 0);
        }
    }

    #[test]
    fn hle_lwmutex_trylock_and_attribute_checks() {
        // Non-recursive relock from the owner thread returns CELL_EDEADLK.
        let mut code = Vec::new();
        let call = |code: &mut Vec<u32>, idx: u32| {
            let pc = 0x10000 + code.len() as u32 * 4;
            code.push(bl_to(pc, PRX_STUB_BASE as u32 + idx * 0x20));
        };
        code.extend([lis(3, 1), ori(3, 3, 0x1020)]);
        code.extend([lis(4, 1), ori(4, 4, 0x1040)]);
        call(&mut code, 0);
        code.extend([lis(3, 1), ori(3, 3, 0x1020)]);
        call(&mut code, 1);
        code.extend([lis(3, 1), ori(3, 3, 0x1020)]);
        call(&mut code, 4);
        code.extend([li(11, 3), SC, B_SELF]);
        let elf = prx_process_elf(
            &code,
            "sysPrxForUser",
            &[
                NID_SYS_LWMUTEX_CREATE,
                NID_SYS_LWMUTEX_LOCK,
                NID_SYS_LWMUTEX_UNLOCK,
                NID_SYS_LWMUTEX_DESTROY,
                NID_SYS_LWMUTEX_TRYLOCK,
            ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(PRX_ATTR_ADDR, 2).unwrap();
        cpu.memory.write_u32(PRX_ATTR_ADDR + 4, 0x20).unwrap();
        cpu.run(1000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8001_0008u32 as i32));

        // Recursive trylock succeeds and increments recursive_count.
        let elf = lwmutex_code(&[0, 1, 4]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(PRX_ATTR_ADDR, 2).unwrap();
        cpu.memory.write_u32(PRX_ATTR_ADDR + 4, 0x10).unwrap();
        cpu.run(1000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR + 0xc).unwrap(), 1);

        // Invalid attribute words return CELL_EINVAL and leave the mutex untouched.
        let mut code = Vec::new();
        let call = |code: &mut Vec<u32>, idx: u32| {
            let pc = 0x10000 + code.len() as u32 * 4;
            code.push(bl_to(pc, PRX_STUB_BASE as u32 + idx * 0x20));
        };
        code.extend([lis(3, 1), ori(3, 3, 0x1020)]);
        code.extend([lis(4, 1), ori(4, 4, 0x1040)]);
        call(&mut code, 0);
        code.extend([li(11, 3), SC, B_SELF]);
        let elf = prx_process_elf(&code, "sysPrxForUser", &[NID_SYS_LWMUTEX_CREATE]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(PRX_ATTR_ADDR, 2).unwrap();
        cpu.memory.write_u32(PRX_ATTR_ADDR + 4, 1).unwrap();
        cpu.run(1000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8001_0002u32 as i32));
        assert_eq!(cpu.memory.read_u32(PRX_MUTEX_ADDR).unwrap(), 0);
    }

    fn stw(rs: u32, d: u16, ra: u32) -> u32 {
        (36 << 26) | (rs << 21) | (ra << 16) | d as u32
    }

    fn std(rs: u32, ds: u16, ra: u32) -> u32 {
        (62 << 26) | (rs << 21) | (ra << 16) | (ds & !3) as u32
    }

    const PRX_THREAD_OPD_ADDR: u32 = 0x11f80;
    /// Mapped stack address used to hold `sys_fs` test path strings (up to
    /// 1025 bytes fit in the 1 MiB stack region).
    const CELL_FS_PATH_ADDR: u32 = 0x7ffe_0000;

    fn cell_fs_stat_call(path_ptr: u32, sb_ptr: u32, path: &[u8]) -> (Ppc64, Option<i32>) {
        let mut code = Vec::new();
        load_args(&mut code, &[(3, path_ptr), (4, sb_ptr)]);
        call_import(&mut code, 0);
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "sys_fs", &[NID_CELL_FS_STAT]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory
            .write_bytes(PRX_OUT_ADDR as u64, &[0xAA; 52])
            .unwrap();
        if !path.is_empty() {
            cpu.memory
                .write_bytes(path_ptr as u64, path)
                .unwrap();
        }
        cpu.run(1000).unwrap();
        let code = cpu.lv2.exit_code;
        (cpu, code)
    }

    fn cell_fs_stat_result(path: &[u8]) -> (Ppc64, Option<i32>) {
        cell_fs_stat_call(CELL_FS_PATH_ADDR, PRX_OUT_ADDR as u32, path)
    }

    fn assert_cell_fs_stat_untouched(cpu: &Ppc64) {
        for off in 0..52u64 {
            assert_eq!(
                cpu.memory.read_u8(PRX_OUT_ADDR as u64 + off).unwrap(),
                0xAA,
                "error modified stat byte {off:#x}"
            );
        }
    }

    #[test]
    fn hle_cell_fs_stat_fills_root_and_device_roots() {
        let (cpu, code) = cell_fs_stat_result(b"/\0");
        assert_eq!(code, Some(0));
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 0o040_711);
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR + 4).unwrap() as i32, -1);
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR + 8).unwrap() as i32, -1);
        for off in [0x0c, 0x14, 0x1c] {
            assert_eq!(cpu.memory.read_u64(PRX_OUT_ADDR + off).unwrap(), u64::MAX);
        }
        assert_eq!(cpu.memory.read_u64(PRX_OUT_ADDR + 0x24).unwrap(), 258);
        assert_eq!(cpu.memory.read_u64(PRX_OUT_ADDR + 0x2c).unwrap(), 512);

        let cases: [(&[u8], u32, i32, u64); 7] = [
            (b"/dev_bdvd\0", 0o040_555, -1, 2048),
            (b"/dev_bdvd/\0", 0o040_555, -1, 2048),
            (b"/app_home\0", 0o040_555, -1, 512),
            (b"/dev_flash\0", 0o040_555, -1, 8192),
            (b"/dev_flash2\0", 0o040_555, -1, 8192),
            (b"/dev_flash3\0", 0o040_555, -1, 8192),
            (b"/dev_hdd0\0", 0o040_777, 0, 4096),
        ];
        for (path, mode, uid_gid, block_size) in cases {
            let (cpu, code) = cell_fs_stat_result(path);
            assert_eq!(code, Some(0), "{path:?}");
            assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), mode, "{path:?}");
            assert_eq!(
                cpu.memory.read_u32(PRX_OUT_ADDR + 4).unwrap() as i32,
                uid_gid,
                "{path:?}"
            );
            assert_eq!(
                cpu.memory.read_u32(PRX_OUT_ADDR + 8).unwrap() as i32,
                uid_gid,
                "{path:?}"
            );
            for off in [0x0c, 0x14, 0x1c] {
                assert_eq!(
                    cpu.memory.read_u64(PRX_OUT_ADDR + off).unwrap(),
                    u64::MAX,
                    "{path:?}"
                );
            }
            assert_eq!(
                cpu.memory.read_u64(PRX_OUT_ADDR + 0x24).unwrap(),
                block_size,
                "{path:?}"
            );
            assert_eq!(
                cpu.memory.read_u64(PRX_OUT_ADDR + 0x2c).unwrap(),
                block_size,
                "{path:?}"
            );
        }
    }

    #[test]
    fn hle_cell_fs_stat_reports_missing_and_unmounted_paths() {
        // The real EBOOT path below /dev_bdvd is not in the minimal VFS yet.
        let (cpu, code) = cell_fs_stat_result(b"/dev_bdvd/PS3_GAME/USRDIR/common.rpf\0");
        assert_eq!(code, Some(0x8001_0006u32 as i32)); // CELL_ENOENT
        assert_cell_fs_stat_untouched(&cpu);
        for path in [&b"relative/path\0"[..], &b"\0"[..], &b"/dev_usb000\0"[..]] {
            let (cpu, code) = cell_fs_stat_result(path);
            let expected = if path.starts_with(b"/") {
                0x8001_003au32 as i32 // CELL_ENOTMOUNTED
            } else {
                0x8001_0006u32 as i32 // CELL_ENOENT
            };
            assert_eq!(code, Some(expected), "{path:?}");
            assert_cell_fs_stat_untouched(&cpu);
        }
        let (cpu, code) = cell_fs_stat_result(b"/invalid/device/path\0");
        assert_eq!(code, Some(0x8001_003au32 as i32));
        assert_cell_fs_stat_untouched(&cpu);
        // 1024 bytes is the largest accepted path (it resolves below
        // /dev_bdvd, so the minimal VFS returns CELL_ENOENT); 1025 is too long.
        let mut max_len = b"/dev_bdvd/".to_vec();
        max_len.extend_from_slice(&[b'a'; 1014]);
        assert_eq!(max_len.len(), 1024);
        max_len.push(0);
        let (cpu, code) = cell_fs_stat_result(&max_len);
        assert_eq!(code, Some(0x8001_0006u32 as i32)); // CELL_ENOENT
        assert_cell_fs_stat_untouched(&cpu);
        let mut too_long = b"/dev_bdvd/".to_vec();
        too_long.extend_from_slice(&[b'a'; 1015]);
        assert_eq!(too_long.len(), 1025);
        too_long.push(0);
        let (cpu, code) = cell_fs_stat_result(&too_long);
        assert_eq!(code, Some(0x8001_0034u32 as i32)); // CELL_ENAMETOOLONG
        assert_cell_fs_stat_untouched(&cpu);
    }

    fn cell_fs_open_call(
        path_ptr: u32,
        fd_ptr: u32,
        path: &[u8],
        flags: u32,
        arg: u32,
        size: u32,
    ) -> (Ppc64, Result<()>) {
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, path_ptr),
                (4, flags),
                (5, fd_ptr),
                (6, arg),
                (7, size),
            ],
        );
        call_import(&mut code, 0);
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "sys_fs", &[NID_CELL_FS_OPEN]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory
            .write_bytes(PRX_OUT_ADDR as u64, &[0xAA; 4])
            .unwrap();
        if !path.is_empty() {
            cpu.memory
                .write_bytes(path_ptr as u64, path)
                .unwrap();
        }
        let result = cpu.run(1000).map(|_| ());
        (cpu, result)
    }

    fn cell_fs_open_result(path: &[u8]) -> (Ppc64, Option<i32>) {
        let (cpu, result) =
            cell_fs_open_call(CELL_FS_PATH_ADDR, PRX_OUT_ADDR as u32, path, 0, 0, 0);
        result.unwrap();
        let code = cpu.lv2.exit_code;
        (cpu, code)
    }

    fn assert_cell_fs_open_fd_untouched(cpu: &Ppc64) {
        for off in 0..4u64 {
            assert_eq!(
                cpu.memory.read_u8(PRX_OUT_ADDR as u64 + off).unwrap(),
                0xAA,
                "error modified fd byte {off}"
            );
        }
    }

    #[test]
    fn hle_cell_fs_open_reports_missing_directory_and_unmounted_paths() {
        // The real EBOOT path below /dev_bdvd is not in the minimal VFS yet.
        let (cpu, code) = cell_fs_open_result(b"/dev_bdvd/PS3_GAME/USRDIR/common.rpf\0");
        assert_eq!(code, Some(0x8001_0006u32 as i32)); // CELL_ENOENT
        assert_cell_fs_open_fd_untouched(&cpu);
        for path in [
            &b"/\0"[..],
            &b"/dev_bdvd\0"[..],
            &b"/dev_bdvd/\0"[..],
            &b"/dev_hdd0\0"[..],
        ] {
            let (cpu, code) = cell_fs_open_result(path);
            assert_eq!(code, Some(0x8001_0012u32 as i32), "{path:?}"); // CELL_EISDIR
            assert_cell_fs_open_fd_untouched(&cpu);
        }
        for path in [&b"/dev_usb000/x\0"[..], &b"/invalid/device/path\0"[..]] {
            let (cpu, code) = cell_fs_open_result(path);
            assert_eq!(code, Some(0x8001_003au32 as i32), "{path:?}"); // CELL_ENOTMOUNTED
            assert_cell_fs_open_fd_untouched(&cpu);
        }
        for path in [&b"relative/path\0"[..], &b"\0"[..]] {
            let (cpu, code) = cell_fs_open_result(path);
            assert_eq!(code, Some(0x8001_0006u32 as i32), "{path:?}"); // CELL_ENOENT
            assert_cell_fs_open_fd_untouched(&cpu);
        }
        let mut max_len = b"/dev_bdvd/".to_vec();
        max_len.extend_from_slice(&[b'a'; 1014]);
        assert_eq!(max_len.len(), 1024);
        max_len.push(0);
        let (cpu, code) = cell_fs_open_result(&max_len);
        assert_eq!(code, Some(0x8001_0006u32 as i32)); // CELL_ENOENT
        assert_cell_fs_open_fd_untouched(&cpu);
        let mut too_long = b"/dev_bdvd/".to_vec();
        too_long.extend_from_slice(&[b'a'; 1015]);
        assert_eq!(too_long.len(), 1025);
        too_long.push(0);
        let (cpu, code) = cell_fs_open_result(&too_long);
        assert_eq!(code, Some(0x8001_0034u32 as i32)); // CELL_ENAMETOOLONG
        assert_cell_fs_open_fd_untouched(&cpu);
    }

    #[test]
    fn hle_cell_fs_open_validates_guest_pointers_and_arguments() {
        let invalid = Some(0x8001_000du32 as i32); // CELL_EFAULT
        let (cpu, result) = cell_fs_open_call(0, PRX_OUT_ADDR as u32, b"", 0, 0, 0);
        result.unwrap();
        assert_eq!(cpu.lv2.exit_code, invalid, "null path pointer");
        assert_cell_fs_open_fd_untouched(&cpu);
        let (cpu, result) = cell_fs_open_call(CELL_FS_PATH_ADDR, 0, b"/\0", 0, 0, 0);
        result.unwrap();
        assert_eq!(cpu.lv2.exit_code, invalid, "null fd pointer");
        let (cpu, result) = cell_fs_open_call(0x20000, PRX_OUT_ADDR as u32, b"", 0, 0, 0);
        result.unwrap();
        assert_eq!(cpu.lv2.exit_code, invalid, "unmapped path pointer");
        assert_cell_fs_open_fd_untouched(&cpu);
        let (cpu, result) = cell_fs_open_call(CELL_FS_PATH_ADDR, 0x20000, b"/\0", 0, 0, 0);
        result.unwrap();
        assert_eq!(cpu.lv2.exit_code, invalid, "unmapped fd pointer");
        let (cpu, result) = cell_fs_open_call(CELL_FS_PATH_ADDR, 0x11ffe, b"/\0", 0, 0, 0);
        result.unwrap();
        assert_eq!(cpu.lv2.exit_code, invalid, "fd pointer crosses into an unmapped page");
        let (cpu, result) =
            cell_fs_open_call(0x11ff0, PRX_OUT_ADDR as u32, b"aaaaaaaaaaaaaaaa", 0, 0, 0);
        result.unwrap();
        assert_eq!(cpu.lv2.exit_code, invalid, "path crosses into an unmapped page");
        assert_cell_fs_open_fd_untouched(&cpu);

        // Unsupported write flags and open argument data fail loudly; the fd
        // output stays untouched.
        let (cpu, result) = cell_fs_open_call(
            CELL_FS_PATH_ADDR,
            PRX_OUT_ADDR as u32,
            b"/dev_bdvd/missing\0",
            1,
            0,
            0,
        );
        let err = result.unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        assert!(err.to_string().contains("flags"), "{err}");
        assert_cell_fs_open_fd_untouched(&cpu);
        let (cpu, result) = cell_fs_open_call(
            CELL_FS_PATH_ADDR,
            PRX_OUT_ADDR as u32,
            b"/dev_bdvd/missing\0",
            0,
            PRX_SCRATCH_ADDR as u32,
            8,
        );
        let err = result.unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        assert!(err.to_string().contains("arg"), "{err}");
        assert_cell_fs_open_fd_untouched(&cpu);

        // Unsupported flags/arguments fail loudly even for directory paths
        // that would otherwise return CELL_EISDIR.
        let (_, result) = cell_fs_open_call(CELL_FS_PATH_ADDR, PRX_OUT_ADDR as u32, b"/\0", 1, 0, 0);
        let err = result.unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        assert!(err.to_string().contains("flags"), "{err}");
        let (_, result) = cell_fs_open_call(
            CELL_FS_PATH_ADDR,
            PRX_OUT_ADDR as u32,
            b"/\0",
            0,
            PRX_SCRATCH_ADDR as u32,
            0,
        );
        let err = result.unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        assert!(err.to_string().contains("arg"), "{err}");
    }

    fn run_cell_fs_call_with_disc(
        nid: u32,
        args: &[(u32, u32)],
        path_ptr: u32,
        path: &[u8],
        files: &[(&str, &[u8])],
    ) -> (Ppc64, std::path::PathBuf) {
        let mut code = Vec::new();
        load_args(&mut code, args);
        call_import(&mut code, 0);
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "sys_fs", &[nid]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let iso = build_iso(files);
        let iso_path = temp_file("cell-fs-disc", &iso);
        let disc = crate::disc::DiscImage::open(&iso_path).unwrap();
        cpu.set_disc_image(disc);
        cpu.memory
            .write_bytes(PRX_OUT_ADDR as u64, &[0xAA; 52])
            .unwrap();
        if !path.is_empty() {
            cpu.memory.write_bytes(path_ptr as u64, path).unwrap();
        }
        cpu.run(1500).unwrap();
        (cpu, iso_path)
    }

    #[test]
    fn hle_cell_fs_open_and_stat_use_attached_disc() {
        let files: [(&str, &[u8]); 2] = [
            ("PS3_GAME/USRDIR/common.rpf", b"RAGE"),
            ("PS3_GAME/USRDIR/other.bin", b"12345678"),
        ];
        let open_args = |fd_ptr: u32| {
            [
                (3, CELL_FS_PATH_ADDR),
                (4, 0),
                (5, fd_ptr),
                (6, 0),
                (7, 0),
            ]
        };
        let fd_ptr = PRX_OUT_ADDR as u32;
        let (cpu, iso) = run_cell_fs_call_with_disc(
            NID_CELL_FS_OPEN,
            &open_args(fd_ptr),
            CELL_FS_PATH_ADDR,
            b"/dev_bdvd/PS3_GAME/USRDIR/common.rpf\0",
            &files,
        );
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 3);
        drop(cpu);
        let _ = std::fs::remove_file(iso);

        // A disc directory cannot be opened as a file.
        let (cpu, iso) = run_cell_fs_call_with_disc(
            NID_CELL_FS_OPEN,
            &open_args(fd_ptr),
            CELL_FS_PATH_ADDR,
            b"/dev_bdvd/PS3_GAME/USRDIR\0",
            &files,
        );
        assert_eq!(cpu.lv2.exit_code, Some(0x8001_0012u32 as i32)); // CELL_EISDIR
        assert_cell_fs_open_fd_untouched(&cpu);
        drop(cpu);
        let _ = std::fs::remove_file(iso);

        // A missing file on the disc still returns CELL_ENOENT.
        let (cpu, iso) = run_cell_fs_call_with_disc(
            NID_CELL_FS_OPEN,
            &open_args(fd_ptr),
            CELL_FS_PATH_ADDR,
            b"/dev_bdvd/PS3_GAME/USRDIR/missing.bin\0",
            &files,
        );
        assert_eq!(cpu.lv2.exit_code, Some(0x8001_0006u32 as i32)); // CELL_ENOENT
        assert_cell_fs_open_fd_untouched(&cpu);
        drop(cpu);
        let _ = std::fs::remove_file(iso);

        // cellFsStat reports the disc file's size and mode and the /dev_bdvd
        // mount block size.
        let (cpu, iso) = run_cell_fs_call_with_disc(
            NID_CELL_FS_STAT,
            &[(3, CELL_FS_PATH_ADDR), (4, fd_ptr)],
            CELL_FS_PATH_ADDR,
            b"/dev_bdvd/PS3_GAME/USRDIR/common.rpf\0",
            &files,
        );
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 0o100_444);
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR + 4).unwrap() as i32, -1);
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR + 8).unwrap() as i32, -1);
        assert_eq!(cpu.memory.read_u64(PRX_OUT_ADDR + 0x24).unwrap(), 4);
        assert_eq!(cpu.memory.read_u64(PRX_OUT_ADDR + 0x2c).unwrap(), 2048);
        drop(cpu);
        let _ = std::fs::remove_file(iso);
    }

    #[test]
    fn hle_cell_fs_open_allocates_sequential_descriptors() {
        let files: [(&str, &[u8]); 2] = [
            ("PS3_GAME/USRDIR/common.rpf", b"RAGE"),
            ("PS3_GAME/USRDIR/other.bin", b"12345678"),
        ];
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, CELL_FS_PATH_ADDR),
                (4, 0),
                (5, PRX_OUT_ADDR as u32),
                (6, 0),
                (7, 0),
            ],
        );
        call_import(&mut code, 0);
        load_args(
            &mut code,
            &[
                (3, CELL_FS_PATH_ADDR + 64),
                (4, 0),
                (5, (PRX_OUT_ADDR + 4) as u32),
                (6, 0),
                (7, 0),
            ],
        );
        call_import(&mut code, 0);
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "sys_fs", &[NID_CELL_FS_OPEN]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let iso = build_iso(&files);
        let iso_path = temp_file("cell-fs-fds", &iso);
        let disc = crate::disc::DiscImage::open(&iso_path).unwrap();
        cpu.set_disc_image(disc);
        cpu.memory
            .write_bytes(PRX_OUT_ADDR as u64, &[0xAA; 8])
            .unwrap();
        cpu.memory
            .write_bytes(
                CELL_FS_PATH_ADDR as u64,
                b"/dev_bdvd/PS3_GAME/USRDIR/common.rpf\0",
            )
            .unwrap();
        cpu.memory
            .write_bytes(
                CELL_FS_PATH_ADDR as u64 + 64,
                b"/dev_bdvd/PS3_GAME/USRDIR/other.bin\0",
            )
            .unwrap();
        cpu.run(1500).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 3);
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR + 4).unwrap(), 4);
        drop(cpu);
        let _ = std::fs::remove_file(iso_path);
    }

    fn oris(ra: u32, rs: u32, imm: u16) -> u32 {
        (25 << 26) | (rs << 21) | (ra << 16) | imm as u32
    }

    fn sldi(ra: u32, rs: u32, sh: u32) -> u32 {
        debug_assert!(sh < 64);
        let sh5 = (sh >> 5) & 1;
        let me = 63 - sh;
        let mbe = ((me & 0x1f) << 1) | ((me >> 5) & 1);
        (30 << 26)
            | (rs << 21)
            | (ra << 16)
            | ((sh & 0x1f) << 11)
            | (mbe << 5)
            | (sh5 << 1)
            | (1 << 2)
    }

    fn push_load_i64(code: &mut Vec<u32>, reg: u32, value: i64) {
        let bits = value as u64;
        let lo = bits as u32;
        load_imm(code, reg, (bits >> 32) as u32);
        code.push(sldi(reg, reg, 32));
        let tmp = 10;
        code.push(li(tmp, 0));
        code.push(oris(tmp, tmp, (lo >> 16) as u16));
        code.push(ori(tmp, tmp, lo as u16));
        code.push(or(reg, reg, tmp));
    }

    fn push_cell_fs_lseek(
        code: &mut Vec<u32>,
        import_idx: u32,
        fd: u32,
        offset: i64,
        whence: u32,
        pos_ptr: u32,
    ) {
        load_imm(code, 3, fd);
        push_load_i64(code, 4, offset);
        load_imm(code, 5, whence);
        load_imm(code, 6, pos_ptr);
        call_import(code, import_idx);
    }

    fn push_cell_fs_read(
        code: &mut Vec<u32>,
        import_idx: u32,
        fd: u32,
        buf_ptr: u32,
        nbytes: u64,
        nread_ptr: u32,
    ) {
        load_imm(code, 3, fd);
        load_imm(code, 4, buf_ptr);
        push_load_i64(code, 5, nbytes as i64);
        load_imm(code, 6, nread_ptr);
        call_import(code, import_idx);
    }

    fn cell_fs_read_call(
        open_first: bool,
        fd: u32,
        buf_ptr: u32,
        nbytes: u64,
        nread_ptr: u32,
    ) -> (Ppc64, std::path::PathBuf) {
        let mut code = Vec::new();
        if open_first {
            load_args(
                &mut code,
                &[
                    (3, CELL_FS_PATH_ADDR),
                    (4, 0),
                    (5, PRX_OUT_ADDR as u32),
                    (6, 0),
                    (7, 0),
                ],
            );
            call_import(&mut code, 0);
        }
        push_cell_fs_read(
            &mut code,
            u32::from(open_first),
            fd,
            buf_ptr,
            nbytes,
            nread_ptr,
        );
        exit_r3(&mut code);
        let nids: Vec<u32> = if open_first {
            vec![NID_CELL_FS_OPEN, NID_CELL_FS_READ]
        } else {
            vec![NID_CELL_FS_READ]
        };
        let elf = prx_process_elf(&code, "sys_fs", &nids);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let payload = vec![0x41u8; 5000];
        let iso = build_iso(&[("PS3_GAME/USRDIR/common.rpf", &payload)]);
        let iso_path = temp_file("cell-fs-read-errors", &iso);
        let disc = crate::disc::DiscImage::open(&iso_path).unwrap();
        cpu.set_disc_image(disc);
        cpu.memory
            .write_bytes(PRX_OUT_ADDR, &[0xAA; 0x80])
            .unwrap();
        cpu.memory.write_bytes(0x11ffc, &[0xAA; 4]).unwrap();
        cpu.memory
            .write_bytes(
                CELL_FS_PATH_ADDR as u64,
                b"/dev_bdvd/PS3_GAME/USRDIR/common.rpf\0",
            )
            .unwrap();
        cpu.run(1000).unwrap();
        (cpu, iso_path)
    }

    fn cell_fs_lseek_call(
        open_first: bool,
        fd: u32,
        offset: i64,
        whence: u32,
        pos_ptr: u32,
    ) -> (Ppc64, std::path::PathBuf) {
        let mut code = Vec::new();
        if open_first {
            load_args(
                &mut code,
                &[
                    (3, CELL_FS_PATH_ADDR),
                    (4, 0),
                    (5, PRX_OUT_ADDR as u32),
                    (6, 0),
                    (7, 0),
                ],
            );
            call_import(&mut code, 0);
        }
        push_cell_fs_lseek(
            &mut code,
            u32::from(open_first),
            fd,
            offset,
            whence,
            pos_ptr,
        );
        exit_r3(&mut code);
        let nids: Vec<u32> = if open_first {
            vec![NID_CELL_FS_OPEN, NID_CELL_FS_LSEEK]
        } else {
            vec![NID_CELL_FS_LSEEK]
        };
        let elf = prx_process_elf(&code, "sys_fs", &nids);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let iso = build_iso(&[("PS3_GAME/USRDIR/common.rpf", b"RAGE")]);
        let iso_path = temp_file("cell-fs-lseek-errors", &iso);
        let disc = crate::disc::DiscImage::open(&iso_path).unwrap();
        cpu.set_disc_image(disc);
        cpu.memory
            .write_bytes(PRX_OUT_ADDR, &[0xAA; 16])
            .unwrap();
        cpu.memory.write_bytes(0x11ffc, &[0xAA; 4]).unwrap();
        cpu.memory
            .write_bytes(
                CELL_FS_PATH_ADDR as u64,
                b"/dev_bdvd/PS3_GAME/USRDIR/common.rpf\0",
            )
            .unwrap();
        cpu.run(1000).unwrap();
        (cpu, iso_path)
    }

    fn assert_cell_fs_lseek_pos_untouched(cpu: &Ppc64) {
        for off in 0..8u64 {
            assert_eq!(
                cpu.memory.read_u8(PRX_OUT_ADDR + 8 + off).unwrap(),
                0xAA,
                "error modified pos byte {off}"
            );
        }
    }

    #[test]
    fn hle_cell_fs_lseek_repositions_open_disc_file() {
        let files: [(&str, &[u8]); 1] = [("PS3_GAME/USRDIR/common.rpf", b"RAGE")];
        let pos_base = PRX_OUT_ADDR as u32 + 8;
        // (offset, whence, expected absolute position); values 0/1/2 are
        // CELL_FS_SEEK_SET/CUR/END. Seeking past EOF (7, 5) and 64-bit
        // offsets/positions are allowed.
        let calls: [(i64, u32, u64); 10] = [
            (0, 1, 0),
            (2, 0, 2),
            (2, 1, 4),
            (0, 2, 4),
            (-1, 2, 3),
            (4, 1, 7),
            (-7, 1, 0),
            (5, 0, 5),
            (0x1_0000_0000, 0, 0x1_0000_0000),
            (0x1_0000_0000, 1, 0x2_0000_0000),
        ];
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, CELL_FS_PATH_ADDR),
                (4, 0),
                (5, PRX_OUT_ADDR as u32),
                (6, 0),
                (7, 0),
            ],
        );
        call_import(&mut code, 0);
        for (i, &(offset, whence, _)) in calls.iter().enumerate() {
            push_cell_fs_lseek(&mut code, 1, 3, offset, whence, pos_base + i as u32 * 8);
        }
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "sys_fs", &[NID_CELL_FS_OPEN, NID_CELL_FS_LSEEK]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let iso = build_iso(&files);
        let iso_path = temp_file("cell-fs-lseek", &iso);
        let disc = crate::disc::DiscImage::open(&iso_path).unwrap();
        cpu.set_disc_image(disc);
        cpu.memory
            .write_bytes(PRX_OUT_ADDR, &vec![0xAA; 8 + calls.len() * 8])
            .unwrap();
        cpu.memory
            .write_bytes(
                CELL_FS_PATH_ADDR as u64,
                b"/dev_bdvd/PS3_GAME/USRDIR/common.rpf\0",
            )
            .unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 3);
        for (i, &(_, _, expected)) in calls.iter().enumerate() {
            assert_eq!(
                cpu.memory
                    .read_u64(PRX_OUT_ADDR + 8 + i as u64 * 8)
                    .unwrap(),
                expected,
                "lseek call {i}"
            );
        }
        drop(cpu);
        let _ = std::fs::remove_file(iso_path);
    }

    #[test]
    fn hle_cell_fs_lseek_validates_pointer_fd_whence_and_ranges() {
        let efault = Some(0x8001_000du32 as i32); // CELL_EFAULT
        let ebadf = 0x8001_002au32 as i32; // CELL_EBADF
        let einval = 0x8001_0002u32 as i32; // CELL_EINVAL
        let pos = PRX_OUT_ADDR as u32 + 8;

        // Before any open, descriptor 3 is invalid and pos stays untouched.
        let (cpu, iso) = cell_fs_lseek_call(false, 3, 0, 0, pos);
        assert_eq!(cpu.lv2.exit_code, Some(ebadf));
        assert_cell_fs_lseek_pos_untouched(&cpu);
        drop(cpu);
        let _ = std::fs::remove_file(iso);

        // Null, unmapped and cross-page pos pointers return CELL_EFAULT.
        for pos_ptr in [0u32, 0x20000, 0x11ffc] {
            let (cpu, iso) = cell_fs_lseek_call(true, 3, 0, 0, pos_ptr);
            assert_eq!(cpu.lv2.exit_code, efault, "pos {pos_ptr:#x}");
            if pos_ptr == 0x11ffc {
                for off in 0..4u64 {
                    assert_eq!(
                        cpu.memory.read_u8(0x11ffc + off).unwrap(),
                        0xAA,
                        "cross-page pointer modified byte {off}"
                    );
                }
            }
            drop(cpu);
            let _ = std::fs::remove_file(iso);
        }

        // Descriptors 0, an unopened 4 and an out-of-range 99 are invalid.
        for fd in [0u32, 4, 99] {
            let (cpu, iso) = cell_fs_lseek_call(true, fd, 0, 0, pos);
            assert_eq!(cpu.lv2.exit_code, Some(ebadf), "fd {fd}");
            assert_cell_fs_lseek_pos_untouched(&cpu);
            drop(cpu);
            let _ = std::fs::remove_file(iso);
        }

        // Unknown whence values and negative resulting offsets are EINVAL.
        for (offset, whence) in [(0i64, 3u32), (0, 0xffff_ffff), (-1, 0), (-1, 1), (-5, 2)] {
            let (cpu, iso) = cell_fs_lseek_call(true, 3, offset, whence, pos);
            assert_eq!(
                cpu.lv2.exit_code,
                Some(einval),
                "offset {offset} whence {whence:#x}"
            );
            assert_cell_fs_lseek_pos_untouched(&cpu);
            drop(cpu);
            let _ = std::fs::remove_file(iso);
        }

        // Failed seeks do not move the descriptor: after a successful seek to
        // 2, negative-range and bad-whence seeks fail, then SEEK_CUR 0 still
        // reports 2.
        let files: [(&str, &[u8]); 1] = [("PS3_GAME/USRDIR/common.rpf", b"RAGE")];
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, CELL_FS_PATH_ADDR),
                (4, 0),
                (5, PRX_OUT_ADDR as u32),
                (6, 0),
                (7, 0),
            ],
        );
        call_import(&mut code, 0);
        push_cell_fs_lseek(&mut code, 1, 3, 2, 0, pos);
        push_cell_fs_lseek(&mut code, 1, 3, -3, 1, pos + 16);
        load_imm(&mut code, 10, PRX_OUT_ADDR as u32 + 16);
        code.push(stw(3, 0, 10));
        push_cell_fs_lseek(&mut code, 1, 3, 0, 3, pos + 16);
        load_imm(&mut code, 10, PRX_OUT_ADDR as u32 + 20);
        code.push(stw(3, 0, 10));
        push_cell_fs_lseek(&mut code, 1, 3, 0, 1, pos);
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "sys_fs", &[NID_CELL_FS_OPEN, NID_CELL_FS_LSEEK]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let iso = build_iso(&files);
        let iso_path = temp_file("cell-fs-lseek-state", &iso);
        let disc = crate::disc::DiscImage::open(&iso_path).unwrap();
        cpu.set_disc_image(disc);
        cpu.memory
            .write_bytes(PRX_OUT_ADDR, &[0xAA; 40])
            .unwrap();
        cpu.memory
            .write_bytes(
                CELL_FS_PATH_ADDR as u64,
                b"/dev_bdvd/PS3_GAME/USRDIR/common.rpf\0",
            )
            .unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR + 16).unwrap() as i32, einval);
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR + 20).unwrap() as i32, einval);
        assert_eq!(cpu.memory.read_u64(PRX_OUT_ADDR + 8).unwrap(), 2);
        for off in 0..8u64 {
            assert_eq!(
                cpu.memory.read_u8(PRX_OUT_ADDR + 24 + off).unwrap(),
                0xAA,
                "failed seek modified temp pos byte {off}"
            );
        }
        drop(cpu);
        let _ = std::fs::remove_file(iso_path);
    }

    #[test]
    fn hle_cell_fs_lseek_tracks_descriptors_independently() {
        let files: [(&str, &[u8]); 2] = [
            ("PS3_GAME/USRDIR/common.rpf", b"RAGE"),
            ("PS3_GAME/USRDIR/other.bin", b"12345678"),
        ];
        let mut code = Vec::new();
        for (path_ptr, fd_ptr) in [
            (CELL_FS_PATH_ADDR, PRX_OUT_ADDR as u32),
            (CELL_FS_PATH_ADDR + 64, PRX_OUT_ADDR as u32 + 4),
        ] {
            load_args(
                &mut code,
                &[(3, path_ptr), (4, 0), (5, fd_ptr), (6, 0), (7, 0)],
            );
            call_import(&mut code, 0);
        }
        let pos_base = PRX_OUT_ADDR as u32 + 8;
        let calls: [(u32, i64, u32); 7] = [
            (3, 2, 0),
            (4, 0, 2),
            (3, 0, 1),
            (4, 0, 1),
            (3, -1, 2),
            (4, 1, 0),
            (3, 0, 1),
        ];
        for (i, &(fd, offset, whence)) in calls.iter().enumerate() {
            push_cell_fs_lseek(&mut code, 1, fd, offset, whence, pos_base + i as u32 * 8);
        }
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "sys_fs", &[NID_CELL_FS_OPEN, NID_CELL_FS_LSEEK]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let iso = build_iso(&files);
        let iso_path = temp_file("cell-fs-lseek-fds", &iso);
        let disc = crate::disc::DiscImage::open(&iso_path).unwrap();
        cpu.set_disc_image(disc);
        cpu.memory
            .write_bytes(PRX_OUT_ADDR, &vec![0xAA; 8 + calls.len() * 8])
            .unwrap();
        cpu.memory
            .write_bytes(
                CELL_FS_PATH_ADDR as u64,
                b"/dev_bdvd/PS3_GAME/USRDIR/common.rpf\0",
            )
            .unwrap();
        cpu.memory
            .write_bytes(
                CELL_FS_PATH_ADDR as u64 + 64,
                b"/dev_bdvd/PS3_GAME/USRDIR/other.bin\0",
            )
            .unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 3);
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR + 4).unwrap(), 4);
        let expected = [2u64, 8, 2, 8, 3, 1, 3];
        for (i, &want) in expected.iter().enumerate() {
            assert_eq!(
                cpu.memory
                    .read_u64(PRX_OUT_ADDR + 8 + i as u64 * 8)
                    .unwrap(),
                want,
                "independent lseek call {i}"
            );
        }
        drop(cpu);
        let _ = std::fs::remove_file(iso_path);
    }

    #[test]
    fn hle_cell_fs_read_uses_descriptor_offset_and_advances() {
        let large: Vec<u8> = (0..5000).map(|i| (i % 251) as u8).collect();
        let files: [(&str, &[u8]); 2] = [
            ("PS3_GAME/USRDIR/common.rpf", b"RAGE"),
            ("PS3_GAME/USRDIR/large.bin", &large),
        ];
        let out = PRX_OUT_ADDR as u32;
        let pos_fd4 = out + 8;
        let nread = |i: u32| out + 16 + i * 8;
        let buf_ra = out + 0x60;
        let buf_ge = out + 0x64;
        let buf_eof = out + 0x68;
        let buf_ag = out + 0x6c;
        let buf_past = out + 0x70;
        let buf_zero = out + 0x74;
        let pos_fd3 = out + 0x78;
        let buf_big = out + 0x80;
        let mut code = Vec::new();
        for (path_ptr, fd_ptr) in [
            (CELL_FS_PATH_ADDR, out),
            (CELL_FS_PATH_ADDR + 64, out + 4),
        ] {
            load_args(
                &mut code,
                &[(3, path_ptr), (4, 0), (5, fd_ptr), (6, 0), (7, 0)],
            );
            call_import(&mut code, 0);
        }
        // Read "RA", then request 8 bytes (gets "GE" at EOF), then read at EOF.
        push_cell_fs_read(&mut code, 2, 3, buf_ra, 2, nread(0));
        push_cell_fs_read(&mut code, 2, 3, buf_ge, 8, nread(1));
        push_cell_fs_read(&mut code, 2, 3, buf_eof, 4, nread(2));
        // Reposition to 1 and read "AG"; then seek past EOF and read 0 bytes.
        push_cell_fs_lseek(&mut code, 1, 3, 1, 0, pos_fd4);
        push_cell_fs_read(&mut code, 2, 3, buf_ag, 2, nread(3));
        push_cell_fs_lseek(&mut code, 1, 3, 7, 0, pos_fd4);
        push_cell_fs_read(&mut code, 2, 3, buf_past, 2, nread(4));
        push_cell_fs_lseek(&mut code, 1, 3, 0, 0, pos_fd4);
        push_cell_fs_read(&mut code, 2, 3, buf_zero, 0, nread(5));
        push_cell_fs_lseek(&mut code, 1, 3, 0, 1, pos_fd3);
        // Read 8 bytes at offset 2046 so the range crosses a 2048-byte sector.
        push_cell_fs_lseek(&mut code, 1, 4, 2046, 0, pos_fd4);
        push_cell_fs_read(&mut code, 2, 4, buf_big, 8, nread(6));
        push_cell_fs_lseek(&mut code, 1, 4, 0, 1, pos_fd4);
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "sys_fs",
            &[NID_CELL_FS_OPEN, NID_CELL_FS_LSEEK, NID_CELL_FS_READ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let iso = build_iso(&files);
        let iso_path = temp_file("cell-fs-read", &iso);
        let disc = crate::disc::DiscImage::open(&iso_path).unwrap();
        cpu.set_disc_image(disc);
        cpu.memory
            .write_bytes(PRX_OUT_ADDR, &[0xAA; 0x90])
            .unwrap();
        cpu.memory
            .write_bytes(
                CELL_FS_PATH_ADDR as u64,
                b"/dev_bdvd/PS3_GAME/USRDIR/common.rpf\0",
            )
            .unwrap();
        cpu.memory
            .write_bytes(
                CELL_FS_PATH_ADDR as u64 + 64,
                b"/dev_bdvd/PS3_GAME/USRDIR/large.bin\0",
            )
            .unwrap();
        cpu.run(3000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(out as u64).unwrap(), 3);
        assert_eq!(cpu.memory.read_u32(out as u64 + 4).unwrap(), 4);
        let expected_nread = [2u64, 2, 0, 2, 0, 0, 8];
        for (i, &want) in expected_nread.iter().enumerate() {
            assert_eq!(
                cpu.memory.read_u64(nread(i as u32) as u64).unwrap(),
                want,
                "read nread call {i}"
            );
        }
        assert_eq!(
            cpu.memory.read_bytes(buf_ra as u64, 2).unwrap(),
            b"RA".to_vec()
        );
        assert_eq!(
            cpu.memory.read_bytes(buf_ge as u64, 2).unwrap(),
            b"GE".to_vec()
        );
        assert_eq!(
            cpu.memory.read_bytes(buf_ag as u64, 2).unwrap(),
            b"AG".to_vec()
        );
        for (addr, what) in [
            (buf_eof, "EOF"),
            (buf_past, "past-EOF"),
            (buf_zero, "zero-length"),
        ] {
            assert_eq!(
                cpu.memory.read_bytes(addr as u64, 4).unwrap(),
                vec![0xAA; 4],
                "{what} read modified the buffer"
            );
        }
        assert_eq!(
            cpu.memory.read_bytes(buf_big as u64, 8).unwrap(),
            large[2046..2054].to_vec()
        );
        assert_eq!(cpu.memory.read_u64(pos_fd3 as u64).unwrap(), 0);
        assert_eq!(cpu.memory.read_u64(pos_fd4 as u64).unwrap(), 2054);
        drop(cpu);
        let _ = std::fs::remove_file(iso_path);
    }

    #[test]
    fn hle_cell_fs_read_validates_pointers_fd_and_nbytes() {
        let efault = Some(0x8001_000du32 as i32); // CELL_EFAULT
        let ebadf = 0x8001_002au32 as i32; // CELL_EBADF
        let out = PRX_OUT_ADDR as u32;
        let buf = out + 0x40;
        let nread = out + 8;

        // Before any open, descriptor 3 is invalid; nread is zeroed.
        let (cpu, iso) = cell_fs_read_call(false, 3, buf, 4, nread);
        assert_eq!(cpu.lv2.exit_code, Some(ebadf));
        assert_eq!(cpu.memory.read_u64(nread as u64).unwrap(), 0);
        assert_eq!(
            cpu.memory.read_bytes(buf as u64, 4).unwrap(),
            vec![0xAA; 4]
        );
        drop(cpu);
        let _ = std::fs::remove_file(iso);

        // Null, unmapped and cross-page nread pointers return CELL_EFAULT and
        // are not modified.
        for nread_ptr in [0u32, 0x20000, 0x11ffc] {
            let (cpu, iso) = cell_fs_read_call(true, 3, buf, 4, nread_ptr);
            assert_eq!(cpu.lv2.exit_code, efault, "nread {nread_ptr:#x}");
            assert_eq!(
                cpu.memory.read_bytes(buf as u64, 4).unwrap(),
                vec![0xAA; 4],
                "nread {nread_ptr:#x} modified buf"
            );
            if nread_ptr == 0x11ffc {
                assert_eq!(
                    cpu.memory.read_bytes(0x11ffc, 4).unwrap(),
                    vec![0xAA; 4],
                    "cross-page nread was modified"
                );
            } else {
                assert_eq!(
                    cpu.memory.read_bytes(nread as u64, 8).unwrap(),
                    vec![0xAA; 8],
                    "invalid nread {nread_ptr:#x} was modified"
                );
            }
            drop(cpu);
            let _ = std::fs::remove_file(iso);
        }

        // Null, unmapped, cross-page and oversized buffers return CELL_EFAULT
        // and write nread = 0.
        for (buf_ptr, nbytes) in [
            (0u32, 4u64),
            (0x20000, 4),
            (0x11ffe, 4),
            (buf, 0x1_0000_0000),
        ] {
            let (cpu, iso) = cell_fs_read_call(true, 3, buf_ptr, nbytes, nread);
            assert_eq!(
                cpu.lv2.exit_code,
                efault,
                "buf {buf_ptr:#x} nbytes {nbytes:#x}"
            );
            assert_eq!(
                cpu.memory.read_u64(nread as u64).unwrap(),
                0,
                "buf {buf_ptr:#x} did not zero nread"
            );
            if buf_ptr == 0x11ffe {
                assert_eq!(
                    cpu.memory.read_bytes(0x11ffe, 2).unwrap(),
                    vec![0xAA; 2],
                    "cross-page buf was modified"
                );
            } else if buf_ptr == buf {
                assert_eq!(
                    cpu.memory.read_bytes(buf as u64, 4).unwrap(),
                    vec![0xAA; 4],
                    "oversized read modified buf"
                );
            }
            drop(cpu);
            let _ = std::fs::remove_file(iso);
        }

        // Invalid descriptors return CELL_EBADF and zero nread. A null buffer
        // with nbytes = 0 is still CELL_EFAULT; a valid zero-byte read succeeds.
        for fd in [0u32, 4, 99] {
            let (cpu, iso) = cell_fs_read_call(true, fd, buf, 4, nread);
            assert_eq!(cpu.lv2.exit_code, Some(ebadf), "fd {fd}");
            assert_eq!(cpu.memory.read_u64(nread as u64).unwrap(), 0);
            assert_eq!(
                cpu.memory.read_bytes(buf as u64, 4).unwrap(),
                vec![0xAA; 4]
            );
            drop(cpu);
            let _ = std::fs::remove_file(iso);
        }
        let (cpu, iso) = cell_fs_read_call(true, 3, 0, 0, nread);
        assert_eq!(cpu.lv2.exit_code, efault);
        assert_eq!(cpu.memory.read_u64(nread as u64).unwrap(), 0);
        drop(cpu);
        let _ = std::fs::remove_file(iso);
        let (cpu, iso) = cell_fs_read_call(true, 3, buf, 0, nread);
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u64(nread as u64).unwrap(), 0);
        assert_eq!(
            cpu.memory.read_bytes(buf as u64, 4).unwrap(),
            vec![0xAA; 4]
        );
        drop(cpu);
        let _ = std::fs::remove_file(iso);

        // Failed reads do not move the descriptor offset: after "RA" the
        // unmapped-buffer and invalid-nread reads fail, then the next read
        // returns "GE". Zero-byte and EOF reads also leave the offset at 4.
        let files: [(&str, &[u8]); 1] = [("PS3_GAME/USRDIR/common.rpf", b"RAGE")];
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, CELL_FS_PATH_ADDR),
                (4, 0),
                (5, out),
                (6, 0),
                (7, 0),
            ],
        );
        call_import(&mut code, 0);
        push_cell_fs_read(&mut code, 2, 3, out + 0x60, 2, out + 16);
        push_cell_fs_read(&mut code, 2, 3, 0x20000, 2, out + 24);
        push_cell_fs_read(&mut code, 2, 3, out + 0x68, 2, 0x20000);
        push_cell_fs_read(&mut code, 2, 3, out + 0x64, 2, out + 32);
        push_cell_fs_read(&mut code, 2, 3, out + 0x6c, 0, out + 40);
        push_cell_fs_read(&mut code, 2, 3, out + 0x70, 4, out + 48);
        push_cell_fs_lseek(&mut code, 1, 3, 0, 1, out + 0x78);
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "sys_fs",
            &[NID_CELL_FS_OPEN, NID_CELL_FS_LSEEK, NID_CELL_FS_READ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let iso = build_iso(&files);
        let iso_path = temp_file("cell-fs-read-state", &iso);
        let disc = crate::disc::DiscImage::open(&iso_path).unwrap();
        cpu.set_disc_image(disc);
        cpu.memory
            .write_bytes(PRX_OUT_ADDR, &[0xAA; 0x90])
            .unwrap();
        cpu.memory
            .write_bytes(
                CELL_FS_PATH_ADDR as u64,
                b"/dev_bdvd/PS3_GAME/USRDIR/common.rpf\0",
            )
            .unwrap();
        cpu.run(3000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_bytes((out + 0x60) as u64, 2).unwrap(), b"RA".to_vec());
        assert_eq!(cpu.memory.read_bytes((out + 0x64) as u64, 2).unwrap(), b"GE".to_vec());
        for (slot, want) in [
            (out + 16, 2u64),
            (out + 24, 0),
            (out + 32, 2),
            (out + 40, 0),
            (out + 48, 0),
        ] {
            assert_eq!(cpu.memory.read_u64(slot as u64).unwrap(), want, "state nread at {slot:#x}");
        }
        for (addr, what) in [
            (out + 0x68, "invalid-nread"),
            (out + 0x6c, "zero-length"),
            (out + 0x70, "EOF"),
        ] {
            assert_eq!(
                cpu.memory.read_bytes(addr as u64, 2).unwrap(),
                vec![0xAA; 2],
                "{what} read modified the buffer"
            );
        }
        assert_eq!(cpu.memory.read_u64((out + 0x78) as u64).unwrap(), 4);
        drop(cpu);
        let _ = std::fs::remove_file(iso_path);
    }

    #[test]
    fn hle_cell_fs_read_tracks_descriptor_offsets_independently() {
        let files: [(&str, &[u8]); 2] = [
            ("PS3_GAME/USRDIR/common.rpf", b"RAGE"),
            ("PS3_GAME/USRDIR/other.bin", b"12345678"),
        ];
        let out = PRX_OUT_ADDR as u32;
        let mut code = Vec::new();
        for (path_ptr, fd_ptr) in [
            (CELL_FS_PATH_ADDR, out),
            (CELL_FS_PATH_ADDR + 64, out + 4),
        ] {
            load_args(
                &mut code,
                &[(3, path_ptr), (4, 0), (5, fd_ptr), (6, 0), (7, 0)],
            );
            call_import(&mut code, 0);
        }
        push_cell_fs_read(&mut code, 2, 3, out + 0x60, 2, out + 16);
        push_cell_fs_read(&mut code, 2, 4, out + 0x64, 3, out + 24);
        push_cell_fs_read(&mut code, 2, 3, out + 0x68, 2, out + 32);
        push_cell_fs_read(&mut code, 2, 4, out + 0x6c, 2, out + 40);
        push_cell_fs_lseek(&mut code, 1, 3, 0, 0, out + 8);
        push_cell_fs_read(&mut code, 2, 3, out + 0x70, 1, out + 48);
        push_cell_fs_lseek(&mut code, 1, 4, 0, 1, out + 0x78);
        push_cell_fs_read(&mut code, 2, 4, out + 0x74, 3, out + 56);
        push_cell_fs_lseek(&mut code, 1, 3, 0, 1, out + 0x80);
        push_cell_fs_lseek(&mut code, 1, 4, 0, 1, out + 8);
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "sys_fs",
            &[NID_CELL_FS_OPEN, NID_CELL_FS_LSEEK, NID_CELL_FS_READ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let iso = build_iso(&files);
        let iso_path = temp_file("cell-fs-read-fds", &iso);
        let disc = crate::disc::DiscImage::open(&iso_path).unwrap();
        cpu.set_disc_image(disc);
        cpu.memory
            .write_bytes(PRX_OUT_ADDR, &[0xAA; 0x88])
            .unwrap();
        cpu.memory
            .write_bytes(
                CELL_FS_PATH_ADDR as u64,
                b"/dev_bdvd/PS3_GAME/USRDIR/common.rpf\0",
            )
            .unwrap();
        cpu.memory
            .write_bytes(
                CELL_FS_PATH_ADDR as u64 + 64,
                b"/dev_bdvd/PS3_GAME/USRDIR/other.bin\0",
            )
            .unwrap();
        cpu.run(3000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u32(out as u64).unwrap(), 3);
        assert_eq!(cpu.memory.read_u32(out as u64 + 4).unwrap(), 4);
        for (i, &want) in [2u64, 3, 2, 2, 1, 3].iter().enumerate() {
            assert_eq!(
                cpu.memory.read_u64((out + 16 + i as u32 * 8) as u64).unwrap(),
                want,
                "independent read nread {i}"
            );
        }
        for (addr, want) in [
            (out + 0x60, b"RA".as_slice()),
            (out + 0x64, b"123".as_slice()),
            (out + 0x68, b"GE".as_slice()),
            (out + 0x6c, b"45".as_slice()),
            (out + 0x70, b"R".as_slice()),
            (out + 0x74, b"678".as_slice()),
        ] {
            assert_eq!(
                cpu.memory.read_bytes(addr as u64, want.len()).unwrap(),
                want.to_vec(),
                "independent read buffer at {addr:#x}"
            );
        }
        assert_eq!(cpu.memory.read_u64((out + 0x78) as u64).unwrap(), 5);
        assert_eq!(cpu.memory.read_u64((out + 0x80) as u64).unwrap(), 1);
        assert_eq!(cpu.memory.read_u64((out + 8) as u64).unwrap(), 8);
        drop(cpu);
        let _ = std::fs::remove_file(iso_path);
    }

    #[test]
    fn run_disc_attaches_disc_image_for_sys_fs_open_lseek_and_read() {
        let path = b"/dev_bdvd/PS3_GAME/USRDIR/common.rpf\0";
        let mut code = Vec::new();
        load_imm(&mut code, 5, CELL_FS_PATH_ADDR);
        for (i, chunk) in path.chunks(4).enumerate() {
            let mut word = [0u8; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            load_imm(&mut code, 6, u32::from_be_bytes(word));
            code.push(stw(6, (i * 4) as u16, 5));
        }
        load_args(
            &mut code,
            &[
                (3, CELL_FS_PATH_ADDR),
                (4, 0),
                (5, PRX_OUT_ADDR as u32),
                (6, 0),
                (7, 0),
            ],
        );
        call_import(&mut code, 0);
        push_cell_fs_lseek(
            &mut code,
            1,
            3,
            0,
            0,
            (PRX_OUT_ADDR + 8) as u32,
        );
        push_cell_fs_read(
            &mut code,
            2,
            3,
            (PRX_OUT_ADDR + 16) as u32,
            4,
            (PRX_OUT_ADDR + 24) as u32,
        );
        load_imm(&mut code, 10, (PRX_OUT_ADDR + 16) as u32);
        code.push(lwz(3, 0, 10));
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "sys_fs",
            &[NID_CELL_FS_OPEN, NID_CELL_FS_LSEEK, NID_CELL_FS_READ],
        );
        let sfb = minimal_sfb();
        let sfo = minimal_sfo();
        let iso = build_iso(&[
            ("PS3_DISC.SFB", &sfb),
            ("PS3_GAME/PARAM.SFO", &sfo),
            (EBOOT_PATH, &elf),
            ("PS3_GAME/USRDIR/common.rpf", b"RAGE"),
        ]);
        let iso_path = temp_file("exec-disc-open", &iso);
        let report = run_disc(&iso_path, 3000).unwrap();
        assert_eq!(report.stop, RunStop::Exited(0x5241_4745));
        let _ = std::fs::remove_file(iso_path);
    }

    #[test]
    fn hle_cell_fs_stat_validates_guest_pointers() {
        let invalid = Some(0x8001_000du32 as i32); // CELL_EFAULT
        let (_, code) = cell_fs_stat_call(0, PRX_OUT_ADDR as u32, b"");
        assert_eq!(code, invalid, "null path pointer");
        let (_, code) = cell_fs_stat_call(CELL_FS_PATH_ADDR, 0, b"/\0");
        assert_eq!(code, invalid, "null stat pointer");
        let (_, code) = cell_fs_stat_call(0x20000, PRX_OUT_ADDR as u32, b"");
        assert_eq!(code, invalid, "unmapped path pointer");
        let (_, code) = cell_fs_stat_call(CELL_FS_PATH_ADDR, 0x20000, b"/\0");
        assert_eq!(code, invalid, "unmapped stat pointer");
        let (_, code) = cell_fs_stat_call(CELL_FS_PATH_ADDR, 0x11fe0, b"/\0");
        assert_eq!(code, invalid, "stat buffer crosses into an unmapped page");
        let (cpu, code) = cell_fs_stat_call(0x11ff0, PRX_OUT_ADDR as u32, b"aaaaaaaaaaaaaaaa");
        assert_eq!(code, invalid, "path crosses into an unmapped page");
        assert_cell_fs_stat_untouched(&cpu);
    }

    #[test]
    fn hle_sys_ppu_thread_create_runs_thread_tls_and_exit() {
        // Main code is followed by the thread entry function. The OPD at
        // PRX_THREAD_OPD_ADDR points at the thread code and TOC PRX_DATA_BASE.
        let mut code = Vec::new();
        let call = |code: &mut Vec<u32>, idx: u32| {
            let pc = 0x10000 + code.len() as u32 * 4;
            code.push(bl_to(pc, PRX_STUB_BASE as u32 + idx * 0x20));
        };
        // Initialize TLS so the child thread gets its own TLS block and r13.
        load_args(
            &mut code,
            &[
                (3, 1),
                (4, PRX_TLS_VADDR as u32),
                (5, PRX_TLS_FILESZ as u32),
                (6, PRX_TLS_MEMSZ as u32),
            ],
        );
        call(&mut code, 1);
        // sys_ppu_thread_create(&thread_id, opd, arg, prio=100,
        //                      stacksize=0x8000, flags=1, name=NULL)
        load_args(
            &mut code,
            &[
                (3, PRX_SCRATCH_ADDR as u32),
                (4, PRX_THREAD_OPD_ADDR),
                (5, 0x1122_3344),
                (6, 100),
                (7, 0x8000),
                (8, 1),
                (9, 0),
            ],
        );
        call(&mut code, 0);
        // Child runs and exits before the main thread continues. Read the
        // marker it stored and exit with it.
        code.extend([
            lis(10, (PRX_OUT_ADDR >> 16) as u16),
            ori(10, 10, (PRX_OUT_ADDR & 0xffff) as u16),
            lwz(3, 0, 10),
        ]);
        exit_r3(&mut code);
        let thread_pc = 0x10000 + code.len() as u32 * 4;
        // Thread entry: r3=arg, store arg at +0 and r13 at +4, then return
        // (blr -> synthetic thread-exit PC).
        code.extend([
            lis(5, (PRX_OUT_ADDR >> 16) as u16),
            ori(5, 5, (PRX_OUT_ADDR & 0xffff) as u16),
            stw(3, 0, 5),
            stw(13, 4, 5),
        ]);
        code.push(0x4e80_0020); // blr
        let elf = prx_process_elf(
            &code,
            "sysPrxForUser",
            &[NID_SYS_PPU_THREAD_CREATE, NID_SYS_INITIALIZE_TLS],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory
            .write_u32(PRX_THREAD_OPD_ADDR as u64, thread_pc)
            .unwrap();
        cpu.memory
            .write_u32(PRX_THREAD_OPD_ADDR as u64 + 4, PRX_DATA_BASE)
            .unwrap();
        let steps = cpu.run(1000).unwrap();
        assert_eq!(
            cpu.lv2.exit_code,
            Some(0x1122_3344),
            "steps={steps} pc={:#x} instr={} gpr3={:#x} out={:#x}",
            cpu.pc,
            cpu.instructions,
            cpu.gpr[3],
            cpu.memory.read_u32(PRX_OUT_ADDR).unwrap()
        );
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 0x1122_3344);
        let child_r13 = cpu.memory.read_u32(PRX_OUT_ADDR + 4).unwrap() as u64;
        assert!(child_r13 > TLS_AREA_BASE + 0x7000, "{child_r13:#x}");
        assert_eq!(cpu.memory.read_u64(PRX_SCRATCH_ADDR).unwrap(), 2);
        assert!(cpu.memory.is_mapped(0x2000_0000));
    }

    #[test]
    fn ppu_threads_block_on_semaphores_and_wake() {
        const SEM1: u32 = 0x9600_0100;
        const SEM2: u32 = 0x9600_0200;
        let mut code = Vec::new();
        // sys_semaphore_create for sem1 and sem2 (initial 0, max 1).
        for out in [PRX_SCRATCH_ADDR as u32, PRX_SCRATCH_ADDR as u32 + 4] {
            load_args(
                &mut code,
                &[
                    (3, out),
                    (4, PRX_ATTR_ADDR as u32),
                    (5, 0),
                    (6, 1),
                    (11, 90),
                ],
            );
            code.push(SC);
        }
        // Create the child with arg = sem1.
        load_args(
            &mut code,
            &[
                (3, PRX_SCRATCH_ADDR as u32 + 8),
                (4, PRX_THREAD_OPD_ADDR),
                (5, SEM1),
                (6, 100),
                (7, 0x8000),
                (8, 1),
                (9, 0),
            ],
        );
        call_import(&mut code, 0);
        // Main posts sem1, then blocks on sem2 until the child posts it.
        load_args(&mut code, &[(3, SEM1), (4, 1), (11, 94)]);
        code.push(SC);
        load_args(&mut code, &[(3, SEM2), (4, 0), (11, 92)]);
        code.push(SC);
        // Exit with the marker the child stored.
        code.extend([
            lis(10, (PRX_OUT_ADDR >> 16) as u16),
            ori(10, 10, (PRX_OUT_ADDR & 0xffff) as u16),
            lwz(3, 0, 10),
        ]);
        exit_r3(&mut code);
        let thread_pc = 0x10000 + code.len() as u32 * 4;
        // Child: wait(sem1, 0); get_id(&PRX_OUT_ADDR+8); store 0x77 at
        // PRX_OUT_ADDR; post(sem2, 1); sys_ppu_thread_exit(5).
        code.extend([li(4, 0), li(11, 92), SC]);
        code.extend([
            lis(3, ((PRX_OUT_ADDR + 8) >> 16) as u16),
            ori(3, 3, ((PRX_OUT_ADDR + 8) & 0xffff) as u16),
        ]);
        call_import(&mut code, 1);
        code.push(lis(5, (PRX_OUT_ADDR >> 16) as u16));
        code.push(ori(5, 5, (PRX_OUT_ADDR & 0xffff) as u16));
        code.push(li(6, 0x77));
        code.push(stw(6, 0, 5));
        load_args(&mut code, &[(3, SEM2), (4, 1), (11, 94)]);
        code.push(SC);
        code.extend([li(3, 5), li(11, 41), SC]);
        // Fallback if syscall 41 did not end the child thread: this would
        // end the process with 0x66 before the main thread exits with 0x77.
        code.extend([li(3, 0x66), li(11, 3), SC]);
        let elf = prx_process_elf(
            &code,
            "sysPrxForUser",
            &[NID_SYS_PPU_THREAD_CREATE, NID_SYS_PPU_THREAD_GET_ID],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(PRX_ATTR_ADDR, 1).unwrap(); // SYS_SYNC_FIFO
        cpu.memory
            .write_u32(PRX_THREAD_OPD_ADDR as u64, thread_pc)
            .unwrap();
        cpu.memory
            .write_u32(PRX_THREAD_OPD_ADDR as u64 + 4, PRX_DATA_BASE)
            .unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x77));
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 0x77);
        assert_eq!(cpu.memory.read_u64(PRX_OUT_ADDR + 8).unwrap(), 2);
        assert_eq!(cpu.memory.read_u64(PRX_SCRATCH_ADDR + 8).unwrap(), 2);
    }

    #[test]
    fn ppu_thread_create_rejects_interrupt_flag_loudly() {
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, PRX_SCRATCH_ADDR as u32),
                (4, PRX_THREAD_OPD_ADDR),
                (5, 0),
                (6, 100),
                (7, 0x8000),
                (8, 2),
                (9, 0),
            ],
        );
        call_import(&mut code, 0);
        exit_r3(&mut code);
        let thread_pc = 0x10000 + code.len() as u32 * 4;
        code.push(0x4e80_0020); // blr
        let elf = prx_process_elf(&code, "sysPrxForUser", &[NID_SYS_PPU_THREAD_CREATE]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory
            .write_u32(PRX_THREAD_OPD_ADDR as u64, thread_pc)
            .unwrap();
        cpu.memory
            .write_u32(PRX_THREAD_OPD_ADDR as u64 + 4, PRX_DATA_BASE)
            .unwrap();
        let err = cpu.run(1000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        assert!(err.to_string().contains("interrupt threads"), "{err}");
        assert_eq!(cpu.memory.read_u64(PRX_SCRATCH_ADDR).unwrap(), 0);
    }

    #[test]
    fn ppu_thread_lwmutex_block_priority_and_hle_exit() {
        const SEM: u32 = 0x9600_0100;
        let mut code = Vec::new();
        let call = |code: &mut Vec<u32>, idx: u32| {
            let pc = 0x10000 + code.len() as u32 * 4;
            code.push(bl_to(pc, PRX_STUB_BASE as u32 + idx * 0x20));
        };
        // lwmutex create(PRX_MUTEX_ADDR, PRX_ATTR_ADDR); semaphore create
        // (SEM id at PRX_SCRATCH_ADDR+0x10, initial 0, max 1).
        load_args(
            &mut code,
            &[
                (3, PRX_MUTEX_ADDR as u32),
                (4, PRX_ATTR_ADDR as u32),
            ],
        );
        call(&mut code, 0);
        load_args(
            &mut code,
            &[
                (3, (PRX_SCRATCH_ADDR + 0x10) as u32),
                (4, PRX_ATTR_ADDR as u32),
                (5, 0),
                (6, 1),
                (11, 90),
            ],
        );
        code.push(SC);
        // Main takes the lwmutex, creates the child, reads the child's
        // priority (syscall 48), unlocks the lwmutex and waits on SEM.
        load_args(&mut code, &[(3, PRX_MUTEX_ADDR as u32)]);
        call(&mut code, 1);
        load_args(
            &mut code,
            &[
                (3, PRX_SCRATCH_ADDR as u32),
                (4, PRX_THREAD_OPD_ADDR),
                (5, PRX_MUTEX_ADDR as u32),
                (6, 250),
                (7, 0x8000),
                (8, 1),
                (9, 0),
            ],
        );
        call(&mut code, 3);
        code.extend([
            lis(3, (PRX_SCRATCH_ADDR >> 16) as u16),
            ori(3, 3, (PRX_SCRATCH_ADDR & 0xffff) as u16),
            lwz(3, 4, 3), // low 32 bits of the big-endian u64 thread id
        ]);
        load_args(
            &mut code,
            &[(4, (PRX_OUT_ADDR + 0x10) as u32), (11, 48)],
        );
        code.push(SC);
        load_args(&mut code, &[(3, PRX_MUTEX_ADDR as u32)]);
        call(&mut code, 2);
        load_args(&mut code, &[(3, SEM), (4, 0), (11, 92)]);
        code.push(SC);
        load_imm(&mut code, 10, PRX_OUT_ADDR as u32);
        code.push(lwz(3, 0, 10));
        exit_r3(&mut code);
        let thread_pc = 0x10000 + code.len() as u32 * 4;
        // Child: lock blocks until the main unlock, then store 0x99, unlock,
        // post SEM, end with HLE sys_ppu_thread_exit(5). A fallback process
        // exit 0x66 exposes a broken HLE thread exit.
        load_args(&mut code, &[(3, PRX_MUTEX_ADDR as u32)]);
        call(&mut code, 1);
        load_imm(&mut code, 5, PRX_OUT_ADDR as u32);
        code.push(li(6, 0x99));
        code.push(stw(6, 0, 5));
        load_args(&mut code, &[(3, PRX_MUTEX_ADDR as u32)]);
        call(&mut code, 2);
        load_args(&mut code, &[(3, SEM), (4, 1), (11, 94)]);
        code.push(SC);
        code.push(li(3, 5));
        call(&mut code, 4);
        code.extend([li(3, 0x66), li(11, 3), SC]);
        let elf = prx_process_elf(
            &code,
            "sysPrxForUser",
            &[
                NID_SYS_LWMUTEX_CREATE,
                NID_SYS_LWMUTEX_LOCK,
                NID_SYS_LWMUTEX_UNLOCK,
                NID_SYS_PPU_THREAD_CREATE,
                NID_SYS_PPU_THREAD_EXIT,
            ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u32(PRX_ATTR_ADDR, 1).unwrap(); // FIFO
        cpu.memory
            .write_u32(PRX_ATTR_ADDR + 4, 0x20)
            .unwrap(); // not recursive
        cpu.memory
            .write_u32(PRX_THREAD_OPD_ADDR as u64, thread_pc)
            .unwrap();
        cpu.memory
            .write_u32(PRX_THREAD_OPD_ADDR as u64 + 4, PRX_DATA_BASE)
            .unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x99));
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 0x99);
        assert_eq!(cpu.memory.read_u64(PRX_SCRATCH_ADDR).unwrap(), 2);
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR + 0x10).unwrap(), 250);
    }

    #[test]
    fn hle_cell_sysutil_register_callback_stores_and_overwrites_slots() {
        let mut code = Vec::new();
        for &(slot, func, userdata) in &[
            (0u32, 0x0112_ba48u32, 0x4000_3b10u32),
            (1, 0x011a_0000, 0),
            (2, 0x011a_1000, 0x11f00),
            (3, 0x011a_2000, 0x11f08),
            (2, 0x011a_3000, 0x11f10),
        ] {
            load_args(&mut code, &[(3, slot), (4, func), (5, userdata)]);
            call_import(&mut code, 0);
        }
        // High 32 bits in r4/r5 must not be stored: guest pointers are 32-bit.
        load_imm(&mut code, 3, 1);
        push_load_i64(&mut code, 4, 0x7abc_def0_011a_0000);
        push_load_i64(&mut code, 5, 0x1234_5678_0001_1f00);
        call_import(&mut code, 0);
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellSysutil",
            &[NID_CELL_SYSUTIL_REGISTER_CALLBACK],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        assert!(cpu.sysutil_callbacks.iter().all(Option::is_none));
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(
            cpu.sysutil_callbacks,
            [
                Some((0x0112_ba48, 0x4000_3b10)),
                Some((0x011a_0000, 0x0001_1f00)),
                Some((0x011a_3000, 0x11f10)),
                Some((0x011a_2000, 0x11f08)),
            ]
        );
    }

    #[test]
    fn hle_cell_sysutil_register_callback_rejects_slots_above_three() {
        for slot in [4u32, 5, 0xffff_ffff] {
            let mut code = Vec::new();
            load_args(
                &mut code,
                &[(3, 0), (4, 0x0112_ba48), (5, 0x4000_3b10)],
            );
            call_import(&mut code, 0);
            load_args(&mut code, &[(3, slot), (4, 0x011a_0000), (5, 0x11f00)]);
            call_import(&mut code, 0);
            exit_r3(&mut code);
            let elf = prx_process_elf(
                &code,
                "cellSysutil",
                &[NID_CELL_SYSUTIL_REGISTER_CALLBACK],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.run(2000).unwrap();
            assert_eq!(
                cpu.lv2.exit_code,
                Some(0x8002_b102u32 as i32),
                "slot {slot:#x}"
            );
            assert_eq!(
                cpu.sysutil_callbacks,
                [
                    Some((0x0112_ba48, 0x4000_3b10)),
                    None,
                    None,
                    None,
                ],
                "slot {slot:#x} changed the callback registry"
            );
        }
    }

    #[test]
    fn hle_cell_video_out_get_state_writes_modeled_primary_state() {
        let mut code = Vec::new();
        // Low 32 bits carry videoOut/deviceIndex/pointer; high bits are ignored.
        push_load_i64(&mut code, 3, 0x7abc_def0_0000_0000); // primary
        push_load_i64(&mut code, 4, 0x7abc_def0_0000_0000); // device 0
        push_load_i64(&mut code, 5, 0x7abc_def0_0001_1f00); // PRX_OUT_ADDR
        call_import(&mut code, 0);
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellSysutil",
            &[NID_CELL_SYSUTIL_VIDEO_OUT_GET_STATE],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_bytes(PRX_OUT_ADDR, &[0xaa; 24]).unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        let state = cpu.memory.read_bytes(PRX_OUT_ADDR, 16).unwrap();
        assert_eq!(
            state,
            [
                0x00, // state: enabled
                0x01, // colorSpace: RGB
                0, 0, 0, 0, 0, 0, // reserved
                0x02, // resolutionId: 720
                0x01, // scanMode: progressive
                0x00, // conversion: none
                0x02, // aspect: 16:9
                0, 0, // reserved
                0x00, 0x01, // refreshRates: 59.94 Hz (big-endian u16)
            ],
            "modeled primary CellVideoOutState"
        );
        // Only the 16-byte state is written.
        assert_eq!(
            cpu.memory.read_bytes(PRX_OUT_ADDR + 16, 8).unwrap(),
            [0xaa; 8]
        );
    }

    #[test]
    fn hle_cell_video_out_get_state_validates_parameters() {
        // (videoOut, deviceIndex, state pointer) -> expected r3. Error paths
        // must not write the state or any other guest memory.
        let cases = [
            (0u32, 0u32, 0u32, 0x8002_b222u32), // null state checked first
            (9, 0, 0, 0x8002_b222),             // null state wins over bad videoOut
            (0, 1, PRX_OUT_ADDR as u32, 0x8002_b224), // no second primary device
            (0, 0xffff_ffff, PRX_OUT_ADDR as u32, 0x8002_b224),
            (1, 0, PRX_OUT_ADDR as u32, 0x8002_b224), // secondary has zero devices
            (2, 0, PRX_OUT_ADDR as u32, 0x8002_b225), // unsupported videoOut
            (0xffff_ffff, 0, PRX_OUT_ADDR as u32, 0x8002_b225),
        ];
        for (video_out, device_index, state_ptr, expected) in cases {
            let mut code = Vec::new();
            load_args(
                &mut code,
                &[(3, video_out), (4, device_index), (5, state_ptr)],
            );
            call_import(&mut code, 0);
            exit_r3(&mut code);
            let elf = prx_process_elf(
                &code,
                "cellSysutil",
                &[NID_CELL_SYSUTIL_VIDEO_OUT_GET_STATE],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            let sentinel = [0x5a; 24];
            cpu.memory.write_bytes(PRX_OUT_ADDR, &sentinel).unwrap();
            cpu.run(2000).unwrap();
            assert_eq!(
                cpu.lv2.exit_code,
                Some(expected as i32),
                "videoOut={video_out:#x} deviceIndex={device_index:#x} state={state_ptr:#x}"
            );
            assert_eq!(
                cpu.memory.read_bytes(PRX_OUT_ADDR, 24).unwrap(),
                sentinel,
                "error path wrote guest memory for videoOut={video_out:#x} deviceIndex={device_index:#x}"
            );
        }
    }

    #[test]
    fn hle_cell_video_out_get_state_unmapped_state_fails_loudly() {
        for (state_ptr, expected, mapped_prefix) in [
            (0x2000_0000u32, "0x20000000", false),
            (PRX_OUT_ADDR as u32 + 0xf8, "0x11ff8", true),
        ] {
            let mut code = Vec::new();
            load_args(&mut code, &[(3, 0), (4, 0), (5, state_ptr)]);
            call_import(&mut code, 0);
            exit_r3(&mut code);
            let elf = prx_process_elf(
                &code,
                "cellSysutil",
                &[NID_CELL_SYSUTIL_VIDEO_OUT_GET_STATE],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            if mapped_prefix {
                // The first 8 bytes are mapped; the last 8 bytes cross into
                // the unmapped page at 0x12000.
                assert!(cpu.memory.is_mapped(u64::from(state_ptr)));
                assert!(!cpu.memory.is_mapped(u64::from(state_ptr) + 8));
                cpu.memory
                    .write_bytes(u64::from(state_ptr), &[0xAA; 8])
                    .unwrap();
            }
            let err = cpu.run(2000).unwrap_err();
            assert!(matches!(err, Error::Execution(_)), "{err}");
            let msg = err.to_string();
            assert!(msg.contains("cellVideoOutGetState"), "{msg}");
            assert!(msg.contains(expected), "{msg}");
            assert!(msg.contains("is not mapped"), "{msg}");
            assert_eq!(cpu.lv2.exit_code, None);
            if mapped_prefix {
                assert_eq!(
                    cpu.memory.read_bytes(u64::from(state_ptr), 8).unwrap(),
                    [0xAA; 8],
                    "cross-page unmapped range wrote mapped bytes"
                );
            }
        }
    }

    #[test]
    fn hle_cell_video_out_get_resolution_writes_modeled_resolution() {
        let mut code = Vec::new();
        // Low 32 bits carry resolutionId/pointer; high bits are ignored.
        push_load_i64(&mut code, 3, 0x7abc_def0_0000_0002); // 720
        push_load_i64(&mut code, 4, 0x7abc_def0_0001_1f00); // PRX_OUT_ADDR
        load_args(
            &mut code,
            &[(5, 0xdead_beef), (6, 0x011d_6040), (7, 0xffff_ffff)],
        );
        call_import(&mut code, 0);
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellSysutil",
            &[NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_bytes(PRX_OUT_ADDR, &[0xaa; 8]).unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(
            cpu.memory.read_bytes(PRX_OUT_ADDR, 4).unwrap(),
            [0x05, 0x00, 0x02, 0xd0],
            "720p CellVideoOutResolution: 1280x720 as big-endian u16 width/height"
        );
        // Only the 4-byte resolution is written.
        assert_eq!(
            cpu.memory.read_bytes(PRX_OUT_ADDR + 4, 4).unwrap(),
            [0xaa; 4]
        );
    }

    #[test]
    fn hle_cell_video_out_get_resolution_maps_supported_ids() {
        let cases: [(u32, u16, u16); 23] = [
            (1, 0x780, 0x438),    // 1080
            (2, 0x500, 0x2d0),    // 720
            (4, 0x2d0, 0x1e0),    // 480
            (5, 0x2d0, 0x240),    // 576
            (0x0a, 0x640, 0x438), // 1600x1080
            (0x0b, 0x5a0, 0x438), // 1440x1080
            (0x0c, 0x500, 0x438), // 1280x1080
            (0x0d, 0x3c0, 0x438), // 960x1080
            (0x64, 0x550, 0x300),
            (0x81, 0x500, 0x5be), // 720 3D frame packing
            (0x82, 0x780, 0x438),
            (0x83, 0x780, 0x89d),
            (0x88, 0x400, 0x5be), // 1024x720 3D frame packing
            (0x89, 0x3c0, 0x5be), // 960x720 3D frame packing
            (0x8a, 0x320, 0x5be), // 800x720 3D frame packing
            (0x8b, 0x280, 0x5be), // 640x720 3D frame packing
            (0x91, 0x500, 0x5be), // 720 dualview frame packing
            (0x92, 0x780, 0x438),
            (0x98, 0x400, 0x5be), // 1024x720 dualview frame packing
            (0x99, 0x3c0, 0x5be), // 960x720 dualview frame packing
            (0x9a, 0x320, 0x5be), // 800x720 dualview frame packing
            (0x9b, 0x280, 0x5be), // 640x720 dualview frame packing
            (0xa1, 0x780, 0x438),
        ];
        for (resolution_id, width, height) in cases {
            let mut code = Vec::new();
            load_args(
                &mut code,
                &[(3, resolution_id), (4, PRX_OUT_ADDR as u32)],
            );
            call_import(&mut code, 0);
            exit_r3(&mut code);
            let elf = prx_process_elf(
                &code,
                "cellSysutil",
                &[NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.run(2000).unwrap();
            assert_eq!(
                cpu.lv2.exit_code,
                Some(0),
                "resolutionId {resolution_id:#x}"
            );
            let mut expected = [0u8; 4];
            expected[0..2].copy_from_slice(&width.to_be_bytes());
            expected[2..4].copy_from_slice(&height.to_be_bytes());
            assert_eq!(
                cpu.memory.read_bytes(PRX_OUT_ADDR, 4).unwrap(),
                expected,
                "resolutionId {resolution_id:#x}"
            );
        }
    }

    #[test]
    fn hle_cell_video_out_get_resolution_validates_parameters() {
        // (resolutionId, resolution pointer) -> ILLEGAL_PARAMETER; error paths
        // must not write the resolution or any other guest memory.
        let cases = [
            (2u32, 0u32), // null output checked first
            (0, 0),       // undefined resolution ID with null output
            (0xffff_ffff, 0),
            (0, PRX_OUT_ADDR as u32), // undefined resolution ID
            (3, PRX_OUT_ADDR as u32),
            (0x63, PRX_OUT_ADDR as u32),
            (0x80, PRX_OUT_ADDR as u32),
            (0x9c, PRX_OUT_ADDR as u32),
            (0xffff_ffff, PRX_OUT_ADDR as u32),
            // An unknown ID returns ILLEGAL_PARAMETER even for an unmapped
            // pointer: RPCS3 does not dereference the output on lookup failure.
            (0, 0x2000_0000),
        ];
        for (resolution_id, resolution_ptr) in cases {
            let mut code = Vec::new();
            load_args(
                &mut code,
                &[(3, resolution_id), (4, resolution_ptr)],
            );
            call_import(&mut code, 0);
            exit_r3(&mut code);
            let elf = prx_process_elf(
                &code,
                "cellSysutil",
                &[NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.memory.write_bytes(PRX_OUT_ADDR, &[0x5a; 8]).unwrap();
            cpu.run(2000).unwrap();
            assert_eq!(
                cpu.lv2.exit_code,
                Some(0x8002_b222u32 as i32),
                "resolutionId={resolution_id:#x} resolution_ptr={resolution_ptr:#x}"
            );
            assert_eq!(
                cpu.memory.read_bytes(PRX_OUT_ADDR, 8).unwrap(),
                [0x5a; 8],
                "error path wrote guest memory for resolutionId={resolution_id:#x} resolution_ptr={resolution_ptr:#x}"
            );
        }
    }

    #[test]
    fn hle_cell_video_out_get_resolution_unmapped_resolution_fails_loudly() {
        for (resolution_ptr, expected, mapped_prefix) in [
            (0x2000_0000u32, "0x20000000", false),
            (PRX_OUT_ADDR as u32 + 0xfe, "0x11ffe", true),
        ] {
            let mut code = Vec::new();
            load_args(&mut code, &[(3, 2), (4, resolution_ptr)]);
            call_import(&mut code, 0);
            exit_r3(&mut code);
            let elf = prx_process_elf(
                &code,
                "cellSysutil",
                &[NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            if mapped_prefix {
                // The first 2 bytes are mapped; the last 2 bytes cross into
                // the unmapped page at 0x12000.
                assert!(cpu.memory.is_mapped(u64::from(resolution_ptr)));
                assert!(!cpu.memory.is_mapped(u64::from(resolution_ptr) + 2));
                cpu.memory
                    .write_bytes(u64::from(resolution_ptr), &[0xaa, 0xbb])
                    .unwrap();
            }
            let err = cpu.run(2000).unwrap_err();
            assert!(matches!(err, Error::Execution(_)), "{err}");
            let msg = err.to_string();
            assert!(msg.contains("cellVideoOutGetResolution"), "{msg}");
            assert!(msg.contains(expected), "{msg}");
            assert!(msg.contains("is not mapped"), "{msg}");
            assert_eq!(cpu.lv2.exit_code, None);
            if mapped_prefix {
                assert_eq!(
                    cpu.memory.read_bytes(u64::from(resolution_ptr), 2).unwrap(),
                    [0xaa, 0xbb],
                    "cross-page unmapped range wrote mapped bytes"
                );
            }
        }
    }

    #[test]
    fn hle_cell_video_out_get_resolution_availability_accepts_modeled_primary_mode() {
        // Real EBOOT call shape with garbage high bits in r3-r7: primary,
        // resolutionId 720, aspect 16:9, option 0 -> boolean 1.
        let cases = [
            (0u64, 2u64, 2u64, 0u64, 0u64), // real call, option 0
            (0, 2, 2, 0xffff_ffff, 0),      // option ignored
            (0, 2, 0, 0, 0x7fff_ffff),      // aspect AUTO accepted
        ];
        for (video_out, resolution_id, aspect, option, high) in cases {
            let mut code = Vec::new();
            push_load_i64(&mut code, 3, ((high << 32) | video_out) as i64);
            push_load_i64(&mut code, 4, ((0x7abc_def0u64 << 32) | resolution_id) as i64);
            push_load_i64(&mut code, 5, ((0x1234_5678u64 << 32) | aspect) as i64);
            push_load_i64(&mut code, 6, ((0x0fed_cba9u64 << 32) | option) as i64);
            load_args(&mut code, &[(7, 0xdead_beef)]);
            call_import(&mut code, 0);
            exit_r3(&mut code);
            let elf = prx_process_elf(
                &code,
                "cellSysutil",
                &[NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION_AVAILABILITY],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.run(2000).unwrap();
            assert_eq!(
                cpu.lv2.exit_code,
                Some(1),
                "videoOut={video_out:#x} resolutionId={resolution_id:#x} aspect={aspect:#x} option={option:#x}"
            );
        }
    }

    #[test]
    fn hle_cell_video_out_get_resolution_availability_rejects_unavailable_modes() {
        // (videoOut, resolutionId, aspect) -> boolean 0 through r3.
        let cases = [
            (0u32, 1u32, 2u32), // all other RPCS3 table IDs are unavailable
            (0, 4, 2),
            (0, 5, 2),
            (0, 0x0a, 2),
            (0, 0x0b, 2),
            (0, 0x0c, 2),
            (0, 0x0d, 2),
            (0, 0x64, 2),
            (0, 0x81, 2), // 720 3D frame packing: stereo disabled
            (0, 0x82, 2),
            (0, 0x83, 2),
            (0, 0x88, 2),
            (0, 0x89, 2),
            (0, 0x8a, 2),
            (0, 0x8b, 2),
            (0, 0x91, 2), // 720 dualview frame packing: stereo disabled
            (0, 0x92, 2),
            (0, 0x98, 2),
            (0, 0x99, 2),
            (0, 0x9a, 2),
            (0, 0x9b, 2),
            (0, 0xa1, 2),
            (0, 0, 2), // undefined resolution IDs
            (0, 3, 2),
            (0, 0xffff_ffff, 2),
            (0, 2, 1), // 4:3 aspect does not match the modeled 16:9 aspect
            (0, 2, 3), // unknown aspect
            (0, 2, 0xffff_ffff),
            (1, 2, 2), // secondary output has no available modes
            (1, 1, 1),
            (1, 0xffff_ffff, 0xffff_ffff),
        ];
        for (video_out, resolution_id, aspect) in cases {
            let mut code = Vec::new();
            load_args(
                &mut code,
                &[
                    (3, video_out),
                    (4, resolution_id),
                    (5, aspect),
                    (6, 0x1234),
                ],
            );
            call_import(&mut code, 0);
            exit_r3(&mut code);
            let elf = prx_process_elf(
                &code,
                "cellSysutil",
                &[NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION_AVAILABILITY],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.run(2000).unwrap();
            assert_eq!(
                cpu.lv2.exit_code,
                Some(0),
                "videoOut={video_out:#x} resolutionId={resolution_id:#x} aspect={aspect:#x}"
            );
        }
    }

    #[test]
    fn hle_cell_video_out_get_resolution_availability_rejects_unsupported_video_out() {
        assert_eq!(
            crate::imports::nid_name(
                crate::imports::CELL_SYSUTIL,
                NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION_AVAILABILITY
            ),
            Some("cellVideoOutGetResolutionAvailability")
        );
        let cases = [(2u32, 0u32, 1u32), (2, 2, 2), (0xffff_ffff, 2, 2)];
        for (video_out, resolution_id, aspect) in cases {
            let mut code = Vec::new();
            // Invalid videoOut must win over aspect/resolution values.
            load_args(
                &mut code,
                &[(3, video_out), (4, resolution_id), (5, aspect), (6, 0)],
            );
            call_import(&mut code, 0);
            exit_r3(&mut code);
            let elf = prx_process_elf(
                &code,
                "cellSysutil",
                &[NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION_AVAILABILITY],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.run(2000).unwrap();
            assert_eq!(
                cpu.lv2.exit_code,
                Some(0x8002_b225u32 as i32),
                "videoOut={video_out:#x} resolutionId={resolution_id:#x} aspect={aspect:#x}"
            );
        }
    }

    fn video_out_config_bytes(
        resolution_id: u8,
        format: u8,
        aspect: u8,
        pitch: u32,
    ) -> [u8; 16] {
        let mut config = [0u8; 16];
        config[0] = resolution_id;
        config[1] = format;
        config[2] = aspect;
        config[12..16].copy_from_slice(&pitch.to_be_bytes());
        config
    }

    #[test]
    fn hle_cell_video_out_configure_records_config_and_updates_state() {
        assert_eq!(
            crate::imports::nid_name(
                crate::imports::CELL_SYSUTIL,
                NID_CELL_SYSUTIL_VIDEO_OUT_CONFIGURE
            ),
            Some("cellVideoOutConfigure")
        );
        assert_eq!(
            crate::imports::nid_name(
                crate::imports::CELL_GCM_SYS,
                NID_CELL_GCM_ADDRESS_TO_OFFSET
            ),
            Some("cellGcmAddressToOffset")
        );
        // (videoOut, resolutionId, format, aspect, pitch, resolved aspect).
        // videoOut, option and waitForEvent are ignored; the low 32 bits of
        // r3-r6 are used and garbage high bits are ignored.
        let cases = [
            (0x0000_0000u32, 1u8, 1u8, 0u8, 0x1e00u32, 2u8),
            (0xdead_beefu32, 4, 2, 1, 0x0b40, 1),
        ];
        for (video_out, resolution_id, format, aspect, pitch, resolved_aspect) in cases {
            let config_addr = PRX_OUT_ADDR;
            let result_addr = PRX_OUT_ADDR + 0x30;
            let state_addr = PRX_OUT_ADDR + 0x40;
            let mut code = Vec::new();
            push_load_i64(
                &mut code,
                3,
                (0x7abc_def0_0000_0000u64 | u64::from(video_out)) as i64,
            );
            push_load_i64(
                &mut code,
                4,
                (0x7abc_def0_0000_0000u64 | config_addr) as i64,
            );
            load_args(&mut code, &[(5, 0xdead_beef), (6, 0xffff_ffff)]);
            call_import(&mut code, 0); // cellVideoOutConfigure
            load_imm(&mut code, 10, result_addr as u32);
            code.push(stw(3, 0, 10));
            load_args(&mut code, &[(3, 0), (4, 0), (5, state_addr as u32)]);
            call_import(&mut code, 1); // cellVideoOutGetState
            exit_r3(&mut code);
            let elf = prx_process_elf(
                &code,
                "cellSysutil",
                &[
                    NID_CELL_SYSUTIL_VIDEO_OUT_CONFIGURE,
                    NID_CELL_SYSUTIL_VIDEO_OUT_GET_STATE,
                ],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            let config = video_out_config_bytes(resolution_id, format, aspect, pitch);
            cpu.memory.write_bytes(config_addr, &config).unwrap();
            cpu.memory.write_bytes(state_addr, &[0xaa; 24]).unwrap();
            cpu.requested_vsync = false;
            cpu.run(2000).unwrap();
            assert_eq!(
                cpu.lv2.exit_code,
                Some(0),
                "videoOut={video_out:#x} resolutionId={resolution_id:#x}"
            );
            assert_eq!(
                cpu.memory.read_u32(result_addr).unwrap(),
                0,
                "configure return value for resolutionId={resolution_id:#x}"
            );
            assert!(cpu.requested_vsync);
            assert_eq!(
                cpu.video_out_config,
                Some(CellVideoOutConfig {
                    resolution_id,
                    format,
                    aspect: resolved_aspect,
                    pitch,
                })
            );
            assert_eq!(
                cpu.memory.read_bytes(state_addr, 16).unwrap(),
                [
                    0x00, 0x01, 0, 0, 0, 0, 0, 0, // enabled, RGB, reserved
                    resolution_id, 0x01, 0x00, resolved_aspect,
                    0, 0, 0x00, 0x01, // reserved, 59.94 Hz
                ],
                "state after configure resolutionId={resolution_id:#x} aspect={aspect:#x}"
            );
            assert_eq!(
                cpu.memory.read_bytes(state_addr + 16, 4).unwrap(),
                [0xaa; 4]
            );
        }
    }

    #[test]
    fn hle_cell_video_out_configure_accepts_normal_modes_and_resolves_aspects() {
        for resolution_id in [1u8, 2, 4, 5, 0x0a, 0x0b, 0x0c, 0x0d, 0x64] {
            let mut code = Vec::new();
            load_args(
                &mut code,
                &[(3, 0), (4, PRX_OUT_ADDR as u32), (5, 0), (6, 0)],
            );
            call_import(&mut code, 0);
            exit_r3(&mut code);
            let elf = prx_process_elf(
                &code,
                "cellSysutil",
                &[NID_CELL_SYSUTIL_VIDEO_OUT_CONFIGURE],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            let config = video_out_config_bytes(resolution_id, 0, 2, 0x100);
            cpu.memory.write_bytes(PRX_OUT_ADDR, &config).unwrap();
            cpu.run(2000).unwrap();
            assert_eq!(
                cpu.lv2.exit_code,
                Some(0),
                "resolutionId={resolution_id:#x}"
            );
            assert_eq!(
                cpu.video_out_config,
                Some(CellVideoOutConfig {
                    resolution_id,
                    format: 0,
                    aspect: 2,
                    pitch: 0x100,
                }),
                "resolutionId={resolution_id:#x}"
            );
            assert!(cpu.requested_vsync);
        }

        // AUTO (0), 16:9 (2) and unknown aspects resolve to the modeled 16:9
        // aspect; 4:3 (1) stays 4:3.
        for (aspect, resolved_aspect) in [(0u8, 2u8), (1, 1), (2, 2), (3, 2)] {
            let mut code = Vec::new();
            load_args(
                &mut code,
                &[(3, 0), (4, PRX_OUT_ADDR as u32), (5, 0), (6, 0)],
            );
            call_import(&mut code, 0);
            exit_r3(&mut code);
            let elf = prx_process_elf(
                &code,
                "cellSysutil",
                &[NID_CELL_SYSUTIL_VIDEO_OUT_CONFIGURE],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            let config = video_out_config_bytes(2, 0, aspect, 0x1400);
            cpu.memory.write_bytes(PRX_OUT_ADDR, &config).unwrap();
            cpu.run(2000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(0), "aspect={aspect:#x}");
            let recorded = cpu.video_out_config.unwrap();
            assert_eq!(recorded.aspect, resolved_aspect, "aspect={aspect:#x}");
            assert_eq!(recorded.resolution_id, 2);
            assert_eq!(recorded.pitch, 0x1400);
            assert!(cpu.requested_vsync);
        }
    }

    #[test]
    fn hle_cell_video_out_configure_validates_config_order_and_state() {
        let sentinel = CellVideoOutConfig {
            resolution_id: 2,
            format: 0,
            aspect: 2,
            pitch: 0x1400,
        };
        // Null config returns ILLEGAL_PARAMETER first, without changing state.
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[(3, 0xdead_beef), (4, 0), (5, 0xdead_beef), (6, 1)],
        );
        call_import(&mut code, 0);
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellSysutil",
            &[NID_CELL_SYSUTIL_VIDEO_OUT_CONFIGURE],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.video_out_config = Some(sentinel);
        cpu.requested_vsync = false;
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8002_b222u32 as i32));
        assert_eq!(cpu.video_out_config, Some(sentinel));
        assert!(!cpu.requested_vsync);

        // (resolutionId, aspect, pitch) -> expected r3 error. Check order and
        // that error paths leave the recorded config and VSYNC flag unchanged.
        let cases: [(u8, u8, u32, u32); 22] = [
            (2, 2, 0, 0x8002_b223),       // zero pitch
            (0x92, 2, 0, 0x8002_b223),    // pitch before illegal configuration
            (0, 2, 0, 0x8002_b223),       // pitch before unsupported mode
            (0x92, 2, 0x100, 0x8002_b221),
            (0xa1, 2, 0x100, 0x8002_b221),
            (0, 2, 0x100, 0x8002_b226),   // unknown ID
            (3, 2, 0x100, 0x8002_b226),
            (0x63, 2, 0x100, 0x8002_b226),
            (0x80, 2, 0x100, 0x8002_b226),
            (0x81, 2, 0x100, 0x8002_b226), // stereo disabled
            (0x82, 2, 0x100, 0x8002_b226),
            (0x83, 2, 0x100, 0x8002_b226),
            (0x88, 2, 0x100, 0x8002_b226),
            (0x89, 2, 0x100, 0x8002_b226),
            (0x8a, 2, 0x100, 0x8002_b226),
            (0x8b, 2, 0x100, 0x8002_b226),
            (0x91, 2, 0x100, 0x8002_b226),
            (0x98, 2, 0x100, 0x8002_b226),
            (0x99, 2, 0x100, 0x8002_b226),
            (0x9a, 2, 0x100, 0x8002_b226),
            (0x9b, 2, 0x100, 0x8002_b226),
            (0xff, 2, 0x100, 0x8002_b226),
        ];
        for (resolution_id, aspect, pitch, expected) in cases {
            let mut code = Vec::new();
            load_args(
                &mut code,
                &[(3, 0), (4, PRX_OUT_ADDR as u32), (5, 0), (6, 0)],
            );
            call_import(&mut code, 0);
            exit_r3(&mut code);
            let elf = prx_process_elf(
                &code,
                "cellSysutil",
                &[NID_CELL_SYSUTIL_VIDEO_OUT_CONFIGURE],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            let config = video_out_config_bytes(resolution_id, 0, aspect, pitch);
            cpu.memory.write_bytes(PRX_OUT_ADDR, &config).unwrap();
            cpu.video_out_config = Some(sentinel);
            cpu.requested_vsync = false;
            cpu.run(2000).unwrap();
            assert_eq!(
                cpu.lv2.exit_code,
                Some(expected as i32),
                "resolutionId={resolution_id:#x} pitch={pitch:#x}"
            );
            assert_eq!(
                cpu.video_out_config,
                Some(sentinel),
                "error path changed config for resolutionId={resolution_id:#x}"
            );
            assert!(!cpu.requested_vsync);
        }
    }

    #[test]
    fn hle_cell_video_out_configure_unmapped_config_fails_loudly() {
        for (config_ptr, expected, mapped_prefix) in [
            (0x2000_0000u32, "0x20000000", false),
            (PRX_OUT_ADDR as u32 + 0xf8, "0x11ff8", true),
        ] {
            let mut code = Vec::new();
            load_args(
                &mut code,
                &[(3, 0), (4, config_ptr), (5, 0), (6, 0)],
            );
            call_import(&mut code, 0);
            exit_r3(&mut code);
            let elf = prx_process_elf(
                &code,
                "cellSysutil",
                &[NID_CELL_SYSUTIL_VIDEO_OUT_CONFIGURE],
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            if mapped_prefix {
                assert!(cpu.memory.is_mapped(u64::from(config_ptr)));
                assert!(!cpu.memory.is_mapped(u64::from(config_ptr) + 8));
                cpu.memory
                    .write_bytes(u64::from(config_ptr), &[0xAA; 8])
                    .unwrap();
            }
            let err = cpu.run(2000).unwrap_err();
            assert!(matches!(err, Error::Execution(_)), "{err}");
            let msg = err.to_string();
            assert!(msg.contains("cellVideoOutConfigure"), "{msg}");
            assert!(msg.contains(expected), "{msg}");
            assert!(msg.contains("is not mapped"), "{msg}");
            assert_eq!(cpu.lv2.exit_code, None);
            assert_eq!(cpu.video_out_config, None);
            assert!(!cpu.requested_vsync);
            if mapped_prefix {
                assert_eq!(
                    cpu.memory.read_bytes(u64::from(config_ptr), 8).unwrap(),
                    [0xAA; 8],
                    "cross-page unmapped config changed mapped bytes"
                );
            }
        }
    }

    #[test]
    fn hle_cell_gcm_init2_writes_context_and_config() {
        let mut code = Vec::new();
        // High 32 bits of r3 must be ignored: context is a 32-bit pointer.
        push_load_i64(&mut code, 3, 0x7abc_def0_0001_1f00);
        load_args(
            &mut code,
            &[(4, 0x0030_0000), (5, 0), (6, 0), (7, 0)],
        );
        call_import(&mut code, 0);
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellGcmSys",
            &[NID_CELL_GCM_INIT2_X_B70B4AD3],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        assert!(cpu.gcm.is_none());
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));

        // *context points at the dedicated context page.
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 0x6E00_0000);
        // CellGcmContextData: begin/end/current/callback, big-endian.
        assert_eq!(cpu.memory.read_u32(0x6E00_0000).unwrap(), 0xC000_1000);
        assert_eq!(cpu.memory.read_u32(0x6E00_0004).unwrap(), 0xC000_7FFC);
        assert_eq!(cpu.memory.read_u32(0x6E00_0008).unwrap(), 0xC000_1000);
        assert_eq!(cpu.memory.read_u32(0x6E00_000C).unwrap(), 0);
        // Command-buffer pages are mapped and writable, including the last byte
        // of the mapped 4 KiB + cmdSize range; the next page stays unmapped.
        assert!(cpu.memory.is_mapped(0xC000_1000));
        assert!(cpu.memory.is_mapped(0xC000_0000 + 0x30_1000 - 1));
        assert!(!cpu.memory.is_mapped(0xC000_0000 + 0x30_1000));
        cpu.memory.write_u32(0xC000_1000, 0x1234_5678).unwrap();
        assert_eq!(cpu.memory.read_u32(0xC000_1000).unwrap(), 0x1234_5678);

        // The synthetic reports page holds the label slots (zeroed guest
        // memory); the following page stays unmapped.
        assert!(cpu.memory.is_mapped(0x6E00_1000));
        assert_eq!(cpu.memory.read_bytes(0x6E00_1000, 16).unwrap(), [0u8; 16]);
        assert!(!cpu.memory.is_mapped(0x6E00_2000));

        let gcm = cpu.gcm.as_ref().unwrap();
        assert_eq!(gcm.context_addr, 0x6E00_0000);
        assert_eq!(gcm.control_addr, 0x6E00_0040);
        assert_eq!(gcm.label_addr, 0x6E00_1000);
        assert_eq!(
            gcm.config,
            crate::ppc::CellGcmConfig {
                local_address: 0xC000_0000,
                io_address: 0xC000_0000,
                local_size: 0x0F20_0000,
                io_size: 0,
                memory_frequency: 650_000_000,
                core_frequency: 500_000_000,
            }
        );
    }

    #[test]
    fn hle_cell_gcm_init2_validates_pointer_and_rejects_main_memory() {
        let make = |r3: u32, r7: u32| -> Vec<u8> {
            let mut code = Vec::new();
            load_args(&mut code, &[(3, r3), (4, 0x8000), (5, 0), (6, 0), (7, r7)]);
            call_import(&mut code, 0);
            exit_r3(&mut code);
            prx_process_elf(&code, "cellGcmSys", &[NID_CELL_GCM_INIT2_X_B70B4AD3])
        };

        // Null context pointer: CELL_GCM_ERROR_INVALID_VALUE, no state changes.
        let elf = make(0, 0);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8021_0003u32 as i32));
        assert!(cpu.gcm.is_none());
        assert!(!cpu.memory.is_mapped(0x6E00_0000));

        // Misaligned context pointer: CELL_GCM_ERROR_INVALID_ALIGNMENT.
        let elf = make((PRX_OUT_ADDR + 2) as u32, 0);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8021_0004u32 as i32));
        assert!(cpu.gcm.is_none());

        // Unmapped context pointer fails loudly and leaves GCM uninitialized.
        let elf = make(0x2000_0000, 0);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let err = cpu.run(2000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellGcmInit2_xB70B4AD3"), "{msg}");
        assert!(msg.contains("not mapped"), "{msg}");
        assert!(cpu.gcm.is_none());

        // is_main_memory=1 is not implemented and fails loudly without mapping.
        let elf = make(PRX_OUT_ADDR as u32, 1);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let err = cpu.run(2000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellGcmInit2_xB70B4AD3"), "{msg}");
        assert!(msg.contains("is_main_memory"), "{msg}");
        assert!(cpu.gcm.is_none());
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 0);
        assert!(!cpu.memory.is_mapped(0xC000_0000));
    }

    #[test]
    fn hle_cell_gcm_init2_handles_edge_cmd_sizes_sdk_io_and_failures() {
        let make = |r3: u32, cmd: u32, io: u32, r7: u32| -> Vec<u8> {
            let mut code = Vec::new();
            load_args(
                &mut code,
                &[(3, r3), (4, cmd), (5, io), (6, 0x1234), (7, r7)],
            );
            call_import(&mut code, 0);
            exit_r3(&mut code);
            prx_process_elf(&code, "cellGcmSys", &[NID_CELL_GCM_INIT2_X_B70B4AD3])
        };

        // SDK thresholds and the negative-version fallback, plus a small
        // cmdSize falling back to the 32 KiB first segment and nonzero ioSize.
        for (sdk_version, expected_local_size) in [
            (0x0022_0000, 0x0F90_0000),
            (0x0020_0000, 0x0F20_0000),
            (0x0019_0000, 0x0EA0_0000),
            (0x0018_0000, 0x0E80_0000),
            (0, 0x0E00_0000),
            (-1, 0x0E00_0000),
        ] {
            let elf = make(PRX_OUT_ADDR as u32, 0x8000, 0x1000, 0);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.lv2.sdk_version = sdk_version;
            cpu.run(2000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(0), "sdk {sdk_version:#x}");
            assert_eq!(cpu.memory.read_u32(0x6E00_0004).unwrap(), 0xC000_7FFC);
            assert!(cpu.memory.is_mapped(0xC000_0000 + 0x9000 - 1));
            assert!(!cpu.memory.is_mapped(0xC000_0000 + 0x9000));
            let gcm = cpu.gcm.as_ref().unwrap();
            assert_eq!(gcm.config.local_size, expected_local_size);
            assert_eq!(gcm.config.io_size, 0x1000);
        }

        // An already-mapped local-memory page fails loudly before any mapping.
        let elf = make(PRX_OUT_ADDR as u32, 0x8000, 0, 0);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory
            .map_zero(0xC000_2000, crate::ppc::PAGE_SIZE as u64)
            .unwrap();
        let err = cpu.run(2000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellGcmInit2_xB70B4AD3"), "{msg}");
        assert!(msg.contains("local-memory page 0xc0002000 is already mapped"), "{msg}");
        assert!(cpu.gcm.is_none());
        assert!(!cpu.memory.is_mapped(0x6E00_0000));
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 0);

        // An already-mapped context page fails loudly before local memory is mapped.
        let elf = make(PRX_OUT_ADDR as u32, 0x8000, 0, 0);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory
            .map_zero(0x6E00_0000, crate::ppc::PAGE_SIZE as u64)
            .unwrap();
        let err = cpu.run(2000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellGcmInit2_xB70B4AD3"), "{msg}");
        assert!(msg.contains("context page 0x6e000000 is already mapped"), "{msg}");
        assert!(cpu.gcm.is_none());
        assert!(!cpu.memory.is_mapped(0xC000_0000));
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 0);

        // An already-mapped label page fails loudly before any mapping.
        let elf = make(PRX_OUT_ADDR as u32, 0x8000, 0, 0);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory
            .map_zero(0x6E00_1000, crate::ppc::PAGE_SIZE as u64)
            .unwrap();
        let err = cpu.run(2000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellGcmInit2_xB70B4AD3"), "{msg}");
        assert!(msg.contains("label page 0x6e001000 is already mapped"), "{msg}");
        assert!(cpu.gcm.is_none());
        assert!(!cpu.memory.is_mapped(0xC000_0000));
        assert!(!cpu.memory.is_mapped(0x6E00_0000));
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 0);

        // A cmdSize that exceeds the 256 MiB memory budget fails loudly before
        // mapping any page, so no partial local-memory mapping remains.
        let elf = make(PRX_OUT_ADDR as u32, 0xFFFF_F000, 0, 0);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let err = cpu.run(2000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellGcmInit2_xB70B4AD3"), "{msg}");
        assert!(msg.contains("memory limit"), "{msg}");
        assert!(cpu.gcm.is_none());
        assert!(!cpu.memory.is_mapped(0xC000_0000));
        assert!(!cpu.memory.is_mapped(0x6E00_0000));
        assert!(!cpu.memory.is_mapped(0x6E00_1000));
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 0);

        // Near the 256 MiB limit, local memory plus the context page fit but
        // adding the label page exceeds the limit: fails loudly before any
        // page is mapped.
        let probe_elf = make(PRX_OUT_ADDR as u32, 0x8000, 0, 0);
        let (probe_cpu, _) = load_executable(&probe_elf).unwrap();
        let mapped = probe_cpu.memory.mapped_bytes();
        drop(probe_cpu);
        let page = crate::ppc::PAGE_SIZE as u64;
        let budget = crate::ppc::MAX_MEMORY_BYTES - mapped;
        let local_pages = (budget - page) / page;
        assert!(local_pages * page + page <= budget);
        assert!(local_pages * page + 2 * page > budget);
        let cmd_size = (local_pages * page - crate::ppc::CELL_GCM_COMMAND_RESERVE as u64) as u32;
        assert!(cmd_size >= 32 * 1024);
        let elf = make(PRX_OUT_ADDR as u32, cmd_size, 0, 0);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        assert_eq!(cpu.memory.mapped_bytes(), mapped);
        let err = cpu.run(2000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellGcmInit2_xB70B4AD3"), "{msg}");
        assert!(msg.contains("memory limit"), "{msg}");
        assert!(msg.contains("context and label pages"), "{msg}");
        assert!(cpu.gcm.is_none());
        assert_eq!(cpu.memory.mapped_bytes(), mapped);
        assert!(!cpu.memory.is_mapped(0xC000_0000));
        assert!(!cpu.memory.is_mapped(0x6E00_0000));
        assert!(!cpu.memory.is_mapped(0x6E00_1000));
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 0);
    }

    #[test]
    fn hle_cell_gcm_map_ea_io_address_records_pages() {
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[(3, PRX_OUT_ADDR as u32), (4, 0x8000), (5, 0), (6, 0), (7, 0)],
        );
        call_import(&mut code, 0); // cellGcmInit2_xB70B4AD3
        load_args(&mut code, &[(3, 0x4000_0000), (4, 0), (5, 0x0020_0000)]);
        call_import(&mut code, 1); // cellGcmMapEaIoAddress
        load_args(&mut code, &[(3, 0x4020_0000), (4, 0x0030_0000), (5, 0x0010_0000)]);
        call_import(&mut code, 1); // cellGcmMapEaIoAddress
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellGcmSys",
            &[NID_CELL_GCM_INIT2_X_B70B4AD3, NID_CELL_GCM_MAP_EA_IO_ADDRESS],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.map_zero(0x4000_0000, 0x0030_0000).unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));

        let gcm = cpu.gcm.as_ref().unwrap();
        assert_eq!(gcm.ea_to_io.len(), 0xc00);
        assert_eq!(gcm.io_to_ea.len(), 0x200);
        assert_eq!(gcm.ea_to_io[0x400], 0);
        assert_eq!(gcm.ea_to_io[0x401], 1);
        assert_eq!(gcm.ea_to_io[0x402], 3);
        assert_eq!(gcm.ea_to_io[0x403], 0xffff);
        assert_eq!(gcm.io_to_ea[0], 0x400);
        assert_eq!(gcm.io_to_ea[1], 0x401);
        assert_eq!(gcm.io_to_ea[2], 0xffff);
        assert_eq!(gcm.io_to_ea[3], 0x402);
        assert_eq!(gcm.io_to_ea[0x200 - 1], 0xffff);

        // Zero `ea`/`io` are valid when aligned and `size` is nonzero.
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[(3, PRX_OUT_ADDR as u32), (4, 0x8000), (5, 0), (6, 0), (7, 0)],
        );
        call_import(&mut code, 0); // cellGcmInit2_xB70B4AD3
        load_args(&mut code, &[(3, 0), (4, 0), (5, 0x0010_0000)]);
        call_import(&mut code, 1); // cellGcmMapEaIoAddress
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellGcmSys",
            &[NID_CELL_GCM_INIT2_X_B70B4AD3, NID_CELL_GCM_MAP_EA_IO_ADDRESS],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.map_zero(0, 0x0010_0000).unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        let gcm = cpu.gcm.as_ref().unwrap();
        assert_eq!(gcm.ea_to_io[0], 0);
        assert_eq!(gcm.io_to_ea[0], 0);
        assert_eq!(gcm.ea_to_io[1], 0xffff);
    }

    #[test]
    fn hle_cell_gcm_map_ea_io_address_validates_args_and_rejects_overlap() {
        let make_init_map = |ea: u32, io: u32, size: u32| -> Vec<u8> {
            let mut code = Vec::new();
            load_args(
                &mut code,
                &[(3, PRX_OUT_ADDR as u32), (4, 0x8000), (5, 0), (6, 0), (7, 0)],
            );
            call_import(&mut code, 0);
            load_args(&mut code, &[(3, ea), (4, io), (5, size)]);
            call_import(&mut code, 1);
            exit_r3(&mut code);
            prx_process_elf(
                &code,
                "cellGcmSys",
                &[NID_CELL_GCM_INIT2_X_B70B4AD3, NID_CELL_GCM_MAP_EA_IO_ADDRESS],
            )
        };

        // Mapping before GCM init returns CELL_GCM_ERROR_FAILURE.
        let mut code = Vec::new();
        load_args(&mut code, &[(3, 0x4000_0000), (4, 0), (5, 0x0010_0000)]);
        call_import(&mut code, 0);
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "cellGcmSys", &[NID_CELL_GCM_MAP_EA_IO_ADDRESS]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8021_00ffu32 as i32));
        assert!(cpu.gcm.is_none());

        // Zero size and misaligned ea/io/size return CELL_GCM_ERROR_FAILURE.
        for (ea, io, size) in [
            (0x4000_0000, 0, 0),
            (0x4000_1000, 0, 0x0010_0000),
            (0x4000_0000, 0x1000, 0x0010_0000),
            (0x4000_0000, 0, 0x0010_1000),
        ] {
            let elf = make_init_map(ea, io, size);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.memory.map_zero(0x4000_0000, 0x0020_0000).unwrap();
            cpu.run(2000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(0x8021_00ffu32 as i32));
            let gcm = cpu.gcm.as_ref().unwrap();
            assert_eq!(gcm.ea_to_io[0x400], 0xffff);
            assert_eq!(gcm.io_to_ea[0], 0xffff);
        }

        // Range violations return CELL_EINVAL without recording a mapping.
        for (ea, io, size) in [
            (0x4000_0000, 0x0ff0_0000, 0x0020_0000), // io + size > 256 MiB
            (0x4000_0000, 0, 0x2010_0000),            // size > 512 MiB
            (0x4100_0000, 0, 0x0010_0000),            // EA range not mapped
            (0xc000_0000, 0, 0x0010_0000),            // EA page past 0xC00 table
            (0xfff0_0000, 0, 0x0010_0000),            // ea + size overflows 32 bits
        ] {
            let elf = make_init_map(ea, io, size);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.memory.map_zero(0x4000_0000, 0x0020_0000).unwrap();
            cpu.run(2000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(0x8001_0002u32 as i32));
            let gcm = cpu.gcm.as_ref().unwrap();
            assert_eq!(gcm.ea_to_io[0x400], 0xffff);
            assert_eq!(gcm.io_to_ea[0], 0xffff);
        }

        // Overlapping/duplicate remapping fails loudly before state changes.
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[(3, PRX_OUT_ADDR as u32), (4, 0x8000), (5, 0), (6, 0), (7, 0)],
        );
        call_import(&mut code, 0);
        load_args(&mut code, &[(3, 0x4000_0000), (4, 0), (5, 0x0020_0000)]);
        call_import(&mut code, 1);
        load_args(&mut code, &[(3, 0x4000_0000), (4, 0x0010_0000), (5, 0x0010_0000)]);
        call_import(&mut code, 1);
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellGcmSys",
            &[NID_CELL_GCM_INIT2_X_B70B4AD3, NID_CELL_GCM_MAP_EA_IO_ADDRESS],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.map_zero(0x4000_0000, 0x0030_0000).unwrap();
        let err = cpu.run(2000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellGcmMapEaIoAddress"), "{msg}");
        assert!(msg.contains("overlapping remap is not implemented"), "{msg}");
        let gcm = cpu.gcm.as_ref().unwrap();
        assert_eq!(gcm.ea_to_io[0x400], 0);
        assert_eq!(gcm.ea_to_io[0x401], 1);
        assert_eq!(gcm.io_to_ea[0x10], 0xffff);

        // IO-only collision with free EA pages also fails loudly before state changes.
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[(3, PRX_OUT_ADDR as u32), (4, 0x8000), (5, 0), (6, 0), (7, 0)],
        );
        call_import(&mut code, 0); // cellGcmInit2_xB70B4AD3
        load_args(&mut code, &[(3, 0x4000_0000), (4, 0), (5, 0x0020_0000)]);
        call_import(&mut code, 1); // cellGcmMapEaIoAddress
        load_args(&mut code, &[(3, 0x4020_0000), (4, 0), (5, 0x0010_0000)]);
        call_import(&mut code, 1); // cellGcmMapEaIoAddress
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellGcmSys",
            &[NID_CELL_GCM_INIT2_X_B70B4AD3, NID_CELL_GCM_MAP_EA_IO_ADDRESS],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.map_zero(0x4000_0000, 0x0030_0000).unwrap();
        let err = cpu.run(2000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("overlapping remap is not implemented"), "{msg}");
        let gcm = cpu.gcm.as_ref().unwrap();
        assert_eq!(gcm.ea_to_io[0x402], 0xffff);
        assert_eq!(gcm.io_to_ea[0], 0x400);
        assert_eq!(gcm.io_to_ea[0x10], 0xffff);
    }

    #[test]
    fn hle_cell_gcm_get_configuration_writes_config_after_init() {
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, PRX_OUT_ADDR as u32),
                (4, 0x8000),
                (5, 0x0040_0000),
                (6, 0),
                (7, 0),
            ],
        );
        call_import(&mut code, 0); // cellGcmInit2_xB70B4AD3
        // High 32 bits of r3 are ignored; low 32 bits are the output pointer.
        push_load_i64(&mut code, 3, 0x7abc_def0_0001_1f00);
        load_args(
            &mut code,
            &[
                (4, 0xffff_ffff),
                (5, 0xffff_ffff),
                (6, 0xffff_ffff),
                (7, 0xffff_ffff),
            ],
        );
        call_import(&mut code, 1); // cellGcmGetConfiguration
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellGcmSys",
            &[
                NID_CELL_GCM_INIT2_X_B70B4AD3,
                NID_CELL_GCM_GET_CONFIGURATION,
            ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.lv2.sdk_version = 0x0022_0000;
        let mut sentinel = [0u8; 32];
        sentinel.fill(0xaa);
        cpu.memory.write_bytes(PRX_OUT_ADDR, &sentinel).unwrap();
        cpu.run(2000).unwrap();
        // exit takes the low 32 bits of r3, so the unchanged r3 is observed.
        assert_eq!(cpu.lv2.exit_code, Some(PRX_OUT_ADDR as i32));

        let mut expected = [0u8; 24];
        for (i, field) in [
            0xC000_0000u32,
            0xC000_0000,
            0x0F90_0000,
            0x0040_0000,
            650_000_000,
            500_000_000,
        ]
        .into_iter()
        .enumerate()
        {
            expected[i * 4..i * 4 + 4].copy_from_slice(&field.to_be_bytes());
        }
        assert_eq!(cpu.memory.read_bytes(PRX_OUT_ADDR, 24).unwrap(), expected);
        // Only the 24 config bytes are written.
        assert_eq!(
            cpu.memory.read_bytes(PRX_OUT_ADDR + 24, 8).unwrap(),
            [0xaa; 8]
        );
        let gcm = cpu.gcm.as_ref().unwrap();
        assert_eq!(gcm.config.local_size, 0x0F90_0000);
        assert_eq!(gcm.config.io_size, 0x0040_0000);
        assert_eq!(gcm.context_addr, 0x6E00_0000);
    }

    #[test]
    fn hle_cell_gcm_get_configuration_handles_uninitialized_and_invalid_pointers() {
        // Before GCM init the call is a no-op and leaves memory untouched.
        let mut code = Vec::new();
        load_args(&mut code, &[(3, PRX_OUT_ADDR as u32)]);
        call_import(&mut code, 0); // cellGcmGetConfiguration
        load_args(&mut code, &[(3, 0)]);
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "cellGcmSys", &[NID_CELL_GCM_GET_CONFIGURATION]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let sentinel = [0xaau8; 8];
        cpu.memory.write_bytes(PRX_OUT_ADDR, &sentinel).unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert!(cpu.gcm.is_none());
        assert_eq!(cpu.memory.read_bytes(PRX_OUT_ADDR, 8).unwrap(), sentinel);

        // Before init even null and unmapped pointers are not dereferenced.
        for pointer in [0u32, 0x2000_0000] {
            let mut code = Vec::new();
            load_args(&mut code, &[(3, pointer)]);
            call_import(&mut code, 0);
            load_args(&mut code, &[(3, 0)]);
            exit_r3(&mut code);
            let elf = prx_process_elf(&code, "cellGcmSys", &[NID_CELL_GCM_GET_CONFIGURATION]);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.run(2000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(0));
            assert!(cpu.gcm.is_none());
        }

        let make = |config_ptr: u32| -> Vec<u8> {
            let mut code = Vec::new();
            load_args(
                &mut code,
                &[(3, PRX_OUT_ADDR as u32), (4, 0x8000), (5, 0), (6, 0), (7, 0)],
            );
            call_import(&mut code, 0); // cellGcmInit2_xB70B4AD3
            load_args(&mut code, &[(3, config_ptr)]);
            call_import(&mut code, 1); // cellGcmGetConfiguration
            exit_r3(&mut code);
            prx_process_elf(
                &code,
                "cellGcmSys",
                &[
                    NID_CELL_GCM_INIT2_X_B70B4AD3,
                    NID_CELL_GCM_GET_CONFIGURATION,
                ],
            )
        };

        for (config_ptr, expected) in [
            (0u32, "null"),
            (PRX_OUT_ADDR as u32 + 1, "not 4-byte aligned"),
            (0x2000_0000, "is not mapped"),
        ] {
            let elf = make(config_ptr);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            let err = cpu.run(2000).unwrap_err();
            assert!(matches!(err, Error::Execution(_)), "{err}");
            let msg = err.to_string();
            assert!(msg.contains("cellGcmGetConfiguration"), "{msg}");
            assert!(msg.contains(expected), "{msg}");
            assert!(cpu.gcm.is_some());
        }

        // A 24-byte range that crosses from mapped into unmapped memory fails
        // loudly before writing any byte.
        let crossing = 0x11ff0u64;
        let elf = make(crossing as u32);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        assert!(cpu.memory.is_mapped(crossing));
        assert!(!cpu.memory.is_mapped(0x12000));
        let sentinel = [0xccu8; 16];
        cpu.memory.write_bytes(crossing, &sentinel).unwrap();
        let err = cpu.run(2000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("is not mapped"), "{msg}");
        assert_eq!(cpu.memory.read_bytes(crossing, 16).unwrap(), sentinel);
    }

    #[test]
    fn hle_cell_gcm_get_control_register_returns_initialized_control_address() {
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, PRX_OUT_ADDR as u32),
                (4, 0x8000),
                (5, 0),
                (6, 0),
                (7, 0),
            ],
        );
        call_import(&mut code, 0); // cellGcmInit2_xB70B4AD3
        let control_addr = 0x6E00_0040u32;
        // Save the initialized control words and place a sentinel in `ref`,
        // so the post-run check also proves the getter leaves them untouched.
        load_imm(&mut code, 10, control_addr);
        load_imm(&mut code, 12, PRX_OUT_ADDR as u32);
        code.extend([lwz(4, 0, 10), stw(4, 0, 12)]);
        code.extend([lwz(5, 4, 10), stw(5, 4, 12)]);
        code.extend([lwz(6, 8, 10), stw(6, 8, 12)]);
        load_imm(&mut code, 11, 0x1122_3344);
        code.push(stw(11, 8, 10)); // overwrite ref with the sentinel
        // Garbage in r3 must be replaced by the zero-extended control address.
        push_load_i64(&mut code, 3, 0x7abc_def0_ffff_ffff);
        call_import(&mut code, 1); // cellGcmGetControlRegister
        load_imm(&mut code, 10, (PRX_OUT_ADDR + 0x10) as u32);
        code.push(std(3, 0, 10)); // save the full 64-bit r3
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellGcmSys",
            &[
                NID_CELL_GCM_INIT2_X_B70B4AD3,
                NID_CELL_GCM_GET_CONTROL_REGISTER,
            ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(control_addr as i32));
        assert_eq!(
            cpu.memory.read_u64(PRX_OUT_ADDR + 0x10).unwrap(),
            u64::from(control_addr),
            "full 64-bit r3 must have its high 32 bits cleared"
        );
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR).unwrap(), 0x1000);
        assert_eq!(cpu.memory.read_u32(PRX_OUT_ADDR + 4).unwrap(), 0x1000);
        assert_eq!(
            cpu.memory.read_u32(PRX_OUT_ADDR + 8).unwrap(),
            0xffff_ffff
        );
        assert!(cpu.memory.is_mapped(u64::from(control_addr)));
        assert_eq!(
            cpu.memory.read_bytes(u64::from(control_addr), 12).unwrap(),
            [
                0x00, 0x00, 0x10, 0x00, // put = 0x1000
                0x00, 0x00, 0x10, 0x00, // get = 0x1000
                0x11, 0x22, 0x33, 0x44, // ref sentinel unchanged by getter
            ]
        );
        let gcm = cpu.gcm.as_ref().unwrap();
        assert_eq!(gcm.context_addr, 0x6E00_0000);
        assert_eq!(gcm.control_addr, control_addr);
    }

    #[test]
    fn hle_cell_gcm_get_control_register_before_init_returns_zero() {
        let mut code = Vec::new();
        push_load_i64(&mut code, 3, 0x7abc_def0_0000_1234);
        call_import(&mut code, 0); // cellGcmGetControlRegister
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "cellGcmSys", &[NID_CELL_GCM_GET_CONTROL_REGISTER]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        assert!(!cpu.memory.is_mapped(0x6E00_0000));
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert!(cpu.gcm.is_none());
        assert!(!cpu.memory.is_mapped(0x6E00_0000));
    }

    #[test]
    fn hle_cell_gcm_get_label_address_returns_mapped_u8_slots_after_init() {
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, PRX_OUT_ADDR as u32),
                (4, 0x8000),
                (5, 0),
                (6, 0),
                (7, 0),
            ],
        );
        call_import(&mut code, 0); // cellGcmInit2_xB70B4AD3
        // The index is the low 8 bits of r3; higher bits are ignored.
        push_load_i64(&mut code, 3, 0x7abc_def0_0000_0100);
        call_import(&mut code, 1); // index 0 -> label_addr + 0
        load_imm(&mut code, 10, (PRX_OUT_ADDR + 0x10) as u32);
        code.push(std(3, 0, 10));
        push_load_i64(&mut code, 3, 0x7abc_def0_ffff_ff40);
        call_import(&mut code, 1); // index 0x40 -> label_addr + 0x400
        load_imm(&mut code, 10, (PRX_OUT_ADDR + 0x18) as u32);
        code.push(std(3, 0, 10));
        // Labels are plain writable guest memory.
        code.push(or(10, 3, 3));
        load_imm(&mut code, 11, 0xcafe_babe);
        code.push(stw(11, 0, 10));
        push_load_i64(&mut code, 3, 0x0000_0001_0000_00ff);
        call_import(&mut code, 1); // index 0xff -> label_addr + 0xff0
        load_imm(&mut code, 10, (PRX_OUT_ADDR + 0x20) as u32);
        code.push(std(3, 0, 10));
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellGcmSys",
            &[
                NID_CELL_GCM_INIT2_X_B70B4AD3,
                NID_CELL_GCM_GET_LABEL_ADDRESS,
            ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(2000).unwrap();
        let label_addr = 0x6E00_1000u32;
        assert_eq!(cpu.lv2.exit_code, Some((label_addr + 0xFF0) as i32));
        assert_eq!(
            cpu.memory.read_u64(PRX_OUT_ADDR + 0x10).unwrap(),
            u64::from(label_addr),
            "index 0 must ignore the high bits of r3"
        );
        assert_eq!(
            cpu.memory.read_u64(PRX_OUT_ADDR + 0x18).unwrap(),
            u64::from(label_addr + 0x400)
        );
        assert_eq!(
            cpu.memory.read_u64(PRX_OUT_ADDR + 0x20).unwrap(),
            u64::from(label_addr + 0xFF0)
        );
        assert!(cpu.memory.is_mapped(u64::from(label_addr)));
        assert_eq!(cpu.memory.read_bytes(u64::from(label_addr), 16).unwrap(), [0u8; 16]);
        assert_eq!(
            cpu.memory.read_u32(u64::from(label_addr + 0x400)).unwrap(),
            0xcafe_babe
        );
        assert_eq!(
            cpu.memory.read_bytes(u64::from(label_addr + 0xFF0), 16).unwrap(),
            [0u8; 16]
        );
        let gcm = cpu.gcm.as_ref().unwrap();
        assert_eq!(gcm.context_addr, 0x6E00_0000);
        assert_eq!(gcm.control_addr, 0x6E00_0040);
        assert_eq!(gcm.label_addr, label_addr);
    }

    #[test]
    fn hle_cell_gcm_get_label_address_before_init_fails_loudly() {
        let mut code = Vec::new();
        load_imm(&mut code, 3, 0x40);
        call_import(&mut code, 0); // cellGcmGetLabelAddress
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "cellGcmSys", &[NID_CELL_GCM_GET_LABEL_ADDRESS]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        assert!(!cpu.memory.is_mapped(0x6E00_1000));
        let err = cpu.run(2000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellGcmGetLabelAddress"), "{msg}");
        assert!(msg.contains("GCM is not initialized"), "{msg}");
        assert!(cpu.gcm.is_none());
        assert!(!cpu.memory.is_mapped(0x6E00_1000));
    }

    #[test]
    fn hle_cell_gcm_set_flip_mode_tracks_requested_vsync() {
        assert_eq!(
            crate::imports::nid_name(crate::imports::CELL_GCM_SYS, NID_CELL_GCM_SET_FLIP_MODE),
            Some("cellGcmSetFlipMode")
        );
        assert_eq!(
            crate::imports::nid_name(
                crate::imports::CELL_GCM_SYS,
                crate::imports::NID_CELL_GCM_SET_DISPLAY_BUFFER
            ),
            Some("cellGcmSetDisplayBuffer")
        );
        let run_modes = |raw_modes: &[i64]| -> Ppc64 {
            let mut code = Vec::new();
            for &raw_mode in raw_modes {
                push_load_i64(&mut code, 3, raw_mode);
                call_import(&mut code, 0);
            }
            load_imm(&mut code, 10, PRX_OUT_ADDR as u32);
            code.push(std(3, 0, 10));
            exit_r3(&mut code);
            let elf = prx_process_elf(&code, "cellGcmSys", &[NID_CELL_GCM_SET_FLIP_MODE]);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.run(2000).unwrap();
            let last = *raw_modes.last().unwrap();
            assert_eq!(cpu.lv2.exit_code, Some((last as u32) as i32));
            assert_eq!(
                cpu.memory.read_u64(PRX_OUT_ADDR).unwrap(),
                last as u64,
                "r3 must be unchanged (all 64 bits)"
            );
            cpu
        };

        // VSYNC (low 32 bits = 2) sets requested_vsync even before GCM init;
        // high 32 bits are ignored and no GCM state or memory is created.
        let raw_vsync = 0x7abc_def0_0000_0002i64;
        let cpu = run_modes(&[raw_vsync]);
        assert!(cpu.requested_vsync);
        assert!(cpu.gcm.is_none());
        assert!(!cpu.memory.is_mapped(0x6E00_0000));
        assert!(!cpu.memory.is_mapped(0x6E00_1000));
        assert!(!cpu.memory.is_mapped(0xC000_0000));

        // Every other mode clears a previous VSYNC request in the same run.
        for raw_mode in [
            0x7abc_def0_0000_0000i64,
            0x7abc_def0_0000_0001,
            0x7abc_def0_0000_0003,
            0x7abc_def0_ffff_ffff,
        ] {
            let cpu = run_modes(&[raw_vsync, raw_mode]);
            assert!(!cpu.requested_vsync, "mode={raw_mode:#x}");
            assert!(cpu.gcm.is_none());
        }

        // The handler also works after GCM init and does not change GCM state.
        let make_init = |with_flip_mode: bool| -> Ppc64 {
            let mut code = Vec::new();
            load_args(
                &mut code,
                &[
                    (3, PRX_OUT_ADDR as u32),
                    (4, 0x8000),
                    (5, 0),
                    (6, 0),
                    (7, 0),
                ],
            );
            call_import(&mut code, 0); // cellGcmInit2_xB70B4AD3
            let nids: &[u32] = if with_flip_mode {
                load_args(&mut code, &[(3, 2)]);
                call_import(&mut code, 1); // cellGcmSetFlipMode
                &[NID_CELL_GCM_INIT2_X_B70B4AD3, NID_CELL_GCM_SET_FLIP_MODE]
            } else {
                &[NID_CELL_GCM_INIT2_X_B70B4AD3]
            };
            exit_r3(&mut code);
            let elf = prx_process_elf(&code, "cellGcmSys", nids);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.run(2000).unwrap();
            cpu
        };
        let init_only = make_init(false);
        assert!(!init_only.requested_vsync);
        assert!(init_only.gcm.is_some());
        let cpu = make_init(true);
        assert_eq!(cpu.lv2.exit_code, Some(2));
        assert!(cpu.requested_vsync);
        assert_eq!(cpu.gcm, init_only.gcm, "GCM state must be unchanged");
    }

    #[test]
    fn hle_cell_gcm_set_display_buffer_records_slots_and_count() {
        assert_eq!(
            crate::imports::nid_name(crate::imports::CELL_GCM_SYS, NID_CELL_GCM_SET_DISPLAY_BUFFER),
            Some("cellGcmSetDisplayBuffer")
        );
        assert_eq!(
            crate::imports::nid_name(
                crate::imports::CELL_SYSUTIL,
                crate::imports::NID_CELL_SYSUTIL_VIDEO_OUT_CONFIGURE
            ),
            Some("cellVideoOutConfigure")
        );
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, PRX_OUT_ADDR as u32),
                (4, 0x8000),
                (5, 0),
                (6, 0),
                (7, 0),
            ],
        );
        call_import(&mut code, 0); // cellGcmInit2_xB70B4AD3

        // id 0: only the low 8 bits of r3 and the low 32 bits of r4-r7 are
        // used; high garbage is ignored.
        for (reg, raw) in [
            (3u32, 0x7abc_def0_0000_0100i64),
            (4, 0x7abc_def0_0040_0000),
            (5, 0x7abc_def0_0000_1400),
            (6, 0x7abc_def0_0000_0500),
            (7, 0x7abc_def0_0000_02d0),
        ] {
            push_load_i64(&mut code, reg, raw);
        }
        call_import(&mut code, 1); // cellGcmSetDisplayBuffer id 0
        load_imm(&mut code, 10, PRX_OUT_ADDR as u32);
        code.push(stw(3, 0x10, 10));

        // id 3 raises the display buffer count to 4.
        for (reg, raw) in [
            (3u32, 0x7abc_def0_0000_0003i64),
            (4, 0x7abc_def0_1111_2222),
            (5, 0x7abc_def0_3333_4444),
            (6, 0x7abc_def0_5555_6666),
            (7, 0x7abc_def0_7777_8888),
        ] {
            push_load_i64(&mut code, reg, raw);
        }
        call_import(&mut code, 1); // cellGcmSetDisplayBuffer id 3
        load_imm(&mut code, 10, PRX_OUT_ADDR as u32);
        code.push(stw(3, 0x14, 10));

        // id 7 raises the count to 8.
        load_args(
            &mut code,
            &[(3, 7), (4, 0x70), (5, 0x71), (6, 0x72), (7, 0x73)],
        );
        call_import(&mut code, 1);
        load_imm(&mut code, 10, PRX_OUT_ADDR as u32);
        code.push(stw(3, 0x18, 10));

        // id 1 and then overwriting id 3 do not lower the count. The final
        // call is id 3, so the final count 8 proves the high-water behavior
        // rather than count = last id + 1.
        load_args(
            &mut code,
            &[(3, 1), (4, 0x10), (5, 0x20), (6, 0x30), (7, 0x40)],
        );
        call_import(&mut code, 1);
        load_imm(&mut code, 10, PRX_OUT_ADDR as u32);
        code.push(stw(3, 0x1c, 10));

        // Overwriting id 3 replaces its four fields and keeps count 8.
        load_args(
            &mut code,
            &[(3, 3), (4, 0xa), (5, 0xb), (6, 0xc), (7, 0xd)],
        );
        call_import(&mut code, 1);
        load_imm(&mut code, 10, PRX_OUT_ADDR as u32);
        code.push(stw(3, 0x20, 10));
        exit_r3(&mut code);

        let elf = prx_process_elf(
            &code,
            "cellGcmSys",
            &[NID_CELL_GCM_INIT2_X_B70B4AD3, NID_CELL_GCM_SET_DISPLAY_BUFFER],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        for off in [0x10, 0x14, 0x18, 0x1c, 0x20] {
            assert_eq!(
                cpu.memory.read_u32(PRX_OUT_ADDR + off).unwrap(),
                0,
                "cellGcmSetDisplayBuffer must return 0 (offset {off:#x})"
            );
        }

        let gcm = cpu.gcm.as_ref().unwrap();
        assert_eq!(gcm.display_buffers_count, 8);
        assert_eq!(
            gcm.display_buffers[0],
            CellGcmDisplayInfo {
                offset: 0x0040_0000,
                pitch: 0x1400,
                width: 0x500,
                height: 0x2d0,
            }
        );
        assert_eq!(
            gcm.display_buffers[1],
            CellGcmDisplayInfo {
                offset: 0x10,
                pitch: 0x20,
                width: 0x30,
                height: 0x40,
            }
        );
        assert_eq!(
            gcm.display_buffers[3],
            CellGcmDisplayInfo {
                offset: 0xa,
                pitch: 0xb,
                width: 0xc,
                height: 0xd,
            }
        );
        assert_eq!(
            gcm.display_buffers[7],
            CellGcmDisplayInfo {
                offset: 0x70,
                pitch: 0x71,
                width: 0x72,
                height: 0x73,
            }
        );
        for index in [2usize, 4, 5, 6] {
            assert_eq!(
                gcm.display_buffers[index],
                CellGcmDisplayInfo::default(),
                "untouched display buffer {index}"
            );
        }
    }

    #[test]
    fn hle_cell_gcm_set_display_buffer_validates_id_and_requires_init() {
        // id > 7 returns CELL_GCM_ERROR_FAILURE even before init.
        let mut code = Vec::new();
        push_load_i64(&mut code, 3, 0x7abc_def0_0000_0008);
        load_args(
            &mut code,
            &[(4, 0x1111), (5, 0x2222), (6, 0x3333), (7, 0x4444)],
        );
        call_import(&mut code, 0); // cellGcmSetDisplayBuffer
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "cellGcmSys", &[NID_CELL_GCM_SET_DISPLAY_BUFFER]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8021_00ffu32 as i32));
        assert!(cpu.gcm.is_none());
        assert!(!cpu.memory.is_mapped(0x6E00_0000));
        assert!(!cpu.memory.is_mapped(0x6E00_1000));
        assert!(!cpu.memory.is_mapped(0xC000_0000));

        // A valid id before init fails loudly because the guest display-info
        // array is allocated by GCM init.
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[(3, 0), (4, 0x1111), (5, 0x2222), (6, 0x3333), (7, 0x4444)],
        );
        call_import(&mut code, 0); // cellGcmSetDisplayBuffer
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "cellGcmSys", &[NID_CELL_GCM_SET_DISPLAY_BUFFER]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let err = cpu.run(2000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellGcmSetDisplayBuffer"), "{msg}");
        assert!(msg.contains("GCM is not initialized"), "{msg}");
        assert!(cpu.gcm.is_none());
        assert!(!cpu.memory.is_mapped(0x6E00_0000));

        // After init, ids 8 and 0xff return CELL_GCM_ERROR_FAILURE without
        // writing any display buffer or changing the count.
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, PRX_OUT_ADDR as u32),
                (4, 0x8000),
                (5, 0),
                (6, 0),
                (7, 0),
            ],
        );
        call_import(&mut code, 0); // cellGcmInit2_xB70B4AD3
        push_load_i64(&mut code, 3, 0x7abc_def0_0000_0008);
        load_args(
            &mut code,
            &[(4, 0x1111), (5, 0x2222), (6, 0x3333), (7, 0x4444)],
        );
        call_import(&mut code, 1); // cellGcmSetDisplayBuffer id 8
        load_imm(&mut code, 10, PRX_OUT_ADDR as u32);
        code.push(stw(3, 0x10, 10));
        push_load_i64(&mut code, 3, 0x7abc_def0_0000_00ff);
        load_args(
            &mut code,
            &[(4, 0x5555), (5, 0x6666), (6, 0x7777), (7, 0x8888)],
        );
        call_import(&mut code, 1); // cellGcmSetDisplayBuffer id 0xff
        load_imm(&mut code, 10, PRX_OUT_ADDR as u32);
        code.push(stw(3, 0x14, 10));
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellGcmSys",
            &[NID_CELL_GCM_INIT2_X_B70B4AD3, NID_CELL_GCM_SET_DISPLAY_BUFFER],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8021_00ffu32 as i32));
        assert_eq!(
            cpu.memory.read_u32(PRX_OUT_ADDR + 0x10).unwrap(),
            0x8021_00ff
        );
        assert_eq!(
            cpu.memory.read_u32(PRX_OUT_ADDR + 0x14).unwrap(),
            0x8021_00ff
        );
        let gcm = cpu.gcm.as_ref().unwrap();
        assert_eq!(gcm.display_buffers_count, 0);
        assert!(gcm
            .display_buffers
            .iter()
            .all(|buffer| *buffer == CellGcmDisplayInfo::default()));

        // A later invalid call must not change a valid display buffer.
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, PRX_OUT_ADDR as u32),
                (4, 0x8000),
                (5, 0),
                (6, 0),
                (7, 0),
            ],
        );
        call_import(&mut code, 0); // cellGcmInit2_xB70B4AD3
        load_args(
            &mut code,
            &[(3, 0), (4, 0xaa), (5, 0xbb), (6, 0xcc), (7, 0xdd)],
        );
        call_import(&mut code, 1); // cellGcmSetDisplayBuffer id 0
        load_args(
            &mut code,
            &[(3, 8), (4, 0x11), (5, 0x22), (6, 0x33), (7, 0x44)],
        );
        call_import(&mut code, 1); // cellGcmSetDisplayBuffer id 8
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellGcmSys",
            &[NID_CELL_GCM_INIT2_X_B70B4AD3, NID_CELL_GCM_SET_DISPLAY_BUFFER],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8021_00ffu32 as i32));
        let gcm = cpu.gcm.as_ref().unwrap();
        assert_eq!(gcm.display_buffers_count, 1);
        assert_eq!(
            gcm.display_buffers[0],
            CellGcmDisplayInfo {
                offset: 0xaa,
                pitch: 0xbb,
                width: 0xcc,
                height: 0xdd,
            }
        );
        assert!(gcm.display_buffers[1..]
            .iter()
            .all(|buffer| *buffer == CellGcmDisplayInfo::default()));
    }

    fn test_gcm_state(local_address: u32, local_size: u32) -> CellGcmState {
        CellGcmState {
            config: CellGcmConfig {
                local_address,
                io_address: 0xC000_0000,
                local_size,
                io_size: 0,
                memory_frequency: 650_000_000,
                core_frequency: 500_000_000,
            },
            context_addr: 0x6E00_0000,
            control_addr: 0x6E00_0040,
            label_addr: 0x6E00_1000,
            ea_to_io: vec![0xffff; 0xc00],
            io_to_ea: vec![0xffff; 0x200],
            display_buffers: [CellGcmDisplayInfo::default(); 8],
            display_buffers_count: 0,
        }
    }

    #[test]
    fn hle_cell_gcm_address_to_offset_maps_local_and_main_memory() {
        assert_eq!(
            crate::imports::nid_name(crate::imports::CELL_GCM_SYS, NID_CELL_GCM_ADDRESS_TO_OFFSET),
            Some("cellGcmAddressToOffset")
        );
        assert_eq!(
            crate::imports::nid_name(
                crate::imports::CELL_SPURS,
                crate::imports::NID_CELL_SPURS_JOB_GUARD_INITIALIZE
            ),
            Some("cellSpursJobGuardInitialize")
        );
        let out = PRX_OUT_ADDR + 0x40;
        let calls = [
            (0xC000_0000u32, 0x0000_0000u32),
            (0xC0B0_8000, 0x00B0_8000),
            (0xCF1F_FFFF, 0x0F1F_FFFF),
            (0x4000_0000, 0x0000_0000),
            (0x4012_3456, 0x0012_3456),
            (0x401F_FFFF, 0x001F_FFFF),
            (0x402F_FFFF, 0x003F_FFFF),
            (0x4030_0000, 0x0FF0_0000),
            (0x403F_FFFF, 0x0FFF_FFFF),
        ];
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, PRX_OUT_ADDR as u32),
                (4, 0x8000),
                (5, 0),
                (6, 0),
                (7, 0),
            ],
        );
        call_import(&mut code, 0); // cellGcmInit2_xB70B4AD3
        load_args(&mut code, &[(3, 0x4000_0000), (4, 0), (5, 0x0020_0000)]);
        call_import(&mut code, 1); // map EA 0x400..0x401 -> IO 0..1
        load_args(
            &mut code,
            &[(3, 0x4020_0000), (4, 0x0030_0000), (5, 0x0010_0000)],
        );
        call_import(&mut code, 1); // map EA 0x402 -> IO 3
        load_args(
            &mut code,
            &[(3, 0x4030_0000), (4, 0x0FF0_0000), (5, 0x0010_0000)],
        );
        call_import(&mut code, 1); // map EA 0x403 -> IO 0xff (top valid page)
        for (i, &(address, _)) in calls.iter().enumerate() {
            let dst = (out + i as u64 * 4) as u32;
            let high_addr = if i % 2 == 0 {
                0x7abc_def0u32
            } else {
                0xffff_ffff
            };
            let high_ptr = if i % 2 == 0 {
                0x1234_5678u32
            } else {
                0x8000_0000
            };
            let raw_addr = (u64::from(high_addr) << 32) | u64::from(address);
            let raw_ptr = (u64::from(high_ptr) << 32) | u64::from(dst);
            push_load_i64(&mut code, 3, raw_addr as i64);
            push_load_i64(&mut code, 4, raw_ptr as i64);
            call_import(&mut code, 2); // cellGcmAddressToOffset
            load_imm(&mut code, 10, (out + 0x40 + i as u64 * 8) as u32);
            code.push(std(3, 0, 10)); // save full 64-bit r3 return
        }
        load_args(&mut code, &[(3, 0)]);
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellGcmSys",
            &[
                NID_CELL_GCM_INIT2_X_B70B4AD3,
                NID_CELL_GCM_MAP_EA_IO_ADDRESS,
                NID_CELL_GCM_ADDRESS_TO_OFFSET,
            ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.map_zero(0x4000_0000, 0x0040_0000).unwrap();
        cpu.memory.write_bytes(out, &[0xaa; 36]).unwrap();
        cpu.run(4000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        for (i, &(address, expected)) in calls.iter().enumerate() {
            assert_eq!(
                cpu.memory.read_u32(out + i as u64 * 4).unwrap(),
                expected,
                "offset for address {address:#x}"
            );
            assert_eq!(
                cpu.memory.read_u64(out + 0x40 + i as u64 * 8).unwrap(),
                0,
                "full 64-bit r3 return for address {address:#x}"
            );
        }
        let gcm = cpu.gcm.as_ref().unwrap();
        assert_eq!(gcm.ea_to_io[0x400], 0);
        assert_eq!(gcm.ea_to_io[0x401], 1);
        assert_eq!(gcm.ea_to_io[0x402], 3);
        assert_eq!(gcm.ea_to_io[0x403], 0xff);
        assert_eq!(gcm.io_to_ea[0], 0x400);
        assert_eq!(gcm.io_to_ea[0xff], 0x403);
        assert_eq!(gcm.display_buffers_count, 0);
        assert!(gcm
            .display_buffers
            .iter()
            .all(|buffer| *buffer == CellGcmDisplayInfo::default()));
    }

    #[test]
    fn hle_cell_gcm_address_to_offset_rejects_unmapped_addresses_before_output_checks() {
        let addresses = [
            0x0000_0000u32, // EA page 0, unmapped sentinel
            0x3FFF_FFFF,    // last page inside the 0xC00-entry table
            0xCF20_0000,    // first page past local memory (outside the table)
            0xCFFF_FFFF,    // last page of the local-memory range
            0xD000_0000,    // first page past the local-memory range
            0xFFFF_FFFF,    // wrapping subtraction is not inside local memory
        ];
        let ret = PRX_OUT_ADDR + 0x80;
        let valid_out = PRX_OUT_ADDR + 0x10;
        let crossing = 0x11ffeu64;
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, PRX_OUT_ADDR as u32),
                (4, 0x8000),
                (5, 0),
                (6, 0),
                (7, 0),
            ],
        );
        call_import(&mut code, 0); // cellGcmInit2_xB70B4AD3
        for (i, &address) in addresses.iter().enumerate() {
            // A mapping failure must return CELL_GCM_ERROR_FAILURE before the
            // output pointer is checked, even when that pointer is null,
            // unmapped or crosses into an unmapped page.
            let ptr = match i % 4 {
                0 => valid_out as u32,
                1 => 0,
                2 => 0x2000_0000,
                _ => crossing as u32,
            };
            let raw_addr = (0x7abc_def0u64 << 32) | u64::from(address);
            let raw_ptr = (0x1234_5678u64 << 32) | u64::from(ptr);
            push_load_i64(&mut code, 3, raw_addr as i64);
            push_load_i64(&mut code, 4, raw_ptr as i64);
            call_import(&mut code, 1); // cellGcmAddressToOffset
            load_imm(&mut code, 10, (ret + i as u64 * 8) as u32);
            code.push(std(3, 0, 10)); // save full 64-bit r3 return
        }
        load_args(&mut code, &[(3, 0)]);
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellGcmSys",
            &[NID_CELL_GCM_INIT2_X_B70B4AD3, NID_CELL_GCM_ADDRESS_TO_OFFSET],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_bytes(valid_out, &[0xaa; 4]).unwrap();
        cpu.memory.write_bytes(crossing, &[0xbb; 2]).unwrap();
        cpu.run(4000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        for (i, &address) in addresses.iter().enumerate() {
            assert_eq!(
                cpu.memory.read_u64(ret + i as u64 * 8).unwrap(),
                0x8021_00ff,
                "error return for address {address:#x}"
            );
        }
        assert_eq!(
            cpu.memory.read_bytes(valid_out, 4).unwrap(),
            [0xaa; 4],
            "failed mapping must not write *offset"
        );
        assert_eq!(cpu.memory.read_bytes(crossing, 2).unwrap(), [0xbb; 2]);
        assert_eq!(cpu.gcm, Some(test_gcm_state(0xC000_0000, 0x0F20_0000)));
    }

    #[test]
    fn hle_cell_gcm_address_to_offset_success_validates_output_pointer() {
        let make = |ptr: u64| -> Vec<u8> {
            let mut code = Vec::new();
            load_args(
                &mut code,
                &[
                    (3, PRX_OUT_ADDR as u32),
                    (4, 0x8000),
                    (5, 0),
                    (6, 0),
                    (7, 0),
                ],
            );
            call_import(&mut code, 0); // cellGcmInit2_xB70B4AD3
            for (reg, raw) in [
                (3u32, (0x7abc_def0u64 << 32) | 0xC0B0_8000),
                (4, (0x1234_5678u64 << 32) | ptr),
            ] {
                push_load_i64(&mut code, reg, raw as i64);
            }
            call_import(&mut code, 1); // cellGcmAddressToOffset
            exit_r3(&mut code);
            prx_process_elf(
                &code,
                "cellGcmSys",
                &[NID_CELL_GCM_INIT2_X_B70B4AD3, NID_CELL_GCM_ADDRESS_TO_OFFSET],
            )
        };
        let crossing = 0x11ffeu64;
        for (ptr, expected) in [
            (0u64, "null"),
            (0x2000_0000, "is not mapped"),
            (crossing, "is not mapped"),
        ] {
            let (mut cpu, _) = load_executable(&make(ptr)).unwrap();
            cpu.memory.write_bytes(crossing, &[0xcc; 2]).unwrap();
            let err = cpu.run(2000).unwrap_err();
            assert!(matches!(err, Error::Execution(_)), "{err}");
            let msg = err.to_string();
            assert!(msg.contains("cellGcmAddressToOffset"), "{msg}");
            assert!(msg.contains(expected), "{msg}");
            assert_eq!(cpu.gcm, Some(test_gcm_state(0xC000_0000, 0x0F20_0000)));
            if ptr == crossing {
                assert_eq!(
                    cpu.memory.read_bytes(crossing, 2).unwrap(),
                    [0xcc; 2],
                    "a partially mapped output range must not be written"
                );
            }
        }
    }

    #[test]
    fn hle_cell_gcm_address_to_offset_before_init_fails_loudly() {
        for (address, ptr) in [
            (0xC0B0_8000u32, PRX_OUT_ADDR as u32),
            (0, 0),
            (0x2000_0000, 0x2000_0000),
        ] {
            let mut code = Vec::new();
            for (reg, raw) in [
                (3u32, (0x7abc_def0u64 << 32) | u64::from(address)),
                (4, (0x1234_5678u64 << 32) | u64::from(ptr)),
            ] {
                push_load_i64(&mut code, reg, raw as i64);
            }
            call_import(&mut code, 0); // cellGcmAddressToOffset
            exit_r3(&mut code);
            let elf = prx_process_elf(&code, "cellGcmSys", &[NID_CELL_GCM_ADDRESS_TO_OFFSET]);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.memory.write_bytes(PRX_OUT_ADDR, &[0xdd; 4]).unwrap();
            let err = cpu.run(2000).unwrap_err();
            assert!(matches!(err, Error::Execution(_)), "{err}");
            let msg = err.to_string();
            assert!(msg.contains("cellGcmAddressToOffset"), "{msg}");
            assert!(msg.contains("GCM is not initialized"), "{msg}");
            assert!(cpu.gcm.is_none());
            assert_eq!(cpu.memory.read_bytes(PRX_OUT_ADDR, 4).unwrap(), [0xdd; 4]);
            assert!(!cpu.memory.is_mapped(0xC000_0000));
            assert!(!cpu.memory.is_mapped(0x6E00_0000));
            assert!(!cpu.memory.is_mapped(0x6E00_1000));
        }
    }

    #[test]
    fn hle_cell_gcm_address_to_offset_enforces_io_page_limit() {
        let ret = PRX_OUT_ADDR + 0x40;
        let calls = [
            (0x010A_BCDEu32, 0x0FFA_BCDEu32), // IO page 0xff is below 256 MiB
            (0x0110_0000, 0x8021_00ff),       // IO page 0x100 is at 256 MiB
            (0x012F_FFFF, 0x8021_00ff),       // unmapped sentinel
        ];
        let mut code = Vec::new();
        for (i, &(address, _)) in calls.iter().enumerate() {
            for (reg, raw) in [
                (3u32, (0x7abc_def0u64 << 32) | u64::from(address)),
                (4, (0x1234_5678u64 << 32) | u64::from((ret + 0x20 + i as u64 * 4) as u32)),
            ] {
                push_load_i64(&mut code, reg, raw as i64);
            }
            call_import(&mut code, 0); // cellGcmAddressToOffset
            load_imm(&mut code, 10, (ret + i as u64 * 8) as u32);
            code.push(std(3, 0, 10)); // save full 64-bit r3 return
        }
        load_args(&mut code, &[(3, 0)]);
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "cellGcmSys", &[NID_CELL_GCM_ADDRESS_TO_OFFSET]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let mut state = test_gcm_state(0xC000_0000, 0x0F20_0000);
        state.ea_to_io[0x10] = 0xff;
        state.ea_to_io[0x11] = 0x100;
        state.ea_to_io[0x12] = 0xffff;
        cpu.gcm = Some(state.clone());
        cpu.memory
            .write_bytes(ret + 0x20, &[0xee; 12])
            .unwrap();
        cpu.run(2000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u64(ret).unwrap(), 0);
        assert_eq!(
            cpu.memory.read_u32(ret + 0x20).unwrap(),
            0x0FFA_BCDE
        );
        for i in 1..=2 {
            assert_eq!(cpu.memory.read_u64(ret + i as u64 * 8).unwrap(), 0x8021_00ff);
        }
        assert_eq!(
            cpu.memory.read_bytes(ret + 0x24, 8).unwrap(),
            [0xee; 8],
            "rejected IO pages must not write *offset"
        );
        assert_eq!(cpu.gcm, Some(state));
    }

    #[test]
    fn hle_cell_sysmodule_rejects_non_u16_ids() {
        let mut code = Vec::new();
        code.extend([lis(3, 1), ori(3, 3, 0x31)]); // 0x10031: valid low 16 bits, garbage high bits
        let pc = 0x10000 + code.len() as u32 * 4;
        code.push(bl_to(pc, PRX_STUB_BASE as u32));
        code.extend([li(11, 3), SC, B_SELF]);
        let elf = prx_process_elf(&code, "cellSysmodule", &[NID_CELL_SYSMODULE_LOAD]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.run(1000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8001_2002u32 as i32));
        assert!(cpu.hle_sysmodules.is_empty());
    }

    #[test]
    fn hle_cell_sysmodule_tracks_loaded_modules() {
        let mut code = Vec::new();
        let call = |code: &mut Vec<u32>, idx: u32| {
            let pc = 0x10000 + code.len() as u32 * 4;
            code.push(bl_to(pc, PRX_STUB_BASE as u32 + idx * 0x20));
        };
        code.push(li(3, 0x31));
        call(&mut code, 0); // LoadModule(0x31)
        code.push(li(3, 0x31));
        call(&mut code, 1); // IsLoaded(0x31) -> CELL_OK
        code.extend([li(11, 3), SC, B_SELF]);
        let elf = prx_process_elf(
            &code,
            "cellSysmodule",
            &[
                NID_CELL_SYSMODULE_LOAD,
                NID_CELL_SYSMODULE_IS_LOADED,
                NID_CELL_SYSMODULE_UNLOAD,
            ],
        );
        let r = run_bytes(&elf, 1000).unwrap();
        assert_eq!(r.stop, RunStop::Exited(0));

        let mut code = Vec::new();
        let call = |code: &mut Vec<u32>, idx: u32| {
            let pc = 0x10000 + code.len() as u32 * 4;
            code.push(bl_to(pc, PRX_STUB_BASE as u32 + idx * 0x20));
        };
        code.push(li(3, 0x31));
        call(&mut code, 0); // LoadModule
        code.push(li(3, 0x31));
        call(&mut code, 2); // UnloadModule
        code.push(li(3, 0x31));
        call(&mut code, 1); // IsLoaded -> UNLOADED error
        code.extend([li(11, 3), SC, B_SELF]);
        let elf = prx_process_elf(
            &code,
            "cellSysmodule",
            &[
                NID_CELL_SYSMODULE_LOAD,
                NID_CELL_SYSMODULE_IS_LOADED,
                NID_CELL_SYSMODULE_UNLOAD,
            ],
        );
        let r = run_bytes(&elf, 1000).unwrap();
        assert_eq!(r.stop, RunStop::Exited(0x8001_2003u32 as i32));
    }

    #[test]
    fn rejects_malformed_prx_import_table() {
        let elf = prx_process_elf(&[li(3, 0), li(11, 3), SC, B_SELF], "sysPrxForUser", &[0x1234]);
        // sys_proc_prx_param magic lives at data offset 0x140 + 4 = file 0x2144.
        let mut bad_magic = elf.clone();
        bad_magic[0x2144..0x2148].copy_from_slice(&0u32.to_be_bytes());
        let err = load_executable(&bad_magic).unwrap_err().to_string();
        assert!(err.contains("magic"), "{err}");
        assert!(err.contains("PT_PROC_PRX_PARAM") || err.contains("sys_proc_prx_param"), "{err}");
        // libstub end at data offset 0x140 + 0x1c = file 0x215c; shrink it.
        let mut truncated = elf.clone();
        truncated[0x215c..0x2160].copy_from_slice(&0x11190u32.to_be_bytes());
        let err = load_executable(&truncated).unwrap_err().to_string();
        assert!(err.contains("truncated") || err.contains("past table end"), "{err}");
        // Stub slot at data offset 0x200 (file 0x2200): point it one word
        // before the end of the mapped page so the 0x20-byte trampoline
        // crosses into unmapped memory.
        let mut bad_stub = elf.clone();
        bad_stub[0x2200..0x2204].copy_from_slice(&0x11ff0u32.to_be_bytes());
        let err = load_executable(&bad_stub).unwrap_err().to_string();
        assert!(err.contains("stub") && err.contains("not mapped"), "{err}");
        // NID table pointer at libstub record data offset 0x180+20 = file 0x2194:
        // require 4-byte alignment.
        let mut bad_align = elf.clone();
        bad_align[0x2194..0x2198].copy_from_slice(&0x111e1u32.to_be_bytes());
        let err = load_executable(&bad_align).unwrap_err().to_string();
        assert!(err.contains("not 4-byte aligned"), "{err}");
        // PT_TLS (phdr 2 at file 0xb0): p_memsz at +0x28 = file 0xd8; filesz 8
        // with memsz 0 must fail loudly instead of being ignored.
        let mut bad_tls = elf.clone();
        bad_tls[0xd8..0xe0].copy_from_slice(&0u64.to_be_bytes());
        let err = load_executable(&bad_tls).unwrap_err().to_string();
        assert!(err.contains("PT_TLS") && err.contains("p_memsz"), "{err}");
        // PT_PROC_PARAM (phdr 3 at file 0xe8): p_filesz at +0x20 = file 0x108;
        // a non-empty header shorter than 0x20 must fail loudly.
        let mut short_param = elf.clone();
        short_param[0x108..0x110].copy_from_slice(&0x10u64.to_be_bytes());
        let err = load_executable(&short_param).unwrap_err().to_string();
        assert!(err.contains("PT_PROC_PARAM") && err.contains("smaller than 0x20"), "{err}");
    }

    #[test]
    fn hle_cell_sync_lfqueue_any2any_body_blocking_unattached_returns_stat() {
        let queue = SYNC_LFQ_ADDR as u32;
        let src = SYNC_SRC_ADDR as u32;
        let dst = SYNC_DST_ADDR as u32;

        // Blocking PushBody on a full ANY2ANY queue without an attached event
        // queue returns STAT and keeps the reservation state unchanged.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_PUSH_BODY,
            &[(3, queue), (4, src), (5, 1)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(
            &mut cpu.memory,
            4,
            [0; 4],
            [0, 0, 0, 4],
            [0; 15],
            [0; 15],
        );
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_010f_u32 as i32));
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 14).unwrap(), 4);

        // Blocking PopBody on an empty ANY2ANY queue without an attached event
        // queue returns STAT and does not modify the destination buffer.
        let elf = call_elf(
            NID_CELL_SYNC_LFQUEUE_POP_BODY,
            &[(3, queue), (4, dst), (5, 1)],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_lfq_any(&mut cpu.memory, 4, [0; 4], [0; 4], [0; 15], [0; 15]);
        cpu.memory.write_bytes(SYNC_DST_ADDR, &[0xaa; 16]).unwrap();
        cpu.run(5000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0x8041_010f_u32 as i32));
        assert_eq!(cpu.memory.read_u16(SYNC_LFQ_ADDR + 6).unwrap(), 0);
        assert!(cpu
            .memory
            .read_bytes(SYNC_DST_ADDR, 16)
            .unwrap()
            .iter()
            .all(|&b| b == 0xaa));
    }

    #[test]
    fn hle_cell_spurs_event_flag_set_and_wait() {
        let spurs = PRX_SPURS_ATTR_ADDR as u32;
        let event_flag = 0x11080u32;
        let mask = PRX_OUT_ADDR as u32;
        let mut code = Vec::new();
        load_args(
            &mut code,
            &[
                (3, spurs),
                (4, 0),
                (5, event_flag),
                (6, 0),
                (7, 1),
            ],
        );
        call_import(&mut code, 0); // EventFlagInitialize (SPU2PPU, auto clear)
        load_args(&mut code, &[(3, event_flag), (4, 0x0003)]);
        call_import(&mut code, 1); // EventFlagSet
        load_args(&mut code, &[(3, event_flag), (4, mask), (5, 0)]);
        call_import(&mut code, 2); // TryWait (mask literal, clear consumed bits)
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellSpurs",
            &[
                NID_CELL_SPURS_EVENT_FLAG_INITIALIZE,
                NID_CELL_SPURS_EVENT_FLAG_SET,
                NID_CELL_SPURS_EVENT_FLAG_TRY_WAIT,
            ],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_u16(mask as u64, 0x0002).unwrap();
        cpu.run(8000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u16(event_flag as u64).unwrap(), 0x0001);
        assert_eq!(cpu.memory.read_u16(mask as u64).unwrap(), 0x0002);

        // A blocking wait with no matching event fails loudly after the set
        // events were consumed.
        let mut code = Vec::new();
        load_args(&mut code, &[(3, event_flag), (4, mask), (5, 0)]);
        call_import(&mut code, 0); // Wait
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "cellSpurs", &[NID_CELL_SPURS_EVENT_FLAG_WAIT]);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let mut init = [0u8; 128];
        init[0x0e] = 1;
        init[0x0c] = 0;
        cpu.memory.write_bytes(event_flag as u64, &init).unwrap();
        cpu.memory.write_u16(mask as u64, 0x0001).unwrap();
        let err = cpu.run(5000).unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)), "{err}");
        assert!(err.to_string().contains("cellSpursEventFlagWait"), "{err}");
    }

    const JOB_GUARD_CHAIN_ADDR: u64 = 0x11500;
    const JOB_GUARD_ADDR: u64 = 0x11700;

    fn job_guard_call_elf(
        job_chain: u64,
        job_guard: u64,
        notify_count: u64,
        request_spu_count: u64,
        auto_reset: u64,
    ) -> Vec<u8> {
        let mut code = Vec::new();
        for (reg, raw) in [
            (3u32, job_chain),
            (4, job_guard),
            (5, notify_count),
            (6, request_spu_count),
            (7, auto_reset),
        ] {
            push_load_i64(&mut code, reg, raw as i64);
        }
        call_import(&mut code, 0);
        exit_r3(&mut code);
        prx_process_elf(&code, "cellSpurs", &[NID_CELL_SPURS_JOB_GUARD_INITIALIZE])
    }

    #[test]
    fn hle_cell_spurs_job_guard_initialize_records_guard_fields() {
        assert_eq!(
            crate::imports::nid_name(
                crate::imports::CELL_SPURS,
                NID_CELL_SPURS_JOB_GUARD_INITIALIZE
            ),
            Some("cellSpursJobGuardInitialize")
        );
        assert_eq!(
            crate::imports::nid_name(
                crate::imports::CELL_SPURS,
                crate::imports::NID_CELL_SPURS_JOB_GUARD_RESET
            ),
            Some("cellSpursJobGuardReset")
        );
        let chain = JOB_GUARD_CHAIN_ADDR as u32;
        let guard = JOB_GUARD_ADDR as u32;
        let canary = JOB_GUARD_ADDR + 0x80;
        let mut code = Vec::new();
        // High 32 bits are ignored for r3-r5; only the low 8 bits of r6/r7
        // are used for requestSpuCount/autoReset.
        for (reg, raw) in [
            (3u32, (0x7abc_def0u64 << 32) | u64::from(chain)),
            (4, (0x1234_5678u64 << 32) | u64::from(guard)),
            (5, 0xdead_beef_1234_5678u64),
            (6, 0x7abc_def0_0000_0103u64),
            (7, 0xffff_ffff_0000_0001u64),
        ] {
            push_load_i64(&mut code, reg, raw as i64);
        }
        call_import(&mut code, 0); // cellSpursJobGuardInitialize
        load_imm(&mut code, 10, PRX_OUT_ADDR as u32);
        code.push(std(3, 0, 10)); // save full 64-bit r3 return
        exit_r3(&mut code);
        let elf = prx_process_elf(
            &code,
            "cellSpurs",
            &[NID_CELL_SPURS_JOB_GUARD_INITIALIZE],
        );
        let (mut cpu, _) = load_executable(&elf).unwrap();
        // 0x1f is the largest workload id accepted for a job guard.
        cpu.memory
            .write_u32(JOB_GUARD_CHAIN_ADDR + 0x74, 0x1f)
            .unwrap();
        cpu.memory.write_bytes(JOB_GUARD_ADDR, &[0xff; 0x80]).unwrap();
        cpu.memory.write_bytes(canary, &[0xaa; 4]).unwrap();
        cpu.run(3000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u64(PRX_OUT_ADDR).unwrap(), 0);

        let mut expected = [0u8; 0x80];
        expected[0x00..0x04].copy_from_slice(&0x1234_5678u32.to_be_bytes());
        expected[0x04..0x08].copy_from_slice(&0x1234_5678u32.to_be_bytes());
        expected[0x08..0x0c].copy_from_slice(&chain.to_be_bytes());
        expected[0x10..0x14].copy_from_slice(&3u32.to_be_bytes());
        expected[0x20..0x24].copy_from_slice(&1u32.to_be_bytes());
        assert_eq!(
            cpu.memory.read_bytes(JOB_GUARD_ADDR, 0x80).unwrap(),
            expected
        );
        assert_eq!(cpu.memory.read_bytes(canary, 4).unwrap(), [0xaa; 4]);
        assert_eq!(
            cpu.memory
                .read_u32(JOB_GUARD_CHAIN_ADDR + 0x74)
                .unwrap(),
            0x1f
        );
    }

    #[test]
    fn hle_cell_spurs_job_guard_initialize_validates_order_and_state() {
        let run = |job_chain: u32, job_guard: u32, workload_id: u32| {
            let elf = job_guard_call_elf(
                u64::from(job_chain),
                u64::from(job_guard),
                5,
                6,
                7,
            );
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.memory
                .write_u32(JOB_GUARD_CHAIN_ADDR + 0x74, workload_id)
                .unwrap();
            cpu.memory.write_bytes(JOB_GUARD_ADDR, &[0x5a; 0x80]).unwrap();
            cpu.run(3000).unwrap();
            (cpu.lv2.exit_code.unwrap(), cpu)
        };
        let chain = JOB_GUARD_CHAIN_ADDR as u32;
        let guard = JOB_GUARD_ADDR as u32;
        for (job_chain, job_guard, workload_id, expected) in [
            (0, guard, 0, 0x8041_0a11u32),             // null job chain
            (chain, 0, 0, 0x8041_0a11),                // null job guard
            (0, guard + 4, 0, 0x8041_0a11),            // null beats alignment
            (chain + 4, guard, 0, 0x8041_0a10),        // misaligned chain
            (chain, guard + 4, 0, 0x8041_0a10),        // misaligned guard
            (chain, guard, 32, 0x8041_0a02),           // first invalid workload id
            (chain, guard, 0xffff_ffff, 0x8041_0a02),  // max u32 invalid
            // The workload id is validated before jobGuard is accessed, so an
            // unmapped guard still returns INVAL rather than failing loudly.
            (chain, 0x3000_0000, 32, 0x8041_0a02),
        ] {
            let (exit, cpu) = run(job_chain, job_guard, workload_id);
            assert_eq!(
                exit,
                expected as i32,
                "exit for chain={job_chain:#x} guard={job_guard:#x} workload={workload_id:#x}"
            );
            assert_eq!(
                cpu.memory.read_bytes(JOB_GUARD_ADDR, 0x80).unwrap(),
                [0x5a; 0x80],
                "invalid call must not modify the job guard"
            );
        }
    }

    #[test]
    fn hle_cell_spurs_job_guard_initialize_unmapped_pointers_fail_loudly() {
        // Unmapped job chain fails loudly before touching the mapped guard.
        let elf = job_guard_call_elf(0x3000_0000, JOB_GUARD_ADDR, 1, 2, 3);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.write_bytes(JOB_GUARD_ADDR, &[0x5a; 0x80]).unwrap();
        let err = cpu.run(3000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellSpursJobGuardInitialize"), "{msg}");
        assert!(msg.contains("job chain at 0x30000000 is not mapped"), "{msg}");
        assert_eq!(
            cpu.memory.read_bytes(JOB_GUARD_ADDR, 0x80).unwrap(),
            [0x5a; 0x80]
        );

        // An aligned job chain whose 0x110-byte structure crosses the end of
        // the mapped page fails loudly as a partially mapped job chain.
        let elf = job_guard_call_elf(0x11f00, JOB_GUARD_ADDR, 1, 2, 3);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let err = cpu.run(3000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellSpursJobGuardInitialize"), "{msg}");
        assert!(msg.contains("job chain at 0x11f00 is not mapped"), "{msg}");

        // A mapped job chain with a valid workload id and an unmapped job
        // guard fails loudly without modifying the job chain.
        let elf = job_guard_call_elf(JOB_GUARD_CHAIN_ADDR, 0x3000_0000, 1, 2, 3);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory
            .write_u32(JOB_GUARD_CHAIN_ADDR + 0x74, 7)
            .unwrap();
        let err = cpu.run(3000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellSpursJobGuardInitialize"), "{msg}");
        assert!(msg.contains("job guard at 0x30000000 is not mapped"), "{msg}");
        assert_eq!(
            cpu.memory
                .read_u32(JOB_GUARD_CHAIN_ADDR + 0x74)
                .unwrap(),
            7
        );
    }

    fn job_guard_reset_call_elf(job_guard: u64) -> Vec<u8> {
        let mut code = Vec::new();
        push_load_i64(&mut code, 3, job_guard as i64);
        call_import(&mut code, 0);
        load_imm(&mut code, 10, PRX_OUT_ADDR as u32);
        code.push(std(3, 0, 10)); // save full 64-bit r3 return
        exit_r3(&mut code);
        prx_process_elf(&code, "cellSpurs", &[NID_CELL_SPURS_JOB_GUARD_RESET])
    }

    #[test]
    fn hle_cell_spurs_job_guard_reset_copies_ncount1_to_ncount0() {
        assert_eq!(
            crate::imports::nid_name(
                crate::imports::CELL_SPURS,
                NID_CELL_SPURS_JOB_GUARD_RESET
            ),
            Some("cellSpursJobGuardReset")
        );
        assert_eq!(
            crate::imports::nid_name(
                crate::imports::CELL_SPURS,
                NID_CELL_SPURS_RUN_JOB_CHAIN
            ),
            Some("cellSpursRunJobChain")
        );
        let guard = JOB_GUARD_ADDR as u32;
        let canary = JOB_GUARD_ADDR + 0x80;
        let mut code = Vec::new();
        // High 32 bits are ignored; only the low 32 bits address the guard.
        push_load_i64(
            &mut code,
            3,
            ((0x7abc_def0u64 << 32) | u64::from(guard)) as i64,
        );
        call_import(&mut code, 0);
        load_imm(&mut code, 10, PRX_OUT_ADDR as u32);
        code.push(std(3, 0, 10)); // save full 64-bit r3 return
        exit_r3(&mut code);
        let elf = prx_process_elf(&code, "cellSpurs", &[NID_CELL_SPURS_JOB_GUARD_RESET]);
        let run = |mut input: [u8; 0x80]| {
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.memory.write_bytes(JOB_GUARD_ADDR, &input).unwrap();
            cpu.memory.write_bytes(canary, &[0xaa; 4]).unwrap();
            cpu.run(3000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(0));
            assert_eq!(cpu.memory.read_u64(PRX_OUT_ADDR).unwrap(), 0);
            assert_eq!(cpu.memory.read_bytes(canary, 4).unwrap(), [0xaa; 4]);
            let actual = cpu.memory.read_bytes(JOB_GUARD_ADDR, 0x80).unwrap();
            let (ncount0, rest) = input.split_at_mut(0x04);
            ncount0.copy_from_slice(&rest[..0x04]);
            assert_eq!(actual, input);
            actual
        };

        let mut input = [0u8; 0x80];
        for (i, byte) in input.iter_mut().enumerate() {
            *byte = (i as u8).wrapping_mul(3).wrapping_add(0x11);
        }
        input[0x00..0x04].copy_from_slice(&0x5566_7788u32.to_be_bytes());
        input[0x04..0x08].copy_from_slice(&0x1122_3344u32.to_be_bytes());
        let actual = run(input);
        assert_eq!(
            &actual[0x00..0x04],
            &0x1122_3344u32.to_be_bytes(),
            "ncount0 is restored from ncount1"
        );
        assert_eq!(
            &actual[0x04..0x08],
            &0x1122_3344u32.to_be_bytes(),
            "ncount1 is unchanged"
        );

        // A zero ncount1 is copied normally; only ncount0 changes.
        input[0x00..0x04].copy_from_slice(&0x9999_aaaa_u32.to_be_bytes());
        input[0x04..0x08].copy_from_slice(&0u32.to_be_bytes());
        let actual = run(input);
        assert_eq!(&actual[0x00..0x04], &0u32.to_be_bytes());
    }

    #[test]
    fn hle_cell_spurs_job_guard_reset_validates_order_and_state() {
        let run = |job_guard: u64| {
            let elf = job_guard_reset_call_elf(job_guard);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            let mut input = [0u8; 0x80];
            for (i, byte) in input.iter_mut().enumerate() {
                *byte = (i as u8).wrapping_mul(5).wrapping_add(0x23);
            }
            input[0x00..0x04].copy_from_slice(&0x5566_7788u32.to_be_bytes());
            input[0x04..0x08].copy_from_slice(&0x1122_3344u32.to_be_bytes());
            cpu.memory.write_bytes(JOB_GUARD_ADDR, &input).unwrap();
            cpu.run(3000).unwrap();
            (cpu.lv2.exit_code.unwrap(), cpu, input)
        };
        let guard = JOB_GUARD_ADDR as u64;
        for (job_guard, expected) in [
            (0, 0x8041_0a11u32),                        // null pointer
            (0x1234_5678_0000_0000, 0x8041_0a11),       // high bits ignored -> null
            (guard + 4, 0x8041_0a10),                   // misaligned pointer
            (guard + 0x40, 0x8041_0a10),                // misaligned pointer
            (0x3000_0004, 0x8041_0a10),                 // alignment before mapping
            (guard, 0),                                 // success
        ] {
            let (exit, cpu, input) = run(job_guard);
            assert_eq!(exit, expected as i32, "exit for guard={job_guard:#x}");
            let mut expected_guard = input;
            if expected == 0 {
                expected_guard[0x00..0x04].copy_from_slice(&0x1122_3344u32.to_be_bytes());
            }
            assert_eq!(
                cpu.memory.read_bytes(JOB_GUARD_ADDR, 0x80).unwrap(),
                expected_guard,
                "guard contents for guard={job_guard:#x}"
            );
        }
    }

    #[test]
    fn hle_cell_spurs_job_guard_reset_unmapped_pointer_fails_loudly() {
        for job_guard in [0x3000_0000u64, 0xffff_ff80] {
            let elf = job_guard_reset_call_elf(job_guard);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            let input = [0x5a; 0x80];
            cpu.memory.write_bytes(JOB_GUARD_ADDR, &input).unwrap();
            let err = cpu.run(3000).unwrap_err();
            assert!(matches!(err, Error::Execution(_)), "{err}");
            let msg = err.to_string();
            assert!(msg.contains("cellSpursJobGuardReset"), "{msg}");
            assert!(
                msg.contains(&format!("job guard at {job_guard:#x} is not mapped")),
                "{msg}"
            );
            assert_eq!(
                cpu.memory.read_bytes(JOB_GUARD_ADDR, 0x80).unwrap(),
                input
            );
        }
    }

    const RUN_JOB_CHAIN_ADDR: u64 = 0x11800;
    const RUN_JOB_CHAIN_SPURS_ADDR: u64 = 0x4008_c800;

    fn run_job_chain_call_elf(job_chain: u64) -> Vec<u8> {
        let mut code = Vec::new();
        push_load_i64(&mut code, 3, job_chain as i64);
        call_import(&mut code, 0);
        load_imm(&mut code, 10, PRX_OUT_ADDR as u32);
        code.push(std(3, 0, 10)); // save full 64-bit r3 return
        exit_r3(&mut code);
        prx_process_elf(&code, "cellSpurs", &[NID_CELL_SPURS_RUN_JOB_CHAIN])
    }

    fn seed_run_job_chain(cpu: &mut Ppc64, workload_id: u32, jm_ver: u8, spurs: u64) {
        cpu.memory
            .write_u8(RUN_JOB_CHAIN_ADDR + 0x2d, jm_ver)
            .unwrap();
        cpu.memory
            .write_u32(RUN_JOB_CHAIN_ADDR + 0x74, workload_id)
            .unwrap();
        cpu.memory
            .write_u64(RUN_JOB_CHAIN_ADDR + 0x78, spurs)
            .unwrap();
    }

    #[test]
    fn hle_cell_spurs_run_job_chain_signals_workload_and_marks_handler_dirty() {
        assert_eq!(
            crate::imports::nid_name(
                crate::imports::CELL_SPURS,
                NID_CELL_SPURS_RUN_JOB_CHAIN
            ),
            Some("cellSpursRunJobChain")
        );
        let chain = RUN_JOB_CHAIN_ADDR;
        let spurs = RUN_JOB_CHAIN_SPURS_ADDR;
        // High 32 bits of r3 are ignored; only the low 32 bits address the
        // job chain.
        let elf = run_job_chain_call_elf((0x7abc_def0u64 << 32) | chain);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.map_zero(spurs, 0x1000).unwrap();
        // The 64-bit spurs field keeps only the low 32-bit guest address.
        seed_run_job_chain(&mut cpu, 0, 2, (0xfeed_faceu64 << 32) | spurs);
        let chain_before = cpu.memory.read_bytes(chain, 0x110).unwrap();
        // wid 0: SPURS1 flags, wklEnabled bit 31, state1[0]=RUNNABLE,
        // exception clear; signal1 keeps its other bits.
        cpu.memory.write_u8(spurs + 0x74, 0).unwrap();
        cpu.memory.write_u16(spurs + 0x70, 0x00ff).unwrap();
        cpu.memory.write_u32(spurs + 0xb0, 0x8000_0000).unwrap();
        cpu.memory.write_u8(spurs + 0x80, 2).unwrap();
        cpu.memory.write_u32(spurs + 0xd6c, 0).unwrap();
        cpu.memory.write_u8(spurs + 0xd64, 0).unwrap();
        cpu.memory.write_u8(spurs + 0xd65, 1).unwrap();
        cpu.run(3000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u64(PRX_OUT_ADDR).unwrap(), 0);
        assert_eq!(cpu.memory.read_u16(spurs + 0x70).unwrap(), 0x80ff);
        assert_eq!(cpu.memory.read_u16(spurs + 0x78).unwrap(), 0);
        assert_eq!(cpu.memory.read_u8(spurs + 0xd64).unwrap(), 1);
        // No handler thread is modelled or signalled; handlerWaiting stays put.
        assert_eq!(cpu.memory.read_u8(spurs + 0xd65).unwrap(), 1);
        assert_eq!(cpu.memory.read_u32(spurs + 0xd6c).unwrap(), 0);
        assert_eq!(cpu.memory.read_bytes(chain, 0x110).unwrap(), chain_before);

        // wid 19 in SPURS2 mode sets bit 3 of wklSignal2 and leaves
        // wklSignal1 alone.
        let elf = run_job_chain_call_elf(chain);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.map_zero(spurs, 0x1000).unwrap();
        seed_run_job_chain(&mut cpu, 19, 3, spurs);
        cpu.memory.write_u8(spurs + 0x74, 0xc0).unwrap();
        cpu.memory.write_u16(spurs + 0x70, 0x1234).unwrap();
        cpu.memory.write_u16(spurs + 0x78, 0x0001).unwrap();
        cpu.memory.write_u32(spurs + 0xb0, 0x8000_0000 >> 19).unwrap();
        cpu.memory.write_u8(spurs + 0xd0 + 3, 2).unwrap();
        cpu.memory.write_u32(spurs + 0xd6c, 0).unwrap();
        cpu.memory.write_u8(spurs + 0xd64, 0).unwrap();
        cpu.run(3000).unwrap();
        assert_eq!(cpu.lv2.exit_code, Some(0));
        assert_eq!(cpu.memory.read_u64(PRX_OUT_ADDR).unwrap(), 0);
        assert_eq!(cpu.memory.read_u16(spurs + 0x78).unwrap(), 0x1001);
        assert_eq!(cpu.memory.read_u16(spurs + 0x70).unwrap(), 0x1234);
        assert_eq!(cpu.memory.read_u8(spurs + 0xd64).unwrap(), 1);
    }

    #[test]
    fn hle_cell_spurs_run_job_chain_validates_order_and_state() {
        let chain = RUN_JOB_CHAIN_ADDR;
        let spurs = RUN_JOB_CHAIN_SPURS_ADDR;
        // Job chain pointer and field validation order.
        for (job_chain, workload_id, jm_ver, expected) in [
            (0u64, 0u32, 2u8, 0x8041_0a11u32), // null job chain
            (0x1234_5678_0000_0000, 0, 2, 0x8041_0a11), // high bits ignored
            (chain + 4, 0, 2, 0x8041_0a10),     // misaligned job chain
            (0x3000_0004, 0, 2, 0x8041_0a10),   // alignment before mapping
            (chain, 32, 2, 0x8041_0a02),        // workloadId >= 32
            (chain, 0xffff_ffff, 2, 0x8041_0a02),
            (chain, 32, 1, 0x8041_0a02),        // workloadId before jmVer
            (chain, 31, 1, 0x8041_0a09),        // jmVer <= 1 -> PERM
            (chain, 31, 0, 0x8041_0a09),
            (chain, 31, 2, 0), // wid 31 without SPURS2 flags still wakes up
        ] {
            let elf = run_job_chain_call_elf(job_chain);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.memory.map_zero(spurs, 0x1000).unwrap();
            seed_run_job_chain(&mut cpu, workload_id, jm_ver, spurs);
            let spurs_before = cpu.memory.read_bytes(spurs, 0x1000).unwrap();
            cpu.run(3000).unwrap();
            assert_eq!(
                cpu.lv2.exit_code,
                Some(expected as i32),
                "exit for chain={job_chain:#x} workload={workload_id} jmVer={jm_ver}"
            );
            assert_eq!(
                cpu.memory.read_u64(PRX_OUT_ADDR).unwrap(),
                u64::from(expected)
            );
            if expected == 0 {
                assert_eq!(cpu.memory.read_u8(spurs + 0xd64).unwrap(), 1);
            } else {
                assert_eq!(
                    cpu.memory.read_bytes(spurs, 0x1000).unwrap(),
                    spurs_before,
                    "chain errors leave spurs untouched"
                );
            }
        }

        // workloadId and jmVer are validated before the spurs pointer is
        // dereferenced, so an unmapped spurs pointer does not fail loudly.
        for (workload_id, jm_ver, expected) in [
            (32u32, 2u8, 0x8041_0a02u32),
            (0, 1, 0x8041_0a09),
        ] {
            let elf = run_job_chain_call_elf(chain);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            seed_run_job_chain(&mut cpu, workload_id, jm_ver, 0x3000_0000);
            cpu.run(3000).unwrap();
            assert_eq!(cpu.lv2.exit_code, Some(expected as i32));
        }

        // Null or misaligned spurs pointers return the WakeUp policy error
        // unchanged and are never dereferenced.
        for (spurs_pointer, expected) in [
            (0u64, 0x8041_0811u32),
            (0x1234_5678_0000_0000, 0x8041_0811),
            (4, 0x8041_0810),
            (0x1234_5678_0000_0004, 0x8041_0810),
            (0x3000_0004, 0x8041_0810),
        ] {
            let elf = run_job_chain_call_elf(chain);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            seed_run_job_chain(&mut cpu, 0, 2, spurs_pointer);
            cpu.run(3000).unwrap();
            assert_eq!(
                cpu.lv2.exit_code,
                Some(expected as i32),
                "exit for spurs={spurs_pointer:#x}"
            );
            assert_eq!(
                cpu.memory.read_u64(PRX_OUT_ADDR).unwrap(),
                u64::from(expected)
            );
        }

        let run_spurs = |workload_id: u32, setup: &dyn Fn(&mut Memory)| {
            let elf = run_job_chain_call_elf(chain);
            let (mut cpu, _) = load_executable(&elf).unwrap();
            cpu.memory.map_zero(spurs, 0x1000).unwrap();
            seed_run_job_chain(&mut cpu, workload_id, 2, spurs);
            setup(&mut cpu.memory);
            cpu.run(3000).unwrap();
            (cpu.lv2.exit_code.unwrap(), cpu)
        };

        // wid 19 without SF1_32_WORKLOADS: SendWorkloadSignal returns INVAL
        // (ignored), no signal bit is set, and WakeUp still sets handlerDirty.
        let (exit, cpu) = run_spurs(19, &|mem: &mut Memory| {
            mem.write_u8(spurs + 0x74, 0).unwrap();
            mem.write_u16(spurs + 0x78, 0x0001).unwrap();
            mem.write_u32(spurs + 0xb0, 0x8000_0000 >> 19).unwrap();
            mem.write_u8(spurs + 0xd0 + 3, 2).unwrap();
            mem.write_u32(spurs + 0xd6c, 0).unwrap();
        });
        assert_eq!(exit, 0);
        assert_eq!(cpu.memory.read_u16(spurs + 0x78).unwrap(), 0x0001);
        assert_eq!(cpu.memory.read_u8(spurs + 0xd64).unwrap(), 1);

        // wid 5 with its wklEnabled bit clear: SendWorkloadSignal returns SRCH
        // (ignored); WakeUp still sets handlerDirty.
        let (exit, cpu) = run_spurs(5, &|mem: &mut Memory| {
            mem.write_u16(spurs + 0x70, 0x8003).unwrap();
            mem.write_u8(spurs + 0x80 + 5, 2).unwrap();
            mem.write_u32(spurs + 0xb0, 0).unwrap();
        });
        assert_eq!(exit, 0);
        assert_eq!(cpu.memory.read_u16(spurs + 0x70).unwrap(), 0x8003);
        assert_eq!(cpu.memory.read_u8(spurs + 0xd64).unwrap(), 1);

        // wid 5 enabled but not RUNNABLE (state 1): no signal, WakeUp succeeds.
        let (exit, cpu) = run_spurs(5, &|mem: &mut Memory| {
            mem.write_u16(spurs + 0x70, 0x0003).unwrap();
            mem.write_u8(spurs + 0x80 + 5, 1).unwrap();
            mem.write_u32(spurs + 0xb0, 0x0400_0000).unwrap();
        });
        assert_eq!(exit, 0);
        assert_eq!(cpu.memory.read_u16(spurs + 0x70).unwrap(), 0x0003);
        assert_eq!(cpu.memory.read_u8(spurs + 0xd64).unwrap(), 1);

        // wid 5 enabled and RUNNABLE: sets bit 5 of wklSignal1.
        let (exit, cpu) = run_spurs(5, &|mem: &mut Memory| {
            mem.write_u16(spurs + 0x70, 0x0003).unwrap();
            mem.write_u8(spurs + 0x80 + 5, 2).unwrap();
            mem.write_u32(spurs + 0xb0, 0x0400_0000).unwrap();
        });
        assert_eq!(exit, 0);
        assert_eq!(cpu.memory.read_u16(spurs + 0x70).unwrap(), 0x0403);
        assert_eq!(cpu.memory.read_u8(spurs + 0xd64).unwrap(), 1);

        // Last SPURS1 workload (wid 15) uses wklState1[15] and bit 0 of
        // wklSignal1.
        let (exit, cpu) = run_spurs(15, &|mem: &mut Memory| {
            mem.write_u16(spurs + 0x70, 0x8000).unwrap();
            mem.write_u8(spurs + 0x80 + 15, 2).unwrap();
            mem.write_u32(spurs + 0xb0, 0x0001_0000).unwrap();
        });
        assert_eq!(exit, 0);
        assert_eq!(cpu.memory.read_u16(spurs + 0x70).unwrap(), 0x8001);

        // First SPURS2 workload (wid 16) uses wklState2[0] and bit 0 of
        // wklSignal2.
        let (exit, cpu) = run_spurs(16, &|mem: &mut Memory| {
            mem.write_u8(spurs + 0x74, 0x40).unwrap();
            mem.write_u16(spurs + 0x78, 0x0001).unwrap();
            mem.write_u8(spurs + 0xd0, 2).unwrap();
            mem.write_u32(spurs + 0xb0, 0x0000_8000).unwrap();
        });
        assert_eq!(exit, 0);
        assert_eq!(cpu.memory.read_u16(spurs + 0x78).unwrap(), 0x8001);

        // Nonzero exception: no signal, WakeUp returns POLICY STAT mapped to
        // CELL_SPURS_JOB_ERROR_STAT, and handlerDirty is not changed.
        let (exit, cpu) = run_spurs(0, &|mem: &mut Memory| {
            mem.write_u16(spurs + 0x70, 0x00ff).unwrap();
            mem.write_u8(spurs + 0x80, 2).unwrap();
            mem.write_u32(spurs + 0xb0, 0x8000_0000).unwrap();
            mem.write_u32(spurs + 0xd6c, 1).unwrap();
            mem.write_u8(spurs + 0xd64, 0).unwrap();
        });
        assert_eq!(exit, 0x8041_0a0fu32 as i32);
        assert_eq!(cpu.memory.read_u64(PRX_OUT_ADDR).unwrap(), 0x8041_0a0f);
        assert_eq!(cpu.memory.read_u16(spurs + 0x70).unwrap(), 0x00ff);
        assert_eq!(cpu.memory.read_u8(spurs + 0xd64).unwrap(), 0);
        assert_eq!(cpu.memory.read_u32(spurs + 0xd6c).unwrap(), 1);
    }

    #[test]
    fn hle_cell_spurs_run_job_chain_unmapped_pointers_fail_loudly() {
        let chain = RUN_JOB_CHAIN_ADDR;
        let spurs = RUN_JOB_CHAIN_SPURS_ADDR;

        // Unmapped job chain fails loudly before touching mapped spurs.
        let elf = run_job_chain_call_elf(0x3000_0000);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        cpu.memory.map_zero(spurs, 0x1000).unwrap();
        cpu.memory.write_bytes(spurs, &[0x5a; 0x100]).unwrap();
        let err = cpu.run(3000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellSpursRunJobChain"), "{msg}");
        assert!(
            msg.contains("job chain at 0x30000000 is not mapped"),
            "{msg}"
        );
        assert_eq!(cpu.memory.read_bytes(spurs, 0x100).unwrap(), [0x5a; 0x100]);

        // An aligned job chain crossing the end of the mapped page fails
        // loudly as a partially mapped job chain.
        let elf = run_job_chain_call_elf(0x11f00);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        let err = cpu.run(3000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellSpursRunJobChain"), "{msg}");
        assert!(
            msg.contains("job chain at 0x11f00 is not mapped"),
            "{msg}"
        );

        // Mapped job chain with an unmapped spurs pointer fails loudly and
        // leaves the job chain unchanged.
        let elf = run_job_chain_call_elf(chain);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_run_job_chain(&mut cpu, 0, 2, 0x3000_0000);
        let chain_before = cpu.memory.read_bytes(chain, 0x110).unwrap();
        let err = cpu.run(3000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellSpursRunJobChain"), "{msg}");
        assert!(msg.contains("spurs at 0x30000000 is not mapped"), "{msg}");
        assert_eq!(
            cpu.memory.read_bytes(chain, 0x110).unwrap(),
            chain_before
        );

        // A mapped spurs prefix that ends before the exception word at +0xd6c
        // fails loudly without partial writes.
        let elf = run_job_chain_call_elf(chain);
        let (mut cpu, _) = load_executable(&elf).unwrap();
        seed_run_job_chain(&mut cpu, 0, 2, 0x11e00);
        cpu.memory.write_bytes(0x11e00, &[0x5a; 0x200]).unwrap();
        let err = cpu.run(3000).unwrap_err();
        assert!(matches!(err, Error::Execution(_)), "{err}");
        let msg = err.to_string();
        assert!(msg.contains("cellSpursRunJobChain"), "{msg}");
        assert!(msg.contains("spurs at 0x11e00 is not mapped"), "{msg}");
        assert_eq!(
            cpu.memory.read_bytes(0x11e00, 0x200).unwrap(),
            [0x5a; 0x200]
        );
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
