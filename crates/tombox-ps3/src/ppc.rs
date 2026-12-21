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
//! * word atomic reservation instructions `lwarx`/`stwcx.` (one reservation,
//!   lost on a PPU thread switch; `ldarx`/`stdcx.` and other reservation forms
//!   are not implemented);
//! * basic double- and single-precision floating-point arithmetic/compare/
//!   conversion; `frsp`, `fctiw` and `fcfid` honor FPSCR[RN] (`fctiwz`
//!   truncates), while double and single-precision arithmetic supports only
//!   round-to-nearest-even; single-precision arithmetic (`fadds`, `fsubs`,
//!   `fmuls`, `fdivs`, `fsqrts`, `fmadds`, `fmsubs`, `fnmadds`, `fnmsubs`) uses
//!   f32 rounding; `stfs`/`stfsu` use the ISA `SINGLE` storage conversion
//!   (truncation, no FPSCR effect);
//! * VMX/AltiVec subset with 128-bit big-endian vector registers: `lvx`/`lvxl`,
//!   `stvx`/`stvxl`, `lvsl`/`lvsr`, element loads/stores, integer add/sub
//!   (wrapping and saturating with VSCR[SAT]), logical, pack/merge/splat,
//!   min/max, rotate/shift, multiply, compares with CR6 dot record, `vperm`,
//!   `vsel`, `vsldoi`, `vmaddfp`/`vnmsubfp`, vector FP add/sub/max/min/compare,
//!   `mfvscr`/`mtvscr`; `vrefp`/`vrsqrtefp`/`vexptefp`/`vlogefp` fail loudly;
//! * `mfspr`/`mtspr` for LR, CTR, XER and VRSAVE; `mftb` for TB/TBU; `mfcr`/
//!   `mtcrf`; `sync`/`isync`/cache hints as no-ops;
//! * `fctid`/`fctidz`, `frin`/`frip`/`friz`/`frim`, and exact single/double
//!   `fre`/`fres`/`frsqrte`/`frsqrtes` estimates;
//! * `sc` dispatches to the LV2 syscall subset in [`crate::lv2`], with `ppc.rs`
//!   handling PPU thread exit/priority and cooperative semaphore blocking;
//!   [`Ppc64::run`] stops when a process-exit syscall records an exit code;
//! * cooperative round-robin PPU threads: per-thread saved register state,
//!   stack/TLS from `sysPrxForUser` `sys_ppu_thread_create`, a 10,000-step
//!   time slice, exit through syscall 41/HLE `sys_ppu_thread_exit`/`blr`, and
//!   blocking semaphore/lwmutex waits;
//! * PS3 Cell LV2 process entry (`ELFOSABI_CELL_LV2` or SCE/TLS headers):
//!   argc/argv/envp/envc in r3-r6, main thread id r7, PT_TLS descriptor
//!   r8-r10 and LV2 page size r12;
//! * `PT_PROC_PRX_PARAM` import parsing (`crate::imports`): every libstub slot
//!   is replaced with a `{code, toc}` descriptor whose code address is an HLE
//!   trap handled in [`Ppc64::step`]; implemented HLE imports include
//!   `sys_initialize_tls`, `sys_lwmutex_*`, `sys_time_get_system_time`,
//!   `sys_ppu_thread_get_id`, `sys_ppu_thread_create`/`sys_ppu_thread_exit`,
//!   `sys_net_initialize_network_ex`,
//!   `_sys_process_atexitspawn`/`_sys_process_at_Exitspawn`,
//!   `cellNetCtlInit`/`Term`/`GetState`, `cellSysmodule*`,
//!   `cellSysutilRegisterCallback`, `cellVideoOutGetState` (modeled primary
//!   output state; default 720p 16:9, updated by `cellVideoOutConfigure`),
//!   `cellVideoOutGetResolution` (resolution ID to big-endian width/height
//!   lookup), `cellVideoOutGetResolutionAvailability` (boolean availability
//!   for the modeled primary 720p 16:9 mode), `cellVideoOutConfigure`
//!   (validates the configuration, records resolution/format/aspect/pitch and
//!   sets the `requested_vsync` boolean; no video backend),
//!   `cellGcmSys` `cellGcmInit2_xB70B4AD3`
//!   (RSX local-memory path only), `cellGcmMapEaIoAddress` (page-map
//!   recording only), `cellGcmGetConfiguration` (copies the recorded config
//!   to guest memory), `cellGcmGetControlRegister` (returns 0 before init
//!   and the modeled control-register address after init) and
//!   `cellGcmGetLabelAddress` (returns a mapped synthetic label slot after
//!   init; fails loudly before init), `cellGcmSetFlipMode` (records the
//!   RPCS3 `requested_vsync` boolean only; no RSX backend consumes it),
//!   `cellGcmSetDisplayBuffer` (records one of eight display-buffer records
//!   and the count after init; `id > 7` returns `CELL_GCM_ERROR_FAILURE`;
//!   no guest-visible display-info array or RSX consumer exists),
//!   `cellGcmAddressToOffset` (maps local-memory addresses or 1 MiB EA-to-IO
//!   page table entries to RSX offsets; fails loudly before init and for an
//!   invalid output pointer on the success path; no RSX IO consumer exists),
//!   `cellVideoOutSetGamma`, `sys_fs`
//!   `cellFsStat`/`cellFsOpen`/`cellFsLseek`/
//!   `cellFsRead` with a minimal root/device-root VFS (an attached disc image
//!   backs `/dev_bdvd` file stat/open/read; opened files return read-only
//!   descriptors from 3 with per-descriptor offsets that `cellFsLseek`
//!   repositions and `cellFsRead` advances), a minimal `cellSpurs` subset
//!   (attribute/initialize, job-chain attribute/create, job-guard initialize,
//!   taskset create, event-flag initialize/attach/set/wait/try-wait, task LS
//!   patterns and create-task execution on the SPU interpreter) and the
//!   `cellSync` Mutex, Barrier, Rwm, Queue and
//!   LFQueue API (the four hidden `_cellSyncLFQueue...2` NIDs are implemented;
//!   blocking waits and waiter callbacks fail loudly; ANY2ANY low-level
//!   push/pop is implemented and only fails loudly when it would block).
//!
//! Not supported (fails loudly):
//! * system calls (`sc`) outside the LV2 subset in [`crate::lv2`];
//! * PRX imports without an implemented HLE handler (the error names library,
//!   NID, stub address and HLE PC); `ET_DYN`/PRX modules are not loaded;
//! * privileged instructions (`mfmsr`, `mtmsr`, `rfi`, TLB ops);
//! * doubleword and other atomic reservation instructions (`ldarx`, `stdcx.`);
//! * VMX instructions outside the implemented subset (estimates `vrefp`,
//!   `vrsqrtefp`, `vexptefp`, `vlogefp`; other opcodes/forms);
//! * other SPRs, `dcbz`, indexed floating-point loads/stores, FP `Rc=1`;
//! * `lmw`/`stmw`, non-default FPSCR rounding modes for arithmetic, and
//!   invalid forms such as `mulh*` with OE=1, integer load update with
//!   RA=0 or RA=RT, or store/FP load update with RA=0;
//! * any other opcode or extended opcode.
//!
//! FPSCR exception flags/traps and alignment exceptions are not modelled
//! (unaligned multi-byte accesses succeed). `mfocrf` is decoded as `mfcr`
//! (all CR fields are returned).

use crate::disc::DiscImage;
use crate::elf::{ElfFile, ElfHeader, ProgramHeader, ET_DYN, ET_EXEC, PT_LOAD, PT_TLS};
use crate::imports::{self, HleImport, PrxImport};
use crate::lv2::{
    Lv2, SemaphoreAcquire, CELL_EBUSY, CELL_EDEADLK, CELL_EFAULT, CELL_EINVAL,
    CELL_EKRESOURCE, CELL_EPERM, CELL_ESRCH,
};
use crate::self_file::{SelfFile, SelfPayload};
use crate::spu::SpuTask;
use crate::{Error, Result};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub const PAGE_SIZE: usize = 4096;
pub const MAX_MEMORY_BYTES: u64 = 256 * 1024 * 1024;
pub const STACK_SIZE: u64 = 1024 * 1024;
/// Top of the initial stack mapped by [`Ppc64::load_elf`].
pub const STACK_TOP: u64 = 0x0000_0000_7fff_0000;
/// ELF OS/ABI value used by PS3 Cell LV2 executables.
pub const ELFOSABI_CELL_LV2: u8 = 102;
/// Base of the main thread's TLS area allocated by `sys_initialize_tls`.
pub const TLS_AREA_BASE: u64 = 0x0e00_0000;
/// Static TLS block bias: TLS variables are at `r13 - 0x7000`.
const TLS_BLOCK_BIAS: u64 = 0x7000;
/// LV2 page size passed to a PS3 process entry in r12.
const LV2_PAGE_SIZE: u64 = 0x10_0000;
/// Synthetic return PC for PPU thread entry functions that execute `blr`.
const THREAD_EXIT_PC: u64 = 0x3f02_0000;
/// Base of the mapped PPU thread stack region (grows upward).
const THREAD_STACK_BASE: u64 = 0x2000_0000;
/// Stack alignment used by `sys_ppu_thread_create` allocation.
const THREAD_STACK_ALIGN: u64 = 64 * 1024;
/// Cooperative scheduler time slice in instructions when several threads are ready.
const THREAD_QUANTUM: u64 = 10_000;
/// `argv[0]` passed to a PS3 process entry.
const PROCESS_ARGV0: &[u8] = b"/dev_bdvd/PS3_GAME/USRDIR/EBOOT.BIN\0";
/// PS3 `sys_lwmutex_t` owner value when unlocked (`lwmutex_free`).
const LWMUTEX_FREE: u32 = 0xffff_ffff;
/// PS3 lwmutex attribute bits (sys_sync.h): recursive flag and protocol values.
const SYS_SYNC_RECURSIVE: u32 = 0x10;
const SYS_SYNC_NOT_RECURSIVE: u32 = 0x20;
const CELL_ENOENT: u32 = 0x8001_0006;
const CELL_EISDIR: u32 = 0x8001_0012;
const CELL_EBADF: u32 = 0x8001_002a;
const CELL_ENAMETOOLONG: u32 = 0x8001_0034;
const CELL_ENOTMOUNTED: u32 = 0x8001_003a;
const CELL_SYSUTIL_CALLBACK_SLOTS: usize = 4;
const CELL_SYSUTIL_ERROR_VALUE: u32 = 0x8002_b102;
/// `cellGcmSys` error codes (PS3 SDK / RPCS3 `cellGcmSys.h`).
const CELL_GCM_ERROR_FAILURE: u32 = 0x8021_00ff;
const CELL_GCM_ERROR_INVALID_VALUE: u32 = 0x8021_0003;
const CELL_GCM_ERROR_INVALID_ALIGNMENT: u32 = 0x8021_0004;
/// RPCS3 `cellGcmInitInternal` RSX local-memory base and command-buffer layout.
const CELL_GCM_LOCAL_MEMORY_BASE: u32 = 0xC000_0000;
/// Dedicated synthetic guest page that holds the `CellGcmContextData`
/// (outside the user heap pool `0x4000_0000..0x5000_0000` and local memory).
const CELL_GCM_CONTEXT_ADDR: u32 = 0x6E00_0000;
/// RPCS3 derives `gcm_info.control_addr` as `fifo.dma_address + 0x40`.
/// This minimal model has no RSX DMA-control allocation, so the control
/// register lives at offset `0x40` in the synthetic context page instead.
const CELL_GCM_CONTROL_OFFSET: u32 = 0x40;
const CELL_GCM_CONTROL_ADDR: u32 = CELL_GCM_CONTEXT_ADDR + CELL_GCM_CONTROL_OFFSET;
/// Synthetic reports page holding RSX labels. RPCS3 sets
/// `fw.label_addr = *lpar_reports` and returns `fw.label_addr + 0x10 * index`;
/// the 256 `u8` label indices span one 4 KiB page.
const CELL_GCM_LABEL_ADDR: u32 = CELL_GCM_CONTEXT_ADDR + PAGE_SIZE as u32;
/// Stride between RPCS3 `cellGcmGetLabelAddress` label slots.
const CELL_GCM_LABEL_STRIDE: u32 = 0x10;
/// Initial PUT/GET FIFO offsets after GCM init (`base + 0x1000` is the
/// command-buffer begin) and the documented initial REF value.
const CELL_GCM_INITIAL_FIFO_OFFSET: u32 = 0x1000;
const CELL_GCM_INITIAL_REF: u32 = 0xffff_ffff;
pub(crate) const CELL_GCM_COMMAND_RESERVE: u32 = 0x1000;
const CELL_GCM_FIRST_SEGMENT_SIZE: u32 = 32 * 1024;
const CELL_GCM_MEMORY_FREQUENCY: u32 = 650_000_000;
const CELL_GCM_CORE_FREQUENCY: u32 = 500_000_000;
/// Size of big-endian `CellGcmConfig` (six `u32` fields).
const CELL_GCM_CONFIG_SIZE: u64 = 24;
/// RPCS3 `gcm_enums.h` `CELL_GCM_DISPLAY_VSYNC`: the only mode that enables
/// `requested_vsync` in `cellGcmSetFlipMode`.
const CELL_GCM_DISPLAY_VSYNC: u32 = 2;
/// Number of display buffers RPCS3 accepts (`id` 0..=7).
const CELL_GCM_MAX_DISPLAY_BUFFERS: usize = 8;
/// `cellGcmMapEaIoAddress` 1 MiB page size, table sizes and RPCS3 limits.
const CELL_GCM_PAGE_SIZE: u32 = 0x10_0000;
const CELL_GCM_EA_PAGE_COUNT: usize = 0xC00;
const CELL_GCM_IO_PAGE_COUNT: usize = 0x200;
const CELL_GCM_MAIN_MEMORY_SIZE: u32 = 0x1000_0000;
const CELL_GCM_MAX_IO_MAP_SIZE: u32 = 0x2000_0000;
const CELL_GCM_UNMAPPED_PAGE: u16 = 0xffff;
const CELL_FS_MAX_FS_PATH_LENGTH: usize = 1024;
const CELL_FS_S_IFDIR: u32 = 0o040000;
const CELL_FS_S_IFREG: u32 = 0o100000;
const CELL_FS_STAT_SIZE: u64 = 52;
const CELL_FS_O_RDONLY: u32 = 0;
const CELL_FS_SEEK_SET: u32 = 0;
const CELL_FS_SEEK_CUR: u32 = 1;
const CELL_FS_SEEK_END: u32 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CellFsDevice {
    Bdvd,
    AppHome,
    Flash,
    Hdd0,
}

#[derive(Clone, Copy)]
struct CellFsMount {
    device: CellFsDevice,
    read_only: bool,
    no_uid_gid: bool,
    block_size: u64,
}

enum CellFsTarget {
    Root,
    MountRoot(CellFsMount),
    BelowMount {
        mount: CellFsMount,
        relative_path: String,
    },
}

/// Optional disc image shared by cloned CPU states for `/dev_bdvd` reads.
#[derive(Clone)]
struct SharedDisc(Rc<RefCell<DiscImage>>);

impl std::fmt::Debug for SharedDisc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SharedDisc(..)")
    }
}

/// State of one read-only guest file descriptor opened from the disc.
#[derive(Clone, Debug)]
struct CellFsOpenFile {
    /// Disc-relative path of the open file (used by `cellFsRead`).
    relative_path: String,
    /// File size in bytes captured at open time (used by `CELL_FS_SEEK_END`
    /// and to bound `cellFsRead`).
    size: u64,
    /// Current absolute byte offset (repositioned by `cellFsLseek` and advanced
    /// by `cellFsRead`).
    offset: u64,
}
const CELL_SYSMODULE_ERROR_UNKNOWN: u32 = 0x8001_2002;
const CELL_SYSMODULE_ERROR_UNLOADED: u32 = 0x8001_2003;
const CELL_VIDEO_OUT_ERROR_ILLEGAL_CONFIGURATION: u32 = 0x8002_b221;
const CELL_VIDEO_OUT_ERROR_ILLEGAL_PARAMETER: u32 = 0x8002_b222;
const CELL_VIDEO_OUT_ERROR_PARAMETER_OUT_OF_RANGE: u32 = 0x8002_b223;
const CELL_VIDEO_OUT_ERROR_DEVICE_NOT_FOUND: u32 = 0x8002_b224;
const CELL_VIDEO_OUT_ERROR_UNSUPPORTED_VIDEO_OUT: u32 = 0x8002_b225;
const CELL_VIDEO_OUT_ERROR_UNSUPPORTED_DISPLAY_MODE: u32 = 0x8002_b226;
/// `CellVideoOutConfiguration` size and modeled `CellVideoOutState` values.
const CELL_VIDEO_OUT_CONFIGURATION_SIZE: u64 = 16;
const CELL_VIDEO_OUT_STATE_SIZE: u64 = 16;
const CELL_VIDEO_OUT_OUTPUT_STATE_ENABLED: u8 = 0;
const CELL_VIDEO_OUT_COLOR_SPACE_RGB: u8 = 0x01;
const CELL_VIDEO_OUT_SCAN_MODE_PROGRESSIVE: u8 = 1;
const CELL_VIDEO_OUT_DISPLAY_CONVERSION_NONE: u8 = 0;
const CELL_VIDEO_OUT_ASPECT_AUTO: u32 = 0;
const CELL_VIDEO_OUT_ASPECT_4_3: u8 = 1;
const CELL_VIDEO_OUT_ASPECT_16_9: u8 = 2;
const CELL_VIDEO_OUT_REFRESH_RATE_59_94HZ: u16 = 0x0001;
/// `CellVideoOutResolution` size and RPCS3 `CellVideoOutResolutionId` values.
const CELL_VIDEO_OUT_RESOLUTION_SIZE: u64 = 4;
const CELL_VIDEO_OUT_RESOLUTION_1080: u32 = 1;
const CELL_VIDEO_OUT_RESOLUTION_720: u32 = 2;
const CELL_VIDEO_OUT_RESOLUTION_480: u32 = 4;
const CELL_VIDEO_OUT_RESOLUTION_576: u32 = 5;
const CELL_VIDEO_OUT_RESOLUTION_1600X1080: u32 = 0x0a;
const CELL_VIDEO_OUT_RESOLUTION_1440X1080: u32 = 0x0b;
const CELL_VIDEO_OUT_RESOLUTION_1280X1080: u32 = 0x0c;
const CELL_VIDEO_OUT_RESOLUTION_960X1080: u32 = 0x0d;
const CELL_VIDEO_OUT_RESOLUTION_720_3D_FRAME_PACKING: u32 = 0x81;
const CELL_VIDEO_OUT_RESOLUTION_1024X720_3D_FRAME_PACKING: u32 = 0x88;
const CELL_VIDEO_OUT_RESOLUTION_960X720_3D_FRAME_PACKING: u32 = 0x89;
const CELL_VIDEO_OUT_RESOLUTION_800X720_3D_FRAME_PACKING: u32 = 0x8a;
const CELL_VIDEO_OUT_RESOLUTION_640X720_3D_FRAME_PACKING: u32 = 0x8b;
const CELL_VIDEO_OUT_RESOLUTION_720_DUALVIEW_FRAME_PACKING: u32 = 0x91;
const CELL_VIDEO_OUT_RESOLUTION_1024X720_DUALVIEW_FRAME_PACKING: u32 = 0x98;
const CELL_VIDEO_OUT_RESOLUTION_960X720_DUALVIEW_FRAME_PACKING: u32 = 0x99;
const CELL_VIDEO_OUT_RESOLUTION_800X720_DUALVIEW_FRAME_PACKING: u32 = 0x9a;
const CELL_VIDEO_OUT_RESOLUTION_640X720_DUALVIEW_FRAME_PACKING: u32 = 0x9b;
/// `cellSpurs` core error codes and attribute layout (PS3 SDK / RPCS3).
const CELL_SPURS_CORE_ERROR_INVAL: u32 = 0x8041_0702;
const CELL_SPURS_CORE_ERROR_STAT: u32 = 0x8041_070f;
const CELL_SPURS_CORE_ERROR_ALIGN: u32 = 0x8041_0710;
const CELL_SPURS_CORE_ERROR_NULL_POINTER: u32 = 0x8041_0711;
const CELL_SPURS_JOB_ERROR_INVAL: u32 = 0x8041_0a02;
const CELL_SPURS_JOB_ERROR_NOMEM: u32 = 0x8041_0a04;
const CELL_SPURS_JOB_ERROR_PERM: u32 = 0x8041_0a09;
const CELL_SPURS_JOB_ERROR_STAT: u32 = 0x8041_0a0f;
const CELL_SPURS_JOB_ERROR_ALIGN: u32 = 0x8041_0a10;
const CELL_SPURS_JOB_ERROR_NULL_POINTER: u32 = 0x8041_0a11;
const CELL_SPURS_POLICY_MODULE_ERROR_ALIGN: u32 = 0x8041_0810;
const CELL_SPURS_POLICY_MODULE_ERROR_NULL_POINTER: u32 = 0x8041_0811;
const CELL_SPURS_TASK_ERROR_AGAIN: u32 = 0x8041_0901;
const CELL_SPURS_TASK_ERROR_INVAL: u32 = 0x8041_0902;
const CELL_SPURS_TASK_ERROR_NOMEM: u32 = 0x8041_0904;
const CELL_SPURS_TASK_ERROR_PERM: u32 = 0x8041_0909;
const CELL_SPURS_TASK_ERROR_BUSY: u32 = 0x8041_090a;
const CELL_SPURS_TASK_ERROR_STAT: u32 = 0x8041_090f;
const CELL_SPURS_TASK_ERROR_ALIGN: u32 = 0x8041_0910;
const CELL_SPURS_TASK_ERROR_NULL_POINTER: u32 = 0x8041_0911;
const CELL_SPURS_EVENT_FLAG_SPU2PPU: u8 = 1;
const CELL_SPURS_EVENT_FLAG_ANY2ANY: u8 = 3;
const CELL_SPURS_EVENT_FLAG_INVALID_SPU_PORT: u8 = 0xff;
const CELL_SPURS_JOB_CHAIN_ATTRIBUTE_SIZE: u64 = 0x40;
const CELL_SPURS_JOB_CHAIN_SIZE: u64 = 0x110;
const CELL_SPURS_JOB_REVISION_1: u8 = 1;
const CELL_SPURS_JOB_GUARD_SIZE: u64 = 0x80;
const CELL_SPURS_MAX_WORKLOAD2: u32 = 32;
const CELL_SPURS_TASKSET_SIZE: u64 = 128 * 50;
const CELL_SPURS_EVENT_FLAG_SIZE: u64 = 128;
const CELL_SPURS_EVENT_FLAG_MAX_WORKLOAD2: u32 = 32;
const CELL_SPURS_EVENT_FLAG_CLEAR_LAST: u32 = 1;
const CELL_SPURS_EVENT_FLAG_DIRECTION_LAST: u32 = 3;
const CELL_SPURS_MAX_TASK: u32 = 128;
const CELL_SPURS_TASK_EXECUTION_CONTEXT_SIZE: u32 = 1024;
const CELL_SPURS_TASKSET_TASK_INFO_OFFSET: u64 = 0x80;
const CELL_SPURS_TASKSET_ENABLED_OFFSET: u64 = 0x30;
const CELL_SPURS_TASKSET_PENDING_READY_OFFSET: u64 = 0x20;
const CELL_SPURS_ATTRIBUTE_SIZE: u64 = 0x200;
const CELL_SPURS_ATTRIBUTE_PREFIX_OFFSET: u64 = 0x15;
const CELL_SPURS_ATTRIBUTE_PREFIX_SIZE_OFFSET: u64 = 0x24;
const CELL_SPURS_ATTRIBUTE_FLAGS_OFFSET: u64 = 0x28;
const CELL_SPURS_NAME_MAX_LENGTH: u32 = 15;
const CELL_SPURS_SAF_SPU_TGT_EXCLUSIVE_NON_CONTEXT: u32 = 0x2000_0000;
const CELL_SPURS_SAF_SPU_MEMORY_CONTAINER_SET: u32 = 0x4000_0000;
const CELL_SPURS_SAF_EXIT_IF_NO_WORK: u32 = 0x0000_0001;
const CELL_SPURS_SAF_SECOND_VERSION: u32 = 0x0000_0004;
const CELL_SPURS_WKL_STATE_RUNNABLE: u8 = 2;
const CELL_SPURS_SF1_32_WORKLOADS: u8 = 0x40;
const CELL_SPURS_SF1_EXIT_IF_NO_WORK: u8 = 0x80;
const CELL_SPURS_SIZE: u64 = 0x1000;
const CELL_SPURS_SIZE2: u64 = 0x2000;
const SYS_SPU_THREAD_GROUP_TYPE_NORMAL: u32 = 0;
const SYS_SPU_THREAD_GROUP_TYPE_EXCLUSIVE_NON_CONTEXT: u32 = 0x18;
/// `CellSpurs` guest-structure offsets (PS3 SDK / RPCS3 cellSpurs.h).
const CELL_SPURS_WKL_FLAG_OFFSET: u64 = 0x6c;
const CELL_SPURS_WKL_SIGNAL1_OFFSET: u64 = 0x70;
const CELL_SPURS_FLAGS1_OFFSET: u64 = 0x74;
const CELL_SPURS_NSPUS_OFFSET: u64 = 0x76;
const CELL_SPURS_WKL_FLAG_RECEIVER_OFFSET: u64 = 0x77;
const CELL_SPURS_WKL_SIGNAL2_OFFSET: u64 = 0x78;
const CELL_SPURS_WKL_STATE1_OFFSET: u64 = 0x80;
const CELL_SPURS_WKL_ENABLED_OFFSET: u64 = 0xb0;
const CELL_SPURS_SYS_SRV_PREEMPT_WKL_ID_OFFSET: u64 = 0xc0;
const CELL_SPURS_WKL_STATE2_OFFSET: u64 = 0xd0;
const CELL_SPURS_TRACE_BUFFER_OFFSET: u64 = 0x900;
const CELL_SPURS_UNK11_OFFSET: u64 = 0x988;
const CELL_SPURS_UNK12_OFFSET: u64 = 0x98c;
const CELL_SPURS_UNK13_OFFSET: u64 = 0x990;
const CELL_SPURS_WKL_INFO_SYS_SRV_OFFSET: u64 = 0xd00;
const CELL_SPURS_PPU0_OFFSET: u64 = 0xd20;
const CELL_SPURS_PPU1_OFFSET: u64 = 0xd28;
const CELL_SPURS_HANDLER_DIRTY_OFFSET: u64 = 0xd64;
const CELL_SPURS_HANDLER_WAITING_OFFSET: u64 = 0xd65;
const CELL_SPURS_HANDLER_EXITING_OFFSET: u64 = 0xd66;
const CELL_SPURS_ENABLE_EH_OFFSET: u64 = 0xd68;
const CELL_SPURS_EXCEPTION_OFFSET: u64 = 0xd6c;
const CELL_SPURS_SPU_IMAGE_OFFSET: u64 = 0xd70;
const CELL_SPURS_FLAGS_OFFSET: u64 = 0xd80;
const CELL_SPURS_SPU_PRIORITY_OFFSET: u64 = 0xd84;
const CELL_SPURS_PPU_PRIORITY_OFFSET: u64 = 0xd88;
const CELL_SPURS_PREFIX_OFFSET: u64 = 0xd8c;
const CELL_SPURS_PREFIX_SIZE_OFFSET: u64 = 0xd9b;
const CELL_SPURS_REVISION_OFFSET: u64 = 0xda0;
const CELL_SPURS_SDK_VERSION_OFFSET: u64 = 0xda4;
const CELL_SPURS_EVENT_PORT_MUX_OFFSET: u64 = 0xf00;
const CELL_SPURS_SPU_IMAGE_TYPE_USER: u32 = 0;
const CELL_SPURS_KERNEL1_ENTRY_ADDR: u32 = 0x818;
const CELL_SPURS_KERNEL2_ENTRY_ADDR: u32 = 0x848;
/// `cellSync` error codes (PS3 SDK / RPCS3 cellSync.h).
const CELL_SYNC_ERROR_AGAIN: u32 = 0x8041_0101;
const CELL_SYNC_ERROR_INVAL: u32 = 0x8041_0102;
const CELL_SYNC_ERROR_PERM: u32 = 0x8041_0109;
const CELL_SYNC_ERROR_BUSY: u32 = 0x8041_010a;
const CELL_SYNC_ERROR_ABORT: u32 = 0x8041_010c;
const CELL_SYNC_ERROR_STAT: u32 = 0x8041_010f;
const CELL_SYNC_ERROR_ALIGN: u32 = 0x8041_0110;
const CELL_SYNC_ERROR_NULL_POINTER: u32 = 0x8041_0111;
/// `cellSync` guest structure sizes and types (PS3 SDK / RPCS3 cellSync.h).
const CELL_SYNC_MUTEX_SIZE: u64 = 4;
const CELL_SYNC_BARRIER_SIZE: u64 = 4;
const CELL_SYNC_RWM_SIZE: u64 = 16;
const CELL_SYNC_QUEUE_SIZE: u64 = 32;
const CELL_SYNC_LFQUEUE_SIZE: u64 = 128;
const CELL_SYNC_LFQUEUE_ALIGN: u64 = 128;
const CELL_SYNC_QUEUE_MASK: u32 = 0x00ff_ffff;
const CELL_SYNC_QUEUE_SPU2PPU: u32 = 1;
const CELL_SYNC_QUEUE_PPU2SPU: u32 = 2;
const CELL_SYNC_QUEUE_ANY2ANY: u32 = 3;
/// LFQueue SDK-version threshold for the init-stat checks (RPCS3 cellSync).
const CELL_SYNC_SDK_VERSION_THRESHOLD: i32 = 0x0017_ffff;
const CELL_SYNC_SDK_VERSION_FALLBACK: i32 = 0x0046_0000;

/// Guest-memory copy of a 128-byte, 128-byte-aligned `CellSyncLFQueue`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SyncLfQueue {
    /// `pop1` / `pop3` union: `h1`, `h2`, `h3`, `h4` at `0x00..0x08`.
    pop1: [u16; 4],
    /// `push1` / `push3` union: `h5`, `h6`, `h7`, `h8` at `0x08..0x10`.
    push1: [u16; 4],
    size: u32,
    depth: u32,
    buffer: u64,
    bs: [u8; 4],
    direction: u32,
    v1: u32,
    init: i32,
    push2: u16,
    hs1: [u16; 15],
    pop2: u16,
    hs2: [u16; 15],
    ea_signal: u64,
    v2: u32,
    eq_id: u32,
}

impl SyncLfQueue {
    fn from_bytes(b: &[u8]) -> Self {
        let r16 = |o: usize| u16::from_be_bytes([b[o], b[o + 1]]);
        let r32 = |o: usize| u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let r64 = |o: usize| u64::from_be_bytes(b[o..o + 8].try_into().unwrap());
        let mut q = Self::default();
        for (i, h) in q.pop1.iter_mut().enumerate() {
            *h = r16(i * 2);
        }
        for (i, h) in q.push1.iter_mut().enumerate() {
            *h = r16(0x08 + i * 2);
        }
        q.size = r32(0x10);
        q.depth = r32(0x14);
        q.buffer = r64(0x18);
        q.bs.copy_from_slice(&b[0x20..0x24]);
        q.direction = r32(0x24);
        q.v1 = r32(0x28);
        q.init = r32(0x2c) as i32;
        q.push2 = r16(0x30);
        for (i, h) in q.hs1.iter_mut().enumerate() {
            *h = r16(0x32 + i * 2);
        }
        q.pop2 = r16(0x50);
        for (i, h) in q.hs2.iter_mut().enumerate() {
            *h = r16(0x52 + i * 2);
        }
        q.ea_signal = r64(0x70);
        q.v2 = r32(0x78);
        q.eq_id = r32(0x7c);
        q
    }

    fn to_bytes(&self) -> [u8; 128] {
        let mut b = [0u8; 128];
        let w16 = |b: &mut [u8; 128], o: usize, v: u16| {
            b[o..o + 2].copy_from_slice(&v.to_be_bytes());
        };
        for (i, h) in self.pop1.iter().enumerate() {
            w16(&mut b, i * 2, *h);
        }
        for (i, h) in self.push1.iter().enumerate() {
            w16(&mut b, 0x08 + i * 2, *h);
        }
        b[0x10..0x14].copy_from_slice(&self.size.to_be_bytes());
        b[0x14..0x18].copy_from_slice(&self.depth.to_be_bytes());
        b[0x18..0x20].copy_from_slice(&self.buffer.to_be_bytes());
        b[0x20..0x24].copy_from_slice(&self.bs);
        b[0x24..0x28].copy_from_slice(&self.direction.to_be_bytes());
        b[0x28..0x2c].copy_from_slice(&self.v1.to_be_bytes());
        b[0x2c..0x30].copy_from_slice(&(self.init as u32).to_be_bytes());
        w16(&mut b, 0x30, self.push2);
        for (i, h) in self.hs1.iter().enumerate() {
            w16(&mut b, 0x32 + i * 2, *h);
        }
        w16(&mut b, 0x50, self.pop2);
        for (i, h) in self.hs2.iter().enumerate() {
            w16(&mut b, 0x52 + i * 2, *h);
        }
        b[0x70..0x78].copy_from_slice(&self.ea_signal.to_be_bytes());
        b[0x78..0x7c].copy_from_slice(&self.v2.to_be_bytes());
        b[0x7c..0x80].copy_from_slice(&self.eq_id.to_be_bytes());
        b
    }
}

const SPR_XER: u32 = 1;
const SPR_LR: u32 = 8;
const SPR_CTR: u32 = 9;
const SPR_VRSAVE: u32 = 256;
const SPR_TB: u32 = 268;
const SPR_TBU: u32 = 269;
/// ELF program header execute permission flag.
const PF_X: u32 = 1;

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

/// RPCS3 `gcmGetLocalMemorySize(sdk_version)`: usable RSX local memory size.
fn gcm_local_memory_size(sdk_version: u32) -> u32 {
    if sdk_version >= 0x0022_0000 {
        0x0F90_0000 // 249 MiB
    } else if sdk_version >= 0x0020_0000 {
        0x0F20_0000 // 242 MiB
    } else if sdk_version >= 0x0019_0000 {
        0x0EA0_0000 // 234 MiB
    } else if sdk_version >= 0x0018_0000 {
        0x0E80_0000 // 232 MiB
    } else {
        0x0E00_0000 // 224 MiB
    }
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

/// RPCS3 `_IntGetResolutionInfo`: resolution ID to `(width, height)` pixels.
/// The raw IDs `0x64`, `0x82`, `0x83`, `0x92` and `0xa1` have no
/// `CellVideoOutResolutionId` enumerant in RPCS3 but are accepted there.
fn cell_video_out_resolution(resolution_id: u32) -> Option<(u16, u16)> {
    Some(match resolution_id {
        CELL_VIDEO_OUT_RESOLUTION_1080 => (0x780, 0x438),
        CELL_VIDEO_OUT_RESOLUTION_720 => (0x500, 0x2d0),
        CELL_VIDEO_OUT_RESOLUTION_480 => (0x2d0, 0x1e0),
        CELL_VIDEO_OUT_RESOLUTION_576 => (0x2d0, 0x240),
        CELL_VIDEO_OUT_RESOLUTION_1600X1080 => (0x640, 0x438),
        CELL_VIDEO_OUT_RESOLUTION_1440X1080 => (0x5a0, 0x438),
        CELL_VIDEO_OUT_RESOLUTION_1280X1080 => (0x500, 0x438),
        CELL_VIDEO_OUT_RESOLUTION_960X1080 => (0x3c0, 0x438),
        0x64 => (0x550, 0x300),
        CELL_VIDEO_OUT_RESOLUTION_720_3D_FRAME_PACKING => (0x500, 0x5be),
        0x82 => (0x780, 0x438),
        0x83 => (0x780, 0x89d),
        CELL_VIDEO_OUT_RESOLUTION_640X720_3D_FRAME_PACKING => (0x280, 0x5be),
        CELL_VIDEO_OUT_RESOLUTION_800X720_3D_FRAME_PACKING => (0x320, 0x5be),
        CELL_VIDEO_OUT_RESOLUTION_960X720_3D_FRAME_PACKING => (0x3c0, 0x5be),
        CELL_VIDEO_OUT_RESOLUTION_1024X720_3D_FRAME_PACKING => (0x400, 0x5be),
        CELL_VIDEO_OUT_RESOLUTION_720_DUALVIEW_FRAME_PACKING => (0x500, 0x5be),
        0x92 => (0x780, 0x438),
        CELL_VIDEO_OUT_RESOLUTION_640X720_DUALVIEW_FRAME_PACKING => (0x280, 0x5be),
        CELL_VIDEO_OUT_RESOLUTION_800X720_DUALVIEW_FRAME_PACKING => (0x320, 0x5be),
        CELL_VIDEO_OUT_RESOLUTION_960X720_DUALVIEW_FRAME_PACKING => (0x3c0, 0x5be),
        CELL_VIDEO_OUT_RESOLUTION_1024X720_DUALVIEW_FRAME_PACKING => (0x400, 0x5be),
        0xa1 => (0x780, 0x438),
        _ => return None,
    })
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

fn vmx_b(a: u128, b: u128, mut f: impl FnMut(u8, u8) -> u8) -> u128 {
    let (a, b) = (a.to_be_bytes(), b.to_be_bytes());
    let mut out = [0u8; 16];
    for i in 0..16 {
        out[i] = f(a[i], b[i]);
    }
    u128::from_be_bytes(out)
}

fn vmx_h(a: u128, b: u128, mut f: impl FnMut(u16, u16) -> u16) -> u128 {
    let (a, b) = (a.to_be_bytes(), b.to_be_bytes());
    let mut out = [0u8; 16];
    for i in 0..8 {
        let x = u16::from_be_bytes([a[i * 2], a[i * 2 + 1]]);
        let y = u16::from_be_bytes([b[i * 2], b[i * 2 + 1]]);
        out[i * 2..i * 2 + 2].copy_from_slice(&f(x, y).to_be_bytes());
    }
    u128::from_be_bytes(out)
}

fn vmx_map_w(a: u128, b: u128, mut f: impl FnMut(u32, u32) -> u32) -> u128 {
    let (a, b) = (a.to_be_bytes(), b.to_be_bytes());
    let mut out = [0u8; 16];
    for i in 0..4 {
        let x = u32::from_be_bytes(a[i * 4..i * 4 + 4].try_into().unwrap());
        let y = u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
        out[i * 4..i * 4 + 4].copy_from_slice(&f(x, y).to_be_bytes());
    }
    u128::from_be_bytes(out)
}

/// Saved register state of one PPU thread.
#[derive(Debug, Clone)]
struct PpuCpuState {
    gpr: [u64; 32],
    fpr: [u64; 32],
    vreg: [u128; 32],
    pc: u64,
    lr: u64,
    ctr: u64,
    cr: u32,
    xer: u64,
    fpscr: u32,
    vscr: u32,
    vrsave: u32,
    reservation: Option<u64>,
}

impl PpuCpuState {
    fn empty() -> Self {
        Self {
            gpr: [0; 32],
            fpr: [0; 32],
            vreg: [0; 32],
            pc: 0,
            lr: 0,
            ctr: 0,
            cr: 0,
            xer: 0,
            fpscr: 0,
            vscr: 0,
            vrsave: 0,
            reservation: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PpuThreadStatus {
    Ready,
    Running,
    Blocked,
    Exited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockReason {
    Semaphore(u32),
    LwMutex(u64),
}

#[derive(Debug, Clone)]
struct PpuThread {
    id: u64,
    priority: i32,
    status: PpuThreadStatus,
    state: PpuCpuState,
    exit_code: Option<u64>,
    blocked_on: Option<BlockReason>,
}

/// Big-endian `CellGcmContextData` written to guest memory by GCM init.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CellGcmContextData {
    pub(crate) begin: u32,
    pub(crate) end: u32,
    pub(crate) current: u32,
    pub(crate) callback: u32,
}

/// Big-endian `CellGcmConfig` recorded by GCM init and returned by
/// `cellGcmGetConfiguration`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CellGcmConfig {
    pub(crate) local_address: u32,
    pub(crate) io_address: u32,
    pub(crate) local_size: u32,
    pub(crate) io_size: u32,
    pub(crate) memory_frequency: u32,
    pub(crate) core_frequency: u32,
}

impl CellGcmConfig {
    /// Serialize the six fields as 24 big-endian bytes.
    fn to_be_bytes(self) -> [u8; CELL_GCM_CONFIG_SIZE as usize] {
        let mut bytes = [0u8; CELL_GCM_CONFIG_SIZE as usize];
        bytes[0..4].copy_from_slice(&self.local_address.to_be_bytes());
        bytes[4..8].copy_from_slice(&self.io_address.to_be_bytes());
        bytes[8..12].copy_from_slice(&self.local_size.to_be_bytes());
        bytes[12..16].copy_from_slice(&self.io_size.to_be_bytes());
        bytes[16..20].copy_from_slice(&self.memory_frequency.to_be_bytes());
        bytes[20..24].copy_from_slice(&self.core_frequency.to_be_bytes());
        bytes
    }
}

/// One internal `CellGcmDisplayInfo` record stored by
/// `cellGcmSetDisplayBuffer` (offset, pitch, width, height).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CellGcmDisplayInfo {
    pub(crate) offset: u32,
    pub(crate) pitch: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// Minimal RSX local-memory GCM state; there is no RSX backend, FIFO consumer
/// or overflow callback. The context data lives in guest memory at
/// `context_addr` and the three-word big-endian `CellGcmControl` register
/// (`put`, `get`, `ref`) lives at `control_addr` in the same synthetic page.
/// `label_addr` is the synthetic reports page where `cellGcmGetLabelAddress`
/// places its 16-byte label slots (plain guest memory; no RSX consumer).
/// `ea_to_io` and `io_to_ea` record 1 MiB page mappings from
/// `cellGcmMapEaIoAddress` (`0xffff` = unmapped). `cellGcmAddressToOffset`
/// translates local-memory addresses and reads `ea_to_io`; no guest-visible
/// offset table, reverse translation or unmap handler exists yet.
/// `display_buffers` and
/// `display_buffers_count` record the eight `cellGcmSetDisplayBuffer` slots
/// and the highest configured slot count; no guest-visible display-info array
/// or RSX consumer exists yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CellGcmState {
    pub(crate) config: CellGcmConfig,
    pub(crate) context_addr: u32,
    pub(crate) control_addr: u32,
    pub(crate) label_addr: u32,
    /// RPCS3 GCM `offsetTable.ioAddress`: EA page -> IO page.
    pub(crate) ea_to_io: Vec<u16>,
    /// RPCS3 GCM `offsetTable.eaAddress`: IO page -> EA page.
    pub(crate) io_to_ea: Vec<u16>,
    /// RPCS3 display buffers set by `cellGcmSetDisplayBuffer` (ids 0..=7).
    pub(crate) display_buffers: [CellGcmDisplayInfo; CELL_GCM_MAX_DISPLAY_BUFFERS],
    /// RPCS3 `display_buffers_count`: highest configured display buffer id + 1.
    pub(crate) display_buffers_count: u32,
}

/// Minimal modeled `CellVideoOutConfiguration` recorded by
/// `cellVideoOutConfigure` (RPCS3 `rsx::avconf` subset).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CellVideoOutConfig {
    pub(crate) resolution_id: u8,
    pub(crate) format: u8,
    pub(crate) aspect: u8,
    pub(crate) pitch: u32,
}

/// Cell PPE state: 32 GPRs, 32 FPRs, 32 VMX vector registers, PC, LR, CTR,
/// CR, XER, FPSCR and memory.
#[derive(Debug, Clone)]
pub struct Ppc64 {
    pub gpr: [u64; 32],
    pub fpr: [u64; 32],
    /// VMX/AltiVec vector registers, each a big-endian 128-bit value.
    pub vreg: [u128; 32],
    pub pc: u64,
    pub lr: u64,
    pub ctr: u64,
    pub cr: u32,
    pub xer: u64,
    pub fpscr: u32,
    /// VMX vector status and control register (VSCR).
    pub vscr: u32,
    /// VMX vector save area register (VRSAVE, SPR 256).
    pub vrsave: u32,
    /// Address reserved by `lwarx`, consumed by the next `stwcx.`.
    pub reservation: Option<u64>,
    pub memory: Memory,
    pub instructions: u64,
    pub lv2: Lv2,
    pub(crate) hle_imports: Vec<HleImport>,
    pub(crate) hle_sysmodules: HashSet<u16>,
    /// Registered `cellSysutil` callbacks per slot: `(callback OPD, userdata)`.
    pub(crate) sysutil_callbacks: [Option<(u64, u64)>; CELL_SYSUTIL_CALLBACK_SLOTS],
    /// Minimal GCM state set by `cellGcmInit2_xB70B4AD3`.
    pub(crate) gcm: Option<CellGcmState>,
    /// Minimal video output configuration recorded by `cellVideoOutConfigure`;
    /// `None` until a successful call. `cellVideoOutGetState` reports its
    /// resolutionId and resolved aspect for primary device 0.
    pub(crate) video_out_config: Option<CellVideoOutConfig>,
    /// RPCS3 RSX renderer `requested_vsync`, set by `cellGcmSetFlipMode`
    /// (`mode == 2`) and set to true by a successful `cellVideoOutConfigure`;
    /// independent of GCM init and not consumed yet.
    pub(crate) requested_vsync: bool,
    /// Optional disc image backing `/dev_bdvd` (set by disc-based runners).
    disc: Option<SharedDisc>,
    /// Next guest file descriptor returned by `cellFsOpen` (0-2 are stdio).
    next_fd: u32,
    /// Open read-only guest files, keyed by `cellFsOpen` descriptor.
    open_files: HashMap<u32, CellFsOpenFile>,
    /// SPURS tasks started by `cellSpursCreateTask`.
    pub(crate) spu_tasks: Vec<SpuTask>,
    /// PPU threads; index 0 is the main thread (id 1).
    threads: Vec<PpuThread>,
    current_thread: usize,
    next_thread_id: u64,
    next_stack_addr: u64,
    next_thread_tls: u64,
    tls_template: Option<(u64, u64, u64)>,
    thread_steps: u64,
    switch_requested: bool,
}

impl Ppc64 {
    pub fn new(memory: Memory) -> Self {
        let main_thread = PpuThread {
            id: 1,
            priority: 1000,
            status: PpuThreadStatus::Running,
            state: PpuCpuState::empty(),
            exit_code: None,
            blocked_on: None,
        };
        Self {
            gpr: [0; 32],
            fpr: [0; 32],
            vreg: [0; 32],
            pc: 0,
            lr: 0,
            ctr: 0,
            cr: 0,
            xer: 0,
            fpscr: 0,
            vscr: 0,
            vrsave: 0,
            reservation: None,
            memory,
            instructions: 0,
            lv2: Lv2::new(),
            hle_imports: Vec::new(),
            hle_sysmodules: HashSet::new(),
            sysutil_callbacks: [None; CELL_SYSUTIL_CALLBACK_SLOTS],
            gcm: None,
            video_out_config: None,
            requested_vsync: false,
            disc: None,
            next_fd: 3,
            open_files: HashMap::new(),
            spu_tasks: Vec::new(),
            threads: vec![main_thread],
            current_thread: 0,
            next_thread_id: 2,
            next_stack_addr: THREAD_STACK_BASE,
            next_thread_tls: 0,
            tls_template: None,
            thread_steps: 0,
            switch_requested: false,
        }
    }

    /// Attach a disc image that backs the guest `/dev_bdvd` mount.
    pub fn set_disc_image(&mut self, disc: DiscImage) {
        self.disc = Some(SharedDisc(Rc::new(RefCell::new(disc))));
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

    /// Load a PS3 SELF wrapping an ELF64 `ET_EXEC` PPC64 file.
    ///
    /// Retail SELF segments are decrypted (AES-128-CTR with the built-in APP
    /// loader key revision `0x0001`) and zlib-compressed segments are
    /// inflated; debug SELF payloads are read as stored. Unsupported key
    /// revisions or self types fail loudly. `ET_DYN`/PRX modules are rejected
    /// like in [`Ppc64::load_elf`].
    pub fn load_self(data: &[u8]) -> Result<Self> {
        let s = SelfFile::parse(data)?;
        let payload = s.load_payload(data)?;
        Self::load_self_payload(&s, &payload)
    }

    /// Load a parsed SELF from an already decrypted payload (used by callers
    /// that need the payload details without decrypting twice).
    pub(crate) fn load_self_payload(s: &SelfFile, payload: &SelfPayload) -> Result<Self> {
        let eh = s
            .elf
            .as_ref()
            .ok_or_else(|| Error::Format("SELF has no embedded ELF header".into()))?;
        if payload.segments.len() != s.phdrs.len() {
            return Err(Error::Format(
                "internal: SELF program header and segment data count differ".into(),
            ));
        }
        let segments: Vec<&[u8]> = payload.segments.iter().map(Vec::as_slice).collect();
        Self::load_parsed(eh, &s.phdrs, &segments)
    }

    /// Shared loader: validate and map `PT_LOAD` segments. `segments[i]` is
    /// the stored file content for `phdrs[i]` (empty for non-`PT_LOAD`).
    ///
    /// If `e_entry` lies in a non-executable `PT_LOAD` segment it is treated
    /// as a PS3 ELFv1 OPD function descriptor (`u32` code address, `u32` TOC
    /// value): PC is set to the code address and r2 to the TOC value. A
    /// direct entry in an executable segment is used as PC unchanged.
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
                "ET_DYN/PRX loading is not implemented; only ET_EXEC ELF64 PPC64 is supported"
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
        let entry = header.e_entry;
        if entry % 4 != 0 {
            return Err(Error::Format(format!(
                "ELF entry point {entry:#x} is not 4-byte aligned"
            )));
        }
        if !cpu.memory.is_mapped(entry) {
            return Err(Error::Execution(format!(
                "ELF entry point {entry:#x} is not mapped"
            )));
        }
        let entry_in_non_exec = phdrs.iter().any(|ph| {
            ph.p_type == PT_LOAD
                && entry >= ph.p_vaddr
                && entry - ph.p_vaddr < ph.p_memsz
                && (ph.p_flags & PF_X) == 0
        });
        let mut pc = entry;
        let mut toc = 0u64;
        if entry_in_non_exec {
            let toc_addr = entry.checked_add(4).ok_or_else(|| {
                Error::Format(format!("ELF entry point {entry:#x}: OPD descriptor range overflow"))
            })?;
            let code = cpu.memory.read_u32(entry).map_err(|_| {
                Error::Execution(format!(
                    "ELF entry point {entry:#x}: OPD descriptor code word is not mapped"
                ))
            })? as u64;
            let toc_value = cpu.memory.read_u32(toc_addr).map_err(|_| {
                Error::Execution(format!(
                    "ELF entry point {entry:#x}: OPD descriptor TOC word is not mapped"
                ))
            })? as u64;
            if code == 0 {
                return Err(Error::Format(format!(
                    "ELF entry point {entry:#x} is an OPD descriptor with a zero code address"
                )));
            }
            if code % 4 != 0 {
                return Err(Error::Format(format!(
                    "ELF entry point {entry:#x} OPD descriptor code address {code:#x} is not 4-byte aligned"
                )));
            }
            if !cpu.memory.is_mapped(code) {
                return Err(Error::Execution(format!(
                    "ELF entry point {entry:#x} OPD descriptor code address {code:#x} is not mapped"
                )));
            }
            pc = code;
            toc = toc_value;
        }
        cpu.pc = pc;
        cpu.gpr[1] = sp;
        cpu.gpr[2] = toc;
        cpu.setup_process_entry(header, phdrs)?;
        let imports = imports::parse_imports(&cpu.memory, phdrs)?;
        cpu.install_imports(imports)?;
        Ok(cpu)
    }

    /// Apply the PS3 process-entry ABI when the image is a Cell LV2 process
    /// (OS/ABI 102 or SCE process/TLS program headers): r3=argc, r4=argv,
    /// r5=envp, r6=envc, r7=main thread id, r8..r10=PT_TLS
    /// (vaddr, filesz, memsz), r12=LV2 page size. A minimal `argv[0]` is
    /// placed above the initial entry frame on the stack.
    fn setup_process_entry(
        &mut self,
        header: &ElfHeader,
        phdrs: &[ProgramHeader],
    ) -> Result<()> {
        let is_ps3_process = header.osabi == ELFOSABI_CELL_LV2
            || phdrs.iter().any(|ph| {
                matches!(
                    ph.p_type,
                    PT_TLS | imports::PT_PROC_PARAM | imports::PT_PROC_PRX_PARAM
                )
            });
        if !is_ps3_process {
            return Ok(());
        }
        let tls = phdrs.iter().find(|ph| ph.p_type == PT_TLS);
        let (tls_vaddr, tls_filesz, tls_memsz) = match tls {
            Some(ph) => {
                if ph.p_filesz > ph.p_memsz {
                    return Err(Error::Format(format!(
                        "PT_TLS at {:#x}: p_filesz {:#x} > p_memsz {:#x}",
                        ph.p_vaddr, ph.p_filesz, ph.p_memsz
                    )));
                }
                if ph.p_memsz == 0 {
                    (0, 0, 0)
                } else {
                    if ph.p_vaddr > u32::MAX as u64
                        || ph.p_filesz > u32::MAX as u64
                        || ph.p_memsz > u32::MAX as u64
                    {
                        return Err(Error::Unsupported(
                            "PT_TLS descriptor does not fit the 32-bit PS3 process-entry ABI"
                                .into(),
                        ));
                    }
                    (ph.p_vaddr, ph.p_filesz, ph.p_memsz)
                }
            }
            None => (0, 0, 0),
        };
        // Stack layout above the initial SP: 0x80-byte zeroed entry frame,
        // then argv[0], argv NULL, envp NULL (0x20 bytes), then the argv[0]
        // string aligned to 16 bytes.
        let entry_frame = 0x80u64;
        let argv_slots = 0x20u64;
        let string_len = (PROCESS_ARGV0.len() as u64 + 15) & !15;
        let reserve = entry_frame + argv_slots + string_len;
        if reserve > STACK_SIZE {
            return Err(Error::Execution(
                "process entry arguments do not fit in the mapped stack".into(),
            ));
        }
        let top = STACK_TOP & !15u64;
        let sp = top - reserve;
        let argv = sp + entry_frame;
        let envp = argv + 0x10;
        let string_addr = argv + argv_slots;
        self.memory.write_u64(sp, 0)?;
        self.memory.write_u64(argv, string_addr)?;
        self.memory.write_u64(argv + 8, 0)?;
        self.memory.write_u64(envp, 0)?;
        self.memory.write_bytes(string_addr, PROCESS_ARGV0)?;
        self.gpr[1] = sp;
        self.gpr[3] = 1;
        self.gpr[4] = argv;
        self.gpr[5] = envp;
        self.gpr[6] = 0;
        self.gpr[7] = 1;
        self.gpr[8] = tls_vaddr;
        self.gpr[9] = tls_filesz;
        self.gpr[10] = tls_memsz;
        self.gpr[12] = LV2_PAGE_SIZE;
        if let Some(ph) = phdrs
            .iter()
            .find(|ph| ph.p_type == imports::PT_PROC_PARAM && ph.p_filesz > 0)
        {
            if ph.p_filesz < 0x20 {
                return Err(Error::Format(format!(
                    "PT_PROC_PARAM at {:#x}: p_filesz {:#x} is smaller than 0x20",
                    ph.p_vaddr, ph.p_filesz
                )));
            }
            if ph.p_vaddr % 4 != 0 {
                return Err(Error::Format(format!(
                    "PT_PROC_PARAM at {:#x}: p_vaddr is not 4-byte aligned",
                    ph.p_vaddr
                )));
            }
            let hdr = self.memory.read_bytes(ph.p_vaddr, 0x20).map_err(|_| {
                Error::Format(format!(
                    "PT_PROC_PARAM at {:#x}: header is not mapped",
                    ph.p_vaddr
                ))
            })?;
            let magic = u32::from_be_bytes(hdr[4..8].try_into().unwrap());
            if magic != imports::PROC_PARAM_MAGIC {
                return Err(Error::Format(format!(
                    "PT_PROC_PARAM at {:#x}: magic {magic:#010x} is not {:#010x}",
                    ph.p_vaddr,
                    imports::PROC_PARAM_MAGIC
                )));
            }
            let prio = i32::from_be_bytes(hdr[0x10..0x14].try_into().unwrap());
            if !(-512..3072).contains(&prio) {
                return Err(Error::Format(format!(
                    "PT_PROC_PARAM at {:#x}: primary_prio {prio} is outside the PS3 priority range -512..3071",
                    ph.p_vaddr
                )));
            }
            self.lv2.main_thread_priority = prio;
            self.threads[0].priority = prio;
            self.lv2.sdk_version = i32::from_be_bytes(hdr[0x0c..0x10].try_into().unwrap());
        }
        Ok(())
    }

    /// Replace PRX import stub slots with the address of a `{code, toc}` HLE
    /// descriptor whose code address is an HLE trap PC. The original
    /// trampoline loads the slot (the descriptor address), branches to its
    /// code word, and the interpreter handles the trap in [`Ppc64::step`].
    fn install_imports(&mut self, imports: Vec<PrxImport>) -> Result<()> {
        if imports.is_empty() {
            return Ok(());
        }
        if imports.len() > imports::HLE_MAX_IMPORTS {
            return Err(Error::Unsupported(format!(
                "{} PRX imports exceed the {}-import HLE limit",
                imports.len(),
                imports::HLE_MAX_IMPORTS
            )));
        }
        let desc_len = (imports.len() * 8) as u64;
        let code_len = (imports.len() * 4) as u64;
        for (base, len, what) in [
            (imports::HLE_DESCRIPTOR_BASE, desc_len, "HLE import descriptor"),
            (imports::HLE_CODE_BASE, code_len, "HLE import stub"),
        ] {
            for page in imports::mapped_region_pages(base, len) {
                if self.memory.is_mapped(page) {
                    return Err(Error::Unsupported(format!(
                        "{what} region {base:#x}.. collides with mapped memory at {page:#x}"
                    )));
                }
            }
        }
        self.memory.map_zero(imports::HLE_DESCRIPTOR_BASE, desc_len)?;
        self.memory.map_zero(imports::HLE_CODE_BASE, code_len)?;
        for (i, imp) in imports.into_iter().enumerate() {
            let code = imports::HLE_CODE_BASE + i as u64 * 4;
            let desc = imports::HLE_DESCRIPTOR_BASE + i as u64 * 8;
            if imp.slot > u32::MAX as u64 || desc > u32::MAX as u64 || code > u32::MAX as u64 {
                return Err(Error::Unsupported(
                    "PRX import address does not fit the 32-bit stub slot".into(),
                ));
            }
            // Function descriptor: {u32 code, u32 toc}. The HLE handler does
            // not need a library TOC; callers restore their own r2.
            self.memory.write_u32(desc, code as u32)?;
            self.memory.write_u32(desc + 4, 0)?;
            self.memory.write_u32(code, 0x4e80_0020)?; // blr; HLE intercepts before fetch
            self.memory.write_u32(imp.slot, desc as u32)?;
            self.hle_imports.push(HleImport {
                library: imp.library,
                nid: imp.nid,
                stub: imp.stub,
                code,
            });
        }
        Ok(())
    }

    fn hle_import_index(&self, pc: u64) -> Option<usize> {
        if self.hle_imports.is_empty() || pc < imports::HLE_CODE_BASE {
            return None;
        }
        let off = pc - imports::HLE_CODE_BASE;
        if off % 4 != 0 {
            return None;
        }
        let idx = (off / 4) as usize;
        (idx < self.hle_imports.len()).then_some(idx)
    }

    fn step_hle_import(&mut self, index: usize) -> Result<()> {
        let library = self.hle_imports[index].library.clone();
        let nid = self.hle_imports[index].nid;
        let stub = self.hle_imports[index].stub;
        match (library.as_str(), nid) {
            (imports::SYS_PRX_FOR_USER, imports::NID_SYS_INITIALIZE_TLS) => {
                self.hle_sys_initialize_tls()?;
            }
            (imports::SYS_PRX_FOR_USER, imports::NID_SYS_LWMUTEX_CREATE) => {
                self.hle_lwmutex_create()?;
            }
            (imports::SYS_PRX_FOR_USER, imports::NID_SYS_LWMUTEX_LOCK) => {
                self.hle_lwmutex_lock()?;
            }
            (imports::SYS_PRX_FOR_USER, imports::NID_SYS_LWMUTEX_TRYLOCK) => {
                self.hle_lwmutex_trylock()?;
            }
            (imports::SYS_PRX_FOR_USER, imports::NID_SYS_LWMUTEX_UNLOCK) => {
                self.hle_lwmutex_unlock()?;
            }
            (imports::SYS_PRX_FOR_USER, imports::NID_SYS_LWMUTEX_DESTROY) => {
                self.hle_lwmutex_destroy()?;
            }
            (imports::SYS_PRX_FOR_USER, imports::NID_SYS_TIME_GET_SYSTEM_TIME) => {
                self.gpr[3] = self.lv2.system_time_us();
            }
            (imports::SYS_PRX_FOR_USER, imports::NID_SYS_PPU_THREAD_GET_ID) => {
                self.hle_ppu_thread_get_id()?;
            }
            (imports::SYS_PRX_FOR_USER, imports::NID_SYS_PPU_THREAD_CREATE) => {
                self.hle_sys_ppu_thread_create()?;
            }
            (imports::SYS_PRX_FOR_USER, imports::NID_SYS_PPU_THREAD_EXIT) => {
                let code = self.gpr[3];
                self.exit_current_thread(code);
            }
            (imports::SYS_PRX_FOR_USER, imports::NID_SYS_PROCESS_ATEXITSPAWN) => {
                let func = self.gpr[3] as u32 as u64;
                if self.lv2.atexitspawn.is_none() {
                    self.lv2.atexitspawn = Some(func);
                }
            }
            (imports::SYS_PRX_FOR_USER, imports::NID_SYS_PROCESS_AT_EXITSPAWN) => {
                let func = self.gpr[3] as u32 as u64;
                if self.lv2.at_exitspawn.is_none() {
                    self.lv2.at_exitspawn = Some(func);
                }
            }
            (imports::SYS_FS, imports::NID_CELL_FS_STAT) => {
                self.hle_cell_fs_stat()?;
            }
            (imports::SYS_FS, imports::NID_CELL_FS_OPEN) => {
                self.hle_cell_fs_open()?;
            }
            (imports::SYS_FS, imports::NID_CELL_FS_LSEEK) => {
                self.hle_cell_fs_lseek()?;
            }
            (imports::SYS_FS, imports::NID_CELL_FS_READ) => {
                self.hle_cell_fs_read()?;
            }
            (imports::SYS_NET, imports::NID_SYS_NET_INITIALIZE_NETWORK_EX) => {
                // Accept the initialization parameters; no network stack exists.
                self.gpr[3] = 0;
            }
            (imports::CELL_NET_CTL, imports::NID_CELL_NET_CTL_INIT) => {
                if self.lv2.netctl_init {
                    self.gpr[3] = 0x8013_0102; // CELL_NET_CTL_ERROR_NOT_TERMINATED
                } else {
                    self.lv2.netctl_init = true;
                    self.gpr[3] = 0;
                }
            }
            (imports::CELL_NET_CTL, imports::NID_CELL_NET_CTL_TERM) => {
                self.lv2.netctl_init = false;
            }
            (imports::CELL_NET_CTL, imports::NID_CELL_NET_CTL_GET_STATE) => {
                let out = self.gpr[3] as u32 as u64;
                if !self.lv2.netctl_init {
                    self.gpr[3] = 0x8013_0101; // CELL_NET_CTL_ERROR_NOT_INITIALIZED
                } else if out == 0 || !self.memory.is_mapped(out) {
                    self.gpr[3] = 0x8013_0107; // CELL_NET_CTL_ERROR_INVALID_ADDR
                } else {
                    self.memory.write_u32(out, 0)?; // Disconnected
                    self.gpr[3] = 0;
                }
            }
            (imports::CELL_SYSMODULE, imports::NID_CELL_SYSMODULE_LOAD) => {
                self.hle_cell_sysmodule_load()?;
            }
            (imports::CELL_SYSMODULE, imports::NID_CELL_SYSMODULE_UNLOAD) => {
                self.hle_cell_sysmodule_unload()?;
            }
            (imports::CELL_SYSMODULE, imports::NID_CELL_SYSMODULE_IS_LOADED) => {
                self.hle_cell_sysmodule_is_loaded()?;
            }
            (imports::CELL_SYSUTIL, imports::NID_CELL_SYSUTIL_REGISTER_CALLBACK) => {
                self.hle_cell_sysutil_register_callback();
            }
            (imports::CELL_SYSUTIL, imports::NID_CELL_SYSUTIL_VIDEO_OUT_GET_STATE) => {
                self.hle_cell_video_out_get_state()?;
            }
            (imports::CELL_SYSUTIL, imports::NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION) => {
                self.hle_cell_video_out_get_resolution()?;
            }
            (
                imports::CELL_SYSUTIL,
                imports::NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION_AVAILABILITY,
            ) => {
                self.hle_cell_video_out_get_resolution_availability();
            }
            (imports::CELL_SYSUTIL, imports::NID_CELL_SYSUTIL_VIDEO_OUT_CONFIGURE) => {
                self.hle_cell_video_out_configure()?;
            }
            (imports::CELL_GCM_SYS, imports::NID_CELL_GCM_INIT2_X_B70B4AD3) => {
                self.hle_cell_gcm_init2()?;
            }
            (imports::CELL_GCM_SYS, imports::NID_CELL_GCM_MAP_EA_IO_ADDRESS) => {
                self.hle_cell_gcm_map_ea_io_address()?;
            }
            (imports::CELL_GCM_SYS, imports::NID_CELL_GCM_GET_CONFIGURATION) => {
                self.hle_cell_gcm_get_configuration()?;
            }
            (imports::CELL_GCM_SYS, imports::NID_CELL_GCM_GET_CONTROL_REGISTER) => {
                self.hle_cell_gcm_get_control_register();
            }
            (imports::CELL_GCM_SYS, imports::NID_CELL_GCM_GET_LABEL_ADDRESS) => {
                self.hle_cell_gcm_get_label_address()?;
            }
            (imports::CELL_GCM_SYS, imports::NID_CELL_GCM_SET_FLIP_MODE) => {
                self.hle_cell_gcm_set_flip_mode();
            }
            (imports::CELL_GCM_SYS, imports::NID_CELL_GCM_SET_DISPLAY_BUFFER) => {
                self.hle_cell_gcm_set_display_buffer()?;
            }
            (imports::CELL_GCM_SYS, imports::NID_CELL_GCM_ADDRESS_TO_OFFSET) => {
                self.hle_cell_gcm_address_to_offset()?;
            }
            (imports::CELL_SYSUTIL_AVCONF_EXT, imports::NID_CELL_VIDEO_OUT_SET_GAMMA) => {
                self.hle_cell_video_out_set_gamma();
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_ATTRIBUTE_INITIALIZE) => {
                self.hle_cell_spurs_attribute_initialize()?;
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_ATTRIBUTE_SET_NAME_PREFIX) => {
                self.hle_cell_spurs_attribute_set_name_prefix()?;
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_ATTRIBUTE_SET_SPU_THREAD_GROUP_TYPE) => {
                self.hle_cell_spurs_attribute_set_spu_thread_group_type()?;
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_INITIALIZE_WITH_ATTRIBUTE) => {
                self.hle_cell_spurs_initialize_with_attribute()?;
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_JOB_CHAIN_ATTRIBUTE_INITIALIZE) => {
                self.hle_cell_spurs_job_chain_attribute_initialize()?;
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_CREATE_JOB_CHAIN_WITH_ATTRIBUTE) => {
                self.hle_cell_spurs_create_job_chain_with_attribute()?;
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_CREATE_TASKSET) => {
                self.hle_cell_spurs_create_taskset()?;
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_EVENT_FLAG_INITIALIZE) => {
                self.hle_cell_spurs_event_flag_initialize()?;
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_EVENT_FLAG_ATTACH_LV2_EVENT_QUEUE) => {
                self.hle_cell_spurs_event_flag_attach_lv2_event_queue()?;
            }
            (
                imports::CELL_SPURS,
                imports::NID_CELL_SPURS_TASK_GET_READ_ONLY_AREA_PATTERN,
            ) => {
                self.hle_cell_spurs_task_get_read_only_area_pattern()?;
            }
            (
                imports::CELL_SPURS,
                imports::NID_CELL_SPURS_TASK_GET_CONTEXT_SAVE_AREA_SIZE,
            ) => {
                self.hle_cell_spurs_task_get_context_save_area_size()?;
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_TASK_GENERATE_LS_PATTERN) => {
                self.hle_cell_spurs_task_generate_ls_pattern()?;
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_CREATE_TASK) => {
                self.hle_cell_spurs_create_task()?;
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_EVENT_FLAG_WAIT) => {
                self.hle_cell_spurs_event_flag_wait(true)?;
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_EVENT_FLAG_TRY_WAIT) => {
                self.hle_cell_spurs_event_flag_wait(false)?;
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_EVENT_FLAG_SET) => {
                self.hle_cell_spurs_event_flag_set()?;
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_JOB_CHAIN_ATTRIBUTE_SET_HALT_ON_ERROR) => {
                let attr = self.gpr[3] as u32 as u64;
                if attr == 0 {
                    self.hle_err(CELL_SPURS_JOB_ERROR_NULL_POINTER);
                } else if attr % 8 != 0 {
                    self.hle_err(CELL_SPURS_JOB_ERROR_ALIGN);
                } else if !self.hle_range_mapped(attr, CELL_SPURS_JOB_CHAIN_ATTRIBUTE_SIZE) {
                    return Err(Error::Execution(format!(
                        "HLE cellSpursJobChainAttributeSetHaltOnError: attribute at {attr:#x} is not mapped"
                    )));
                } else {
                    self.memory.write_u32(attr + 0x34, 1)?;
                    self.gpr[3] = 0;
                }
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_JOB_GUARD_INITIALIZE) => {
                self.hle_cell_spurs_job_guard_initialize()?;
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_JOB_GUARD_RESET) => {
                self.hle_cell_spurs_job_guard_reset()?;
            }
            (imports::CELL_SPURS, imports::NID_CELL_SPURS_RUN_JOB_CHAIN) => {
                self.hle_cell_spurs_run_job_chain()?;
            }
            (imports::CELL_SYNC, nid) => self.hle_cell_sync(nid, stub)?,
            _ => {
                let name = imports::nid_name(&library, nid)
                    .map(|n| format!(" ({n})"))
                    .unwrap_or_default();
                return Err(Error::Unsupported(format!(
                    "PRX import {library} NID {nid:#010x}{name} (stub {stub:#x}) is not implemented (HLE dispatch at PC {:#x})",
                    self.pc
                )));
            }
        }
        // A thread blocked in an import keeps its PC at the HLE trap so the
        // call is retried after it wakes.
        if self.threads[self.current_thread].status == PpuThreadStatus::Blocked {
            return Ok(());
        }
        // Model the imported function returning to its caller (`blr`).
        self.pc = self.lr;
        self.instructions += 1;
        Ok(())
    }

    /// HLE `sysPrxForUser` `sys_initialize_tls(main_thread_id, tls_seg_addr,
    /// tls_seg_size, tls_mem_size)`: allocate the main thread's static TLS
    /// block at [`TLS_AREA_BASE`], copy the PT_TLS template, zero the tail and
    /// set r13 to `block + 0x7000` (TLS variables live at `r13 - 0x7000`).
    fn hle_sys_initialize_tls(&mut self) -> Result<()> {
        let seg_addr = self.gpr[4] as u32 as u64;
        let seg_size = self.gpr[5] as u32 as u64;
        let mem_size = self.gpr[6] as u32 as u64;
        if self.gpr[13] != 0 {
            self.gpr[3] = 0;
            return Ok(());
        }
        if seg_size > mem_size {
            return Err(Error::Execution(format!(
                "sys_initialize_tls: tls_seg_size {seg_size:#x} exceeds tls_mem_size {mem_size:#x}"
            )));
        }
        let template = if seg_size > 0 {
            let len = usize::try_from(seg_size).map_err(|_| {
                Error::Execution("sys_initialize_tls: TLS segment size does not fit memory".into())
            })?;
            Some(self.memory.read_bytes(seg_addr, len).map_err(|_| {
                Error::Execution(format!(
                    "sys_initialize_tls: TLS template {seg_addr:#x}+{seg_size:#x} is not mapped"
                ))
            })?)
        } else {
            None
        };
        let total = mem_size
            .checked_add(TLS_BLOCK_BIAS + PAGE_SIZE as u64)
            .and_then(|n| n.checked_add(PAGE_SIZE as u64 - 1))
            .map(|n| n & !(PAGE_SIZE as u64 - 1))
            .ok_or_else(|| Error::Execution("sys_initialize_tls: TLS size overflow".into()))?;
        let last = TLS_AREA_BASE
            .checked_add(total - 1)
            .ok_or_else(|| Error::Execution("sys_initialize_tls: TLS area overflow".into()))?;
        let mut page = TLS_AREA_BASE & !(PAGE_SIZE as u64 - 1);
        while page <= last {
            if self.memory.is_mapped(page) {
                return Err(Error::Execution(format!(
                    "sys_initialize_tls: TLS area at {TLS_AREA_BASE:#x} collides with mapped memory at {page:#x}"
                )));
            }
            page += PAGE_SIZE as u64;
        }
        self.memory.map_zero(TLS_AREA_BASE, total)?;
        if let Some(bytes) = template {
            self.memory.write_bytes(TLS_AREA_BASE, &bytes)?;
        }
        self.gpr[13] = TLS_AREA_BASE + TLS_BLOCK_BIAS;
        self.tls_template = Some((seg_addr, seg_size, mem_size));
        self.next_thread_tls = TLS_AREA_BASE + total;
        self.gpr[3] = 0;
        Ok(())
    }

    /// Read a NUL-terminated guest path of at most
    /// [`CELL_FS_MAX_FS_PATH_LENGTH`] bytes.
    fn hle_read_fs_path(&self, addr: u64) -> std::result::Result<String, u32> {
        if addr == 0 {
            return Err(CELL_EFAULT);
        }
        let mut bytes = Vec::new();
        for i in 0..=CELL_FS_MAX_FS_PATH_LENGTH as u64 {
            let b = self.memory.read_u8(addr + i).map_err(|_| CELL_EFAULT)?;
            if b == 0 {
                return Ok(String::from_utf8_lossy(&bytes).into_owned());
            }
            if bytes.len() == CELL_FS_MAX_FS_PATH_LENGTH {
                return Err(CELL_ENAMETOOLONG);
            }
            bytes.push(b);
        }
        Err(CELL_ENAMETOOLONG)
    }

    /// Minimal mount table for `sys_fs`: device name without the leading `/`.
    /// Mode/uid/gid and block sizes follow the RPCS3 mount definitions
    /// (`/dev_bdvd` 2048, `/app_home` 512, `/dev_flash*` 8192,
    /// `/dev_hdd0` 4096).
    fn cell_fs_mount_info(device: &str) -> Option<CellFsMount> {
        match device {
            "dev_bdvd" => Some(CellFsMount {
                device: CellFsDevice::Bdvd,
                read_only: true,
                no_uid_gid: true,
                block_size: 2048,
            }),
            "app_home" => Some(CellFsMount {
                device: CellFsDevice::AppHome,
                read_only: true,
                no_uid_gid: true,
                block_size: 512,
            }),
            "dev_flash" | "dev_flash2" | "dev_flash3" => Some(CellFsMount {
                device: CellFsDevice::Flash,
                read_only: true,
                no_uid_gid: true,
                block_size: 8192,
            }),
            "dev_hdd0" => Some(CellFsMount {
                device: CellFsDevice::Hdd0,
                read_only: false,
                no_uid_gid: false,
                block_size: 4096,
            }),
            _ => None,
        }
    }

    fn cell_fs_disc_stat(&self, path: &str) -> Result<Option<crate::disc::FileInfo>> {
        let Some(disc) = &self.disc else {
            return Ok(None);
        };
        disc.0.borrow_mut().try_stat(path)
    }

    /// Read a guest path and classify it against the minimal `sys_fs` VFS.
    ///
    /// The VFS models `/` and the mounted device roots `/dev_bdvd`,
    /// `/app_home`, `/dev_hdd0`, `/dev_flash`, `/dev_flash2` and `/dev_flash3`.
    /// Paths below a device root are returned as [`CellFsTarget::BelowMount`];
    /// callers look them up on an attached disc for `/dev_bdvd`, while other
    /// mounts have no backing store yet. Relative and empty paths return
    /// `CELL_ENOENT`; unknown devices return `CELL_ENOTMOUNTED`.
    fn resolve_cell_fs_target(&self, path_ptr: u64) -> std::result::Result<CellFsTarget, u32> {
        let path = self.hle_read_fs_path(path_ptr)?;
        if !path.starts_with('/') {
            return Err(CELL_ENOENT);
        }
        let trimmed = path.trim_end_matches('/');
        if trimmed.is_empty() {
            return Ok(CellFsTarget::Root);
        }
        let body = &trimmed[1..];
        let (device, rest) = match body.find('/') {
            Some(i) => (&body[..i], Some(&body[i + 1..])),
            None => (body, None),
        };
        let Some(mount) = Self::cell_fs_mount_info(device) else {
            return Err(CELL_ENOTMOUNTED);
        };
        if let Some(rest) = rest.filter(|rest| !rest.is_empty()) {
            Ok(CellFsTarget::BelowMount {
                mount,
                relative_path: rest.to_string(),
            })
        } else {
            Ok(CellFsTarget::MountRoot(mount))
        }
    }

    /// HLE `sys_fs` `cellFsStat(const char *path, CellFsStat *sb)`.
    ///
    /// The minimal VFS models `/` (mode `IFDIR|0711`, size 258, block size
    /// 512, uid/gid/time -1) and the mounted device roots. Device roots are
    /// directories (read-only mounts lose write bits; mounts with `no_uid_gid`
    /// report uid/gid -1; directory size equals the mount block size). A path
    /// below `/dev_bdvd` stats the attached disc file when a disc is attached
    /// (mode `IFREG|0444` with the real file size, or `IFDIR|0555` with the
    /// mount block size); missing files and paths on mounts without a backing
    /// store return `CELL_ENOENT`; an unknown device returns
    /// `CELL_ENOTMOUNTED`.
    fn hle_cell_fs_stat(&mut self) -> Result<()> {
        let path_ptr = self.gpr[3] as u32 as u64;
        let sb = self.gpr[4] as u32 as u64;
        if sb == 0 || !self.hle_range_mapped(sb, CELL_FS_STAT_SIZE) {
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        match self.resolve_cell_fs_target(path_ptr) {
            Ok(CellFsTarget::Root) => {
                self.write_cell_fs_stat(sb, CELL_FS_S_IFDIR | 0o711, -1, 258, 512)?;
                self.gpr[3] = 0;
            }
            Ok(CellFsTarget::MountRoot(mount)) => {
                let mode = CELL_FS_S_IFDIR | if mount.read_only { 0o555 } else { 0o777 };
                let uid_gid = if mount.no_uid_gid { -1 } else { 0 };
                self.write_cell_fs_stat(sb, mode, uid_gid, mount.block_size, mount.block_size)?;
                self.gpr[3] = 0;
            }
            Ok(CellFsTarget::BelowMount {
                mount,
                relative_path,
            }) => {
                if mount.device == CellFsDevice::Bdvd {
                    if let Some(info) = self.cell_fs_disc_stat(&relative_path)? {
                        let mode = if info.is_dir {
                            CELL_FS_S_IFDIR | if mount.read_only { 0o555 } else { 0o777 }
                        } else {
                            CELL_FS_S_IFREG | if mount.read_only { 0o444 } else { 0o666 }
                        };
                        let size = if info.is_dir {
                            mount.block_size
                        } else {
                            info.size
                        };
                        let uid_gid = if mount.no_uid_gid { -1 } else { 0 };
                        self.write_cell_fs_stat(sb, mode, uid_gid, size, mount.block_size)?;
                        self.gpr[3] = 0;
                        return Ok(());
                    }
                }
                self.hle_err(CELL_ENOENT);
            }
            Err(code) => self.hle_err(code),
        }
        Ok(())
    }

    /// HLE `sys_fs` `cellFsOpen(const char *path, int flags, u32 *fd,
    /// const void *arg, u64 size)`.
    ///
    /// Minimal read-only support: validates `fd` and the path, returns
    /// `CELL_EISDIR` for `/`, device roots and disc directories, and
    /// `CELL_ENOTMOUNTED` for unknown devices. A file below `/dev_bdvd` opens
    /// from the attached disc image (the descriptor is allocated, written to
    /// `fd` and tracked with the file size and initial offset 0); missing files
    /// and paths on mounts without a backing store return `CELL_ENOENT`. Only
    /// `CELL_FS_O_RDONLY` with null `arg`/`size` is implemented; other
    /// flags/arguments fail loudly before path resolution.
    fn hle_cell_fs_open(&mut self) -> Result<()> {
        let path_ptr = self.gpr[3] as u32 as u64;
        let flags = self.gpr[4] as u32;
        let fd_ptr = self.gpr[5] as u32 as u64;
        let arg = self.gpr[6] as u32 as u64;
        let size = self.gpr[7];
        if fd_ptr == 0 || !self.hle_range_mapped(fd_ptr, 4) {
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        if flags != CELL_FS_O_RDONLY {
            return Err(Error::Unsupported(format!(
                "HLE sys_fs cellFsOpen: flags {flags:#x} are not supported (only CELL_FS_O_RDONLY = 0 is implemented)"
            )));
        }
        if arg != 0 || size != 0 {
            return Err(Error::Unsupported(format!(
                "HLE sys_fs cellFsOpen: arg={arg:#x} and size={size:#x} are not supported"
            )));
        }
        let target = match self.resolve_cell_fs_target(path_ptr) {
            Ok(target) => target,
            Err(code) => {
                self.hle_err(code);
                return Ok(());
            }
        };
        if matches!(target, CellFsTarget::Root | CellFsTarget::MountRoot(_)) {
            self.hle_err(CELL_EISDIR);
            return Ok(());
        }
        let CellFsTarget::BelowMount {
            mount,
            relative_path,
        } = target
        else {
            unreachable!();
        };
        if mount.device == CellFsDevice::Bdvd {
            if let Some(info) = self.cell_fs_disc_stat(&relative_path)? {
                if info.is_dir {
                    self.hle_err(CELL_EISDIR);
                    return Ok(());
                }
                let fd = self.next_fd;
                let next_fd = fd
                    .checked_add(1)
                    .ok_or_else(|| Error::Execution("sys_fs cellFsOpen: file descriptor limit reached".into()))?;
                self.memory.write_u32(fd_ptr, fd)?;
                self.open_files.insert(
                    fd,
                    CellFsOpenFile {
                        relative_path,
                        size: info.size,
                        offset: 0,
                    },
                );
                self.next_fd = next_fd;
                self.gpr[3] = 0;
                return Ok(());
            }
        }
        // No backing store for this path (other mounts or a file absent from
        // the disc): do not allocate or write a fake descriptor.
        self.hle_err(CELL_ENOENT);
        Ok(())
    }

    /// HLE `sys_fs` `cellFsLseek(int fd, s64 offset, u32 whence, u64 *pos)`.
    ///
    /// Repositions an open disc-backed descriptor (`CELL_FS_SEEK_SET`,
    /// `CELL_FS_SEEK_CUR` or `CELL_FS_SEEK_END`) and writes the resulting
    /// absolute byte offset to `pos` as a big-endian u64. Seeking past end of
    /// file is allowed. `pos` is validated first (`CELL_EFAULT`), then the
    /// descriptor (`CELL_EBADF`), then `whence` and the resulting range
    /// (`CELL_EINVAL` for an unknown whence or a negative/overflowing offset).
    /// On error `pos` and the descriptor offset are unchanged.
    fn hle_cell_fs_lseek(&mut self) -> Result<()> {
        let fd = self.gpr[3] as u32;
        let offset = self.gpr[4] as i64;
        let whence = self.gpr[5] as u32;
        let pos_ptr = self.gpr[6] as u32 as u64;
        if pos_ptr == 0 || !self.hle_range_mapped(pos_ptr, 8) {
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        let Some(file) = self.open_files.get(&fd) else {
            self.hle_err(CELL_EBADF);
            return Ok(());
        };
        let (current, size) = (file.offset, file.size);
        let base = match whence {
            CELL_FS_SEEK_SET => 0i128,
            CELL_FS_SEEK_CUR => current as i128,
            CELL_FS_SEEK_END => size as i128,
            _ => {
                self.hle_err(CELL_EINVAL);
                return Ok(());
            }
        };
        let Ok(new_pos) = u64::try_from(base + offset as i128) else {
            self.hle_err(CELL_EINVAL);
            return Ok(());
        };
        self.memory.write_u64(pos_ptr, new_pos)?;
        self.open_files
            .get_mut(&fd)
            .expect("open_files entry validated above")
            .offset = new_pos;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `sys_fs` `cellFsRead(int fd, void *buf, u64 nbytes, u64 *nread)`.
    ///
    /// Reads from an open disc-backed descriptor at its stored byte offset and
    /// advances the offset by the bytes read. Reads stop at the file end, so
    /// reading at or past EOF returns 0 with `*nread = 0`; seeking past EOF
    /// with `cellFsLseek` is allowed and does not move the offset on read.
    /// `nread` is validated first (8 mapped bytes, `CELL_EFAULT`), then a null
    /// buffer (`CELL_EFAULT`), then the descriptor (`CELL_EBADF`), then the
    /// buffer range for the bytes actually available (`CELL_EFAULT`). On the
    /// latter three errors `*nread` is set to 0 and the offset is unchanged;
    /// when `nread` itself is invalid it is left untouched. A zero-byte read
    /// sets `*nread = 0` without touching `buf` or the offset.
    fn hle_cell_fs_read(&mut self) -> Result<()> {
        let fd = self.gpr[3] as u32;
        let buf = self.gpr[4] as u32 as u64;
        let nbytes = self.gpr[5];
        let nread_ptr = self.gpr[6] as u32 as u64;
        if nread_ptr == 0 || !self.hle_range_mapped(nread_ptr, 8) {
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        if buf == 0 {
            self.memory.write_u64(nread_ptr, 0)?;
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        let Some(file) = self.open_files.get(&fd) else {
            self.memory.write_u64(nread_ptr, 0)?;
            self.hle_err(CELL_EBADF);
            return Ok(());
        };
        let (offset, size, relative_path) =
            (file.offset, file.size, file.relative_path.clone());
        let want = nbytes.min(size.saturating_sub(offset));
        if want > 0 && !self.hle_range_mapped(buf, want) {
            self.memory.write_u64(nread_ptr, 0)?;
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        let data = if want == 0 {
            Vec::new()
        } else {
            let len = usize::try_from(want)
                .map_err(|_| Error::Execution("HLE sys_fs cellFsRead: read size overflow".into()))?;
            let Some(disc) = &self.disc else {
                return Err(Error::Execution(format!(
                    "HLE sys_fs cellFsRead: descriptor {fd} ({relative_path}) has no attached disc image"
                )));
            };
            disc.0
                .borrow_mut()
                .read_range(&relative_path, offset, len)?
        };
        self.memory.write_bytes(buf, &data)?;
        let bytes_read = data.len() as u64;
        if bytes_read > 0 {
            self.open_files
                .get_mut(&fd)
                .expect("open_files entry validated above")
                .offset += bytes_read;
        }
        self.memory.write_u64(nread_ptr, bytes_read)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn write_cell_fs_stat(
        &mut self,
        sb: u64,
        mode: u32,
        uid_gid: i32,
        size: u64,
        blksize: u64,
    ) -> Result<()> {
        let mut stat = [0u8; CELL_FS_STAT_SIZE as usize];
        stat[0x00..0x04].copy_from_slice(&mode.to_be_bytes());
        stat[0x04..0x08].copy_from_slice(&(uid_gid as u32).to_be_bytes());
        stat[0x08..0x0c].copy_from_slice(&(uid_gid as u32).to_be_bytes());
        stat[0x0c..0x14].copy_from_slice(&u64::MAX.to_be_bytes());
        stat[0x14..0x1c].copy_from_slice(&u64::MAX.to_be_bytes());
        stat[0x1c..0x24].copy_from_slice(&u64::MAX.to_be_bytes());
        stat[0x24..0x2c].copy_from_slice(&size.to_be_bytes());
        stat[0x2c..0x34].copy_from_slice(&blksize.to_be_bytes());
        self.memory.write_bytes(sb, &stat)?;
        Ok(())
    }

    fn hle_range_mapped(&self, addr: u64, len: u64) -> bool {
        if len == 0 {
            return true;
        }
        if len > MAX_MEMORY_BYTES {
            return false;
        }
        let Some(end) = addr.checked_add(len - 1) else {
            return false;
        };
        let mut page = addr & !(PAGE_SIZE as u64 - 1);
        let last = end & !(PAGE_SIZE as u64 - 1);
        loop {
            if !self.memory.is_mapped(page) {
                return false;
            }
            if page == last {
                return true;
            }
            page += PAGE_SIZE as u64;
        }
    }

    fn hle_err(&mut self, code: u32) {
        self.gpr[3] = code as u64;
    }

    /// HLE `sys_lwmutex_create(sys_lwmutex_t *lwmutex, attribute *attr)`.
    /// Validates the attribute words (protocol 1/2/4, recursive 0x10/0x20)
    /// and initializes the 24-byte guest mutex with owner `LWMUTEX_FREE`
    /// (`0xffffffff`).
    fn hle_lwmutex_create(&mut self) -> Result<()> {
        let lwm = self.gpr[3] as u32 as u64;
        let attr = self.gpr[4] as u32 as u64;
        if !self.hle_range_mapped(lwm, 0x18) {
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        if !self.hle_range_mapped(attr, 8) {
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        let protocol = self.memory.read_u32(attr)?;
        let recursive = self.memory.read_u32(attr + 4)?;
        if !matches!(protocol, 1 | 2 | 4)
            || !matches!(recursive, SYS_SYNC_RECURSIVE | SYS_SYNC_NOT_RECURSIVE)
        {
            self.hle_err(CELL_EINVAL);
            return Ok(());
        }
        let attribute = protocol | recursive;
        self.memory.write_u32(lwm, LWMUTEX_FREE)?; // owner (free)
        self.memory.write_u32(lwm + 4, 0)?; // waiter
        self.memory.write_u32(lwm + 8, attribute)?; // attribute
        self.memory.write_u32(lwm + 0xc, 0)?; // recursive_count
        self.memory.write_u32(lwm + 0x10, 0)?; // sleep_queue
        self.memory.write_u32(lwm + 0x14, 0)?; // pad
        self.gpr[3] = 0;
        Ok(())
    }

    /// Acquire an unlocked or self-owned guest lwmutex (shared by lock and
    /// trylock); returns 0 on success or the PS3 `CELL_*` error code.
    fn hle_lwmutex_acquire(&mut self, lwm: u64) -> Result<u32> {
        let current = self.current_thread_id() as u32;
        let owner = self.memory.read_u32(lwm)?;
        if owner == LWMUTEX_FREE {
            self.memory.write_u32(lwm, current)?;
            return Ok(0);
        }
        if owner == current {
            let attribute = self.memory.read_u32(lwm + 8)?;
            if attribute & SYS_SYNC_RECURSIVE == 0 {
                return Ok(CELL_EDEADLK);
            }
            let count = self.memory.read_u32(lwm + 0xc)?;
            if count == u32::MAX {
                return Ok(CELL_EKRESOURCE);
            }
            self.memory.write_u32(lwm + 0xc, count + 1)?;
            return Ok(0);
        }
        // Another PPU thread owns the mutex; return EBUSY so lock can block.
        Ok(CELL_EBUSY)
    }

    /// HLE `sys_lwmutex_lock`: acquire the lock or block the calling thread
    /// until `sys_lwmutex_unlock` wakes it (retrying the import on resume).
    fn hle_lwmutex_lock(&mut self) -> Result<()> {
        let lwm = self.gpr[3] as u32 as u64;
        if !self.hle_range_mapped(lwm, 0x18) {
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        let code = self.hle_lwmutex_acquire(lwm)?;
        if code == CELL_EBUSY {
            self.block_current_thread(BlockReason::LwMutex(lwm));
            return Ok(());
        }
        self.hle_err(code);
        Ok(())
    }

    /// HLE `sys_lwmutex_trylock`: non-blocking acquisition (returns
    /// `CELL_EBUSY`, `CELL_EDEADLK` or `CELL_EKRESOURCE` on failure).
    fn hle_lwmutex_trylock(&mut self) -> Result<()> {
        let lwm = self.gpr[3] as u32 as u64;
        if !self.hle_range_mapped(lwm, 0x18) {
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        let code = self.hle_lwmutex_acquire(lwm)?;
        self.hle_err(code);
        Ok(())
    }

    /// HLE `sys_lwmutex_unlock`: decrements the recursive count or releases
    /// the mutex; fails with `CELL_EPERM` when the current thread is not the
    /// owner.
    fn hle_lwmutex_unlock(&mut self) -> Result<()> {
        let lwm = self.gpr[3] as u32 as u64;
        if !self.hle_range_mapped(lwm, 0x18) {
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        let current = self.current_thread_id() as u32;
        if self.memory.read_u32(lwm)? != current {
            self.hle_err(CELL_EPERM);
            return Ok(());
        }
        let count = self.memory.read_u32(lwm + 0xc)?;
        if count > 0 {
            self.memory.write_u32(lwm + 0xc, count - 1)?;
        } else {
            self.memory.write_u32(lwm, LWMUTEX_FREE)?;
            self.memory.write_u32(lwm + 4, 0)?;
            self.memory.write_u32(lwm + 0xc, 0)?;
            self.wake_lwmutex_waiters(lwm);
        }
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `sys_ppu_thread_get_id(u64 *thread_id)`: writes the current
    /// emulated thread id and returns 0.
    fn hle_ppu_thread_get_id(&mut self) -> Result<()> {
        let out = self.gpr[3] as u32 as u64;
        if out == 0 || !self.hle_range_mapped(out, 8) {
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        self.memory.write_u64(out, self.current_thread_id())?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn current_thread_id(&self) -> u64 {
        self.threads[self.current_thread].id
    }

    fn save_active_state(&self) -> PpuCpuState {
        PpuCpuState {
            gpr: self.gpr,
            fpr: self.fpr,
            vreg: self.vreg,
            pc: self.pc,
            lr: self.lr,
            ctr: self.ctr,
            cr: self.cr,
            xer: self.xer,
            fpscr: self.fpscr,
            vscr: self.vscr,
            vrsave: self.vrsave,
            reservation: self.reservation,
        }
    }

    fn load_cpu_state(&mut self, state: &PpuCpuState) {
        self.gpr = state.gpr;
        self.fpr = state.fpr;
        self.vreg = state.vreg;
        self.pc = state.pc;
        self.lr = state.lr;
        self.ctr = state.ctr;
        self.cr = state.cr;
        self.xer = state.xer;
        self.fpscr = state.fpscr;
        self.vscr = state.vscr;
        self.vrsave = state.vrsave;
        self.reservation = state.reservation;
    }

    /// Mark the running PPU thread as exited. The main thread exit ends the
    /// process; another thread exit wakes the scheduler.
    fn exit_current_thread(&mut self, code: u64) {
        let cur = self.current_thread;
        self.threads[cur].exit_code = Some(code);
        self.threads[cur].blocked_on = None;
        self.threads[cur].status = PpuThreadStatus::Exited;
        if cur == 0 {
            self.lv2.exit_code = Some(code as u32 as i32);
        } else {
            self.switch_requested = true;
        }
    }

    /// Mark the running thread blocked and ask the scheduler to switch away.
    /// The blocked instruction is retried after the thread is woken.
    fn block_current_thread(&mut self, reason: BlockReason) {
        let cur = self.current_thread;
        self.threads[cur].blocked_on = Some(reason);
        self.threads[cur].status = PpuThreadStatus::Blocked;
        self.switch_requested = true;
    }

    /// Wake threads blocked in `sys_semaphore_wait` after another thread
    /// posted the semaphore. Woken threads retry their wait syscall and take
    /// the count cooperatively.
    fn wake_semaphore_waiters(&mut self, id: u32) {
        if !self.lv2.semaphore_has_value(id) {
            return;
        }
        for thread in &mut self.threads {
            if thread.status == PpuThreadStatus::Blocked
                && thread.blocked_on == Some(BlockReason::Semaphore(id))
            {
                thread.blocked_on = None;
                thread.status = PpuThreadStatus::Ready;
            }
        }
    }

    /// Wake threads blocked in `sys_lwmutex_lock` after the mutex is freed.
    fn wake_lwmutex_waiters(&mut self, lwm: u64) {
        for thread in &mut self.threads {
            if thread.status == PpuThreadStatus::Blocked
                && thread.blocked_on == Some(BlockReason::LwMutex(lwm))
            {
                thread.blocked_on = None;
                thread.status = PpuThreadStatus::Ready;
            }
        }
    }

    /// LV2 `sys_semaphore_wait(sem_id, timeout)` with cooperative blocking.
    fn lv2_semaphore_wait(&mut self, id: u32, timeout: u64) -> Result<()> {
        match self.lv2.semaphore_acquire(id) {
            SemaphoreAcquire::Acquired => self.gpr[3] = 0,
            SemaphoreAcquire::NotFound => self.hle_err(CELL_ESRCH),
            SemaphoreAcquire::Blocked => {
                if timeout == 0 {
                    self.block_current_thread(BlockReason::Semaphore(id));
                } else {
                    return Err(Error::Unsupported(format!(
                        "LV2 sys_semaphore_wait would block on semaphore {id:#x} with timeout {timeout:#x}; timed waits are not implemented"
                    )));
                }
            }
        }
        Ok(())
    }

    /// Save the running thread and make the next ready thread current.
    fn schedule_next(&mut self) -> Result<()> {
        let cur = self.current_thread;
        let saved = self.save_active_state();
        self.threads[cur].state = saved;
        if self.threads[cur].status == PpuThreadStatus::Running {
            self.threads[cur].status = PpuThreadStatus::Ready;
        }
        // A context switch drops every saved reservation: another PPU thread
        // may have stored to the reserved address while this one was stopped.
        for thread in &mut self.threads {
            thread.state.reservation = None;
        }
        self.reservation = None;
        self.switch_requested = false;
        self.thread_steps = 0;
        let n = self.threads.len();
        for offset in 1..=n {
            let idx = (cur + offset) % n;
            if self.threads[idx].status == PpuThreadStatus::Ready {
                let state = self.threads[idx].state.clone();
                self.load_cpu_state(&state);
                self.threads[idx].status = PpuThreadStatus::Running;
                self.current_thread = idx;
                return Ok(());
            }
        }
        let blocked: Vec<String> = self
            .threads
            .iter()
            .filter(|t| t.status == PpuThreadStatus::Blocked)
            .map(|t| {
                let reason = match t.blocked_on {
                    Some(BlockReason::Semaphore(id)) => format!("semaphore {id:#x}"),
                    Some(BlockReason::LwMutex(addr)) => format!("lwmutex {addr:#x}"),
                    None => "unknown wait".to_string(),
                };
                format!("thread {:#x} on {reason}", t.id)
            })
            .collect();
        if blocked.is_empty() {
            Err(Error::Unsupported(
                "all PPU threads exited but the process did not exit".into(),
            ))
        } else {
            Err(Error::Unsupported(format!(
                "all PPU threads are blocked (thread(s) {}); blocking waits are not implemented yet",
                blocked.join(", ")
            )))
        }
    }

    /// HLE `sysPrxForUser` `sys_ppu_thread_create(u64 *thread_id,
    /// void (*entry)(u64), u64 arg, s32 prio, u32 stacksize, u64 flags,
    /// const char *threadname)`: create a joinable PPU thread with its own
    /// stack and TLS block, an OPD entry descriptor ({code, rtoc}), r3=arg,
    /// r4=0, and LR set to the synthetic thread-exit PC.
    fn hle_sys_ppu_thread_create(&mut self) -> Result<()> {
        let thread_id_ptr = self.gpr[3] as u32 as u64;
        let entry = self.gpr[4] as u32 as u64;
        let arg = self.gpr[5];
        let prio = self.gpr[6] as u32 as i32;
        let stacksize = self.gpr[7] as u32 as u64;
        let flags = self.gpr[8];
        let threadname = self.gpr[9] as u32 as u64;
        if thread_id_ptr == 0 || !self.hle_range_mapped(thread_id_ptr, 8) {
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        if entry == 0 || !self.hle_range_mapped(entry, 8) {
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        let code = self.memory.read_u32(entry)? as u64;
        let toc = self.memory.read_u32(entry + 4)? as u64;
        if code == 0 || code % 4 != 0 || !self.hle_range_mapped(code, 4) {
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        if !(-512..=3071).contains(&prio) {
            self.hle_err(CELL_EINVAL);
            return Ok(());
        }
        if flags & 3 == 3 {
            self.hle_err(CELL_EPERM);
            return Ok(());
        }
        if flags & 2 != 0 {
            return Err(Error::Unsupported(
                "sys_ppu_thread_create: interrupt threads (flag 0x2) are not implemented"
                    .into(),
            ));
        }
        if threadname != 0 && !self.hle_range_mapped(threadname, 1) {
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        let stack_size = if stacksize == 0 {
            4096
        } else {
            stacksize.div_ceil(4096) * 4096
        };
        let stack_base = self.next_stack_addr.div_ceil(THREAD_STACK_ALIGN) * THREAD_STACK_ALIGN;
        let stack_end = stack_base
            .checked_add(stack_size)
            .ok_or_else(|| Error::Execution("sys_ppu_thread_create: stack address overflow".into()))?;
        let mut page = stack_base;
        while page < stack_end {
            if self.memory.is_mapped(page) {
                return Err(Error::Unsupported(format!(
                    "sys_ppu_thread_create: thread stack at {stack_base:#x} ({stack_size:#x} bytes) collides with mapped memory at {page:#x}"
                )));
            }
            page += PAGE_SIZE as u64;
        }
        self.memory.map_zero(stack_base, stack_size)?;
        self.next_stack_addr = stack_end;
        let r13 = if let Some((seg_addr, seg_size, mem_size)) = self.tls_template {
            let total = (mem_size + TLS_BLOCK_BIAS + PAGE_SIZE as u64 - 1)
                & !(PAGE_SIZE as u64 - 1);
            let total = total.max(PAGE_SIZE as u64);
            let base = self.next_thread_tls;
            let end = base
                .checked_add(total)
                .ok_or_else(|| Error::Execution("sys_ppu_thread_create: TLS address overflow".into()))?;
            let mut page = base;
            while page < end {
                if self.memory.is_mapped(page) {
                    return Err(Error::Unsupported(format!(
                        "sys_ppu_thread_create: thread TLS at {base:#x} ({total:#x} bytes) collides with mapped memory at {page:#x}"
                    )));
                }
                page += PAGE_SIZE as u64;
            }
            self.memory.map_zero(base, total)?;
            if seg_size > 0 {
                let len = usize::try_from(seg_size).map_err(|_| {
                    Error::Execution("sys_ppu_thread_create: TLS size does not fit memory".into())
                })?;
                let template = self.memory.read_bytes(seg_addr, len).map_err(|_| {
                    Error::Execution(format!(
                        "sys_ppu_thread_create: TLS template {seg_addr:#x}+{seg_size:#x} is not mapped"
                    ))
                })?;
                self.memory.write_bytes(base, &template)?;
            }
            self.next_thread_tls = end;
            base + TLS_BLOCK_BIAS
        } else {
            0
        };
        let id = self.next_thread_id;
        self.next_thread_id += 1;
        let mut state = PpuCpuState::empty();
        state.pc = code;
        state.lr = THREAD_EXIT_PC;
        state.gpr[1] = stack_end - 0x70;
        state.gpr[2] = toc;
        state.gpr[3] = arg;
        state.gpr[4] = 0;
        state.gpr[13] = r13;
        self.threads.push(PpuThread {
            id,
            priority: prio,
            status: PpuThreadStatus::Ready,
            state,
            exit_code: None,
            blocked_on: None,
        });
        self.memory.write_u64(thread_id_ptr, id)?;
        self.gpr[3] = 0;
        self.switch_requested = true;
        Ok(())
    }

    /// LV2 `sys_ppu_thread_get_priority(thread_id, s32 *prio)`.
    fn lv2_ppu_thread_get_priority(&mut self) -> Result<()> {
        let tid = self.gpr[3] as u32 as u64;
        let out = self.gpr[4] as u32 as u64;
        if out == 0 || !self.hle_range_mapped(out, 4) {
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        if let Some(thread) = self.threads.iter().find(|t| t.id == tid) {
            self.memory.write_u32(out, thread.priority as u32)?;
            self.gpr[3] = 0;
        } else {
            self.hle_err(0x8001_0005); // CELL_ESRCH
        }
        Ok(())
    }

    /// HLE `cellSysutil` `cellSysutilRegisterCallback(u32 slot,
    /// CellSysutilCallback func, void *userdata)`.
    ///
    /// Stores the low 32 bits of `(func, userdata)` in one of four callback
    /// slots (0-3) and returns 0. A slot >= 4 returns
    /// `CELL_SYSUTIL_ERROR_VALUE` and leaves all slots unchanged. No callback
    /// is invoked yet (there is no `cellSysutilCheckCallback` handler), and no
    /// guest memory is accessed.
    fn hle_cell_sysutil_register_callback(&mut self) {
        let slot = self.gpr[3] as u32 as usize;
        if slot >= CELL_SYSUTIL_CALLBACK_SLOTS {
            self.hle_err(CELL_SYSUTIL_ERROR_VALUE);
            return;
        }
        let func = self.gpr[4] as u32 as u64;
        let userdata = self.gpr[5] as u32 as u64;
        self.sysutil_callbacks[slot] = Some((func, userdata));
        self.gpr[3] = 0;
    }

    /// HLE `cellSysutil` `cellVideoOutGetState(u32 videoOut, u32 deviceIndex,
    /// CellVideoOutState *state)`.
    ///
    /// RPCS3 returns `CELL_VIDEO_OUT_ERROR_ILLEGAL_PARAMETER` for a null state
    /// pointer before checking `videoOut`, returns
    /// `CELL_VIDEO_OUT_ERROR_DEVICE_NOT_FOUND` when `deviceIndex` is outside
    /// the primary output's one device (and for the secondary output, which has
    /// zero devices), and otherwise fills the 16-byte big-endian
    /// `CellVideoOutState` for the primary output and returns 0. There is no
    /// video output backend: this writes the modeled primary state:
    /// enabled (0), RGB color space (1), progressive scan (1), no conversion
    /// (0), 59.94 Hz refresh (1), with all reserved bytes zero. Before a
    /// successful `cellVideoOutConfigure` the display mode defaults to 720p
    /// (2) and 16:9 aspect (2); afterwards it reports the recorded
    /// resolutionId and resolved aspect. `videoOut` other than 0/1 returns
    /// `CELL_VIDEO_OUT_ERROR_UNSUPPORTED_VIDEO_OUT`. An unmapped 16-byte output
    /// range fails loudly with `Error::Execution`. High 32 bits of r3-r5 are
    /// ignored.
    fn hle_cell_video_out_get_state(&mut self) -> Result<()> {
        let video_out = self.gpr[3] as u32;
        let device_index = self.gpr[4] as u32;
        let state_ptr = self.gpr[5] as u32 as u64;
        if state_ptr == 0 {
            self.hle_err(CELL_VIDEO_OUT_ERROR_ILLEGAL_PARAMETER);
            return Ok(());
        }
        let device_count = match video_out {
            0 => 1,
            1 => 0,
            _ => {
                self.hle_err(CELL_VIDEO_OUT_ERROR_UNSUPPORTED_VIDEO_OUT);
                return Ok(());
            }
        };
        if device_index >= device_count {
            self.hle_err(CELL_VIDEO_OUT_ERROR_DEVICE_NOT_FOUND);
            return Ok(());
        }
        if !self.hle_range_mapped(state_ptr, CELL_VIDEO_OUT_STATE_SIZE) {
            return Err(Error::Execution(format!(
                "HLE cellSysutil cellVideoOutGetState: state pointer at {state_ptr:#x} ({CELL_VIDEO_OUT_STATE_SIZE} bytes) is not mapped"
            )));
        }
        let (resolution_id, aspect) = match self.video_out_config {
            Some(config) => (config.resolution_id, config.aspect),
            None => (
                CELL_VIDEO_OUT_RESOLUTION_720 as u8,
                CELL_VIDEO_OUT_ASPECT_16_9,
            ),
        };
        let refresh = CELL_VIDEO_OUT_REFRESH_RATE_59_94HZ.to_be_bytes();
        let state = [
            CELL_VIDEO_OUT_OUTPUT_STATE_ENABLED,
            CELL_VIDEO_OUT_COLOR_SPACE_RGB,
            0,
            0,
            0,
            0,
            0,
            0,
            resolution_id,
            CELL_VIDEO_OUT_SCAN_MODE_PROGRESSIVE,
            CELL_VIDEO_OUT_DISPLAY_CONVERSION_NONE,
            aspect,
            0,
            0,
            refresh[0],
            refresh[1],
        ];
        self.memory.write_bytes(state_ptr, &state)?;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSysutil` `cellVideoOutGetResolution(u32 resolutionId,
    /// CellVideoOutResolution *resolution)`.
    ///
    /// RPCS3 returns `CELL_VIDEO_OUT_ERROR_ILLEGAL_PARAMETER` for a null
    /// output pointer before checking `resolutionId`, and for a resolution ID
    /// outside the `_IntGetResolutionInfo` table; it does not write the output
    /// on either error. On a known ID it writes the 4-byte big-endian
    /// `CellVideoOutResolution { u16 width, u16 height }` and returns 0. This
    /// is a pure lookup table with no video output backend. An unmapped 4-byte
    /// output range for a known ID fails loudly with `Error::Execution`. Low
    /// 32 bits of r3/r4 are `resolutionId`/pointer; high 32 bits are ignored.
    fn hle_cell_video_out_get_resolution(&mut self) -> Result<()> {
        let resolution_id = self.gpr[3] as u32;
        let resolution_ptr = self.gpr[4] as u32 as u64;
        if resolution_ptr == 0 {
            self.hle_err(CELL_VIDEO_OUT_ERROR_ILLEGAL_PARAMETER);
            return Ok(());
        }
        let Some((width, height)) = cell_video_out_resolution(resolution_id) else {
            self.hle_err(CELL_VIDEO_OUT_ERROR_ILLEGAL_PARAMETER);
            return Ok(());
        };
        if !self.hle_range_mapped(resolution_ptr, CELL_VIDEO_OUT_RESOLUTION_SIZE) {
            return Err(Error::Execution(format!(
                "HLE cellSysutil cellVideoOutGetResolution: resolution pointer at {resolution_ptr:#x} ({CELL_VIDEO_OUT_RESOLUTION_SIZE} bytes) is not mapped"
            )));
        }
        let mut resolution = [0u8; 4];
        resolution[0..2].copy_from_slice(&width.to_be_bytes());
        resolution[2..4].copy_from_slice(&height.to_be_bytes());
        self.memory.write_bytes(resolution_ptr, &resolution)?;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSysutil` `cellVideoOutGetResolutionAvailability(u32 videoOut,
    /// u32 resolutionId, u32 aspect, u32 option)`.
    ///
    /// RPCS3 returns a boolean result (0 or 1) through r3, not an error, for
    /// a valid `videoOut`: for the primary output, aspect AUTO (0) or the
    /// modeled 16:9 aspect and resolutionId 720 (2) return 1; every other
    /// resolution ID, aspect or secondary output returns 0. There is no
    /// stereo output, so the 3D/dualview modes stay unavailable even for 720p.
    /// `option` is ignored, as in RPCS3. `videoOut` other than 0/1 returns
    /// `CELL_VIDEO_OUT_ERROR_UNSUPPORTED_VIDEO_OUT`. Low 32 bits of r3-r6 are
    /// the arguments; high 32 bits are ignored. No guest memory is accessed.
    fn hle_cell_video_out_get_resolution_availability(&mut self) {
        let video_out = self.gpr[3] as u32;
        let resolution_id = self.gpr[4] as u32;
        let aspect = self.gpr[5] as u32;
        let available = match video_out {
            0 => {
                (aspect == CELL_VIDEO_OUT_ASPECT_AUTO
                    || aspect == u32::from(CELL_VIDEO_OUT_ASPECT_16_9))
                    && resolution_id == CELL_VIDEO_OUT_RESOLUTION_720
            }
            1 => false,
            _ => {
                self.hle_err(CELL_VIDEO_OUT_ERROR_UNSUPPORTED_VIDEO_OUT);
                return;
            }
        };
        self.gpr[3] = u64::from(available);
    }

    /// HLE `cellSysutil` `cellVideoOutConfigure(u32 videoOut,
    /// CellVideoOutConfiguration *config, CellVideoOutOption *option,
    /// u32 waitForEvent)`.
    ///
    /// RPCS3 validates the 16-byte big-endian config in this order: a null
    /// config returns `CELL_VIDEO_OUT_ERROR_ILLEGAL_PARAMETER`; a zero pitch
    /// (offset 0xc) returns `CELL_VIDEO_OUT_ERROR_PARAMETER_OUT_OF_RANGE`;
    /// resolutionId 0x92 or 0xa1 returns
    /// `CELL_VIDEO_OUT_ERROR_ILLEGAL_CONFIGURATION`; an unknown resolutionId or
    /// any resolutionId >= 0x81 with stereo disabled returns
    /// `CELL_VIDEO_OUT_ERROR_UNSUPPORTED_DISPLAY_MODE`. `videoOut`, `option`
    /// and `waitForEvent` are ignored, and format/aspect are not validated. On
    /// success RPCS3 records resolutionId, format, pitch and the resolved
    /// aspect (4:3 stays 4:3; AUTO or unknown becomes the modeled 16:9
    /// aspect), sets `requested_vsync = true`, and returns 0. This model stores
    /// the configuration and exposes resolutionId/aspect through
    /// [`Self::hle_cell_video_out_get_state`]; there is no video backend. Low
    /// 32 bits of r3-r6 are the arguments; high 32 bits are ignored. A non-null
    /// config whose 16-byte range is not mapped fails loudly with
    /// `Error::Execution`.
    fn hle_cell_video_out_configure(&mut self) -> Result<()> {
        let config_ptr = self.gpr[4] as u32 as u64;
        if config_ptr == 0 {
            self.hle_err(CELL_VIDEO_OUT_ERROR_ILLEGAL_PARAMETER);
            return Ok(());
        }
        if !self.hle_range_mapped(config_ptr, CELL_VIDEO_OUT_CONFIGURATION_SIZE) {
            return Err(Error::Execution(format!(
                "HLE cellSysutil cellVideoOutConfigure: config pointer at {config_ptr:#x} ({CELL_VIDEO_OUT_CONFIGURATION_SIZE} bytes) is not mapped"
            )));
        }
        let bytes = self
            .memory
            .read_bytes(config_ptr, CELL_VIDEO_OUT_CONFIGURATION_SIZE as usize)?;
        let resolution_id = bytes[0];
        let format = bytes[1];
        let aspect = bytes[2];
        let pitch = u32::from_be_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        if pitch == 0 {
            self.hle_err(CELL_VIDEO_OUT_ERROR_PARAMETER_OUT_OF_RANGE);
            return Ok(());
        }
        if resolution_id == 0x92 || resolution_id == 0xa1 {
            self.hle_err(CELL_VIDEO_OUT_ERROR_ILLEGAL_CONFIGURATION);
            return Ok(());
        }
        if cell_video_out_resolution(u32::from(resolution_id)).is_none()
            || u32::from(resolution_id) >= CELL_VIDEO_OUT_RESOLUTION_720_3D_FRAME_PACKING
        {
            self.hle_err(CELL_VIDEO_OUT_ERROR_UNSUPPORTED_DISPLAY_MODE);
            return Ok(());
        }
        let aspect = if aspect == CELL_VIDEO_OUT_ASPECT_4_3 {
            CELL_VIDEO_OUT_ASPECT_4_3
        } else {
            CELL_VIDEO_OUT_ASPECT_16_9
        };
        self.video_out_config = Some(CellVideoOutConfig {
            resolution_id,
            format,
            aspect,
            pitch,
        });
        self.requested_vsync = true;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellGcmSys` `cellGcmInit2_xB70B4AD3(context, cmdSize, ioSize,
    /// ioAddress, is_main_memory)` (RPCS3 `cellGcmInitInternal`).
    ///
    /// Minimal RSX local-memory path: maps the command-buffer region at
    /// [`CELL_GCM_LOCAL_MEMORY_BASE`] (4 KiB reserved header plus
    /// `max(cmdSize, 32 KiB)` bytes), a dedicated context page at
    /// [`CELL_GCM_CONTEXT_ADDR`] and a synthetic reports page at
    /// [`CELL_GCM_LABEL_ADDR`] for `cellGcmGetLabelAddress` (zeroed guest
    /// memory; no RSX consumer). Writes `CellGcmContextData` with
    /// `begin = base + 0x1000`, `end = base + 32 KiB - 4`, `current = begin`
    /// and `callback = 0` (no overflow callback exists), writes the context
    /// address to `*context`, records the RPCS3 `CellGcmConfig` (local and IO
    /// address `0xC0000000`, local size from the SDK version, 650/500 MHz) and
    /// returns 0. `is_main_memory != 0` fails loudly because main-memory RSX
    /// I/O mapping is not implemented. Null/misaligned context pointers return
    /// `CELL_GCM_ERROR_INVALID_VALUE`/`INVALID_ALIGNMENT`; an unmapped context
    /// pointer fails loudly. The full RSX local-memory size is not mapped, only
    /// the command-buffer range; no RSX device context or FIFO consumer exists,
    /// and the control register is only a guest-memory `CellGcmControl` block
    /// (`put`/`get` = `0x1000`, `ref` = `0xffffffff`) at `0x6E000040`. A target
    /// page that is already mapped, or a mapping that would exceed
    /// [`MAX_MEMORY_BYTES`], fails loudly before any page is mapped.
    fn hle_cell_gcm_init2(&mut self) -> Result<()> {
        const WHAT: &str = "cellGcmInit2_xB70B4AD3";
        let context_ptr = self.gpr[3] as u32 as u64;
        let cmd_size = self.gpr[4] as u32;
        let io_size = self.gpr[5] as u32;
        let is_main_memory = self.gpr[7] as u8 != 0;
        if context_ptr == 0 {
            self.hle_err(CELL_GCM_ERROR_INVALID_VALUE);
            return Ok(());
        }
        if context_ptr % 4 != 0 {
            self.hle_err(CELL_GCM_ERROR_INVALID_ALIGNMENT);
            return Ok(());
        }
        if !self.hle_range_mapped(context_ptr, 4) {
            return Err(Error::Execution(format!(
                "HLE {WHAT}: context pointer at {context_ptr:#x} is not mapped"
            )));
        }
        if is_main_memory {
            return Err(Error::Unsupported(format!(
                "HLE cellGcmSys {WHAT}: is_main_memory nonzero (main-memory RSX I/O mapping) is not supported; only the RSX local-memory path (is_main_memory=0) is implemented"
            )));
        }

        // RPCS3 overrides ioAddress to the local-memory base when !is_main_memory.
        let local_base = CELL_GCM_LOCAL_MEMORY_BASE as u64;
        let mapped_local_bytes = CELL_GCM_COMMAND_RESERVE as u64
            + cmd_size.max(CELL_GCM_FIRST_SEGMENT_SIZE) as u64;
        let local_pages = mapped_local_bytes.div_ceil(PAGE_SIZE as u64);
        let new_bytes = local_pages
            .checked_mul(PAGE_SIZE as u64)
            .and_then(|bytes| bytes.checked_add(2 * PAGE_SIZE as u64))
            .ok_or_else(|| {
                Error::Unsupported(format!(
                    "HLE cellGcmSys {WHAT}: local-memory mapping size overflows"
                ))
            })?;
        if self.memory.mapped_bytes().saturating_add(new_bytes) > MAX_MEMORY_BYTES {
            return Err(Error::Unsupported(format!(
                "HLE cellGcmSys {WHAT}: mapping {local_pages} local-memory page(s) plus the context and label pages exceeds the {MAX_MEMORY_BYTES:#x}-byte memory limit"
            )));
        }
        let context_addr = CELL_GCM_CONTEXT_ADDR as u64;
        let label_addr = CELL_GCM_LABEL_ADDR as u64;
        let mut page = local_base;
        for _ in 0..local_pages {
            if self.memory.is_mapped(page) {
                return Err(Error::Execution(format!(
                    "HLE cellGcmSys {WHAT}: local-memory page {page:#x} is already mapped; refusing to replace it"
                )));
            }
            page += PAGE_SIZE as u64;
        }
        if self.memory.is_mapped(context_addr) {
            return Err(Error::Execution(format!(
                "HLE cellGcmSys {WHAT}: context page {context_addr:#x} is already mapped; refusing to replace it"
            )));
        }
        if self.memory.is_mapped(label_addr) {
            return Err(Error::Execution(format!(
                "HLE cellGcmSys {WHAT}: label page {label_addr:#x} is already mapped; refusing to replace it"
            )));
        }
        self.memory.map_zero(local_base, mapped_local_bytes)?;
        self.memory.map_zero(context_addr, PAGE_SIZE as u64)?;
        self.memory.map_zero(label_addr, PAGE_SIZE as u64)?;

        let begin = CELL_GCM_LOCAL_MEMORY_BASE + CELL_GCM_COMMAND_RESERVE;
        let end = CELL_GCM_LOCAL_MEMORY_BASE + CELL_GCM_FIRST_SEGMENT_SIZE - 4;
        let context = CellGcmContextData {
            begin,
            end,
            current: begin,
            callback: 0,
        };
        self.memory.write_u32(context_addr, context.begin)?;
        self.memory.write_u32(context_addr + 4, context.end)?;
        self.memory.write_u32(context_addr + 8, context.current)?;
        self.memory.write_u32(context_addr + 0xc, context.callback)?;
        self.memory.write_u32(context_ptr, CELL_GCM_CONTEXT_ADDR)?;
        let control_addr = CELL_GCM_CONTROL_ADDR as u64;
        self.memory
            .write_u32(control_addr, CELL_GCM_INITIAL_FIFO_OFFSET)?;
        self.memory
            .write_u32(control_addr + 4, CELL_GCM_INITIAL_FIFO_OFFSET)?;
        self.memory.write_u32(control_addr + 8, CELL_GCM_INITIAL_REF)?;

        let sdk_version = u32::try_from(self.lv2.sdk_version).unwrap_or(0);
        self.gcm = Some(CellGcmState {
            config: CellGcmConfig {
                local_address: CELL_GCM_LOCAL_MEMORY_BASE,
                io_address: CELL_GCM_LOCAL_MEMORY_BASE,
                local_size: gcm_local_memory_size(sdk_version),
                io_size,
                memory_frequency: CELL_GCM_MEMORY_FREQUENCY,
                core_frequency: CELL_GCM_CORE_FREQUENCY,
            },
            context_addr: CELL_GCM_CONTEXT_ADDR,
            control_addr: CELL_GCM_CONTROL_ADDR,
            label_addr: CELL_GCM_LABEL_ADDR,
            ea_to_io: vec![CELL_GCM_UNMAPPED_PAGE; CELL_GCM_EA_PAGE_COUNT],
            io_to_ea: vec![CELL_GCM_UNMAPPED_PAGE; CELL_GCM_IO_PAGE_COUNT],
            display_buffers: [CellGcmDisplayInfo::default(); CELL_GCM_MAX_DISPLAY_BUFFERS],
            display_buffers_count: 0,
        });
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellGcmSys` `cellGcmMapEaIoAddress(u32 ea, u32 io, u32 size)`.
    ///
    /// RPCS3 `gcmMapEaIoAddress`: `size` must be nonzero and `ea`/`io`/`size`
    /// must be 1 MiB aligned (`ea` and `io` may be zero; else
    /// `CELL_GCM_ERROR_FAILURE`), and GCM must be initialized (else
    /// `CELL_GCM_ERROR_FAILURE`). `size <= 512 MiB`,
    /// `io + size <= 256 MiB`, a 32-bit EA range inside the `0xC00`-page GCM
    /// EA table, an IO range inside the `0x200`-page table and mapped guest
    /// pages for the whole EA range are required (else `CELL_EINVAL`). The
    /// mapping is recorded page by page in `ea_to_io`/`io_to_ea` and returns
    /// 0. Overlapping or duplicate remapping is not modelled and fails loudly
    /// before changing state. No RSX IO space, reverse address translation
    /// (`cellGcmIoOffsetToAddress`) or unmap exists yet;
    /// `cellGcmAddressToOffset` reads the recorded `ea_to_io` table.
    fn hle_cell_gcm_map_ea_io_address(&mut self) -> Result<()> {
        const WHAT: &str = "cellGcmMapEaIoAddress";
        let ea = self.gpr[3] as u32;
        let io = self.gpr[4] as u32;
        let size = self.gpr[5] as u32;
        if size == 0 || (ea | io | size) & (CELL_GCM_PAGE_SIZE - 1) != 0 {
            self.hle_err(CELL_GCM_ERROR_FAILURE);
            return Ok(());
        }
        let Some(gcm) = self.gcm.as_ref() else {
            self.hle_err(CELL_GCM_ERROR_FAILURE);
            return Ok(());
        };
        let io_end = u64::from(io) + u64::from(size);
        let ea_pages = size / CELL_GCM_PAGE_SIZE;
        let ea_page = ea / CELL_GCM_PAGE_SIZE;
        let io_page = io / CELL_GCM_PAGE_SIZE;
        if size > CELL_GCM_MAX_IO_MAP_SIZE
            || io_end > u64::from(CELL_GCM_MAIN_MEMORY_SIZE)
            || ea.checked_add(size).is_none()
            || (ea_page + ea_pages) as usize > CELL_GCM_EA_PAGE_COUNT
            || (io_page + ea_pages) as usize > CELL_GCM_IO_PAGE_COUNT
        {
            self.hle_err(CELL_EINVAL);
            return Ok(());
        }
        if !self.hle_range_mapped(u64::from(ea), u64::from(size)) {
            self.hle_err(CELL_EINVAL);
            return Ok(());
        }
        for i in 0..ea_pages {
            let ea_idx = (ea_page + i) as usize;
            let io_idx = (io_page + i) as usize;
            if gcm.ea_to_io[ea_idx] != CELL_GCM_UNMAPPED_PAGE
                || gcm.io_to_ea[io_idx] != CELL_GCM_UNMAPPED_PAGE
            {
                return Err(Error::Unsupported(format!(
                    "HLE cellGcmSys {WHAT}: EA page {:#x} or IO page {:#x} is already mapped; overlapping remap is not implemented",
                    ea_page + i,
                    io_page + i
                )));
            }
        }
        let Some(gcm) = self.gcm.as_mut() else {
            unreachable!("GCM state validated above");
        };
        for i in 0..ea_pages {
            let ea_idx = (ea_page + i) as usize;
            let io_idx = (io_page + i) as usize;
            gcm.ea_to_io[ea_idx] = (io_page + i) as u16;
            gcm.io_to_ea[io_idx] = (ea_page + i) as u16;
        }
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellGcmSys` `cellGcmGetConfiguration(CellGcmConfig *config)`.
    ///
    /// RPCS3 `cellGcmGetConfiguration` returns void. When the GCM context is
    /// initialized it writes the six big-endian `CellGcmConfig` fields to
    /// `config`; before init it writes nothing. This handler keeps that order:
    /// before init the call is a no-op even for a null or unmapped pointer.
    /// After init, a null, misaligned or unmapped 24-byte output range fails
    /// loudly with `Error::Execution` because the API has no error return;
    /// otherwise the config recorded by `cellGcmInit2_xB70B4AD3` is written and
    /// r3 is unchanged.
    fn hle_cell_gcm_get_configuration(&mut self) -> Result<()> {
        const WHAT: &str = "cellGcmGetConfiguration";
        let config_ptr = self.gpr[3] as u32 as u64;
        let Some(config) = self.gcm.as_ref().map(|gcm| gcm.config) else {
            return Ok(());
        };
        if config_ptr == 0 {
            return Err(Error::Execution(format!(
                "HLE cellGcmSys {WHAT}: config pointer is null"
            )));
        }
        if config_ptr % 4 != 0 {
            return Err(Error::Execution(format!(
                "HLE cellGcmSys {WHAT}: config pointer at {config_ptr:#x} is not 4-byte aligned"
            )));
        }
        if !self.hle_range_mapped(config_ptr, CELL_GCM_CONFIG_SIZE) {
            return Err(Error::Execution(format!(
                "HLE cellGcmSys {WHAT}: config pointer at {config_ptr:#x} is not mapped"
            )));
        }
        self.memory.write_bytes(config_ptr, &config.to_be_bytes())?;
        Ok(())
    }

    /// HLE `cellGcmSys` `cellGcmGetControlRegister()`.
    ///
    /// RPCS3 returns `gcm_info.control_addr` with no arguments; before GCM
    /// init that field is zero. After `cellGcmInit2_xB70B4AD3`, this returns
    /// the recorded control-register address (the three big-endian
    /// `CellGcmControl` words `put`, `get`, `ref`) in r3 with the high 32 bits
    /// cleared. There is no RSX FIFO consumer, so guest reads and writes to
    /// those words change guest memory only; no device reacts to them.
    fn hle_cell_gcm_get_control_register(&mut self) {
        let control_addr = self.gcm.as_ref().map_or(0, |gcm| gcm.control_addr);
        self.gpr[3] = u64::from(control_addr);
    }

    /// HLE `cellGcmSys` `cellGcmGetLabelAddress(u8 index)`.
    ///
    /// RPCS3 returns `fw.label_addr + 0x10 * index` (the RSX reports area,
    /// with `fw.label_addr = *lpar_reports`) for the low 8 bits of r3; it has
    /// no init check and no error return. This minimal model reserves the
    /// synthetic reports page at [`CELL_GCM_LABEL_ADDR`], so every `u8` index
    /// resolves to a mapped 16-byte slot in `0x6E001000..=0x6E001FF0`. Before
    /// init no label page is mapped, so the call fails loudly with
    /// `Error::Execution` instead of returning an unmapped address. Labels are
    /// plain guest memory: no RSX consumer reads or writes them.
    fn hle_cell_gcm_get_label_address(&mut self) -> Result<()> {
        const WHAT: &str = "cellGcmGetLabelAddress";
        let Some(gcm) = self.gcm.as_ref() else {
            return Err(Error::Execution(format!(
                "HLE cellGcmSys {WHAT}: GCM is not initialized"
            )));
        };
        let index = self.gpr[3] as u8;
        let label_addr = gcm.label_addr + u32::from(index) * CELL_GCM_LABEL_STRIDE;
        self.gpr[3] = u64::from(label_addr);
        Ok(())
    }

    /// HLE `cellGcmSys` `cellGcmSetFlipMode(u32 mode)`.
    ///
    /// RPCS3 declares `void cellGcmSetFlipMode(u32 mode)` and stores the
    /// renderer boolean `requested_vsync = (mode == CELL_GCM_DISPLAY_VSYNC)`,
    /// where `CELL_GCM_DISPLAY_VSYNC` is 2. Only the low 32 bits of r3 are
    /// used and the high 32 bits are ignored. There is no GCM init check,
    /// error return or guest memory access, and r3 is left unchanged. No RSX
    /// backend consumes `requested_vsync` yet.
    fn hle_cell_gcm_set_flip_mode(&mut self) {
        let mode = self.gpr[3] as u32;
        self.requested_vsync = mode == CELL_GCM_DISPLAY_VSYNC;
    }

    /// HLE `cellGcmSys` `cellGcmSetDisplayBuffer(u8 id, u32 offset, u32 pitch,
    /// u32 width, u32 height)`.
    ///
    /// RPCS3 checks `id > 7` first and returns `CELL_GCM_ERROR_FAILURE`;
    /// otherwise it stores `offset`, `pitch`, `width` and `height` for that
    /// display buffer, raises the context's display buffer count to at least
    /// `id + 1`, and returns 0. Only the low 8 bits of r3 and the low 32 bits
    /// of r4-r7 are used; high 32 bits are ignored. RPCS3 writes both the
    /// renderer context array and the eight-entry `gcm_buffers` guest array
    /// allocated by `cellGcmInit2_xB70B4AD3`, so a valid call before init
    /// fails loudly with `Error::Execution`. This minimal model records the
    /// slots and count in [`CellGcmState`] only; no guest-visible display-info
    /// array or RSX consumer exists yet.
    fn hle_cell_gcm_set_display_buffer(&mut self) -> Result<()> {
        const WHAT: &str = "cellGcmSetDisplayBuffer";
        let id = self.gpr[3] as u8;
        if usize::from(id) >= CELL_GCM_MAX_DISPLAY_BUFFERS {
            self.hle_err(CELL_GCM_ERROR_FAILURE);
            return Ok(());
        }
        let buffer = CellGcmDisplayInfo {
            offset: self.gpr[4] as u32,
            pitch: self.gpr[5] as u32,
            width: self.gpr[6] as u32,
            height: self.gpr[7] as u32,
        };
        let Some(gcm) = self.gcm.as_mut() else {
            return Err(Error::Execution(format!(
                "HLE cellGcmSys {WHAT}: GCM is not initialized"
            )));
        };
        gcm.display_buffers[usize::from(id)] = buffer;
        gcm.display_buffers_count = gcm.display_buffers_count.max(u32::from(id) + 1);
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellGcmSys` `cellGcmAddressToOffset(u32 address, u32 *offset)`.
    ///
    /// RPCS3 first tests whether `address - local_address < local_size`
    /// (32-bit wrapping subtraction): if so, the result is that local offset.
    /// Otherwise it looks up the 1 MiB EA page `address >> 20` in the
    /// EA-to-IO offset table (`CellGcmState.ea_to_io`, `0xC00` entries) and
    /// succeeds only when `io_page << 20` is below the modeled 256 MiB main
    /// memory size (`CELL_GCM_MAIN_MEMORY_SIZE`), producing
    /// `(io_page << 20) | (address & 0xFFFFF)`. An unmapped page (the `0xffff`
    /// sentinel), an IO page at or above 256 MiB, or an EA page outside the
    /// table returns `CELL_GCM_ERROR_FAILURE` without writing `*offset`. On
    /// success the big-endian `u32` result is written to `*offset` and 0 is
    /// returned. Only the low 32 bits of r3/r4 are used; high 32 bits are
    /// ignored. Before `cellGcmInit2_xB70B4AD3` there is no offset table, so the
    /// call fails loudly with `Error::Execution`. On the success path a null or
    /// unmapped 4-byte output range also fails loudly with `Error::Execution`;
    /// the mapping failure is decided first, so a failing address returns its
    /// error code even when the output pointer is invalid. No RSX IO space or
    /// consumer exists behind the table.
    fn hle_cell_gcm_address_to_offset(&mut self) -> Result<()> {
        const WHAT: &str = "cellGcmAddressToOffset";
        let address = self.gpr[3] as u32;
        let offset_ptr = self.gpr[4] as u32 as u64;
        let Some(gcm) = self.gcm.as_ref() else {
            return Err(Error::Execution(format!(
                "HLE cellGcmSys {WHAT}: GCM is not initialized"
            )));
        };
        let local_offset = address.wrapping_sub(gcm.config.local_address);
        let result = if local_offset < gcm.config.local_size {
            Some(local_offset)
        } else {
            let ea_page = (address >> 20) as usize;
            gcm.ea_to_io.get(ea_page).and_then(|&io_page| {
                let io_offset = u32::from(io_page) << 20;
                (io_offset < CELL_GCM_MAIN_MEMORY_SIZE).then_some(
                    io_offset | (address & (CELL_GCM_PAGE_SIZE - 1)),
                )
            })
        };
        let Some(result) = result else {
            self.hle_err(CELL_GCM_ERROR_FAILURE);
            return Ok(());
        };
        if offset_ptr == 0 {
            return Err(Error::Execution(format!(
                "HLE cellGcmSys {WHAT}: offset pointer is null"
            )));
        }
        if !self.hle_range_mapped(offset_ptr, 4) {
            return Err(Error::Execution(format!(
                "HLE cellGcmSys {WHAT}: offset pointer at {offset_ptr:#x} (4 bytes) is not mapped"
            )));
        }
        self.memory.write_u32(offset_ptr, result)?;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSysutilAvconfExt` `cellVideoOutSetGamma(u32 videoOut, f32 gamma)`.
    /// Validates the primary output and gamma range; no display gamma is
    /// modelled because no getter is imported.
    fn hle_cell_video_out_set_gamma(&mut self) {
        let video_out = self.gpr[3] as u32;
        let gamma = f64::from_bits(self.fpr[1]) as f32;
        if !(0.8..=1.2).contains(&gamma) {
            self.hle_err(CELL_VIDEO_OUT_ERROR_PARAMETER_OUT_OF_RANGE);
        } else if video_out != 0 {
            self.hle_err(CELL_VIDEO_OUT_ERROR_UNSUPPORTED_VIDEO_OUT);
        } else {
            self.gpr[3] = 0;
        }
    }

    /// Validate a `CellSpursAttribute *` argument. Null and misaligned
    /// pointers return the PS3 `CELL_SPURS_CORE_ERROR_*` code (r3 is set and
    /// `None` is returned); an unmapped pointer fails loudly.
    fn hle_spurs_attribute_arg(&mut self, what: &str, attr: u64) -> Result<Option<u64>> {
        if attr == 0 {
            self.hle_err(CELL_SPURS_CORE_ERROR_NULL_POINTER);
            return Ok(None);
        }
        if attr % 8 != 0 {
            self.hle_err(CELL_SPURS_CORE_ERROR_ALIGN);
            return Ok(None);
        }
        if !self.hle_range_mapped(attr, CELL_SPURS_ATTRIBUTE_SIZE) {
            return Err(Error::Execution(format!(
                "HLE {what}: attribute at {attr:#x} ({CELL_SPURS_ATTRIBUTE_SIZE:#x} bytes) is not mapped"
            )));
        }
        Ok(Some(attr))
    }

    /// HLE `cellSpurs` `_cellSpursAttributeInitialize(attr, revision, sdkVersion,
    /// nSpus, spuPriority, ppuPriority, exitIfNoWork)`: zero the 512-byte
    /// attribute and store the seven fields (prefix stays empty, flags zero).
    fn hle_cell_spurs_attribute_initialize(&mut self) -> Result<()> {
        let Some(attr) = self.hle_spurs_attribute_arg(
            "_cellSpursAttributeInitialize",
            self.gpr[3] as u32 as u64,
        )?
        else {
            return Ok(());
        };
        let revision = self.gpr[4] as u32;
        let sdk_version = self.gpr[5] as u32;
        let n_spus = self.gpr[6] as u32;
        let spu_priority = self.gpr[7] as u32;
        let ppu_priority = self.gpr[8] as u32;
        let exit_if_no_work = self.gpr[9] as u8;
        self.memory
            .write_bytes(attr, &[0u8; CELL_SPURS_ATTRIBUTE_SIZE as usize])?;
        self.memory.write_u32(attr, revision)?;
        self.memory.write_u32(attr + 4, sdk_version)?;
        self.memory.write_u32(attr + 8, n_spus)?;
        self.memory.write_u32(attr + 0xc, spu_priority)?;
        self.memory.write_u32(attr + 0x10, ppu_priority)?;
        self.memory.write_u8(attr + 0x14, exit_if_no_work)?;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSpursAttributeSetNamePrefix(attr, prefix, size)`: copy up to
    /// 15 prefix bytes into `attr->prefix` and store `prefixSize`.
    fn hle_cell_spurs_attribute_set_name_prefix(&mut self) -> Result<()> {
        let Some(attr) = self.hle_spurs_attribute_arg(
            "cellSpursAttributeSetNamePrefix",
            self.gpr[3] as u32 as u64,
        )?
        else {
            return Ok(());
        };
        let prefix = self.gpr[4] as u32 as u64;
        let size = self.gpr[5] as u32;
        if prefix == 0 {
            self.hle_err(CELL_SPURS_CORE_ERROR_NULL_POINTER);
            return Ok(());
        }
        if size > CELL_SPURS_NAME_MAX_LENGTH {
            self.hle_err(CELL_SPURS_CORE_ERROR_INVAL);
            return Ok(());
        }
        let bytes = if size > 0 {
            if !self.hle_range_mapped(prefix, size as u64) {
                return Err(Error::Execution(format!(
                    "HLE cellSpursAttributeSetNamePrefix: prefix {prefix:#x}+{size:#x} is not mapped"
                )));
            }
            self.memory.read_bytes(prefix, size as usize)?
        } else {
            Vec::new()
        };
        self.memory
            .write_bytes(attr + CELL_SPURS_ATTRIBUTE_PREFIX_OFFSET, &bytes)?;
        self.memory.write_u32(
            attr + CELL_SPURS_ATTRIBUTE_PREFIX_SIZE_OFFSET,
            size,
        )?;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSpursAttributeSetSpuThreadGroupType(attr, type)`: accept
    /// `SYS_SPU_THREAD_GROUP_TYPE_NORMAL` (0) and `EXCLUSIVE_NON_CONTEXT`
    /// (0x18); the latter sets the attribute's SPU group type flag.
    fn hle_cell_spurs_attribute_set_spu_thread_group_type(&mut self) -> Result<()> {
        let Some(attr) = self.hle_spurs_attribute_arg(
            "cellSpursAttributeSetSpuThreadGroupType",
            self.gpr[3] as u32 as u64,
        )?
        else {
            return Ok(());
        };
        let ty = self.gpr[4] as u32;
        let flags = self.memory.read_u32(attr + CELL_SPURS_ATTRIBUTE_FLAGS_OFFSET)?;
        let new_flags = if ty == SYS_SPU_THREAD_GROUP_TYPE_EXCLUSIVE_NON_CONTEXT {
            if flags & CELL_SPURS_SAF_SPU_MEMORY_CONTAINER_SET != 0 {
                self.hle_err(CELL_SPURS_CORE_ERROR_STAT);
                return Ok(());
            }
            flags | CELL_SPURS_SAF_SPU_TGT_EXCLUSIVE_NON_CONTEXT
        } else if ty == SYS_SPU_THREAD_GROUP_TYPE_NORMAL {
            flags & !CELL_SPURS_SAF_SPU_TGT_EXCLUSIVE_NON_CONTEXT
        } else {
            self.hle_err(CELL_SPURS_CORE_ERROR_INVAL);
            return Ok(());
        };
        self.memory
            .write_u32(attr + CELL_SPURS_ATTRIBUTE_FLAGS_OFFSET, new_flags)?;
        self.gpr[3] = 0;
        Ok(())
    }

    /// Read a 64-bit stack argument slot (argument `arg` is 9-based). The LV2
    /// PPU ABI keeps the parameter save area at `sp + 0x30` with eight
    /// register-argument slots, so argument 9 starts at `sp + 0x70`.
    fn hle_stack_arg(&self, what: &str, arg: usize) -> Result<u64> {
        let addr = self
            .gpr[1]
            .wrapping_add(0x70 + (arg as u64 - 9) * 8);
        if !self.hle_range_mapped(addr, 8) {
            return Err(Error::Execution(format!(
                "HLE {what}: stack argument {arg} at {addr:#x} is not mapped"
            )));
        }
        self.memory.read_u64(addr)
    }

    /// HLE `_cellSpursJobChainAttributeInitialize(jmRevision, sdkRevision,
    /// attr, jobChainEntry, sizeJobDescriptor, maxGrabbedJob, priorityTable,
    /// maxContention, autoRequestSpuCount, tag1, tag2, isFixedMemAlloc,
    /// maxSizeJobDescriptor, initialRequestSpuCount)`: validate the arguments
    /// like `_spurs::check_job_chain_attribute` and fill the 0x40-byte
    /// guest job-chain attribute.
    fn hle_cell_spurs_job_chain_attribute_initialize(&mut self) -> Result<()> {
        const WHAT: &str = "_cellSpursJobChainAttributeInitialize";
        let jm_revision = self.gpr[3] as u32;
        let sdk_revision = self.gpr[4] as u32;
        let attr = self.gpr[5] as u32 as u64;
        let job_chain_entry = self.gpr[6] as u32;
        let size_job_descriptor = self.gpr[7] as u16;
        let max_grabbed_job = self.gpr[8] as u16;
        let priority_table = self.gpr[9] as u32 as u64;
        let max_contention = self.gpr[10] as u32;
        let auto_request_spu_count = self.hle_stack_arg(WHAT, 9)? as u8;
        let tag1 = self.hle_stack_arg(WHAT, 10)? as u32;
        let tag2 = self.hle_stack_arg(WHAT, 11)? as u32;
        let is_fixed_mem_alloc = self.hle_stack_arg(WHAT, 12)? as u8;
        let max_size_job_descriptor = self.hle_stack_arg(WHAT, 13)? as u32;
        let initial_request_spu_count = self.hle_stack_arg(WHAT, 14)? as u32;
        if attr == 0 || priority_table == 0 {
            self.hle_err(CELL_SPURS_JOB_ERROR_NULL_POINTER);
            return Ok(());
        }
        if attr % 8 != 0 {
            self.hle_err(CELL_SPURS_JOB_ERROR_ALIGN);
            return Ok(());
        }
        if !self.hle_range_mapped(attr, CELL_SPURS_JOB_CHAIN_ATTRIBUTE_SIZE) {
            return Err(Error::Execution(format!(
                "HLE {WHAT}: attribute at {attr:#x} is not mapped"
            )));
        }
        if !self.hle_range_mapped(priority_table, 8) {
            return Err(Error::Execution(format!(
                "HLE {WHAT}: priority table at {priority_table:#x} is not mapped"
            )));
        }
        let priorities = self.memory.read_bytes(priority_table, 8)?;
        if job_chain_entry == 0 {
            self.hle_err(CELL_SPURS_JOB_ERROR_NULL_POINTER);
            return Ok(());
        }
        if job_chain_entry % 8 != 0 {
            self.hle_err(CELL_SPURS_JOB_ERROR_ALIGN);
            return Ok(());
        }
        if max_grabbed_job == 0 || max_grabbed_job > 0x10 {
            self.hle_err(CELL_SPURS_JOB_ERROR_INVAL);
            return Ok(());
        }
        let max_tag = if sdk_revision < 0x19000 { 31 } else { 30 };
        if tag1 > max_tag || tag2 > max_tag {
            self.hle_err(CELL_SPURS_JOB_ERROR_INVAL);
            return Ok(());
        }
        if priorities.iter().any(|b| b & 0xf0 != 0) {
            self.hle_err(CELL_SPURS_JOB_ERROR_INVAL);
            return Ok(());
        }
        if size_job_descriptor % 0x80 != 0 && size_job_descriptor != 64 {
            self.hle_err(CELL_SPURS_JOB_ERROR_INVAL);
            return Ok(());
        }
        if auto_request_spu_count != 0 && initial_request_spu_count > 0xff {
            self.hle_err(CELL_SPURS_JOB_ERROR_INVAL);
            return Ok(());
        }
        if max_size_job_descriptor <= 0xff
            || max_size_job_descriptor > 0x400
            || max_size_job_descriptor % 0x80 != 0
        {
            self.hle_err(CELL_SPURS_JOB_ERROR_INVAL);
            return Ok(());
        }
        self.memory
            .write_bytes(attr, &[0u8; CELL_SPURS_JOB_CHAIN_ATTRIBUTE_SIZE as usize])?;
        self.memory.write_u32(attr, jm_revision)?;
        self.memory.write_u32(attr + 4, sdk_revision)?;
        self.memory.write_u32(attr + 8, job_chain_entry)?;
        self.memory.write_u16(attr + 0xc, size_job_descriptor)?;
        self.memory.write_u16(attr + 0xe, max_grabbed_job)?;
        self.memory.write_bytes(attr + 0x10, &priorities)?;
        self.memory.write_u32(attr + 0x18, max_contention)?;
        self.memory.write_u8(attr + 0x1c, auto_request_spu_count)?;
        self.memory.write_u32(attr + 0x20, tag1)?;
        self.memory.write_u32(attr + 0x24, tag2)?;
        self.memory.write_u8(attr + 0x28, is_fixed_mem_alloc)?;
        self.memory.write_u32(attr + 0x2c, max_size_job_descriptor)?;
        self.memory.write_u32(attr + 0x30, initial_request_spu_count)?;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `_cellSpursEventFlagInitialize(spurs, taskset, eventFlag,
    /// flagClearMode, flagDirection)`: validate pointers and modes, clear the
    /// 128-byte event flag and store its direction, clear mode, SPU port,
    /// taskset/spurs address and IWL flag.
    fn hle_cell_spurs_event_flag_initialize(&mut self) -> Result<()> {
        let spurs = self.gpr[3] as u32 as u64;
        let taskset = self.gpr[4] as u32 as u64;
        let event_flag = self.gpr[5] as u32 as u64;
        let flag_clear_mode = self.gpr[6] as u32;
        let flag_direction = self.gpr[7] as u32;
        if (taskset == 0 && spurs == 0) || event_flag == 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_NULL_POINTER);
            return Ok(());
        }
        if spurs % 128 != 0 || taskset % 128 != 0 || event_flag % 128 != 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_ALIGN);
            return Ok(());
        }
        if taskset != 0 {
            if !self.hle_range_mapped(taskset, CELL_SPURS_TASKSET_SIZE) {
                return Err(Error::Execution(format!(
                    "HLE _cellSpursEventFlagInitialize: taskset at {taskset:#x} is not mapped"
                )));
            }
            let wid = self.memory.read_u32(taskset + 0x74)?;
            if wid >= CELL_SPURS_EVENT_FLAG_MAX_WORKLOAD2 {
                self.hle_err(CELL_SPURS_TASK_ERROR_INVAL);
                return Ok(());
            }
        }
        if flag_direction > CELL_SPURS_EVENT_FLAG_DIRECTION_LAST
            || flag_clear_mode > CELL_SPURS_EVENT_FLAG_CLEAR_LAST
        {
            self.hle_err(CELL_SPURS_TASK_ERROR_INVAL);
            return Ok(());
        }
        if !self.hle_range_mapped(event_flag, CELL_SPURS_EVENT_FLAG_SIZE) {
            return Err(Error::Execution(format!(
                "HLE _cellSpursEventFlagInitialize: event flag at {event_flag:#x} is not mapped"
            )));
        }
        self.memory
            .write_bytes(event_flag, &[0u8; CELL_SPURS_EVENT_FLAG_SIZE as usize])?;
        self.memory.write_u8(event_flag + 0x0e, flag_direction as u8)?;
        self.memory.write_u8(event_flag + 0x0f, flag_clear_mode as u8)?;
        self.memory.write_u8(event_flag + 0x0c, 0xff)?;
        if taskset != 0 {
            self.memory.write_u64(event_flag + 0x70, taskset)?;
        } else {
            self.memory.write_u8(event_flag + 0x0d, 1)?;
            self.memory.write_u64(event_flag + 0x70, spurs)?;
        }
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSpursEventFlagAttachLv2EventQueue(eventFlag)`: validate the
    /// event flag and record a synthetic LV2 event queue/port attachment.
    /// The LV2 event queue itself is not emulated yet, so no SPU-side events
    /// can arrive through it.
    fn hle_cell_spurs_event_flag_attach_lv2_event_queue(&mut self) -> Result<()> {
        let event_flag = self.gpr[3] as u32 as u64;
        if event_flag == 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_NULL_POINTER);
            return Ok(());
        }
        if event_flag % 128 != 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_AGAIN);
            return Ok(());
        }
        if !self.hle_range_mapped(event_flag, CELL_SPURS_EVENT_FLAG_SIZE) {
            return Err(Error::Execution(format!(
                "HLE cellSpursEventFlagAttachLv2EventQueue: event flag at {event_flag:#x} is not mapped"
            )));
        }
        let direction = self.memory.read_u8(event_flag + 0x0e)?;
        if direction != CELL_SPURS_EVENT_FLAG_SPU2PPU
            && direction != CELL_SPURS_EVENT_FLAG_ANY2ANY
        {
            self.hle_err(CELL_SPURS_TASK_ERROR_PERM);
            return Ok(());
        }
        if self.memory.read_u8(event_flag + 0x0c)? != CELL_SPURS_EVENT_FLAG_INVALID_SPU_PORT {
            self.hle_err(CELL_SPURS_TASK_ERROR_STAT);
            return Ok(());
        }
        let event_queue_id = 1 + self.lv2.spurs_next_workload;
        let port = (self.lv2.spurs_next_workload & 0x7f) as u8;
        self.memory.write_u8(event_flag + 0x0c, port)?;
        self.memory.write_u32(event_flag + 0x7c, event_queue_id)?;
        if direction == CELL_SPURS_EVENT_FLAG_ANY2ANY {
            self.memory.write_u32(event_flag + 0x78, event_queue_id)?;
        }
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSpursTaskGetReadOnlyAreaPattern(pattern, elf)`: parse the
    /// big-endian ELF32 SPU image and mark the 2 KiB local-store blocks
    /// covered by non-writable PT_LOAD segments in the 128-bit pattern.
    fn hle_cell_spurs_task_get_read_only_area_pattern(&mut self) -> Result<()> {
        let pattern = self.gpr[3] as u32 as u64;
        let elf = self.gpr[4] as u32 as u64;
        if pattern == 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_NULL_POINTER);
            return Ok(());
        }
        if !self.hle_range_mapped(pattern, 16) {
            return Err(Error::Execution(format!(
                "HLE cellSpursTaskGetReadOnlyAreaPattern: pattern at {pattern:#x} is not mapped"
            )));
        }
        let mut word = [0u64; 2];
        if elf != 0 {
            if !self.hle_range_mapped(elf, 52) {
                return Err(Error::Execution(format!(
                    "HLE cellSpursTaskGetReadOnlyAreaPattern: ELF at {elf:#x} is not mapped"
                )));
            }
            let hdr = self.memory.read_bytes(elf, 52)?;
            if &hdr[0..4] != b"\x7fELF" || hdr[4] != 1 || hdr[5] != 2 {
                self.hle_err(CELL_SPURS_TASK_ERROR_INVAL);
                return Ok(());
            }
            let e_phoff = u32::from_be_bytes([hdr[0x1c], hdr[0x1d], hdr[0x1e], hdr[0x1f]]) as u64;
            let e_phentsize = u16::from_be_bytes([hdr[0x2a], hdr[0x2b]]) as u64;
            let e_phnum = u16::from_be_bytes([hdr[0x2c], hdr[0x2d]]) as u64;
            let e_phentsize = e_phentsize.max(0x20);
            let table_size = e_phentsize
                .checked_mul(e_phnum)
                .ok_or_else(|| Error::Execution("HLE cellSpursTaskGetReadOnlyAreaPattern: ELF program header table size overflow".into()))?;
            let table_addr = elf
                .checked_add(e_phoff)
                .ok_or_else(|| Error::Execution("HLE cellSpursTaskGetReadOnlyAreaPattern: ELF program header address overflow".into()))?;
            if !self.hle_range_mapped(table_addr, table_size) {
                return Err(Error::Execution(format!(
                    "HLE cellSpursTaskGetReadOnlyAreaPattern: ELF program headers at {table_addr:#x} ({table_size} bytes) are not mapped"
                )));
            }
            for i in 0..e_phnum {
                let ph = self.memory.read_bytes(table_addr + i * e_phentsize, 0x20)?;
                let p_type = u32::from_be_bytes([ph[0], ph[1], ph[2], ph[3]]);
                let p_vaddr = u32::from_be_bytes([ph[8], ph[9], ph[10], ph[11]]) as u64;
                let p_memsz = u32::from_be_bytes([ph[0x14], ph[0x15], ph[0x16], ph[0x17]]) as u64;
                let p_flags = u32::from_be_bytes([ph[0x18], ph[0x19], ph[0x1a], ph[0x1b]]);
                if p_type != 1 || p_memsz == 0 || p_flags & 2 != 0 {
                    continue;
                }
                if p_vaddr + p_memsz > 0x4_0000 {
                    continue;
                }
                let first = p_vaddr / 2048;
                let last = (p_vaddr + p_memsz - 1) / 2048;
                for b in first..=last.min(127) {
                    word[(b >> 6) as usize] |= 1u64 << (63 - (b & 63));
                }
            }
        }
        self.memory.write_u64(pattern, word[0])?;
        self.memory.write_u64(pattern + 8, word[1])?;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSpursEventFlagSet(eventFlag, bits)`: validate the event flag
    /// and OR the event bits into its control word. There is no blocking
    /// event-flag wait scheduler/wakeup path yet.
    fn hle_cell_spurs_event_flag_set(&mut self) -> Result<()> {
        let event_flag = self.gpr[3] as u32 as u64;
        let bits = self.gpr[4] as u16;
        if event_flag == 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_NULL_POINTER);
            return Ok(());
        }
        if event_flag % 128 != 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_ALIGN);
            return Ok(());
        }
        if !self.hle_range_mapped(event_flag, CELL_SPURS_EVENT_FLAG_SIZE) {
            return Err(Error::Execution(format!(
                "HLE cellSpursEventFlagSet: event flag at {event_flag:#x} is not mapped"
            )));
        }
        let direction = self.memory.read_u8(event_flag + 0x0e)?;
        if direction != CELL_SPURS_EVENT_FLAG_SPU2PPU
            && direction != CELL_SPURS_EVENT_FLAG_ANY2ANY
        {
            self.hle_err(CELL_SPURS_TASK_ERROR_PERM);
            return Ok(());
        }
        let events = self.memory.read_u16(event_flag)?;
        self.memory.write_u16(event_flag, events | bits)?;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSpursEventFlagWait(eventFlag, mask, mode)` and
    /// `cellSpursEventFlagTryWait(...)`: check the event condition without
    /// blocking. A blocking wait that would have to sleep fails loudly because
    /// no event-flag wakeup path exists yet.
    fn hle_cell_spurs_event_flag_wait(&mut self, block: bool) -> Result<()> {
        let what = if block {
            "cellSpursEventFlagWait"
        } else {
            "cellSpursEventFlagTryWait"
        };
        let event_flag = self.gpr[3] as u32 as u64;
        let mask_ptr = self.gpr[4] as u32 as u64;
        let mode = self.gpr[5] as u32;
        if event_flag == 0 || mask_ptr == 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_NULL_POINTER);
            return Ok(());
        }
        if event_flag % 128 != 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_ALIGN);
            return Ok(());
        }
        if mode > 1 {
            self.hle_err(CELL_SPURS_TASK_ERROR_INVAL);
            return Ok(());
        }
        if !self.hle_range_mapped(event_flag, CELL_SPURS_EVENT_FLAG_SIZE) {
            return Err(Error::Execution(format!(
                "HLE {what}: event flag at {event_flag:#x} is not mapped"
            )));
        }
        if !self.hle_range_mapped(mask_ptr, 2) {
            return Err(Error::Execution(format!(
                "HLE {what}: mask at {mask_ptr:#x} is not mapped"
            )));
        }
        let direction = self.memory.read_u8(event_flag + 0x0e)?;
        if direction != CELL_SPURS_EVENT_FLAG_SPU2PPU
            && direction != CELL_SPURS_EVENT_FLAG_ANY2ANY
        {
            self.hle_err(CELL_SPURS_TASK_ERROR_PERM);
            return Ok(());
        }
        if block && self.memory.read_u8(event_flag + 0x0c)? == CELL_SPURS_EVENT_FLAG_INVALID_SPU_PORT {
            self.hle_err(CELL_SPURS_TASK_ERROR_STAT);
            return Ok(());
        }
        let ctrl = self.memory.read_bytes(event_flag, 8)?;
        let ppu_wait_mask = u16::from_be_bytes([ctrl[4], ctrl[5]]);
        let ppu_pending_recv = ctrl[7];
        if ppu_wait_mask != 0 || ppu_pending_recv != 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_BUSY);
            return Ok(());
        }
        let events = u16::from_be_bytes([ctrl[0], ctrl[1]]);
        let mask_in = u16::from_be_bytes(self.memory.read_bytes(mask_ptr, 2)?.try_into().unwrap());
        let relevant = events & mask_in;
        if (mask_in & !relevant) == 0 || (mode == 0 && relevant != 0) {
            let clear_mode = self.memory.read_u8(event_flag + 0x0f)?;
            if clear_mode == 0 {
                self.memory
                    .write_u16(event_flag, events & !relevant)?;
            }
            self.memory.write_u16(mask_ptr, relevant)?;
            self.gpr[3] = 0;
            return Ok(());
        }
        if !block {
            self.hle_err(CELL_SPURS_TASK_ERROR_BUSY);
            return Ok(());
        }
        Err(Error::Unsupported(format!(
            "HLE {what} would block on event flag {event_flag:#x} (events {events:#06x}, mask {mask_in:#06x}); no SPU producer exists"
        )))
    }

    /// HLE `cellSpursCreateTask(taskset, taskId, elf, context, size,
    /// lsPattern, argument)`: validate the task parameters like
    /// `_spurs::create_task`, allocate the first free task slot in the
    /// `enabled` bitset, store the TaskInfo, set the `pending_ready` bit and
    /// write the task id, then start the task in the SPU interpreter and run it
    /// until it blocks or exits.
    fn hle_cell_spurs_create_task(&mut self) -> Result<()> {
        let taskset = self.gpr[3] as u32 as u64;
        let task_id_ptr = self.gpr[4] as u32 as u64;
        let elf = self.gpr[5] as u32 as u64;
        let context = self.gpr[6] as u32 as u64;
        let size = self.gpr[7] as u32;
        let ls_pattern = self.gpr[8] as u32 as u64;
        let argument = self.gpr[9] as u32 as u64;
        if taskset == 0 || elf == 0 || task_id_ptr == 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_NULL_POINTER);
            return Ok(());
        }
        if taskset % 128 != 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_ALIGN);
            return Ok(());
        }
        if elf % 16 != 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_ALIGN);
            return Ok(());
        }
        if !self.hle_range_mapped(taskset, CELL_SPURS_TASKSET_SIZE) {
            return Err(Error::Execution(format!(
                "HLE cellSpursCreateTask: taskset at {taskset:#x} is not mapped"
            )));
        }
        if !self.hle_range_mapped(task_id_ptr, 4) {
            return Err(Error::Execution(format!(
                "HLE cellSpursCreateTask: task id output at {task_id_ptr:#x} is not mapped"
            )));
        }
        if context != 0 {
            let spurs = self.memory.read_u64(taskset + 0x60)? as u32 as u64;
            if spurs == 0 || !self.hle_range_mapped(spurs, 0xda8) {
                return Err(Error::Execution(format!(
                    "HLE cellSpursCreateTask: taskset spurs pointer {spurs:#x} is invalid"
                )));
            }
            let sdk_version = self.memory.read_u32(spurs + 0xda4)?;
            let required_align = if sdk_version < 0x0027_ffff { 16 } else { 128 };
            if context % required_align != 0 {
                self.hle_err(CELL_SPURS_TASK_ERROR_ALIGN);
                return Ok(());
            }
            if size < CELL_SPURS_TASK_EXECUTION_CONTEXT_SIZE {
                self.hle_err(CELL_SPURS_TASK_ERROR_INVAL);
                return Ok(());
            }
        }
        let alloc_ls_blocks = if context == 0 {
            0
        } else if size > 0x3d400 {
            0x7a
        } else {
            (size - CELL_SPURS_TASK_EXECUTION_CONTEXT_SIZE) >> 11
        };
        let mut ls_bytes = [0u8; 16];
        if ls_pattern != 0 {
            if !self.hle_range_mapped(ls_pattern, 16) {
                return Err(Error::Execution(format!(
                    "HLE cellSpursCreateTask: LS pattern at {ls_pattern:#x} is not mapped"
                )));
            }
            ls_bytes.copy_from_slice(&self.memory.read_bytes(ls_pattern, 16)?);
            let hi = u64::from_be_bytes(ls_bytes[0..8].try_into().unwrap());
            let lo = u64::from_be_bytes(ls_bytes[8..16].try_into().unwrap());
            let ls_blocks = hi.count_ones() + lo.count_ones();
            if ls_blocks > alloc_ls_blocks {
                self.hle_err(CELL_SPURS_TASK_ERROR_INVAL);
                return Ok(());
            }
            // The preferred word of the 128-bit pattern covers the first four
            // local-store blocks; the SPURS management area blocks (0 and 1)
            // must not be saved or restored.
            if ls_bytes[0] & 0xfc != 0 {
                self.hle_err(CELL_SPURS_TASK_ERROR_INVAL);
                return Ok(());
            }
        }
        let mut task_id = CELL_SPURS_MAX_TASK;
        for word in 0..4u32 {
            let addr = taskset + CELL_SPURS_TASKSET_ENABLED_OFFSET + word as u64 * 4;
            let enabled = self.memory.read_u32(addr)?;
            if enabled != 0xffff_ffff {
                let bit = (!enabled).leading_zeros();
                task_id = word * 32 + bit;
                self.memory
                    .write_u32(addr, enabled | (0x8000_0000u32 >> bit))?;
                break;
            }
        }
        if task_id >= CELL_SPURS_MAX_TASK {
            self.hle_err(CELL_SPURS_TASK_ERROR_AGAIN);
            return Ok(());
        }
        let info = taskset + CELL_SPURS_TASKSET_TASK_INFO_OFFSET + task_id as u64 * 48;
        let args_bytes = if argument != 0 {
            if !self.hle_range_mapped(argument, 16) {
                return Err(Error::Execution(format!(
                    "HLE cellSpursCreateTask: argument at {argument:#x} is not mapped"
                )));
            }
            self.memory.read_bytes(argument, 16)?
        } else {
            vec![0u8; 16]
        };
        self.memory.write_bytes(info, &args_bytes)?;
        self.memory.write_u64(info + 0x10, elf)?;
        self.memory
            .write_u64(info + 0x18, context | alloc_ls_blocks as u64)?;
        if ls_pattern != 0 {
            self.memory.write_bytes(info + 0x20, &ls_bytes)?;
        } else {
            self.memory.write_bytes(info + 0x20, &[0u8; 16])?;
        }
        self.memory.write_u32(task_id_ptr, task_id)?;
        let ready_addr =
            taskset + CELL_SPURS_TASKSET_PENDING_READY_OFFSET + (task_id / 32) as u64 * 4;
        let ready = self.memory.read_u32(ready_addr)?;
        self.memory
            .write_u32(ready_addr, ready | (0x8000_0000u32 >> (task_id % 32)))?;
        let mut task = SpuTask::from_taskset(&self.memory, taskset, task_id)?;
        task.run(&mut self.memory)?;
        self.spu_tasks.push(task);
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSpursTaskGenerateLsPattern(pattern, start, size)`: mark the
    /// 2 KiB local-store blocks overlapped by `[start, start + size)` in the
    /// 128-bit PPU-bit-numbered pattern.
    fn hle_cell_spurs_task_generate_ls_pattern(&mut self) -> Result<()> {
        let pattern = self.gpr[3] as u32 as u64;
        let start = self.gpr[4] as u32 as u64;
        let size = self.gpr[5] as u32 as u64;
        if pattern == 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_NULL_POINTER);
            return Ok(());
        }
        if !self.hle_range_mapped(pattern, 16) {
            return Err(Error::Execution(format!(
                "HLE cellSpursTaskGenerateLsPattern: pattern at {pattern:#x} is not mapped"
            )));
        }
        if size == 0 || start >= 0x4_0000 || start + size > 0x4_0000 {
            self.hle_err(CELL_SPURS_TASK_ERROR_INVAL);
            return Ok(());
        }
        let mut word = [0u64; 2];
        let first = start / 2048;
        let last = (start + size - 1) / 2048;
        for b in first..=last.min(127) {
            word[(b >> 6) as usize] |= 1u64 << (63 - (b & 63));
        }
        self.memory.write_u64(pattern, word[0])?;
        self.memory.write_u64(pattern + 8, word[1])?;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSpursTaskGetContextSaveAreaSize(sizeOut, lsPattern)`: the
    /// context save area is a 2 KiB register header plus 2 KiB for every set
    /// bit of the 128-bit local-store pattern, rounded to 128 bytes.
    fn hle_cell_spurs_task_get_context_save_area_size(&mut self) -> Result<()> {
        let size_out = self.gpr[3] as u32 as u64;
        let pattern = self.gpr[4] as u32 as u64;
        if size_out == 0 || pattern == 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_NULL_POINTER);
            return Ok(());
        }
        if !self.hle_range_mapped(size_out, 4) {
            return Err(Error::Execution(format!(
                "HLE cellSpursTaskGetContextSaveAreaSize: output at {size_out:#x} is not mapped"
            )));
        }
        if !self.hle_range_mapped(pattern, 16) {
            return Err(Error::Execution(format!(
                "HLE cellSpursTaskGetContextSaveAreaSize: pattern at {pattern:#x} is not mapped"
            )));
        }
        let hi = self.memory.read_u64(pattern)?;
        let lo = self.memory.read_u64(pattern + 8)?;
        let blocks = hi.count_ones() + lo.count_ones();
        let size = 2048u32 + blocks * 2048;
        self.memory.write_u32(size_out, size)?;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSpursCreateTaskset(spurs, taskset, args, priority,
    /// maxContention)`: validate pointers, zero the 0x1900-byte taskset and
    /// fill its configuration fields.
    fn hle_cell_spurs_create_taskset(&mut self) -> Result<()> {
        let spurs = self.gpr[3] as u32 as u64;
        let taskset = self.gpr[4] as u32 as u64;
        let args = self.gpr[5];
        let priority = self.gpr[6] as u32 as u64;
        let max_contention = self.gpr[7] as u32;
        if spurs == 0 || taskset == 0 || priority == 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_NULL_POINTER);
            return Ok(());
        }
        if spurs % 128 != 0 || taskset % 128 != 0 {
            self.hle_err(CELL_SPURS_TASK_ERROR_ALIGN);
            return Ok(());
        }
        if !self.hle_range_mapped(priority, 8) {
            return Err(Error::Execution(format!(
                "HLE cellSpursCreateTaskset: priority table at {priority:#x} is not mapped"
            )));
        }
        let priorities = self.memory.read_bytes(priority, 8)?;
        if priorities.iter().any(|b| b & 0xf0 != 0) {
            self.hle_err(CELL_SPURS_TASK_ERROR_INVAL);
            return Ok(());
        }
        let _ = max_contention;
        if !self.hle_range_mapped(taskset, CELL_SPURS_TASKSET_SIZE) {
            return Err(Error::Execution(format!(
                "HLE cellSpursCreateTaskset: taskset at {taskset:#x} is not mapped"
            )));
        }
        if self.lv2.spurs_next_workload >= 16 {
            self.hle_err(CELL_SPURS_TASK_ERROR_NOMEM);
            return Ok(());
        }
        let wid = self.lv2.spurs_next_workload;
        self.lv2.spurs_next_workload += 1;
        self.memory
            .write_bytes(taskset, &vec![0u8; CELL_SPURS_TASKSET_SIZE as usize])?;
        self.memory.write_u64(taskset + 0x60, spurs)?;
        self.memory.write_u64(taskset + 0x68, args)?;
        self.memory.write_u8(taskset + 0x70, 0)?;
        self.memory.write_u8(taskset + 0x72, 0x80)?;
        self.memory.write_u32(taskset + 0x74, wid)?;
        self.memory.write_u32(taskset + 0x1890, CELL_SPURS_TASKSET_SIZE as u32)?;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSpursCreateJobChainWithAttribute(spurs, jobChain, attr)`:
    /// validate the attribute, zero the 0x110-byte job chain structure, fill
    /// in its configuration fields and assign a workload id. This minimal
    /// model does not create the SPU workload; job-chain execution is not
    /// emulated.
    fn hle_cell_spurs_create_job_chain_with_attribute(&mut self) -> Result<()> {
        const WHAT: &str = "cellSpursCreateJobChainWithAttribute";
        let spurs = self.gpr[3] as u32 as u64;
        let job_chain = self.gpr[4] as u32 as u64;
        let attr = self.gpr[5] as u32 as u64;
        if attr == 0 {
            self.hle_err(CELL_SPURS_JOB_ERROR_NULL_POINTER);
            return Ok(());
        }
        if attr % 8 != 0 {
            self.hle_err(CELL_SPURS_JOB_ERROR_ALIGN);
            return Ok(());
        }
        if !self.hle_range_mapped(attr, CELL_SPURS_JOB_CHAIN_ATTRIBUTE_SIZE) {
            return Err(Error::Execution(format!(
                "HLE {WHAT}: attribute at {attr:#x} is not mapped"
            )));
        }
        let jm_revision = self.memory.read_u32(attr)?;
        let sdk_revision = self.memory.read_u32(attr + 4)?;
        let job_chain_entry = self.memory.read_u32(attr + 8)?;
        let size_job_descriptor = self.memory.read_u16(attr + 0xc)?;
        let max_grabbed_job = self.memory.read_u16(attr + 0xe)?;
        let priorities = self.memory.read_bytes(attr + 0x10, 8)?;
        let max_contention = self.memory.read_u32(attr + 0x18)?;
        let auto_spu_count = self.memory.read_u8(attr + 0x1c)?;
        let tag1 = self.memory.read_u32(attr + 0x20)?;
        let tag2 = self.memory.read_u32(attr + 0x24)?;
        let is_fixed_mem_alloc = self.memory.read_u8(attr + 0x28)?;
        let max_size_job_descriptor = self.memory.read_u32(attr + 0x2c)?;
        let init_spu_count = self.memory.read_u32(attr + 0x30)?;
        let job_memory_check = self.memory.read_u8(attr + 0x3c)?;
        if job_chain_entry == 0 {
            self.hle_err(CELL_SPURS_JOB_ERROR_NULL_POINTER);
            return Ok(());
        }
        if job_chain_entry % 8 != 0 {
            self.hle_err(CELL_SPURS_JOB_ERROR_ALIGN);
            return Ok(());
        }
        if max_grabbed_job == 0 || max_grabbed_job > 0x10 {
            self.hle_err(CELL_SPURS_JOB_ERROR_INVAL);
            return Ok(());
        }
        let max_tag = if sdk_revision < 0x19000 { 31 } else { 30 };
        if tag1 > max_tag || tag2 > max_tag {
            self.hle_err(CELL_SPURS_JOB_ERROR_INVAL);
            return Ok(());
        }
        if priorities.iter().any(|b| b & 0xf0 != 0) {
            self.hle_err(CELL_SPURS_JOB_ERROR_INVAL);
            return Ok(());
        }
        if size_job_descriptor % 0x80 != 0 && size_job_descriptor != 64 {
            self.hle_err(CELL_SPURS_JOB_ERROR_INVAL);
            return Ok(());
        }
        if auto_spu_count != 0 && init_spu_count > 0xff {
            self.hle_err(CELL_SPURS_JOB_ERROR_INVAL);
            return Ok(());
        }
        if max_size_job_descriptor <= 0xff
            || max_size_job_descriptor > 0x400
            || max_size_job_descriptor % 0x80 != 0
        {
            self.hle_err(CELL_SPURS_JOB_ERROR_INVAL);
            return Ok(());
        }
        if job_chain == 0 || spurs == 0 {
            self.hle_err(CELL_SPURS_JOB_ERROR_NULL_POINTER);
            return Ok(());
        }
        if job_chain % 128 != 0 || spurs % 128 != 0 {
            self.hle_err(CELL_SPURS_JOB_ERROR_ALIGN);
            return Ok(());
        }
        if !self.hle_range_mapped(job_chain, CELL_SPURS_JOB_CHAIN_SIZE) {
            return Err(Error::Execution(format!(
                "HLE {WHAT}: job chain at {job_chain:#x} is not mapped"
            )));
        }
        if jm_revision != 2 && jm_revision != 3 {
            self.hle_err(CELL_SPURS_JOB_ERROR_INVAL);
            return Ok(());
        }
        if self.lv2.spurs_next_workload >= 16 {
            self.hle_err(CELL_SPURS_JOB_ERROR_NOMEM);
            return Ok(());
        }
        let wid = self.lv2.spurs_next_workload;
        self.lv2.spurs_next_workload += 1;
        self.memory
            .write_bytes(job_chain, &[0u8; CELL_SPURS_JOB_CHAIN_SIZE as usize])?;
        self.memory.write_u64(job_chain, job_chain_entry as u64)?;
        self.memory
            .write_u8(job_chain + 0x24, auto_spu_count)?;
        self.memory
            .write_u8(job_chain + 0x28, init_spu_count as u8)?;
        self.memory.write_u8(job_chain + 0x2a, tag1 as u8)?;
        self.memory.write_u8(job_chain + 0x2b, tag2 as u8)?;
        let val2c = (is_fixed_mem_alloc << 7)
            | ((((max_size_job_descriptor - 0x100) / 128) & 7) as u8) << 4;
        self.memory.write_u8(job_chain + 0x2c, val2c)?;
        self.memory.write_u8(job_chain + 0x2d, jm_revision as u8)?;
        self.memory.write_u16(job_chain + 0x70, max_grabbed_job)?;
        self.memory
            .write_u16(job_chain + 0x72, size_job_descriptor)?;
        self.memory.write_u32(job_chain + 0x74, wid)?;
        self.memory.write_u64(job_chain + 0x78, spurs)?;
        self.memory.write_u32(job_chain + 0x90, sdk_revision)?;
        self.memory
            .write_u8(job_chain + 0x94, job_memory_check << 1)?;
        let _ = max_contention;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSpursJobGuardInitialize(jobChain, jobGuard, notifyCount,
    /// requestSpuCount, autoReset)`: validate pointers, 128-byte alignment and
    /// `jobChain->workloadId` like RPCS3, then clear the 0x80-byte job guard
    /// and store its reset counters, SPU request count, auto-reset flag and
    /// job-chain pointer. This minimal model does not run job chains or guards.
    fn hle_cell_spurs_job_guard_initialize(&mut self) -> Result<()> {
        const WHAT: &str = "cellSpursJobGuardInitialize";
        let job_chain = self.gpr[3] as u32 as u64;
        let job_guard = self.gpr[4] as u32 as u64;
        let notify_count = self.gpr[5] as u32;
        let request_spu_count = self.gpr[6] as u32 as u8;
        let auto_reset = self.gpr[7] as u32 as u8;
        if job_chain == 0 || job_guard == 0 {
            self.hle_err(CELL_SPURS_JOB_ERROR_NULL_POINTER);
            return Ok(());
        }
        if job_chain % 128 != 0 || job_guard % 128 != 0 {
            self.hle_err(CELL_SPURS_JOB_ERROR_ALIGN);
            return Ok(());
        }
        if !self.hle_range_mapped(job_chain, CELL_SPURS_JOB_CHAIN_SIZE) {
            return Err(Error::Execution(format!(
                "HLE {WHAT}: job chain at {job_chain:#x} is not mapped"
            )));
        }
        let workload_id = self.memory.read_u32(job_chain + 0x74)?;
        if workload_id >= CELL_SPURS_MAX_WORKLOAD2 {
            self.hle_err(CELL_SPURS_JOB_ERROR_INVAL);
            return Ok(());
        }
        if !self.hle_range_mapped(job_guard, CELL_SPURS_JOB_GUARD_SIZE) {
            return Err(Error::Execution(format!(
                "HLE {WHAT}: job guard at {job_guard:#x} is not mapped"
            )));
        }
        self.memory
            .write_bytes(job_guard, &[0u8; CELL_SPURS_JOB_GUARD_SIZE as usize])?;
        // RPCS3 CellSpursJobGuard layout: ncount0 0x00, ncount1 0x04,
        // jobChain 0x08 (the header's 0x0C comment is off by one field),
        // requestSpuCount 0x10, autoReset 0x20, zero 0x30.
        self.memory.write_u32(job_guard + 0x00, notify_count)?;
        self.memory.write_u32(job_guard + 0x04, notify_count)?;
        self.memory.write_u32(job_guard + 0x08, job_chain as u32)?;
        self.memory.write_u32(job_guard + 0x10, u32::from(request_spu_count))?;
        self.memory.write_u32(job_guard + 0x20, u32::from(auto_reset))?;
        self.memory.write_u32(job_guard + 0x30, 0)?;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSpursJobGuardReset(jobGuard)`: validate the 128-byte-aligned
    /// job guard and restore `ncount0` from `ncount1` like RPCS3. This minimal
    /// model does not notify or run job chains.
    fn hle_cell_spurs_job_guard_reset(&mut self) -> Result<()> {
        const WHAT: &str = "cellSpursJobGuardReset";
        let job_guard = self.gpr[3] as u32 as u64;
        if job_guard == 0 {
            self.hle_err(CELL_SPURS_JOB_ERROR_NULL_POINTER);
            return Ok(());
        }
        if job_guard % 128 != 0 {
            self.hle_err(CELL_SPURS_JOB_ERROR_ALIGN);
            return Ok(());
        }
        if !self.hle_range_mapped(job_guard, CELL_SPURS_JOB_GUARD_SIZE) {
            return Err(Error::Execution(format!(
                "HLE {WHAT}: job guard at {job_guard:#x} is not mapped"
            )));
        }
        // RPCS3 CellSpursJobGuard layout: ncount0 0x00, ncount1 0x04.
        let ncount1 = self.memory.read_u32(job_guard + 0x04)?;
        self.memory.write_u32(job_guard, ncount1)?;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSpursRunJobChain(jobChain)`: validate the 128-byte-aligned
    /// 0x110-byte job chain, read `workloadId` (+0x74) and `jmVer` (+0x2d),
    /// then perform the `cellSpursSendWorkloadSignal(spurs, workloadId)`
    /// (ignored result) and `cellSpursWakeUp(spurs)` effects on the 64-bit
    /// `spurs` pointer at +0x78. No SPU job or handler thread exists, so a
    /// successful wakeup only sets `handlerDirty`.
    fn hle_cell_spurs_run_job_chain(&mut self) -> Result<()> {
        const WHAT: &str = "cellSpursRunJobChain";
        let job_chain = self.gpr[3] as u32 as u64;
        if job_chain == 0 {
            self.hle_err(CELL_SPURS_JOB_ERROR_NULL_POINTER);
            return Ok(());
        }
        if job_chain % 128 != 0 {
            self.hle_err(CELL_SPURS_JOB_ERROR_ALIGN);
            return Ok(());
        }
        if !self.hle_range_mapped(job_chain, CELL_SPURS_JOB_CHAIN_SIZE) {
            return Err(Error::Execution(format!(
                "HLE {WHAT}: job chain at {job_chain:#x} is not mapped"
            )));
        }
        let workload_id = self.memory.read_u32(job_chain + 0x74)?;
        if workload_id >= CELL_SPURS_MAX_WORKLOAD2 {
            self.hle_err(CELL_SPURS_JOB_ERROR_INVAL);
            return Ok(());
        }
        let jm_ver = self.memory.read_u8(job_chain + 0x2d)?;
        if jm_ver <= CELL_SPURS_JOB_REVISION_1 {
            self.hle_err(CELL_SPURS_JOB_ERROR_PERM);
            return Ok(());
        }
        // `CellSpursJobChain::spurs` is a big-endian 64-bit guest pointer;
        // RPCS3 converts it to a 32-bit `vm::ptr<CellSpurs>` before use.
        let spurs = self.memory.read_u64(job_chain + 0x78)? as u32 as u64;
        if spurs != 0 && spurs % 128 == 0 {
            // SendWorkloadSignal and WakeUp only touch CellSpurs fields below
            // the exception word at +0xd6c.
            if !self.hle_range_mapped(spurs, CELL_SPURS_EXCEPTION_OFFSET + 4) {
                return Err(Error::Execution(format!(
                    "HLE {WHAT}: spurs at {spurs:#x} is not mapped"
                )));
            }
            let flags1 = self.memory.read_u8(spurs + CELL_SPURS_FLAGS1_OFFSET)?;
            let wid_valid =
                workload_id < 16 || flags1 & CELL_SPURS_SF1_32_WORKLOADS != 0;
            let wkl_enabled = self
                .memory
                .read_u32(spurs + CELL_SPURS_WKL_ENABLED_OFFSET)?;
            let exception = self
                .memory
                .read_u32(spurs + CELL_SPURS_EXCEPTION_OFFSET)?;
            let state_offset = if workload_id < 16 {
                CELL_SPURS_WKL_STATE1_OFFSET + u64::from(workload_id)
            } else {
                CELL_SPURS_WKL_STATE2_OFFSET + u64::from(workload_id - 16)
            };
            let state = self.memory.read_u8(spurs + state_offset)?;
            // cellSpursSendWorkloadSignal: its error is ignored by
            // cellSpursRunJobChain; only a valid enabled runnable workload sets
            // the signal bit.
            if wid_valid
                && wkl_enabled & (0x8000_0000u32 >> workload_id) != 0
                && exception == 0
                && state == CELL_SPURS_WKL_STATE_RUNNABLE
            {
                let signal_offset = if workload_id < 16 {
                    CELL_SPURS_WKL_SIGNAL1_OFFSET
                } else {
                    CELL_SPURS_WKL_SIGNAL2_OFFSET
                };
                let signals = self.memory.read_u16(spurs + signal_offset)?;
                self.memory.write_u16(
                    spurs + signal_offset,
                    signals | (0x8000u16 >> (workload_id % 16)),
                )?;
            }
            // cellSpursWakeUp: a set exception word returns POLICY STAT, which
            // cellSpursRunJobChain translates to CELL_SPURS_JOB_ERROR_STAT.
            // Otherwise handlerDirty is set; a handlerWaiting flag would
            // signal the handler thread in RPCS3, but no handler thread exists
            // in this model and handlerWaiting is left unchanged.
            if exception != 0 {
                self.hle_err(CELL_SPURS_JOB_ERROR_STAT);
                return Ok(());
            }
            self.memory
                .write_u8(spurs + CELL_SPURS_HANDLER_DIRTY_OFFSET, 1)?;
            self.gpr[3] = 0;
            return Ok(());
        }
        // A null or misaligned spurs pointer makes cellSpursSendWorkloadSignal
        // and cellSpursWakeUp fail without dereferencing it; RunJobChain
        // returns the WakeUp policy error unchanged.
        let wakeup_error = if spurs == 0 {
            CELL_SPURS_POLICY_MODULE_ERROR_NULL_POINTER
        } else {
            CELL_SPURS_POLICY_MODULE_ERROR_ALIGN
        };
        self.hle_err(wakeup_error);
        Ok(())
    }

    /// HLE `cellSpursInitializeWithAttribute(spurs, attr)`: validate the
    /// attribute and fill the guest `CellSpurs` structure as the PS3 library
    /// does. This minimal SPURS model does not create SPU threads, LV2
    /// semaphores or event queues; it records the configuration and API state
    /// in the 0x1000-byte (0x2000 for SPURS2) guest structure.
    fn hle_cell_spurs_initialize_with_attribute(&mut self) -> Result<()> {
        let spurs = self.gpr[3] as u32 as u64;
        let Some(attr) = self.hle_spurs_attribute_arg(
            "cellSpursInitializeWithAttribute",
            self.gpr[4] as u32 as u64,
        )?
        else {
            return Ok(());
        };
        let revision = self.memory.read_u32(attr)?;
        if revision > 2 {
            self.hle_err(CELL_SPURS_CORE_ERROR_INVAL);
            return Ok(());
        }
        if spurs == 0 {
            self.hle_err(CELL_SPURS_CORE_ERROR_NULL_POINTER);
            return Ok(());
        }
        if spurs % 128 != 0 {
            self.hle_err(CELL_SPURS_CORE_ERROR_ALIGN);
            return Ok(());
        }
        let sdk_version = self.memory.read_u32(attr + 4)?;
        let n_spus = self.memory.read_u32(attr + 8)?;
        if n_spus == 0 || n_spus > 8 {
            self.hle_err(CELL_SPURS_CORE_ERROR_INVAL);
            return Ok(());
        }
        let spu_priority = self.memory.read_u32(attr + 0xc)?;
        let ppu_priority = self.memory.read_u32(attr + 0x10)?;
        let exit_if_no_work = self.memory.read_u8(attr + 0x14)?;
        let prefix_size = self.memory.read_u32(attr + CELL_SPURS_ATTRIBUTE_PREFIX_SIZE_OFFSET)?;
        if prefix_size > CELL_SPURS_NAME_MAX_LENGTH {
            self.hle_err(CELL_SPURS_CORE_ERROR_INVAL);
            return Ok(());
        }
        let prefix = self
            .memory
            .read_bytes(attr + CELL_SPURS_ATTRIBUTE_PREFIX_OFFSET, prefix_size as usize)?;
        let mut flags = self.memory.read_u32(attr + CELL_SPURS_ATTRIBUTE_FLAGS_OFFSET)?;
        if exit_if_no_work != 0 {
            flags |= CELL_SPURS_SAF_EXIT_IF_NO_WORK;
        }
        let is_second = flags & CELL_SPURS_SAF_SECOND_VERSION != 0;
        let size = if is_second {
            CELL_SPURS_SIZE2
        } else {
            CELL_SPURS_SIZE
        };
        if !self.hle_range_mapped(spurs, size) {
            return Err(Error::Execution(format!(
                "HLE cellSpursInitializeWithAttribute: CellSpurs at {spurs:#x} ({size:#x} bytes) is not mapped"
            )));
        }
        self.memory.write_bytes(spurs, &vec![0u8; size as usize])?;
        self.memory
            .write_u32(spurs + CELL_SPURS_REVISION_OFFSET, revision)?;
        self.memory
            .write_u32(spurs + CELL_SPURS_SDK_VERSION_OFFSET, sdk_version)?;
        self.memory
            .write_u64(spurs + CELL_SPURS_PPU0_OFFSET, 0x0000_0000_ffff_ffff)?;
        self.memory
            .write_u64(spurs + CELL_SPURS_PPU1_OFFSET, 0x0000_0000_ffff_ffff)?;
        self.memory.write_u32(spurs + CELL_SPURS_FLAGS_OFFSET, flags)?;
        self.memory
            .write_u8(spurs + CELL_SPURS_PREFIX_SIZE_OFFSET, prefix_size as u8)?;
        self.memory.write_bytes(spurs + CELL_SPURS_PREFIX_OFFSET, &prefix)?;
        if !is_second {
            self.memory
                .write_u32(spurs + CELL_SPURS_WKL_ENABLED_OFFSET, 0xffff)?;
        }
        self.memory.write_bytes(
            spurs + CELL_SPURS_SYS_SRV_PREEMPT_WKL_ID_OFFSET,
            &[0xff; 8],
        )?;
        self.memory
            .write_u64(spurs + CELL_SPURS_WKL_INFO_SYS_SRV_OFFSET, 0x100)?;
        self.memory.write_u32(
            spurs + CELL_SPURS_WKL_INFO_SYS_SRV_OFFSET + 0x10,
            0x2200,
        )?;
        self.memory.write_u8(
            spurs + CELL_SPURS_WKL_INFO_SYS_SRV_OFFSET + 0x14,
            0xff,
        )?;
        self.memory
            .write_u32(spurs + CELL_SPURS_UNK11_OFFSET, 0xffff_ffff)?;
        self.memory
            .write_u32(spurs + CELL_SPURS_UNK12_OFFSET, 0xffff_ffff)?;
        self.memory.write_u64(spurs + CELL_SPURS_UNK13_OFFSET, 0)?;
        self.memory
            .write_u8(spurs + CELL_SPURS_NSPUS_OFFSET, n_spus as u8)?;
        self.memory
            .write_u32(spurs + CELL_SPURS_SPU_PRIORITY_OFFSET, spu_priority)?;
        let flags1 = (if flags & CELL_SPURS_SAF_EXIT_IF_NO_WORK != 0 {
            CELL_SPURS_SF1_EXIT_IF_NO_WORK
        } else {
            0
        }) | (if is_second {
            CELL_SPURS_SF1_32_WORKLOADS
        } else {
            0
        });
        self.memory.write_u8(spurs + CELL_SPURS_FLAGS1_OFFSET, flags1)?;
        self.memory
            .write_u8(spurs + CELL_SPURS_WKL_FLAG_RECEIVER_OFFSET, 0xff)?;
        self.memory
            .write_u32(spurs + CELL_SPURS_WKL_FLAG_OFFSET, 0xffff_ffff)?;
        self.memory.write_u8(
            spurs + CELL_SPURS_HANDLER_DIRTY_OFFSET,
            if flags & CELL_SPURS_SAF_EXIT_IF_NO_WORK != 0 {
                1
            } else {
                0
            },
        )?;
        self.memory
            .write_u8(spurs + CELL_SPURS_HANDLER_WAITING_OFFSET, 0)?;
        self.memory
            .write_u8(spurs + CELL_SPURS_HANDLER_EXITING_OFFSET, 0)?;
        self.memory
            .write_u8(spurs + CELL_SPURS_ENABLE_EH_OFFSET, 1)?;
        self.memory
            .write_u32(spurs + CELL_SPURS_PPU_PRIORITY_OFFSET, ppu_priority)?;
        self.memory
            .write_u64(spurs + CELL_SPURS_TRACE_BUFFER_OFFSET, 0)?;
        self.memory
            .write_u32(spurs + CELL_SPURS_SPU_IMAGE_OFFSET, CELL_SPURS_SPU_IMAGE_TYPE_USER)?;
        self.memory.write_u32(
            spurs + CELL_SPURS_SPU_IMAGE_OFFSET + 4,
            if is_second {
                CELL_SPURS_KERNEL2_ENTRY_ADDR
            } else {
                CELL_SPURS_KERNEL1_ENTRY_ADDR
            },
        )?;
        self.memory.write_u32(
            spurs + CELL_SPURS_EVENT_PORT_MUX_OFFSET + 8,
            3,
        )?;
        self.gpr[3] = 0;
        Ok(())
    }

    /// Dispatch every exported `cellSync` PRX NID.
    fn hle_cell_sync(&mut self, nid: u32, stub: u64) -> Result<()> {
        match nid {
            imports::NID_CELL_SYNC_MUTEX_INITIALIZE => self.hle_cell_sync_mutex_initialize()?,
            imports::NID_CELL_SYNC_MUTEX_LOCK => self.hle_cell_sync_mutex_lock()?,
            imports::NID_CELL_SYNC_MUTEX_TRYLOCK => self.hle_cell_sync_mutex_trylock()?,
            imports::NID_CELL_SYNC_MUTEX_UNLOCK => self.hle_cell_sync_mutex_unlock()?,
            imports::NID_CELL_SYNC_BARRIER_INITIALIZE => {
                self.hle_cell_sync_barrier_initialize()?
            }
            imports::NID_CELL_SYNC_BARRIER_NOTIFY => self.hle_cell_sync_barrier_notify(false)?,
            imports::NID_CELL_SYNC_BARRIER_TRY_NOTIFY => {
                self.hle_cell_sync_barrier_notify(true)?
            }
            imports::NID_CELL_SYNC_BARRIER_WAIT => self.hle_cell_sync_barrier_wait(false)?,
            imports::NID_CELL_SYNC_BARRIER_TRY_WAIT => self.hle_cell_sync_barrier_wait(true)?,
            imports::NID_CELL_SYNC_RWM_INITIALIZE => self.hle_cell_sync_rwm_initialize()?,
            imports::NID_CELL_SYNC_RWM_READ => self.hle_cell_sync_rwm_read(false)?,
            imports::NID_CELL_SYNC_RWM_TRY_READ => self.hle_cell_sync_rwm_read(true)?,
            imports::NID_CELL_SYNC_RWM_WRITE => self.hle_cell_sync_rwm_write(false)?,
            imports::NID_CELL_SYNC_RWM_TRY_WRITE => self.hle_cell_sync_rwm_write(true)?,
            imports::NID_CELL_SYNC_QUEUE_INITIALIZE => self.hle_cell_sync_queue_initialize()?,
            imports::NID_CELL_SYNC_QUEUE_PUSH => self.hle_cell_sync_queue_push(false)?,
            imports::NID_CELL_SYNC_QUEUE_TRY_PUSH => self.hle_cell_sync_queue_push(true)?,
            imports::NID_CELL_SYNC_QUEUE_POP => self.hle_cell_sync_queue_pop(false, false)?,
            imports::NID_CELL_SYNC_QUEUE_TRY_POP => self.hle_cell_sync_queue_pop(true, false)?,
            imports::NID_CELL_SYNC_QUEUE_PEEK => self.hle_cell_sync_queue_pop(false, true)?,
            imports::NID_CELL_SYNC_QUEUE_TRY_PEEK => self.hle_cell_sync_queue_pop(true, true)?,
            imports::NID_CELL_SYNC_QUEUE_SIZE => self.hle_cell_sync_queue_size()?,
            imports::NID_CELL_SYNC_QUEUE_CLEAR => self.hle_cell_sync_queue_clear()?,
            imports::NID_CELL_SYNC_LFQUEUE_INITIALIZE => {
                self.hle_cell_sync_lfqueue_initialize()?
            }
            imports::NID_CELL_SYNC_LFQUEUE_CLEAR => self.hle_cell_sync_lfqueue_clear()?,
            imports::NID_CELL_SYNC_LFQUEUE_SIZE => self.hle_cell_sync_lfqueue_size()?,
            imports::NID_CELL_SYNC_LFQUEUE_DEPTH => self.hle_cell_sync_lfqueue_depth()?,
            imports::NID_CELL_SYNC_LFQUEUE_GET_DIRECTION => {
                self.hle_cell_sync_lfqueue_get_direction()?
            }
            imports::NID_CELL_SYNC_LFQUEUE_GET_ENTRY_SIZE => {
                self.hle_cell_sync_lfqueue_get_entry_size()?
            }
            imports::NID_CELL_SYNC_LFQUEUE_GET_SIGNAL_ADDRESS => {
                self.hle_cell_sync_lfqueue_get_signal_address()?
            }
            imports::NID_CELL_SYNC_LFQUEUE_ATTACH_LV2_EVENT_QUEUE => {
                self.hle_cell_sync_lfqueue_event_queue(true)?
            }
            imports::NID_CELL_SYNC_LFQUEUE_DETACH_LV2_EVENT_QUEUE => {
                self.hle_cell_sync_lfqueue_event_queue(false)?
            }
            imports::NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER => {
                self.hle_cell_sync_lfqueue_get_push_pointer()?
            }
            imports::NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER => {
                self.hle_cell_sync_lfqueue_complete_push_pointer()?
            }
            imports::NID_CELL_SYNC_LFQUEUE_PUSH_BODY => {
                self.hle_cell_sync_lfqueue_body(true)?
            }
            imports::NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER => {
                self.hle_cell_sync_lfqueue_get_pop_pointer()?
            }
            imports::NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER => {
                self.hle_cell_sync_lfqueue_complete_pop_pointer()?
            }
            imports::NID_CELL_SYNC_LFQUEUE_POP_BODY => self.hle_cell_sync_lfqueue_body(false)?,
            imports::NID_CELL_SYNC_LFQUEUE_GET_PUSH_POINTER2 => {
                self.hle_cell_sync_lfqueue_get_push_pointer2()?
            }
            imports::NID_CELL_SYNC_LFQUEUE_COMPLETE_PUSH_POINTER2 => {
                self.hle_cell_sync_lfqueue_complete_push_pointer2()?
            }
            imports::NID_CELL_SYNC_LFQUEUE_GET_POP_POINTER2 => {
                self.hle_cell_sync_lfqueue_get_pop_pointer2()?
            }
            imports::NID_CELL_SYNC_LFQUEUE_COMPLETE_POP_POINTER2 => {
                self.hle_cell_sync_lfqueue_complete_pop_pointer2()?
            }
            _ => {
                let name = imports::nid_name(imports::CELL_SYNC, nid)
                    .map(|n| format!(" ({n})"))
                    .unwrap_or_default();
                return Err(Error::Unsupported(format!(
                    "PRX import cellSync NID {nid:#010x}{name} (stub {stub:#x}) is not implemented (HLE dispatch at PC {:#x})",
                    self.pc
                )));
            }
        }
        Ok(())
    }

    fn hle_sync_object(&self, func: &str, what: &str, addr: u64, len: u64) -> Result<()> {
        if !self.hle_range_mapped(addr, len) {
            return Err(Error::Execution(format!(
                "HLE {func}: {what} at {addr:#x} ({len} bytes) is not mapped"
            )));
        }
        Ok(())
    }

    fn hle_sync_read(&self, func: &str, what: &str, addr: u64, len: u64) -> Result<Vec<u8>> {
        if len == 0 {
            return Ok(Vec::new());
        }
        self.hle_sync_object(func, what, addr, len)?;
        let n = usize::try_from(len).map_err(|_| {
            Error::Execution(format!("HLE {func}: {what} length {len} does not fit memory"))
        })?;
        self.memory.read_bytes(addr, n)
    }

    fn hle_sync_write(
        &mut self,
        func: &str,
        what: &str,
        addr: u64,
        len: u64,
        data: &[u8],
    ) -> Result<()> {
        if len == 0 {
            return Ok(());
        }
        debug_assert_eq!(len as usize, data.len());
        self.hle_sync_object(func, what, addr, len)?;
        self.memory.write_bytes(addr, data)
    }

    fn hle_sync_copy(&mut self, func: &str, what: &str, from: u64, to: u64, len: u32) -> Result<()> {
        if len == 0 {
            return Ok(());
        }
        let len = u64::from(len);
        let src_what = format!("{what} source");
        let dst_what = format!("{what} destination");
        let data = self.hle_sync_read(func, &src_what, from, len)?;
        self.hle_sync_write(func, &dst_what, to, len, &data)
    }

    fn hle_sync_store_u32(&mut self, func: &str, what: &str, addr: u64, value: u32) -> Result<()> {
        self.hle_sync_object(func, what, addr, 4)?;
        self.memory.write_u32(addr, value)
    }

    fn hle_sync_load_lfq(&self, func: &str, queue: u64) -> Result<SyncLfQueue> {
        let bytes = self.hle_sync_read(func, "CellSyncLFQueue", queue, CELL_SYNC_LFQUEUE_SIZE)?;
        Ok(SyncLfQueue::from_bytes(&bytes))
    }

    fn hle_sync_store_lfq(&mut self, func: &str, queue: u64, q: &SyncLfQueue) -> Result<()> {
        let bytes = q.to_bytes();
        self.memory.write_bytes(queue, &bytes).map_err(|e| {
            Error::Execution(format!(
                "HLE {func}: CellSyncLFQueue at {queue:#x} (128 bytes) is not mapped ({e})"
            ))
        })?;
        Ok(())
    }

    fn hle_cell_sync_check(
        &mut self,
        func: &str,
        ptr: u64,
        align: u64,
        what: &str,
        size: u64,
    ) -> Result<bool> {
        if ptr == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(false);
        }
        if ptr % align != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(false);
        }
        self.hle_sync_object(func, what, ptr, size)?;
        Ok(true)
    }

    fn hle_cell_sync_mutex_initialize(&mut self) -> Result<()> {
        let mutex = self.gpr[3] as u32 as u64;
        if !self.hle_cell_sync_check(
            "cellSyncMutexInitialize",
            mutex,
            4,
            "CellSyncMutex",
            CELL_SYNC_MUTEX_SIZE,
        )? {
            return Ok(());
        }
        self.memory.write_u32(mutex, 0)?;
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSyncMutexLock`: a single PPU thread can take a free mutex; a
    /// held mutex would wait for another PPU thread or SPU, so fail loudly.
    fn hle_cell_sync_mutex_lock(&mut self) -> Result<()> {
        let func = "cellSyncMutexLock";
        let mutex = self.gpr[3] as u32 as u64;
        if !self.hle_cell_sync_check(func, mutex, 4, "CellSyncMutex", CELL_SYNC_MUTEX_SIZE)? {
            return Ok(());
        }
        let raw = self.memory.read_u32(mutex)?;
        let rel = (raw >> 16) as u16;
        let acq = raw as u16;
        if rel != acq {
            return Err(Error::Unsupported(format!(
                "HLE {func}: CellSyncMutex at {mutex:#x} is held (rel={rel}, acq={acq}); waiting for another thread is not implemented"
            )));
        }
        let new_acq = acq.wrapping_add(1);
        self.memory.write_u32(mutex, ((rel as u32) << 16) | new_acq as u32)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_mutex_trylock(&mut self) -> Result<()> {
        let func = "cellSyncMutexTryLock";
        let mutex = self.gpr[3] as u32 as u64;
        if !self.hle_cell_sync_check(func, mutex, 4, "CellSyncMutex", CELL_SYNC_MUTEX_SIZE)? {
            return Ok(());
        }
        let raw = self.memory.read_u32(mutex)?;
        let rel = (raw >> 16) as u16;
        let acq = raw as u16;
        if rel != acq {
            self.hle_err(CELL_SYNC_ERROR_BUSY);
            return Ok(());
        }
        let new_acq = acq.wrapping_add(1);
        self.memory.write_u32(mutex, ((rel as u32) << 16) | new_acq as u32)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_mutex_unlock(&mut self) -> Result<()> {
        let func = "cellSyncMutexUnlock";
        let mutex = self.gpr[3] as u32 as u64;
        if !self.hle_cell_sync_check(func, mutex, 4, "CellSyncMutex", CELL_SYNC_MUTEX_SIZE)? {
            return Ok(());
        }
        let raw = self.memory.read_u32(mutex)?;
        let rel = (raw >> 16) as u16;
        let acq = raw as u16;
        let new_rel = rel.wrapping_add(1);
        self.memory.write_u32(mutex, ((new_rel as u32) << 16) | acq as u32)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_barrier_initialize(&mut self) -> Result<()> {
        let func = "cellSyncBarrierInitialize";
        let barrier = self.gpr[3] as u32 as u64;
        let total_count = self.gpr[4] as u16;
        if !self.hle_cell_sync_check(
            func,
            barrier,
            4,
            "CellSyncBarrier",
            CELL_SYNC_BARRIER_SIZE,
        )? {
            return Ok(());
        }
        if total_count == 0 || total_count > 32767 {
            self.hle_err(CELL_SYNC_ERROR_INVAL);
            return Ok(());
        }
        self.memory.write_u32(barrier, total_count as u32)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn cell_sync_barrier_try_notify(value: &mut u16, count: u16) -> bool {
        if *value & 0x8000 != 0 {
            return false;
        }
        *value = value.wrapping_add(1);
        if *value == count {
            *value |= 0x8000;
        }
        true
    }

    fn hle_cell_sync_barrier_notify(&mut self, try_only: bool) -> Result<()> {
        let func = if try_only {
            "cellSyncBarrierTryNotify"
        } else {
            "cellSyncBarrierNotify"
        };
        let barrier = self.gpr[3] as u32 as u64;
        if !self.hle_cell_sync_check(
            func,
            barrier,
            4,
            "CellSyncBarrier",
            CELL_SYNC_BARRIER_SIZE,
        )? {
            return Ok(());
        }
        let raw = self.memory.read_u32(barrier)?;
        let mut value = (raw >> 16) as u16;
        let count = raw as u16;
        if !Self::cell_sync_barrier_try_notify(&mut value, count) {
            if try_only {
                self.hle_err(CELL_SYNC_ERROR_BUSY);
                return Ok(());
            }
            return Err(Error::Unsupported(format!(
                "HLE {func}: CellSyncBarrier at {barrier:#x} is full; waiting for waiters is not implemented"
            )));
        }
        self.memory
            .write_u32(barrier, ((value as u32) << 16) | count as u32)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_barrier_wait(&mut self, try_only: bool) -> Result<()> {
        let func = if try_only {
            "cellSyncBarrierTryWait"
        } else {
            "cellSyncBarrierWait"
        };
        let barrier = self.gpr[3] as u32 as u64;
        if !self.hle_cell_sync_check(
            func,
            barrier,
            4,
            "CellSyncBarrier",
            CELL_SYNC_BARRIER_SIZE,
        )? {
            return Ok(());
        }
        let raw = self.memory.read_u32(barrier)?;
        let value = (raw >> 16) as u16;
        let count = raw as u16;
        if value & 0x8000 == 0 {
            if try_only {
                self.hle_err(CELL_SYNC_ERROR_BUSY);
                return Ok(());
            }
            return Err(Error::Unsupported(format!(
                "HLE {func}: CellSyncBarrier at {barrier:#x} is not full; waiting for notifiers is not implemented"
            )));
        }
        let mut new_value = value.wrapping_sub(1);
        if new_value == 0x8000 {
            new_value = 0;
        }
        self.memory
            .write_u32(barrier, ((new_value as u32) << 16) | count as u32)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_rwm_initialize(&mut self) -> Result<()> {
        let func = "cellSyncRwmInitialize";
        let rwm = self.gpr[3] as u32 as u64;
        let buffer = self.gpr[4] as u32 as u64;
        let size = self.gpr[5] as u32;
        if rwm == 0 || buffer == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if rwm % 16 != 0 || buffer % 128 != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        if size % 128 != 0 || size > 0x4000 {
            self.hle_err(CELL_SYNC_ERROR_INVAL);
            return Ok(());
        }
        self.hle_sync_object(func, "CellSyncRwm", rwm, CELL_SYNC_RWM_SIZE)?;
        self.memory.write_u32(rwm, 0)?;
        self.memory.write_u32(rwm + 4, size)?;
        self.memory.write_u64(rwm + 8, buffer)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_rwm_read(&mut self, try_only: bool) -> Result<()> {
        let func = if try_only {
            "cellSyncRwmTryRead"
        } else {
            "cellSyncRwmRead"
        };
        let rwm = self.gpr[3] as u32 as u64;
        let dest = self.gpr[4] as u32 as u64;
        if rwm == 0 || dest == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if rwm % 16 != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        self.hle_sync_object(func, "CellSyncRwm", rwm, CELL_SYNC_RWM_SIZE)?;
        let raw = self.memory.read_u32(rwm)?;
        let mut readers = (raw >> 16) as u16;
        let writers = raw as u16;
        if writers != 0 {
            if try_only {
                self.hle_err(CELL_SYNC_ERROR_BUSY);
                return Ok(());
            }
            return Err(Error::Unsupported(format!(
                "HLE {func}: CellSyncRwm at {rwm:#x} has an active writer; waiting for it is not implemented"
            )));
        }
        let size = self.memory.read_u32(rwm + 4)?;
        let buffer = self.memory.read_u64(rwm + 8)?;
        if size != 0 {
            self.hle_sync_object(func, "Rwm buffer", buffer, u64::from(size))?;
            self.hle_sync_object(func, "Rwm destination", dest, u64::from(size))?;
        }
        readers = readers.wrapping_add(1);
        self.memory
            .write_u32(rwm, ((readers as u32) << 16) | writers as u32)?;
        self.hle_sync_copy(func, "Rwm buffer", buffer, dest, size)?;
        let raw2 = self.memory.read_u32(rwm)?;
        let mut readers2 = (raw2 >> 16) as u16;
        let writers2 = raw2 as u16;
        if readers2 == 0 {
            self.hle_err(CELL_SYNC_ERROR_ABORT);
            return Ok(());
        }
        readers2 = readers2.wrapping_sub(1);
        self.memory
            .write_u32(rwm, ((readers2 as u32) << 16) | writers2 as u32)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_rwm_write(&mut self, try_only: bool) -> Result<()> {
        let func = if try_only {
            "cellSyncRwmTryWrite"
        } else {
            "cellSyncRwmWrite"
        };
        let rwm = self.gpr[3] as u32 as u64;
        let src = self.gpr[4] as u32 as u64;
        if rwm == 0 || src == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if rwm % 16 != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        self.hle_sync_object(func, "CellSyncRwm", rwm, CELL_SYNC_RWM_SIZE)?;
        let raw = self.memory.read_u32(rwm)?;
        let readers = (raw >> 16) as u16;
        let writers = raw as u16;
        let size = self.memory.read_u32(rwm + 4)?;
        let buffer = self.memory.read_u64(rwm + 8)?;
        if try_only && raw != 0 {
            self.hle_err(CELL_SYNC_ERROR_BUSY);
            return Ok(());
        }
        if !try_only {
            if writers != 0 {
                return Err(Error::Unsupported(format!(
                    "HLE {func}: CellSyncRwm at {rwm:#x} has an active writer; waiting for it is not implemented"
                )));
            }
            if readers != 0 {
                return Err(Error::Unsupported(format!(
                    "HLE {func}: CellSyncRwm at {rwm:#x} has active readers; waiting for them is not implemented"
                )));
            }
        }
        if size != 0 {
            self.hle_sync_object(func, "Rwm buffer", buffer, u64::from(size))?;
            self.hle_sync_object(func, "Rwm source", src, u64::from(size))?;
        }
        self.memory.write_u32(rwm, 1)?;
        self.hle_sync_copy(func, "Rwm buffer", src, buffer, size)?;
        self.memory.write_u32(rwm, 0)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_queue_fields(
        &self,
        func: &str,
        queue: u64,
    ) -> Result<(u8, u32, u8, u32, u32, u32, u64)> {
        self.hle_sync_object(func, "CellSyncQueue", queue, CELL_SYNC_QUEUE_SIZE)?;
        let x0 = self.memory.read_u32(queue)?;
        let x4 = self.memory.read_u32(queue + 4)?;
        let size = self.memory.read_u32(queue + 8)?;
        let depth = self.memory.read_u32(queue + 12)?;
        let buffer = self.memory.read_u64(queue + 16)?;
        Ok((
            (x0 >> 24) as u8,
            x0 & CELL_SYNC_QUEUE_MASK,
            (x4 >> 24) as u8,
            x4 & CELL_SYNC_QUEUE_MASK,
            size,
            depth,
            buffer,
        ))
    }

    fn cell_sync_queue_check_depth(
        func: &str,
        queue: u64,
        next: u32,
        count: u32,
        depth: u32,
    ) -> Result<()> {
        if next > depth || count > depth {
            return Err(Error::Execution(format!(
                "HLE {func}: CellSyncQueue at {queue:#x} has invalid queue pointers (next={next}, count={count}, depth={depth})"
            )));
        }
        Ok(())
    }

    fn hle_cell_sync_queue_initialize(&mut self) -> Result<()> {
        let func = "cellSyncQueueInitialize";
        let queue = self.gpr[3] as u32 as u64;
        let buffer = self.gpr[4] as u32 as u64;
        let size = self.gpr[5] as u32;
        let depth = self.gpr[6] as u32;
        if queue == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if size != 0 && buffer == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % 32 != 0 || buffer % 16 != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        if depth == 0 || size % 16 != 0 {
            self.hle_err(CELL_SYNC_ERROR_INVAL);
            return Ok(());
        }
        self.hle_sync_object(func, "CellSyncQueue", queue, CELL_SYNC_QUEUE_SIZE)?;
        self.memory.write_u32(queue, 0)?;
        self.memory.write_u32(queue + 4, 0)?;
        self.memory.write_u32(queue + 8, size)?;
        self.memory.write_u32(queue + 12, depth)?;
        self.memory.write_u64(queue + 16, buffer)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_queue_push(&mut self, try_only: bool) -> Result<()> {
        let func = if try_only {
            "cellSyncQueueTryPush"
        } else {
            "cellSyncQueuePush"
        };
        let queue = self.gpr[3] as u32 as u64;
        let src = self.gpr[4] as u32 as u64;
        if queue == 0 || src == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % 32 != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        let (pop, next, push, count, size, depth, buffer) =
            self.hle_cell_sync_queue_fields(func, queue)?;
        Self::cell_sync_queue_check_depth(func, queue, next, count, depth)?;
        if push != 0 || count.wrapping_add(pop as u32) >= depth {
            if try_only {
                self.hle_err(CELL_SYNC_ERROR_BUSY);
                return Ok(());
            }
            return Err(Error::Unsupported(format!(
                "HLE {func}: CellSyncQueue at {queue:#x} is full or has a push in progress; blocking waits are not implemented"
            )));
        }
        let position = next;
        let new_next = if position.wrapping_add(1) != depth {
            position.wrapping_add(1) & CELL_SYNC_QUEUE_MASK
        } else {
            0
        };
        let new_count = count.wrapping_add(1) & CELL_SYNC_QUEUE_MASK;
        let offset = (position as u64)
            .checked_mul(size as u64)
            .ok_or_else(|| Error::Execution(format!("HLE {func}: queue buffer offset overflow")))?;
        let dest = buffer
            .checked_add(offset)
            .ok_or_else(|| Error::Execution(format!("HLE {func}: queue buffer address overflow")))?;
        self.hle_sync_copy(func, "queue entry", src, dest, size)?;
        let x0 = ((pop as u32) << 24) | new_next;
        self.memory.write_u32(queue, x0)?;
        self.memory.write_u32(queue + 4, new_count)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_queue_pop(&mut self, try_only: bool, peek: bool) -> Result<()> {
        let func = match (try_only, peek) {
            (false, false) => "cellSyncQueuePop",
            (true, false) => "cellSyncQueueTryPop",
            (false, true) => "cellSyncQueuePeek",
            (true, true) => "cellSyncQueueTryPeek",
        };
        let queue = self.gpr[3] as u32 as u64;
        let dest = self.gpr[4] as u32 as u64;
        if queue == 0 || dest == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % 32 != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        let (pop, next, push, count, size, depth, buffer) =
            self.hle_cell_sync_queue_fields(func, queue)?;
        Self::cell_sync_queue_check_depth(func, queue, next, count, depth)?;
        if pop != 0 || count <= push as u32 {
            if try_only {
                self.hle_err(CELL_SYNC_ERROR_BUSY);
                return Ok(());
            }
            return Err(Error::Unsupported(format!(
                "HLE {func}: CellSyncQueue at {queue:#x} is empty or has a pop/peek in progress; blocking waits are not implemented"
            )));
        }
        if depth == 0 {
            return Err(Error::Execution(format!(
                "HLE {func}: CellSyncQueue at {queue:#x} has depth zero"
            )));
        }
        let position = next.wrapping_add(depth).wrapping_sub(count);
        let slot = position % depth;
        let offset = (slot as u64)
            .checked_mul(size as u64)
            .ok_or_else(|| Error::Execution(format!("HLE {func}: queue buffer offset overflow")))?;
        let src = buffer
            .checked_add(offset)
            .ok_or_else(|| Error::Execution(format!("HLE {func}: queue buffer address overflow")))?;
        self.hle_sync_copy(func, "queue entry", src, dest, size)?;
        if !peek {
            let new_count = count.wrapping_sub(1) & CELL_SYNC_QUEUE_MASK;
            self.memory.write_u32(queue, next)?;
            self.memory
                .write_u32(queue + 4, ((push as u32) << 24) | new_count)?;
        }
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_queue_size(&mut self) -> Result<()> {
        let func = "cellSyncQueueSize";
        let queue = self.gpr[3] as u32 as u64;
        if queue == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % 32 != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        let (_pop, next, _push, count, _size, depth, _buffer) =
            self.hle_cell_sync_queue_fields(func, queue)?;
        Self::cell_sync_queue_check_depth(func, queue, next, count, depth)?;
        self.gpr[3] = count as u64;
        Ok(())
    }

    fn hle_cell_sync_queue_clear(&mut self) -> Result<()> {
        let func = "cellSyncQueueClear";
        let queue = self.gpr[3] as u32 as u64;
        if queue == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % 32 != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        let (pop, next, push, count, _size, depth, _buffer) =
            self.hle_cell_sync_queue_fields(func, queue)?;
        Self::cell_sync_queue_check_depth(func, queue, next, count, depth)?;
        if pop != 0 || push != 0 {
            return Err(Error::Unsupported(format!(
                "HLE {func}: CellSyncQueue at {queue:#x} has an operation in progress; blocking clear is not implemented"
            )));
        }
        self.memory.write_u32(queue, 0)?;
        self.memory.write_u32(queue + 4, 0)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_lfqueue_initialize(&mut self) -> Result<()> {
        let func = "cellSyncLFQueueInitialize";
        let queue = self.gpr[3] as u32 as u64;
        let buffer = self.gpr[4] as u32 as u64;
        let size = self.gpr[5] as u32;
        let depth = self.gpr[6] as u32;
        let direction = self.gpr[7] as u32;
        let ea_signal = self.gpr[8] as u32 as u64;
        if queue == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if size != 0 {
            if buffer == 0 {
                self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
                return Ok(());
            }
            if size > 0x4000 || size % 16 != 0 {
                self.hle_err(CELL_SYNC_ERROR_INVAL);
                return Ok(());
            }
        }
        if depth == 0 || depth > 0x7fff || direction > 3 {
            self.hle_err(CELL_SYNC_ERROR_INVAL);
            return Ok(());
        }
        if queue % CELL_SYNC_LFQUEUE_ALIGN != 0 || buffer % 16 != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        let raw = self.hle_sync_read(func, "CellSyncLFQueue", queue, CELL_SYNC_LFQUEUE_SIZE)?;
        let mut lq = SyncLfQueue::from_bytes(&raw);
        let mut sdk_ver = self.lv2.sdk_version;
        if sdk_ver == -1 {
            sdk_ver = CELL_SYNC_SDK_VERSION_FALLBACK;
        }
        let old = lq.init;
        let old_value: u32;
        if old != 0 {
            if sdk_ver > CELL_SYNC_SDK_VERSION_THRESHOLD && old != 2 {
                self.hle_err(CELL_SYNC_ERROR_STAT);
                return Ok(());
            }
            old_value = old as u32;
        } else {
            if sdk_ver > CELL_SYNC_SDK_VERSION_THRESHOLD && raw.iter().any(|&b| b != 0) {
                self.hle_err(CELL_SYNC_ERROR_STAT);
                return Ok(());
            }
            old_value = 1;
        }
        if old_value == 2 {
            if lq.size != size || lq.depth != depth || lq.buffer != buffer {
                self.hle_err(CELL_SYNC_ERROR_INVAL);
                return Ok(());
            }
            if sdk_ver > CELL_SYNC_SDK_VERSION_THRESHOLD
                && (lq.ea_signal != ea_signal || lq.direction != direction)
            {
                self.hle_err(CELL_SYNC_ERROR_INVAL);
                return Ok(());
            }
            self.gpr[3] = 0;
            return Ok(());
        }
        lq.size = size;
        lq.depth = depth;
        lq.buffer = buffer;
        lq.direction = direction;
        lq.hs1 = [0; 15];
        lq.hs2 = [0; 15];
        lq.ea_signal = ea_signal;
        if direction == CELL_SYNC_QUEUE_ANY2ANY {
            lq.pop1 = [0; 4];
            lq.push1 = [0; 4];
            lq.buffer = buffer | 1;
            lq.bs[0] = 0xff;
            lq.bs[1] = 0xff;
            lq.v1 = 0xffff_ffff;
            lq.push2 = 0xffff;
            lq.pop2 = 0xffff;
        } else {
            let h3 = lq.pop1[2];
            let h7 = lq.push1[2];
            lq.pop1 = [0, 0, h3, 0];
            lq.push1 = [0, 0, h7, 0];
            lq.bs = [0xff; 4];
            lq.v1 = 0;
            lq.push2 = 0;
            lq.pop2 = 0;
        }
        lq.v2 = 0;
        lq.eq_id = 0;
        lq.init = 0;
        self.hle_sync_store_lfq(func, queue, &lq)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_lfqueue_clear(&mut self) -> Result<()> {
        let func = "cellSyncLFQueueClear";
        let queue = self.gpr[3] as u32 as u64;
        if !self.hle_cell_sync_check(
            func,
            queue,
            CELL_SYNC_LFQUEUE_ALIGN,
            "CellSyncLFQueue",
            CELL_SYNC_LFQUEUE_SIZE,
        )? {
            return Ok(());
        }
        let mut lq = self.hle_sync_load_lfq(func, queue)?;
        let (var1, var2) = if lq.direction != CELL_SYNC_QUEUE_ANY2ANY {
            (lq.pop2 as i32, lq.pop2 as i32)
        } else {
            (lq.push1[2] as i32, lq.pop1[2] as i32)
        };
        if (lq.pop1[3] as i16 as i32) != lq.pop1[0] as i32
            || (lq.push1[3] as i16 as i32) != lq.push1[0] as i32
            || ((var2 >> 10) & 0x1f) != (var2 & 0x1f)
            || ((var1 >> 10) & 0x1f) != (var1 & 0x1f)
        {
            self.hle_err(CELL_SYNC_ERROR_BUSY);
            return Ok(());
        }
        lq.pop1 = lq.push1;
        self.hle_sync_store_lfq(func, queue, &lq)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_lfqueue_size(&mut self) -> Result<()> {
        let func = "cellSyncLFQueueSize";
        let queue = self.gpr[3] as u32 as u64;
        let out = self.gpr[4] as u32 as u64;
        if queue == 0 || out == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % CELL_SYNC_LFQUEUE_ALIGN != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        let lq = self.hle_sync_load_lfq(func, queue)?;
        let var1 = lq.pop1[0] as u32;
        let var2 = lq.push1[0] as u32;
        let size = if var1 <= var2 {
            var2 - var1
        } else {
            var2.wrapping_sub(var1)
                .wrapping_add(lq.depth.wrapping_mul(2))
        };
        self.hle_sync_store_u32(func, "size output", out, size)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_lfqueue_depth(&mut self) -> Result<()> {
        let func = "cellSyncLFQueueDepth";
        let queue = self.gpr[3] as u32 as u64;
        let out = self.gpr[4] as u32 as u64;
        if queue == 0 || out == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % CELL_SYNC_LFQUEUE_ALIGN != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        let lq = self.hle_sync_load_lfq(func, queue)?;
        self.hle_sync_store_u32(func, "depth output", out, lq.depth)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_lfqueue_get_direction(&mut self) -> Result<()> {
        let func = "cellSyncLFQueueGetDirection";
        let queue = self.gpr[3] as u32 as u64;
        let out = self.gpr[4] as u32 as u64;
        if queue == 0 || out == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % CELL_SYNC_LFQUEUE_ALIGN != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        let lq = self.hle_sync_load_lfq(func, queue)?;
        self.hle_sync_store_u32(func, "direction output", out, lq.direction)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_lfqueue_get_entry_size(&mut self) -> Result<()> {
        let func = "cellSyncLFQueueGetEntrySize";
        let queue = self.gpr[3] as u32 as u64;
        let out = self.gpr[4] as u32 as u64;
        if queue == 0 || out == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % CELL_SYNC_LFQUEUE_ALIGN != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        let lq = self.hle_sync_load_lfq(func, queue)?;
        self.hle_sync_store_u32(func, "entry size output", out, lq.size)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_lfqueue_get_signal_address(&mut self) -> Result<()> {
        let func = "_cellSyncLFQueueGetSignalAddress";
        let queue = self.gpr[3] as u32 as u64;
        let out = self.gpr[4] as u32 as u64;
        if queue == 0 || out == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % CELL_SYNC_LFQUEUE_ALIGN != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        let lq = self.hle_sync_load_lfq(func, queue)?;
        let sig = (lq.ea_signal & 0xffff_ffff) as u32;
        self.hle_sync_store_u32(func, "signal output", out, sig)?;
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_lfqueue_event_queue(&mut self, attach: bool) -> Result<()> {
        let func = if attach {
            "_cellSyncLFQueueAttachLv2EventQueue"
        } else {
            "_cellSyncLFQueueDetachLv2EventQueue"
        };
        let spus = self.gpr[3] as u32 as u64;
        let num = self.gpr[4] as u32;
        let queue = self.gpr[5] as u32 as u64;
        if queue == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % CELL_SYNC_LFQUEUE_ALIGN != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        self.hle_sync_object(func, "CellSyncLFQueue", queue, CELL_SYNC_LFQUEUE_SIZE)?;
        if num != 0 {
            if spus == 0 {
                self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
                return Ok(());
            }
            let len = (num as u64).checked_mul(4).ok_or_else(|| {
                Error::Execution(format!("HLE {func}: SPU id list length overflow"))
            })?;
            self.hle_sync_object(func, "SPU id list", spus, len)?;
            return Err(Error::Unsupported(format!(
                "HLE {func}: LV2 event queue attach/detach for {num} SPU(s) is not implemented"
            )));
        }
        self.gpr[3] = 0;
        Ok(())
    }

    fn hle_cell_sync_lfqueue_get_push_pointer(&mut self) -> Result<()> {
        let func = "_cellSyncLFQueueGetPushPointer";
        let queue = self.gpr[3] as u32 as u64;
        let pointer = self.gpr[4] as u32 as u64;
        let is_blocking = self.gpr[5] as u32;
        let use_event_queue = self.gpr[6] as u32;
        if queue == 0 || pointer == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % CELL_SYNC_LFQUEUE_ALIGN != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        self.hle_sync_object(func, "CellSyncLFQueue", queue, CELL_SYNC_LFQUEUE_SIZE)?;
        self.hle_sync_object(func, "s32 pointer output", pointer, 4)?;
        let (code, pos) =
            self.lfq_get_push_pointer_impl(func, queue, is_blocking, use_event_queue)?;
        if code == 0 {
            self.memory.write_u32(pointer, pos as u32)?;
        }
        self.hle_err(code);
        Ok(())
    }

    fn hle_cell_sync_lfqueue_complete_push_pointer(&mut self) -> Result<()> {
        let func = "_cellSyncLFQueueCompletePushPointer";
        let queue = self.gpr[3] as u32 as u64;
        let pointer = self.gpr[4] as u32 as i32;
        let fp_send_signal = self.gpr[5] as u32;
        if queue == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % CELL_SYNC_LFQUEUE_ALIGN != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        let code = self.lfq_complete_push_pointer_impl(func, queue, pointer, fp_send_signal)?;
        self.hle_err(code);
        Ok(())
    }

    fn hle_cell_sync_lfqueue_get_pop_pointer(&mut self) -> Result<()> {
        let func = "_cellSyncLFQueueGetPopPointer";
        let queue = self.gpr[3] as u32 as u64;
        let pointer = self.gpr[4] as u32 as u64;
        let is_blocking = self.gpr[5] as u32;
        let _arg4 = self.gpr[6] as u32;
        let use_event_queue = self.gpr[7] as u32;
        if queue == 0 || pointer == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % CELL_SYNC_LFQUEUE_ALIGN != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        self.hle_sync_object(func, "CellSyncLFQueue", queue, CELL_SYNC_LFQUEUE_SIZE)?;
        self.hle_sync_object(func, "s32 pointer output", pointer, 4)?;
        let (code, pos) =
            self.lfq_get_pop_pointer_impl(func, queue, is_blocking, use_event_queue)?;
        if code == 0 {
            self.memory.write_u32(pointer, pos as u32)?;
        }
        self.hle_err(code);
        Ok(())
    }

    fn hle_cell_sync_lfqueue_complete_pop_pointer(&mut self) -> Result<()> {
        let func = "_cellSyncLFQueueCompletePopPointer";
        let queue = self.gpr[3] as u32 as u64;
        let pointer = self.gpr[4] as u32 as i32;
        let fp_send_signal = self.gpr[5] as u32;
        let no_queue_full = self.gpr[6] as u32;
        if queue == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % CELL_SYNC_LFQUEUE_ALIGN != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        let code = self.lfq_complete_pop_pointer_impl(
            func,
            queue,
            pointer,
            fp_send_signal,
            no_queue_full,
        )?;
        self.hle_err(code);
        Ok(())
    }

    fn hle_cell_sync_lfqueue_get_push_pointer2(&mut self) -> Result<()> {
        let func = "_cellSyncLFQueueGetPushPointer2";
        let queue = self.gpr[3] as u32 as u64;
        let pointer = self.gpr[4] as u32 as u64;
        let is_blocking = self.gpr[5] as u32;
        let use_event_queue = self.gpr[6] as u32;
        if queue == 0 || pointer == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % CELL_SYNC_LFQUEUE_ALIGN != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        self.hle_sync_object(func, "CellSyncLFQueue", queue, CELL_SYNC_LFQUEUE_SIZE)?;
        self.hle_sync_object(func, "s32 pointer output", pointer, 4)?;
        let (code, pos) = self.lfq_any2any_get_push_pointer_impl(
            func,
            queue,
            is_blocking,
            use_event_queue,
        )?;
        if code == 0 {
            self.memory.write_u32(pointer, pos as u32)?;
        }
        self.hle_err(code);
        Ok(())
    }

    fn hle_cell_sync_lfqueue_complete_push_pointer2(&mut self) -> Result<()> {
        let func = "_cellSyncLFQueueCompletePushPointer2";
        let queue = self.gpr[3] as u32 as u64;
        let pointer = self.gpr[4] as u32 as i32;
        let fp_send_signal = self.gpr[5] as u32;
        if queue == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % CELL_SYNC_LFQUEUE_ALIGN != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        let code = self.lfq_any2any_complete_push_impl(func, queue, pointer, fp_send_signal)?;
        self.hle_err(code);
        Ok(())
    }

    fn hle_cell_sync_lfqueue_get_pop_pointer2(&mut self) -> Result<()> {
        let func = "_cellSyncLFQueueGetPopPointer2";
        let queue = self.gpr[3] as u32 as u64;
        let pointer = self.gpr[4] as u32 as u64;
        let is_blocking = self.gpr[5] as u32;
        let use_event_queue = self.gpr[6] as u32;
        if queue == 0 || pointer == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % CELL_SYNC_LFQUEUE_ALIGN != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        self.hle_sync_object(func, "CellSyncLFQueue", queue, CELL_SYNC_LFQUEUE_SIZE)?;
        self.hle_sync_object(func, "s32 pointer output", pointer, 4)?;
        let (code, pos) = self.lfq_any2any_get_pop_pointer_impl(
            func,
            queue,
            is_blocking,
            use_event_queue,
        )?;
        if code == 0 {
            self.memory.write_u32(pointer, pos as u32)?;
        }
        self.hle_err(code);
        Ok(())
    }

    fn hle_cell_sync_lfqueue_complete_pop_pointer2(&mut self) -> Result<()> {
        let func = "_cellSyncLFQueueCompletePopPointer2";
        let queue = self.gpr[3] as u32 as u64;
        let pointer = self.gpr[4] as u32 as i32;
        let fp_send_signal = self.gpr[5] as u32;
        let no_queue_full = self.gpr[6] as u32;
        if queue == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % CELL_SYNC_LFQUEUE_ALIGN != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        let code = self.lfq_any2any_complete_pop_impl(
            func,
            queue,
            pointer,
            fp_send_signal,
            no_queue_full,
        )?;
        self.hle_err(code);
        Ok(())
    }

    fn hle_cell_sync_lfqueue_body(&mut self, push: bool) -> Result<()> {
        let func = if push {
            "_cellSyncLFQueuePushBody"
        } else {
            "_cellSyncLFQueuePopBody"
        };
        let queue = self.gpr[3] as u32 as u64;
        let buffer = self.gpr[4] as u32 as u64;
        let is_blocking = self.gpr[5] as u32;
        if queue == 0 || buffer == 0 {
            self.hle_err(CELL_SYNC_ERROR_NULL_POINTER);
            return Ok(());
        }
        if queue % CELL_SYNC_LFQUEUE_ALIGN != 0 || buffer % 16 != 0 {
            self.hle_err(CELL_SYNC_ERROR_ALIGN);
            return Ok(());
        }
        let lq = self.hle_sync_load_lfq(func, queue)?;
        if lq.size != 0 {
            self.hle_sync_object(
                func,
                if push {
                    "LFQueue source"
                } else {
                    "LFQueue destination"
                },
                buffer,
                u64::from(lq.size),
            )?;
        }
        let any2any = lq.direction == CELL_SYNC_QUEUE_ANY2ANY;
        let (code, pos) = if any2any {
            if push {
                self.lfq_any2any_get_push_pointer_impl(func, queue, is_blocking, 1)?
            } else {
                self.lfq_any2any_get_pop_pointer_impl(func, queue, is_blocking, 1)?
            }
        } else if push {
            self.lfq_get_push_pointer_impl(func, queue, is_blocking, 0)?
        } else {
            self.lfq_get_pop_pointer_impl(func, queue, is_blocking, 0)?
        };
        if code != 0 {
            self.hle_err(code);
            return Ok(());
        }
        let depth = lq.depth as i32;
        let size = lq.size as i32;
        let index = if pos >= depth {
            pos.wrapping_sub(depth)
        } else {
            pos
        };
        if size < 0 || index < 0 {
            return Err(Error::Execution(format!(
                "HLE {func}: LFQueue position {pos} with depth {depth} and size {size} is out of range"
            )));
        }
        let offset = (size as i64)
            .checked_mul(index as i64)
            .and_then(|v| u64::try_from(v).ok())
            .ok_or_else(|| Error::Execution(format!("HLE {func}: LFQueue buffer offset overflow")))?;
        let base = lq.buffer & !1u64;
        let addr = base
            .checked_add(offset)
            .ok_or_else(|| Error::Execution(format!("HLE {func}: LFQueue buffer address overflow")))?;
        let copy = if push {
            self.hle_sync_copy(func, "LFQueue entry", buffer, addr, lq.size)
        } else {
            self.hle_sync_copy(func, "LFQueue entry", addr, buffer, lq.size)
        };
        if let Err(err) = copy {
            return Err(err);
        }
        let completed = if any2any {
            if push {
                self.lfq_any2any_complete_push_impl(func, queue, pos, 0)
            } else {
                self.lfq_any2any_complete_pop_impl(func, queue, pos, 0, 0)
            }
        } else if push {
            self.lfq_complete_push_pointer_impl(func, queue, pos, 0)
        } else {
            self.lfq_complete_pop_pointer_impl(func, queue, pos, 0, 0)
        };
        let code = match completed {
            Ok(code) => code,
            Err(err) => return Err(err),
        };
        self.hle_err(code);
        Ok(())
    }

    fn lfq_get_push_pointer_impl(
        &mut self,
        func: &str,
        queue: u64,
        is_blocking: u32,
        use_event_queue: u32,
    ) -> Result<(u32, i32)> {
        let mut lq = self.hle_sync_load_lfq(func, queue)?;
        if lq.direction != CELL_SYNC_QUEUE_PPU2SPU {
            return Ok((CELL_SYNC_ERROR_PERM, 0));
        }
        let depth = lq.depth as i32;
        let old = lq.push1;
        let mut push = old;
        if is_blocking != 0
            && use_event_queue != 0
            && i32::from_be_bytes(lq.bs) == -1
        {
            return Ok((CELL_SYNC_ERROR_STAT, 0));
        }
        let mut var2 = (push[3] as i16) as i32;
        let res: u32;
        let position: i32;
        if use_event_queue != 0 && ((push[0] as i32) != var2 || push[2] != 0) {
            res = CELL_SYNC_ERROR_BUSY;
            position = 0;
        } else {
            var2 = var2.wrapping_sub(lq.pop1[0] as i32);
            if var2 < 0 {
                var2 = var2.wrapping_add(depth.wrapping_mul(2));
            }
            if var2 < depth {
                let p = (push[3] as i16) as i32;
                position = p;
                if p.wrapping_add(1) >= depth.wrapping_mul(2) {
                    push[3] = 0;
                } else {
                    push[3] = push[3].wrapping_add(1);
                }
                res = 0;
            } else if is_blocking == 0 {
                return Ok((CELL_SYNC_ERROR_AGAIN, 0));
            } else if use_event_queue == 0 {
                return Err(Error::Unsupported(format!(
                    "HLE {func}: blocking push would wait for a consumer at CellSyncLFQueue {queue:#x}; blocking waits are not implemented"
                )));
            } else {
                return Err(Error::Unsupported(format!(
                    "HLE {func}: blocking push would wait on LV2 event queue {} at CellSyncLFQueue {queue:#x}; event queue waits are not implemented",
                    lq.eq_id
                )));
            }
        }
        if res != 0 {
            return Ok((res, position));
        }
        if push[2] != 0 {
            return Err(Error::Unsupported(format!(
                "HLE {func}: push wait-lane marker set at CellSyncLFQueue {queue:#x}; waking waiters is not implemented"
            )));
        }
        lq.push1 = push;
        self.hle_sync_store_lfq(func, queue, &lq)?;
        Ok((0, position))
    }

    fn lfq_get_pop_pointer_impl(
        &mut self,
        func: &str,
        queue: u64,
        is_blocking: u32,
        use_event_queue: u32,
    ) -> Result<(u32, i32)> {
        let mut lq = self.hle_sync_load_lfq(func, queue)?;
        if lq.direction != CELL_SYNC_QUEUE_SPU2PPU {
            return Ok((CELL_SYNC_ERROR_PERM, 0));
        }
        let depth = lq.depth as i32;
        let old = lq.pop1;
        let mut pop = old;
        if is_blocking != 0
            && use_event_queue != 0
            && i32::from_be_bytes(lq.bs) == -1
        {
            return Ok((CELL_SYNC_ERROR_STAT, 0));
        }
        let mut var2 = (pop[3] as i16) as i32;
        let res: u32;
        let position: i32;
        if use_event_queue != 0 && ((pop[0] as i32) != var2 || pop[2] != 0) {
            res = CELL_SYNC_ERROR_BUSY;
            position = 0;
        } else {
            var2 = (lq.push1[0] as i32).wrapping_sub(var2);
            if var2 < 0 {
                var2 = var2.wrapping_add(depth.wrapping_mul(2));
            }
            if var2 > 0 {
                let p = (pop[3] as i16) as i32;
                position = p;
                if p.wrapping_add(1) >= depth.wrapping_mul(2) {
                    pop[3] = 0;
                } else {
                    pop[3] = pop[3].wrapping_add(1);
                }
                res = 0;
            } else if is_blocking == 0 {
                return Ok((CELL_SYNC_ERROR_AGAIN, 0));
            } else if use_event_queue == 0 {
                return Err(Error::Unsupported(format!(
                    "HLE {func}: blocking pop would wait for a producer at CellSyncLFQueue {queue:#x}; blocking waits are not implemented"
                )));
            } else {
                return Err(Error::Unsupported(format!(
                    "HLE {func}: blocking pop would wait on LV2 event queue {} at CellSyncLFQueue {queue:#x}; event queue waits are not implemented",
                    lq.eq_id
                )));
            }
        }
        if res != 0 {
            return Ok((res, position));
        }
        if pop[2] != 0 {
            return Err(Error::Unsupported(format!(
                "HLE {func}: pop wait-lane marker set at CellSyncLFQueue {queue:#x}; waking waiters is not implemented"
            )));
        }
        lq.pop1 = pop;
        self.hle_sync_store_lfq(func, queue, &lq)?;
        Ok((0, position))
    }

    fn lfq_complete_push_pointer_impl(
        &mut self,
        func: &str,
        queue: u64,
        pointer: i32,
        fp_send_signal: u32,
    ) -> Result<u32> {
        let mut lq = self.hle_sync_load_lfq(func, queue)?;
        if lq.direction != CELL_SYNC_QUEUE_PPU2SPU {
            return Ok(CELL_SYNC_ERROR_PERM);
        }
        let depth = lq.depth as i32;
        let old = lq.push2;
        let mut push2 = old;
        let old2 = (lq.push1[0], lq.push1[1]);
        let mut push3_h5 = old2.0;
        let mut push3_h6 = old2.1;
        let mut var1 = pointer.wrapping_sub(push3_h5 as i32);
        if var1 < 0 {
            var1 = var1.wrapping_add(depth.wrapping_mul(2));
        }
        let mut var2 = ((lq.pop1[3] as i16) as i32).wrapping_sub(lq.pop1[0] as i32);
        if var2 < 0 {
            var2 = var2.wrapping_add(depth.wrapping_mul(2));
        }
        let mut var9_ = 15i32.wrapping_sub(var1);
        var9_ = if (var9_ & 0x30) != 0 || !(0..32).contains(&var9_) {
            0
        } else {
            1i32 << (var9_ as u32)
        };
        let x = (!(var9_ | (push3_h6 as i32))) as u16;
        let var9 = ((x as u32).leading_zeros() as i32) - 16;
        let mut var5 = (push3_h6 as i32) | var9_;
        var5 = if (var9 & 0x30) != 0 {
            0
        } else {
            var5.wrapping_shl((var9 & 31) as u32)
        };
        let mut var3 = (push3_h5 as i32).wrapping_add(var9);
        if var3 >= depth.wrapping_mul(2) {
            var3 = var3.wrapping_sub(depth.wrapping_mul(2));
        }
        let pack = push2;
        let mut var4 = (((pack >> 10) & 0x1f) as i32)
            .wrapping_sub(((pack >> 5) & 0x1f) as i32);
        if var4 < 0 {
            var4 += 0x1e;
        }
        let var6: u32;
        if var2.wrapping_add(var4) <= 15 && ((pack >> 10) & 0x1f) != (pack & 0x1f) {
            let mut var8 = ((pack & 0x1f) as i32)
                .wrapping_sub(((pack >> 10) & 0x1f) as i32);
            if var8 < 0 {
                var8 += 0x1e;
            }
            if var9 > 1 && (var8 as u32) > 1 && 16i32.wrapping_sub(var2) > 1 {
                return Err(Error::Execution(format!(
                    "HLE {func}: LFQueue wait-lane invariant failed at {queue:#x} (16 - var2 = {})",
                    16i32.wrapping_sub(var2)
                )));
            }
            let mut var11 = ((pack >> 10) & 0x1f) as i32;
            if var11 >= 15 {
                var11 -= 15;
            }
            let idx = usize::try_from(var11)
                .ok()
                .filter(|&i| i < lq.hs1.len())
                .ok_or_else(|| {
                    Error::Execution(format!(
                        "HLE {func}: LFQueue push handshake index {var11} out of range at {queue:#x}"
                    ))
                })?;
            let mut var12 = (pack >> 10) & 0x1f;
            if var12 == 0x1d {
                var12 = 0;
            } else {
                var12 = ((var12 + 1) << 10) & 0xffff;
            }
            push2 = (pack & 0x83ff) | var12;
            var6 = lq.hs1[idx] as u32;
        } else {
            var6 = u32::MAX;
        }
        if var2.wrapping_add(var4) >= 16 {
            return Err(Error::Execution(format!(
                "HLE {func}: LFQueue wait-lane full invariant failed at {queue:#x} (var2 + var4 = {})",
                var2.wrapping_add(var4)
            )));
        }
        if var6 != u32::MAX {
            if fp_send_signal == 0 {
                return Err(Error::Execution(format!(
                    "HLE {func}: LFQueue waiter needs fpSendSignal but it is null at {queue:#x}"
                )));
            }
            return Err(Error::Unsupported(format!(
                "HLE {func}: waking LFQueue waiter via fpSendSignal {fp_send_signal:#x} at {queue:#x} is not implemented"
            )));
        }
        if (push2 & 0x1f) != ((push2 >> 10) & 0x1f) {
            return Err(Error::Unsupported(format!(
                "HLE {func}: LFQueue completion at {queue:#x} would wait for another producer (pack={push2:#x}); blocking waits are not implemented"
            )));
        }
        push3_h5 = var3 as u16;
        push3_h6 = var5 as u16;
        lq.push2 = push2;
        lq.push1[0] = push3_h5;
        lq.push1[1] = push3_h6;
        self.hle_sync_store_lfq(func, queue, &lq)?;
        Ok(0)
    }

    fn lfq_complete_pop_pointer_impl(
        &mut self,
        func: &str,
        queue: u64,
        pointer: i32,
        fp_send_signal: u32,
        no_queue_full: u32,
    ) -> Result<u32> {
        let mut lq = self.hle_sync_load_lfq(func, queue)?;
        if lq.direction != CELL_SYNC_QUEUE_SPU2PPU {
            return Ok(CELL_SYNC_ERROR_PERM);
        }
        let depth = lq.depth as i32;
        let old = lq.pop2;
        let mut pop2 = old;
        let old2 = (lq.pop1[0], lq.pop1[1]);
        let mut pop3_h1 = old2.0;
        let mut pop3_h2 = old2.1;
        let mut var1 = pointer.wrapping_sub(pop3_h1 as i32);
        if var1 < 0 {
            var1 = var1.wrapping_add(depth.wrapping_mul(2));
        }
        let mut var2 = ((lq.push1[3] as i16) as i32).wrapping_sub(lq.push1[0] as i32);
        if var2 < 0 {
            var2 = var2.wrapping_add(depth.wrapping_mul(2));
        }
        let mut var9_ = 15i32.wrapping_sub(var1);
        var9_ = if (var9_ & 0x30) != 0 || !(0..32).contains(&var9_) {
            0
        } else {
            1i32 << (var9_ as u32)
        };
        let x = (!(var9_ | (pop3_h2 as i32))) as u16;
        let var9 = ((x as u32).leading_zeros() as i32) - 16;
        let mut var5 = (pop3_h2 as i32) | var9_;
        var5 = if (var9 & 0x30) != 0 {
            0
        } else {
            var5.wrapping_shl((var9 & 31) as u32)
        };
        let mut var3 = (pop3_h1 as i32).wrapping_add(var9);
        if var3 >= depth.wrapping_mul(2) {
            var3 = var3.wrapping_sub(depth.wrapping_mul(2));
        }
        let pack = pop2;
        let mut var4 = (((pack >> 10) & 0x1f) as i32)
            .wrapping_sub(((pack >> 5) & 0x1f) as i32);
        if var4 < 0 {
            var4 += 0x1e;
        }
        let var6: u32;
        if no_queue_full != 0
            || var2.wrapping_add(var4) > 15
            || ((pack >> 10) & 0x1f) == (pack & 0x1f)
        {
            var6 = u32::MAX;
        } else {
            let mut var8 = ((pack & 0x1f) as i32)
                .wrapping_sub(((pack >> 10) & 0x1f) as i32);
            if var8 < 0 {
                var8 += 0x1e;
            }
            if var9 > 1 && (var8 as u32) > 1 && 16i32.wrapping_sub(var2) > 1 {
                return Err(Error::Execution(format!(
                    "HLE {func}: LFQueue wait-lane invariant failed at {queue:#x} (16 - var2 = {})",
                    16i32.wrapping_sub(var2)
                )));
            }
            let mut var11 = ((pack >> 10) & 0x1f) as i32;
            if var11 >= 15 {
                var11 -= 15;
            }
            let idx = usize::try_from(var11)
                .ok()
                .filter(|&i| i < lq.hs2.len())
                .ok_or_else(|| {
                    Error::Execution(format!(
                        "HLE {func}: LFQueue pop handshake index {var11} out of range at {queue:#x}"
                    ))
                })?;
            let mut var12 = (pack >> 10) & 0x1f;
            if var12 == 0x1d {
                var12 = 0;
            } else {
                var12 = ((var12 + 1) << 10) & 0xffff;
            }
            pop2 = (pack & 0x83ff) | var12;
            var6 = lq.hs2[idx] as u32;
        }
        if var6 != u32::MAX {
            if fp_send_signal == 0 {
                return Err(Error::Execution(format!(
                    "HLE {func}: LFQueue waiter needs fpSendSignal but it is null at {queue:#x}"
                )));
            }
            return Err(Error::Unsupported(format!(
                "HLE {func}: waking LFQueue waiter via fpSendSignal {fp_send_signal:#x} at {queue:#x} is not implemented"
            )));
        }
        if (pop2 & 0x1f) != ((pop2 >> 10) & 0x1f) {
            return Err(Error::Unsupported(format!(
                "HLE {func}: LFQueue completion at {queue:#x} would wait for another consumer (pack={pop2:#x}); blocking waits are not implemented"
            )));
        }
        pop3_h1 = var3 as u16;
        pop3_h2 = var5 as u16;
        lq.pop2 = pop2;
        lq.pop1[0] = pop3_h1;
        lq.pop1[1] = pop3_h2;
        self.hle_sync_store_lfq(func, queue, &lq)?;
        Ok(0)
    }

    fn lfq_lane_fields(func: &str, queue: u64, lanes: u16, side: &str) -> Result<(i32, i32, i32)> {
        let end = i32::from(lanes & 31);
        let gone = i32::from((lanes >> 5) & 31);
        let wake = i32::from((lanes >> 10) & 31);
        if end > 29 || gone > 29 || wake > 29 {
            return Err(Error::Execution(format!(
                "HLE {func}: LFQueue {side} wait-lane index out of range at {queue:#x} (lanes={lanes:#06x})"
            )));
        }
        Ok((end, gone, wake))
    }

    fn lfq_lane_gap(a: i32, b: i32) -> i32 {
        if a < b { a - b + 30 } else { a - b }
    }

    fn lfq_lane_next(v: i32) -> i32 {
        if v == 29 { 0 } else { v + 1 }
    }

    fn lfq_lane_slot(v: i32) -> usize {
        if v >= 15 { (v - 15) as usize } else { v as usize }
    }

    fn lfq_set_lane_wake(lanes: u16, wake: i32) -> u16 {
        (lanes & !(31u16 << 10)) | ((wake as u16) << 10)
    }

    fn lfq_ring(a: i32, b: i32, span: i32) -> i32 {
        let mut d = (a - b) % span;
        if d < 0 {
            d += span;
        }
        d
    }

    fn lfq_depth_span(func: &str, queue: u64, depth: u32) -> Result<i32> {
        if depth == 0 || depth > 0x7fff {
            return Err(Error::Execution(format!(
                "HLE {func}: LFQueue at {queue:#x} has invalid depth {depth}"
            )));
        }
        Ok((depth * 2) as i32)
    }

    fn lfq_leading_done_bits(bitmap: u16) -> i32 {
        let mut n = 0i32;
        while n < 16 && (bitmap & (1u16 << ((15 - n) as u32))) != 0 {
            n += 1;
        }
        n
    }

    /// ANY2ANY `GetPushPointer2` (libsre reserve algorithm): reserve the next
    /// push position in `push1.m_h8` while the reserved-not-popped count plus
    /// woken push waiters stays below `depth`, the in-flight pushes plus woken
    /// waiters stay within the 16-bit completion bitmap, and no push waiter is
    /// ahead. A blocked call returns AGAIN when non-blocking or when the
    /// 15-slot waiter lane is full; a blocking call that must sleep fails
    /// loudly because blocking waits and waiter wake-up are not implemented.
    fn lfq_any2any_get_push_pointer_impl(
        &mut self,
        func: &str,
        queue: u64,
        is_blocking: u32,
        use_event_queue: u32,
    ) -> Result<(u32, i32)> {
        let mut lq = self.hle_sync_load_lfq(func, queue)?;
        if lq.direction != CELL_SYNC_QUEUE_ANY2ANY {
            return Ok((CELL_SYNC_ERROR_PERM, 0));
        }
        let span = Self::lfq_depth_span(func, queue, lq.depth)?;
        let depth = lq.depth as i32;
        let h1 = i32::from(lq.pop1[0]);
        let h5 = i32::from(lq.push1[0]);
        let h8 = i32::from(lq.push1[3]);
        let (end, gone, wake) = Self::lfq_lane_fields(func, queue, lq.push1[2], "push")?;
        let waiting = Self::lfq_lane_gap(end, wake);
        let signalled = Self::lfq_lane_gap(wake, gone);
        let used = Self::lfq_ring(h8, h1, span);
        let in_flight = Self::lfq_ring(h8, h5, span);
        let full = used + signalled >= depth;
        let over = in_flight + signalled > 15;
        if full || over || waiting != 0 {
            if is_blocking == 0 || waiting == 15 || signalled == 15 {
                return Ok((CELL_SYNC_ERROR_AGAIN, 0));
            }
            if use_event_queue != 0 && lq.bs[1] == 0xff {
                return Ok((CELL_SYNC_ERROR_STAT, 0));
            }
            return Err(Error::Unsupported(format!(
                "HLE {func}: ANY2ANY push at CellSyncLFQueue {queue:#x} would block waiting for room (used={used}, in_flight={in_flight}, waiters={waiting}); blocking waits are not implemented"
            )));
        }
        let position = h8;
        lq.push1[3] = if position + 1 >= span { 0 } else { position + 1 } as u16;
        self.hle_sync_store_lfq(func, queue, &lq)?;
        Ok((0, position))
    }

    /// ANY2ANY `GetPopPointer2` (mirror of the reserve algorithm on the pop
    /// word): reserve the next pop position in `pop1.m_h4` while committed
    /// pushes remain unreserved after accounting for woken pop waiters, the
    /// in-flight pops plus woken waiters stay within 16, and no pop waiter is
    /// ahead.
    fn lfq_any2any_get_pop_pointer_impl(
        &mut self,
        func: &str,
        queue: u64,
        is_blocking: u32,
        use_event_queue: u32,
    ) -> Result<(u32, i32)> {
        let mut lq = self.hle_sync_load_lfq(func, queue)?;
        if lq.direction != CELL_SYNC_QUEUE_ANY2ANY {
            return Ok((CELL_SYNC_ERROR_PERM, 0));
        }
        let span = Self::lfq_depth_span(func, queue, lq.depth)?;
        let h1 = i32::from(lq.pop1[0]);
        let h4 = i32::from(lq.pop1[3]);
        let h5 = i32::from(lq.push1[0]);
        let (end, gone, wake) = Self::lfq_lane_fields(func, queue, lq.pop1[2], "pop")?;
        let waiting = Self::lfq_lane_gap(end, wake);
        let signalled = Self::lfq_lane_gap(wake, gone);
        let in_flight = Self::lfq_ring(h4, h1, span);
        let available = Self::lfq_ring(h5, h4, span);
        let empty = available <= signalled;
        let over = in_flight + signalled > 15;
        if empty || over || waiting != 0 {
            if is_blocking == 0 || waiting == 15 || signalled == 15 {
                return Ok((CELL_SYNC_ERROR_AGAIN, 0));
            }
            if use_event_queue != 0 && lq.bs[0] == 0xff {
                return Ok((CELL_SYNC_ERROR_STAT, 0));
            }
            return Err(Error::Unsupported(format!(
                "HLE {func}: ANY2ANY pop at CellSyncLFQueue {queue:#x} would block waiting for data (available={available}, in_flight={in_flight}, waiters={waiting}); blocking waits are not implemented"
            )));
        }
        let position = h4;
        lq.pop1[3] = if position + 1 >= span { 0 } else { position + 1 } as u16;
        self.hle_sync_store_lfq(func, queue, &lq)?;
        Ok((0, position))
    }

    /// ANY2ANY `CompletePushPointer2` (libsre commit algorithm): set the
    /// completed bit for `pointer` in `push1.m_h6`, retire the leading run of
    /// completed positions into `push1.m_h5`, and wake pop waiters for data
    /// and push waiters for room. Wake-ups are not implemented, so a
    /// completion that must signal a waiter fails loudly without a store.
    fn lfq_any2any_complete_push_impl(
        &mut self,
        func: &str,
        queue: u64,
        pointer: i32,
        fp_send_signal: u32,
    ) -> Result<u32> {
        let mut lq = self.hle_sync_load_lfq(func, queue)?;
        if lq.direction != CELL_SYNC_QUEUE_ANY2ANY {
            return Ok(CELL_SYNC_ERROR_PERM);
        }
        let span = Self::lfq_depth_span(func, queue, lq.depth)?;
        let depth = lq.depth as i32;
        if pointer < 0 || pointer >= span {
            return Err(Error::Execution(format!(
                "HLE {func}: LFQueue push pointer {pointer} is out of range at {queue:#x} (depth {depth})"
            )));
        }
        let h5 = i32::from(lq.push1[0]);
        let h8 = i32::from(lq.push1[3]);
        let offset = Self::lfq_ring(pointer, h5, span);
        if offset >= 16 {
            return Err(Error::Execution(format!(
                "HLE {func}: LFQueue push pointer {pointer} is outside the 16-entry completion window at {queue:#x} (h5={h5})"
            )));
        }
        let bitmap = u32::from(lq.push1[1]) | (1u32 << ((15 - offset) as u32));
        let retired = Self::lfq_leading_done_bits(bitmap as u16);
        let head = (h5 + retired) % span;
        let new_bitmap = ((bitmap << (retired as u32)) & 0xffff) as u16;
        let (pop_end, pop_gone, mut pop_wake) =
            Self::lfq_lane_fields(func, queue, lq.pop1[2], "pop")?;
        let (push_end, push_gone, mut push_wake) =
            Self::lfq_lane_fields(func, queue, lq.push1[2], "push")?;
        let mut pop_lanes = lq.pop1[2];
        let mut push_lanes = lq.push1[2];
        let mut pops = Self::lfq_ring(i32::from(lq.pop1[3]), i32::from(lq.pop1[0]), span)
            + Self::lfq_lane_gap(pop_wake, pop_gone);
        let mut pushes = Self::lfq_ring(h8, i32::from(lq.pop1[0]), span)
            + Self::lfq_lane_gap(push_wake, push_gone);
        let mut pop_waiters = if pops <= 15 {
            Self::lfq_lane_gap(pop_end, pop_wake)
        } else {
            0
        };
        let mut push_waiters = if pushes < depth {
            Self::lfq_lane_gap(push_end, push_wake)
        } else {
            0
        };
        let mut signals = 0usize;
        for _ in (0..retired).rev() {
            if pop_waiters > 0 && pops <= 15 {
                let slot = Self::lfq_lane_slot(pop_wake);
                let _waiter = lq.hs1[slot];
                signals += 1;
                pop_wake = Self::lfq_lane_next(pop_wake);
                pop_lanes = Self::lfq_set_lane_wake(pop_lanes, pop_wake);
                pops += 1;
                pop_waiters -= 1;
            }
            if push_waiters > 0 && pushes < depth {
                let slot = Self::lfq_lane_slot(push_wake);
                let _waiter = lq.hs2[slot];
                signals += 1;
                push_wake = Self::lfq_lane_next(push_wake);
                push_lanes = Self::lfq_set_lane_wake(push_lanes, push_wake);
                pushes += 1;
                push_waiters -= 1;
            }
        }
        if signals != 0 {
            if fp_send_signal == 0 {
                return Err(Error::Execution(format!(
                    "HLE {func}: LFQueue waiter needs fpSendSignal but it is null at {queue:#x}"
                )));
            }
            return Err(Error::Unsupported(format!(
                "HLE {func}: waking {signals} LFQueue waiter(s) via fpSendSignal {fp_send_signal:#x} at {queue:#x} is not implemented (SPU tasks and LV2 event ports are not implemented)"
            )));
        }
        lq.push1[0] = head as u16;
        lq.push1[1] = new_bitmap;
        lq.push1[2] = push_lanes;
        lq.pop1[2] = pop_lanes;
        self.hle_sync_store_lfq(func, queue, &lq)?;
        Ok(0)
    }

    /// ANY2ANY `CompletePopPointer2` (mirror of the commit algorithm on the
    /// pop word): set the completed bit for `pointer` in `pop1.m_h2`, retire
    /// the leading run into `pop1.m_h1`, then wake push waiters when the
    /// retired pops free room and pop waiters when free data and bitmap room
    /// exist. `no_queue_full != 0` suppresses push-waiter wake-ups.
    fn lfq_any2any_complete_pop_impl(
        &mut self,
        func: &str,
        queue: u64,
        pointer: i32,
        fp_send_signal: u32,
        no_queue_full: u32,
    ) -> Result<u32> {
        let mut lq = self.hle_sync_load_lfq(func, queue)?;
        if lq.direction != CELL_SYNC_QUEUE_ANY2ANY {
            return Ok(CELL_SYNC_ERROR_PERM);
        }
        let span = Self::lfq_depth_span(func, queue, lq.depth)?;
        let depth = lq.depth as i32;
        if pointer < 0 || pointer >= span {
            return Err(Error::Execution(format!(
                "HLE {func}: LFQueue pop pointer {pointer} is out of range at {queue:#x} (depth {depth})"
            )));
        }
        let h1 = i32::from(lq.pop1[0]);
        let offset = Self::lfq_ring(pointer, h1, span);
        if offset >= 16 {
            return Err(Error::Execution(format!(
                "HLE {func}: LFQueue pop pointer {pointer} is outside the 16-entry completion window at {queue:#x} (h1={h1})"
            )));
        }
        let bitmap = u32::from(lq.pop1[1]) | (1u32 << ((15 - offset) as u32));
        let retired = Self::lfq_leading_done_bits(bitmap as u16);
        let head = (h1 + retired) % span;
        let new_bitmap = ((bitmap << (retired as u32)) & 0xffff) as u16;
        let (pop_end, pop_gone, mut pop_wake) =
            Self::lfq_lane_fields(func, queue, lq.pop1[2], "pop")?;
        let (push_end, push_gone, mut push_wake) =
            Self::lfq_lane_fields(func, queue, lq.push1[2], "push")?;
        let mut pop_lanes = lq.pop1[2];
        let mut push_lanes = lq.push1[2];
        let mut pops = Self::lfq_ring(i32::from(lq.pop1[3]), head, span)
            + Self::lfq_lane_gap(pop_wake, pop_gone);
        let mut pushes = Self::lfq_ring(i32::from(lq.push1[3]), head, span)
            + Self::lfq_lane_gap(push_wake, push_gone);
        let mut free_data = Self::lfq_ring(i32::from(lq.push1[0]), i32::from(lq.pop1[3]), span)
            - Self::lfq_lane_gap(pop_wake, pop_gone);
        let mut pop_waiters = if pops <= 15 && free_data > 0 {
            Self::lfq_lane_gap(pop_end, pop_wake)
        } else {
            0
        };
        let mut push_waiters = if no_queue_full == 0 && pushes < depth {
            Self::lfq_lane_gap(push_end, push_wake)
        } else {
            0
        };
        let mut signals = 0usize;
        for _ in (0..retired).rev() {
            if push_waiters > 0 && pushes < depth {
                let slot = Self::lfq_lane_slot(push_wake);
                let _waiter = lq.hs2[slot];
                signals += 1;
                push_wake = Self::lfq_lane_next(push_wake);
                push_lanes = Self::lfq_set_lane_wake(push_lanes, push_wake);
                pushes += 1;
                push_waiters -= 1;
            }
            if pop_waiters > 0 && pops <= 15 && free_data > 0 {
                let slot = Self::lfq_lane_slot(pop_wake);
                let _waiter = lq.hs1[slot];
                signals += 1;
                pop_wake = Self::lfq_lane_next(pop_wake);
                pop_lanes = Self::lfq_set_lane_wake(pop_lanes, pop_wake);
                pops += 1;
                free_data -= 1;
                pop_waiters -= 1;
            }
        }
        if signals != 0 {
            if fp_send_signal == 0 {
                return Err(Error::Execution(format!(
                    "HLE {func}: LFQueue waiter needs fpSendSignal but it is null at {queue:#x}"
                )));
            }
            return Err(Error::Unsupported(format!(
                "HLE {func}: waking {signals} LFQueue waiter(s) via fpSendSignal {fp_send_signal:#x} at {queue:#x} is not implemented (SPU tasks and LV2 event ports are not implemented)"
            )));
        }
        lq.pop1[0] = head as u16;
        lq.pop1[1] = new_bitmap;
        lq.pop1[2] = pop_lanes;
        lq.push1[2] = push_lanes;
        self.hle_sync_store_lfq(func, queue, &lq)?;
        Ok(0)
    }

    fn sysmodule_slot_ok(id: u16) -> bool {
        id < 0x100 || (id & 0xff00) == 0xf000
    }

    /// HLE `cellSysmoduleLoadModule(u16 id)`: system libraries are built into
    /// the HLE layer, so loading only records the module id in the loaded set.
    fn hle_cell_sysmodule_load(&mut self) -> Result<()> {
        if self.gpr[3] > u16::MAX as u64 {
            self.hle_err(CELL_SYSMODULE_ERROR_UNKNOWN);
            return Ok(());
        }
        let id = self.gpr[3] as u16;
        if !Self::sysmodule_slot_ok(id) {
            self.hle_err(CELL_SYSMODULE_ERROR_UNKNOWN);
            return Ok(());
        }
        self.hle_sysmodules.insert(id);
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSysmoduleUnloadModule(u16 id)`: removes the id from the loaded
    /// set; unloading a module that is not loaded returns UNLOADED.
    fn hle_cell_sysmodule_unload(&mut self) -> Result<()> {
        if self.gpr[3] > u16::MAX as u64 {
            self.hle_err(CELL_SYSMODULE_ERROR_UNKNOWN);
            return Ok(());
        }
        let id = self.gpr[3] as u16;
        if !Self::sysmodule_slot_ok(id) {
            self.hle_err(CELL_SYSMODULE_ERROR_UNKNOWN);
            return Ok(());
        }
        if !self.hle_sysmodules.remove(&id) {
            self.hle_err(CELL_SYSMODULE_ERROR_UNLOADED);
            return Ok(());
        }
        self.gpr[3] = 0;
        Ok(())
    }

    /// HLE `cellSysmoduleIsLoaded(u16 id)`: CELL_OK when loaded, UNLOADED
    /// otherwise.
    fn hle_cell_sysmodule_is_loaded(&mut self) -> Result<()> {
        if self.gpr[3] > u16::MAX as u64 {
            self.hle_err(CELL_SYSMODULE_ERROR_UNKNOWN);
            return Ok(());
        }
        let id = self.gpr[3] as u16;
        if !Self::sysmodule_slot_ok(id) {
            self.hle_err(CELL_SYSMODULE_ERROR_UNKNOWN);
            return Ok(());
        }
        let code = if self.hle_sysmodules.contains(&id) {
            0
        } else {
            CELL_SYSMODULE_ERROR_UNLOADED
        };
        self.hle_err(code);
        Ok(())
    }

    /// HLE `sys_lwmutex_destroy`: clear the guest mutex structure.
    fn hle_lwmutex_destroy(&mut self) -> Result<()> {
        let lwm = self.gpr[3] as u32 as u64;
        if !self.hle_range_mapped(lwm, 0x18) {
            self.hle_err(CELL_EFAULT);
            return Ok(());
        }
        for off in [0u64, 4, 8, 0xc, 0x10, 0x14] {
            self.memory.write_u32(lwm + off, 0)?;
        }
        self.gpr[3] = 0;
        Ok(())
    }

    /// Execute up to `max_steps` instructions, stopping early when a
    /// process-exit syscall records an exit code. Returns the number executed.
    /// When several PPU threads are ready, a cooperative round-robin time
    /// slice switches between them; a thread exit or create also switches.
    pub fn run(&mut self, max_steps: u64) -> Result<u64> {
        let mut done = 0u64;
        while done < max_steps && !self.lv2.exited() {
            if self.switch_requested
                || (self.threads.len() > 1 && self.thread_steps >= THREAD_QUANTUM)
            {
                self.schedule_next()?;
            }
            self.step()?;
            self.thread_steps += 1;
            done += 1;
        }
        Ok(done)
    }

    /// Execute one instruction at `pc`.
    pub fn step(&mut self) -> Result<()> {
        // Returning from a PPU thread entry function ends that thread.
        if self.pc == THREAD_EXIT_PC {
            let code = self.gpr[3];
            self.exit_current_thread(code);
            self.instructions += 1;
            return Ok(());
        }
        if self.pc % 4 != 0 {
            return Err(Error::Execution(format!(
                "unaligned instruction fetch at PC {:#x}",
                self.pc
            )));
        }
        if let Some(index) = self.hle_import_index(self.pc) {
            return self.step_hle_import(index);
        }
        let pc = self.pc;
        let word = self.memory.read_u32(pc)?;
        let next = pc.wrapping_add(4);
        let op = word >> 26;
        let mut new_pc = next;
        match op {
            2 => self.trap_d(word, pc, "tdi", true)?,
            3 => self.trap_d(word, pc, "twi", false)?,
            4 => self.op_vmx(word, pc)?,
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
                if nr == 41 {
                    // sys_ppu_thread_exit: ends this thread only.
                    self.exit_current_thread(args[0]);
                    self.gpr[3] = 0;
                } else if nr == 48 {
                    // sys_ppu_thread_get_priority: know every live thread.
                    self.lv2_ppu_thread_get_priority()?;
                } else if nr == 92 {
                    // sys_semaphore_wait: block cooperatively when empty.
                    self.lv2_semaphore_wait(args[0] as u32, args[1])?;
                } else if nr == 94 {
                    // sys_semaphore_post: wake blocked waiters after posting.
                    let ret = self.lv2.syscall(&mut self.memory, nr, &args)?;
                    self.gpr[3] = ret;
                    if ret == 0 {
                        self.wake_semaphore_waiters(args[0] as u32);
                    }
                } else {
                    let ret = self.lv2.syscall(&mut self.memory, nr, &args)?;
                    self.gpr[3] = ret;
                }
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
            59 => self.op_fps(word, pc)?,
            62 => self.op_std(word, pc)?,
            63 => self.op_fp(word, pc)?,
            _ => {
                return Err(Error::Unsupported(format!(
                    "unsupported instruction {word:#010x} at PC {pc:#x} (primary opcode {op})"
                )));
            }
        }
        // A blocked syscall stays at its `sc` so it is retried after wake-up.
        if self.threads[self.current_thread].status == PpuThreadStatus::Blocked {
            new_pc = pc;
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
                    SPR_VRSAVE => u64::from(self.vrsave),
                    SPR_TB => self.lv2.time_base(),
                    SPR_TBU => self.lv2.time_base() >> 32,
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
                    SPR_VRSAVE => self.vrsave = rs_val as u32,
                    _ => {
                        return Err(Error::Unsupported(format!(
                            "mtspr at PC {pc:#x}: SPR {spr} is not implemented"
                        )));
                    }
                }
            }
            371 => {
                // mftb RT,TBR (TBR 268 = TB, 269 = TBU).
                let tbr = ((word >> 16) & 0x1f) | (((word >> 11) & 0x1f) << 5);
                let tb = self.lv2.time_base();
                self.gpr[rt] = match tbr {
                    SPR_TB => tb,
                    SPR_TBU => tb >> 32,
                    _ => {
                        return Err(Error::Unsupported(format!(
                            "mftb at PC {pc:#x}: time base register {tbr} is not implemented"
                        )));
                    }
                };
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
            20 => {
                // lwarx RT,RA,RB,EH (word reservation load).
                if rc {
                    return Err(Error::Unsupported(format!(
                        "lwarx with EH=1 ({word:#010x}) at PC {pc:#x} is not implemented"
                    )));
                }
                let ea = self.ea(ra, rb_val);
                let value = self.memory.read_u32(ea)? as u64;
                self.reservation = Some(ea);
                self.gpr[rt] = value;
            }
            150 => {
                // stwcx. RS,RA,RB: store if the word reservation matches and
                // set CR0[EQ] to the result (single-threaded emulation).
                let ea = self.ea(ra, rb_val);
                let success = self.reservation == Some(ea);
                self.reservation = None;
                if success {
                    self.memory.write_u32(ea, rs_val as u32)?;
                }
                let so = u32::from((self.xer & XER_SO) != 0);
                self.set_cr_field(0, (u32::from(success) << 1) | so);
            }
            84 | 214 => {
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
            7 | 39 | 71 | 135 | 167 | 199 => {
                // lvebx/lvehx/lvewx and stvebx/stvehx/stvewx: access one
                // element of a vector register selected by EA[28:31].
                let is_store = xo >= 135;
                let size: usize = match xo {
                    7 | 135 => 1,
                    39 | 167 => 2,
                    _ => 4,
                };
                let ea = self.ea(ra, rb_val) & !(size as u64 - 1);
                let off = (ea & 0xf) as usize;
                if is_store {
                    let bytes = self.vreg[rt].to_be_bytes();
                    self.memory.write_bytes(ea, &bytes[off..off + size])?;
                } else {
                    let data = self.memory.read_bytes(ea, size)?;
                    let mut bytes = self.vreg[rt].to_be_bytes();
                    bytes[off..off + size].copy_from_slice(&data);
                    self.vreg[rt] = u128::from_be_bytes(bytes);
                }
            }
            103 | 359 => {
                // lvx / lvxl: EA[60:63] is ignored (16-byte aligned).
                let ea = self.ea(ra, rb_val) & !0xf;
                self.vreg[rt] = Self::read_vector(&self.memory, ea)?;
            }
            231 | 487 => {
                // stvx / stvxl: EA[60:63] is ignored (16-byte aligned).
                let ea = self.ea(ra, rb_val) & !0xf;
                Self::write_vector(&mut self.memory, ea, self.vreg[rt])?;
            }
            6 | 38 => {
                // lvsl / lvsr: permutation control for unaligned vector access.
                let sh = (self.ea(ra, rb_val) & 0xf) as u8;
                let mut out = [0u8; 16];
                for (i, b) in out.iter_mut().enumerate() {
                    *b = if xo == 6 {
                        i as u8 + sh
                    } else {
                        16 - sh + i as u8
                    };
                }
                self.vreg[rt] = u128::from_be_bytes(out);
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

    // ----- opcode 4 (VMX/AltiVec) -----------------------------------------

    fn read_vector(memory: &Memory, ea: u64) -> Result<u128> {
        let bytes = memory.read_bytes(ea, 16)?;
        let arr: [u8; 16] = bytes.try_into().expect("read_bytes returned 16 bytes");
        Ok(u128::from_be_bytes(arr))
    }

    fn write_vector(memory: &mut Memory, ea: u64, value: u128) -> Result<()> {
        memory.write_bytes(ea, &value.to_be_bytes())
    }

    /// VMX/AltiVec instructions. Implemented: integer add/sub (modulo and
    /// saturating), logical, compare, splat, min/max, merge/pack, shifts and
    /// rotates, byte permute (`vperm`/`vsel`/`vsldoi`), single-precision
    /// vector FP add/sub/max/min/compare/multiply-add, and `mfvscr`/
    /// `mtvscr`. FP estimates and conversions fail loudly.
    fn op_vmx(&mut self, word: u32, pc: u64) -> Result<()> {
        let vd = ((word >> 21) & 31) as usize;
        let va = ((word >> 16) & 31) as usize;
        let vb = ((word >> 11) & 31) as usize;

        // VA-form instructions: bits 26..=31 hold the 6-bit opcode and bits
        // 21..=25 hold the VRC register (or SH for vsldoi).
        let xo6 = word & 0x3f;
        match xo6 {
            42 => {
                // vsel vD,vA,vB,vC: vC=1 selects vB, vC=0 selects vA.
                let vc = ((word >> 6) & 31) as usize;
                self.vreg[vd] = (self.vreg[vb] & self.vreg[vc])
                    | (self.vreg[va] & !self.vreg[vc]);
                return Ok(());
            }
            43 => {
                // vperm vD,vA,vB,vC: concatenate vA||vB, select with vC.
                let vc = ((word >> 6) & 31) as usize;
                let a = self.vreg[va].to_be_bytes();
                let b = self.vreg[vb].to_be_bytes();
                let c = self.vreg[vc].to_be_bytes();
                let mut out = [0u8; 16];
                for i in 0..16 {
                    let idx = (c[i] & 0x1f) as usize;
                    out[i] = if idx < 16 { a[idx] } else { b[idx - 16] };
                }
                self.vreg[vd] = u128::from_be_bytes(out);
                return Ok(());
            }
            44 => {
                // vsldoi vD,vA,vB,SH: shift vA||vB left by SH bytes.
                let sh = ((word >> 6) & 0xf) as usize;
                let a = self.vreg[va].to_be_bytes();
                let b = self.vreg[vb].to_be_bytes();
                let mut out = [0u8; 16];
                for (i, byte) in out.iter_mut().enumerate() {
                    *byte = if i + sh < 16 { a[i + sh] } else { b[i + sh - 16] };
                }
                self.vreg[vd] = u128::from_be_bytes(out);
                return Ok(());
            }
            46 => {
                // vmaddfp vD,vA,vC,vB: vD = vA*vC + vB.
                let rc = ((word >> 6) & 31) as usize;
                let a = self.vreg[va].to_be_bytes();
                let c = self.vreg[rc].to_be_bytes();
                let b = self.vreg[vb].to_be_bytes();
                let mut out = [0u8; 16];
                for i in 0..4 {
                    let x = f32::from_bits(u32::from_be_bytes(a[i * 4..i * 4 + 4].try_into().unwrap()));
                    let y = f32::from_bits(u32::from_be_bytes(c[i * 4..i * 4 + 4].try_into().unwrap()));
                    let z = f32::from_bits(u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()));
                    out[i * 4..i * 4 + 4].copy_from_slice(&x.mul_add(y, z).to_bits().to_be_bytes());
                }
                self.vreg[vd] = u128::from_be_bytes(out);
                return Ok(());
            }
            47 => {
                // vnmsubfp vD,vA,vC,vB: vD = -(vA*vC - vB).
                let rc = ((word >> 6) & 31) as usize;
                let a = self.vreg[va].to_be_bytes();
                let c = self.vreg[rc].to_be_bytes();
                let b = self.vreg[vb].to_be_bytes();
                let mut out = [0u8; 16];
                for i in 0..4 {
                    let x = f32::from_bits(u32::from_be_bytes(a[i * 4..i * 4 + 4].try_into().unwrap()));
                    let y = f32::from_bits(u32::from_be_bytes(c[i * 4..i * 4 + 4].try_into().unwrap()));
                    let z = f32::from_bits(u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()));
                    out[i * 4..i * 4 + 4]
                        .copy_from_slice(&(-x.mul_add(y, -z)).to_bits().to_be_bytes());
                }
                self.vreg[vd] = u128::from_be_bytes(out);
                return Ok(());
            }
            _ => {}
        }

        let xo = word & 0x7ff;
        // VXR-form compares keep a record bit in bit 10 (0x400).
        let cmp_base = xo & 0x3ff;
        let cmp_rc = (xo & 0x400) != 0;
        let cmp_result = match cmp_base {
            6 => {
                let a = self.vreg[va].to_be_bytes();
                let b = self.vreg[vb].to_be_bytes();
                let mut out = [0u8; 16];
                for i in 0..16 {
                    out[i] = if a[i] == b[i] { 0xff } else { 0 };
                }
                Some(u128::from_be_bytes(out))
            }
            70 => {
                let a = self.vreg[va].to_be_bytes();
                let b = self.vreg[vb].to_be_bytes();
                let mut out = [0u8; 16];
                for i in 0..8 {
                    let x = u16::from_be_bytes(a[i * 2..i * 2 + 2].try_into().unwrap());
                    let y = u16::from_be_bytes(b[i * 2..i * 2 + 2].try_into().unwrap());
                    let r: u16 = if x == y { 0xffff } else { 0 };
                    out[i * 2..i * 2 + 2].copy_from_slice(&r.to_be_bytes());
                }
                Some(u128::from_be_bytes(out))
            }
            134 => {
                let a = self.vreg[va].to_be_bytes();
                let b = self.vreg[vb].to_be_bytes();
                let mut out = [0u8; 16];
                for i in 0..4 {
                    let x = u32::from_be_bytes(a[i * 4..i * 4 + 4].try_into().unwrap());
                    let y = u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
                    let r: u32 = if x == y { 0xffff_ffff } else { 0 };
                    out[i * 4..i * 4 + 4].copy_from_slice(&r.to_be_bytes());
                }
                Some(u128::from_be_bytes(out))
            }
            518 => Some(vmx_b(self.vreg[va], self.vreg[vb], |x, y| {
                u8::from(x > y) * 0xff
            })),
            582 => Some(vmx_h(self.vreg[va], self.vreg[vb], |x, y| {
                u16::from(x > y) * 0xffff
            })),
            646 => Some(vmx_map_w(self.vreg[va], self.vreg[vb], |x, y| {
                if x > y { 0xffff_ffff } else { 0 }
            })),
            774 => Some(vmx_b(self.vreg[va], self.vreg[vb], |x, y| {
                u8::from(x as i8 > y as i8) * 0xff
            })),
            838 => Some(vmx_h(self.vreg[va], self.vreg[vb], |x, y| {
                u16::from(x as i16 > y as i16) * 0xffff
            })),
            902 => Some(vmx_map_w(self.vreg[va], self.vreg[vb], |x, y| {
                if x as i32 > y as i32 { 0xffff_ffff } else { 0 }
            })),
            _ => None,
        };
        if let Some(result) = cmp_result {
            if cmp_rc {
                let bytes = result.to_be_bytes();
                let all_true = bytes.iter().all(|&b| b == 0xff);
                let all_false = bytes.iter().all(|&b| b == 0);
                let cr6 = if all_true {
                    0b1000
                } else if all_false {
                    0b0010
                } else {
                    0
                };
                self.set_cr_field(6, cr6);
            }
            self.vreg[vd] = result;
            return Ok(());
        }

        let mut sat = false;
        match xo {
            0 => self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], u8::wrapping_add),
            64 => self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], u16::wrapping_add),
            128 => {
                self.vreg[vd] = vmx_map_w(self.vreg[va], self.vreg[vb], u32::wrapping_add)
            }
            1024 => self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], u8::wrapping_sub),
            1088 => self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], u16::wrapping_sub),
            1152 => {
                self.vreg[vd] = vmx_map_w(self.vreg[va], self.vreg[vb], u32::wrapping_sub)
            }
            512 => {
                // vaddubs
                self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], |x, y| {
                    let s = x as u16 + y as u16;
                    if s > 0xff {
                        sat = true;
                        0xff
                    } else {
                        s as u8
                    }
                });
            }
            576 => {
                // vadduhs
                self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], |x, y| {
                    let s = x as u32 + y as u32;
                    if s > 0xffff {
                        sat = true;
                        0xffff
                    } else {
                        s as u16
                    }
                });
            }
            640 => {
                // vadduws
                self.vreg[vd] = vmx_map_w(self.vreg[va], self.vreg[vb], |x, y| {
                    let s = x as u64 + y as u64;
                    if s > 0xffff_ffff {
                        sat = true;
                        0xffff_ffff
                    } else {
                        s as u32
                    }
                });
            }
            768 => {
                // vaddsbs
                self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], |x, y| {
                    let s = x as i8 as i16 + y as i8 as i16;
                    if s > 127 {
                        sat = true;
                        127u8
                    } else if s < -128 {
                        sat = true;
                        0x80
                    } else {
                        s as i8 as u8
                    }
                });
            }
            832 => {
                // vaddshs
                self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], |x, y| {
                    let s = x as i16 as i32 + y as i16 as i32;
                    if s > i16::MAX as i32 {
                        sat = true;
                        i16::MAX as u16
                    } else if s < i16::MIN as i32 {
                        sat = true;
                        i16::MIN as u16
                    } else {
                        s as i16 as u16
                    }
                });
            }
            896 => {
                // vaddsws
                self.vreg[vd] = vmx_map_w(self.vreg[va], self.vreg[vb], |x, y| {
                    let s = x as i32 as i64 + y as i32 as i64;
                    if s > i32::MAX as i64 {
                        sat = true;
                        i32::MAX as u32
                    } else if s < i32::MIN as i64 {
                        sat = true;
                        i32::MIN as u32
                    } else {
                        s as i32 as u32
                    }
                });
            }
            1536 => {
                // vsububs
                self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], |x, y| {
                    if x < y {
                        sat = true;
                        0
                    } else {
                        x - y
                    }
                });
            }
            1600 => {
                // vsubuhs
                self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], |x, y| {
                    if x < y {
                        sat = true;
                        0
                    } else {
                        x - y
                    }
                });
            }
            1664 => {
                // vsubuws
                self.vreg[vd] = vmx_map_w(self.vreg[va], self.vreg[vb], |x, y| {
                    if x < y {
                        sat = true;
                        0
                    } else {
                        x - y
                    }
                });
            }
            1792 => {
                // vsubsbs
                self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], |x, y| {
                    let d = x as i8 as i16 - y as i8 as i16;
                    if d > 127 {
                        sat = true;
                        127u8
                    } else if d < -128 {
                        sat = true;
                        0x80
                    } else {
                        d as i8 as u8
                    }
                });
            }
            1856 => {
                // vsubshs
                self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], |x, y| {
                    let d = x as i16 as i32 - y as i16 as i32;
                    if d > i16::MAX as i32 {
                        sat = true;
                        i16::MAX as u16
                    } else if d < i16::MIN as i32 {
                        sat = true;
                        i16::MIN as u16
                    } else {
                        d as i16 as u16
                    }
                });
            }
            1920 => {
                // vsubsws
                self.vreg[vd] = vmx_map_w(self.vreg[va], self.vreg[vb], |x, y| {
                    let d = x as i32 as i64 - y as i32 as i64;
                    if d > i32::MAX as i64 {
                        sat = true;
                        i32::MAX as u32
                    } else if d < i32::MIN as i64 {
                        sat = true;
                        i32::MIN as u32
                    } else {
                        d as i32 as u32
                    }
                });
            }
            1028 => self.vreg[vd] = self.vreg[va] & self.vreg[vb],
            1092 => self.vreg[vd] = self.vreg[va] & !self.vreg[vb],
            1156 => self.vreg[vd] = self.vreg[va] | self.vreg[vb],
            1220 => self.vreg[vd] = self.vreg[va] ^ self.vreg[vb],
            1284 => self.vreg[vd] = !(self.vreg[va] | self.vreg[vb]),
            12 | 76 | 140 => {
                // vmrghb / vmrghh / vmrghw
                let a = self.vreg[va].to_be_bytes();
                let b = self.vreg[vb].to_be_bytes();
                let width = match xo {
                    12 => 1,
                    76 => 2,
                    _ => 4,
                };
                let mut out = [0u8; 16];
                let half = 8 / width;
                for i in 0..half {
                    let src = i * width;
                    let dst = i * 2 * width;
                    out[dst..dst + width].copy_from_slice(&a[src..src + width]);
                    out[dst + width..dst + 2 * width]
                        .copy_from_slice(&b[src..src + width]);
                }
                self.vreg[vd] = u128::from_be_bytes(out);
            }
            268 | 332 | 396 => {
                // vmrglb / vmrglh / vmrglw
                let a = self.vreg[va].to_be_bytes();
                let b = self.vreg[vb].to_be_bytes();
                let width = match xo {
                    268 => 1,
                    332 => 2,
                    _ => 4,
                };
                let mut out = [0u8; 16];
                let half = 8 / width;
                for i in 0..half {
                    let src = 8 + i * width;
                    let dst = i * 2 * width;
                    out[dst..dst + width].copy_from_slice(&a[src..src + width]);
                    out[dst + width..dst + 2 * width]
                        .copy_from_slice(&b[src..src + width]);
                }
                self.vreg[vd] = u128::from_be_bytes(out);
            }
            14 | 78 => {
                // vpkuhum / vpkuwum
                let a = self.vreg[va].to_be_bytes();
                let b = self.vreg[vb].to_be_bytes();
                let width = if xo == 14 { 2 } else { 4 };
                let count = 16 / width;
                let mut out = [0u8; 16];
                for i in 0..count {
                    out[i * width] = a[i * 2 * width];
                    out[(count + i) * width] = b[i * 2 * width];
                }
                self.vreg[vd] = u128::from_be_bytes(out);
            }
            524 | 588 | 652 => {
                // vspltb / vsplth / vspltw: UIMM is in the VA field, source VBR.
                let uimm = ((word >> 16) & 31) as usize;
                let src = (word >> 11) & 31;
                let v = self.vreg[src as usize].to_be_bytes();
                let mut out = [0u8; 16];
                match xo {
                    524 => {
                        let x = v[uimm & 15];
                        out.fill(x);
                    }
                    588 => {
                        let off = (uimm & 7) * 2;
                        let x = &v[off..off + 2];
                        for chunk in out.chunks_mut(2) {
                            chunk.copy_from_slice(x);
                        }
                    }
                    _ => {
                        let off = (uimm & 3) * 4;
                        let x = &v[off..off + 4];
                        for chunk in out.chunks_mut(4) {
                            chunk.copy_from_slice(x);
                        }
                    }
                }
                self.vreg[vd] = u128::from_be_bytes(out);
            }
            780 | 844 | 908 => {
                // vspltisb / vspltish / vspltisw: signed 5-bit immediate in VA.
                let raw = ((word >> 16) & 31) as i32;
                let simm = (raw << 27) >> 27;
                let bytes = match xo {
                    780 => [simm as i8 as u8; 16],
                    844 => {
                        let mut out = [0u8; 16];
                        let x = (simm as i16 as u16).to_be_bytes();
                        for chunk in out.chunks_mut(2) {
                            chunk.copy_from_slice(&x);
                        }
                        out
                    }
                    _ => {
                        let mut out = [0u8; 16];
                        let x = (simm as u32).to_be_bytes();
                        for chunk in out.chunks_mut(4) {
                            chunk.copy_from_slice(&x);
                        }
                        out
                    }
                };
                self.vreg[vd] = u128::from_be_bytes(bytes);
            }
            2 => self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], u8::max),
            66 => self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], u16::max),
            130 => self.vreg[vd] = vmx_map_w(self.vreg[va], self.vreg[vb], u32::max),
            514 => self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], u8::min),
            578 => self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], u16::min),
            642 => self.vreg[vd] = vmx_map_w(self.vreg[va], self.vreg[vb], u32::min),
            258 => {
                self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], |x, y| {
                    (x as i8).max(y as i8) as u8
                })
            }
            322 => {
                self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], |x, y| {
                    (x as i16).max(y as i16) as u16
                })
            }
            386 => {
                self.vreg[vd] = vmx_map_w(self.vreg[va], self.vreg[vb], |x, y| {
                    (x as i32).max(y as i32) as u32
                })
            }
            770 => {
                self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], |x, y| {
                    (x as i8).min(y as i8) as u8
                })
            }
            834 => {
                self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], |x, y| {
                    (x as i16).min(y as i16) as u16
                })
            }
            898 => {
                self.vreg[vd] = vmx_map_w(self.vreg[va], self.vreg[vb], |x, y| {
                    (x as i32).min(y as i32) as u32
                })
            }
            4 => {
                self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], |x, y| {
                    x.rotate_left((y & 7) as u32)
                })
            }
            68 => {
                self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], |x, y| {
                    x.rotate_left((y & 15) as u32)
                })
            }
            132 => {
                self.vreg[vd] = vmx_map_w(self.vreg[va], self.vreg[vb], |x, y| {
                    x.rotate_left((y & 31) as u32)
                })
            }
            260 => {
                self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], |x, y| {
                    x.wrapping_shl((y & 7) as u32)
                })
            }
            324 => {
                self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], |x, y| {
                    x.wrapping_shl((y & 15) as u32)
                })
            }
            388 => {
                self.vreg[vd] = vmx_map_w(self.vreg[va], self.vreg[vb], |x, y| {
                    x.wrapping_shl(y & 31)
                })
            }
            516 => {
                self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], |x, y| {
                    x.wrapping_shr((y & 7) as u32)
                })
            }
            580 => {
                self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], |x, y| {
                    x.wrapping_shr((y & 15) as u32)
                })
            }
            644 => {
                self.vreg[vd] = vmx_map_w(self.vreg[va], self.vreg[vb], |x, y| {
                    x.wrapping_shr(y & 31)
                })
            }
            452 | 708 => {
                // vsl / vsr: 128-bit vector shift by the low 3 bits of vB.
                let sh = (self.vreg[vb] & 7) as u32;
                self.vreg[vd] = if xo == 452 {
                    self.vreg[va] << sh
                } else {
                    self.vreg[va] >> sh
                };
            }
            1036 | 1100 => {
                // vslo / vsro: byte shift by the low nibble of vB.
                let sh = (self.vreg[vb] & 0xf) as usize;
                let a = self.vreg[va].to_be_bytes();
                let mut out = [0u8; 16];
                if xo == 1036 {
                    for i in 0..16 - sh {
                        out[i] = a[i + sh];
                    }
                } else {
                    for i in sh..16 {
                        out[i] = a[i - sh];
                    }
                }
                self.vreg[vd] = u128::from_be_bytes(out);
            }
            8 => {
                // vmuloub
                self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], |x, y| {
                    x.wrapping_mul(y)
                })
            }
            72 => {
                // vmulouh
                self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], |x, y| {
                    x.wrapping_mul(y)
                })
            }
            520 => {
                // vmuleub
                self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], |x, y| {
                    (x as u16 * y as u16 >> 8) as u8
                })
            }
            584 => {
                // vmuleuh
                self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], |x, y| {
                    (x as u32 * y as u32 >> 16) as u16
                })
            }
            264 => {
                // vmulosb
                self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], |x, y| {
                    (x as i8).wrapping_mul(y as i8) as u8
                })
            }
            328 => {
                // vmulosh
                self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], |x, y| {
                    (x as i16).wrapping_mul(y as i16) as u16
                })
            }
            776 => {
                // vmulesb
                self.vreg[vd] = vmx_b(self.vreg[va], self.vreg[vb], |x, y| {
                    ((x as i8 as i16 * y as i8 as i16) >> 8) as u8
                })
            }
            840 => {
                // vmulesh
                self.vreg[vd] = vmx_h(self.vreg[va], self.vreg[vb], |x, y| {
                    ((x as i16 as i32 * y as i16 as i32) >> 16) as u16
                })
            }
            10 => {
                // vaddfp
                let a = self.vreg[va].to_be_bytes();
                let b = self.vreg[vb].to_be_bytes();
                let mut out = [0u8; 16];
                for i in 0..4 {
                    let x = f32::from_bits(u32::from_be_bytes(a[i * 4..i * 4 + 4].try_into().unwrap()));
                    let y = f32::from_bits(u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()));
                    out[i * 4..i * 4 + 4].copy_from_slice(&(x + y).to_bits().to_be_bytes());
                }
                self.vreg[vd] = u128::from_be_bytes(out);
            }
            74 => {
                // vsubfp
                let a = self.vreg[va].to_be_bytes();
                let b = self.vreg[vb].to_be_bytes();
                let mut out = [0u8; 16];
                for i in 0..4 {
                    let x = f32::from_bits(u32::from_be_bytes(a[i * 4..i * 4 + 4].try_into().unwrap()));
                    let y = f32::from_bits(u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()));
                    out[i * 4..i * 4 + 4].copy_from_slice(&(x - y).to_bits().to_be_bytes());
                }
                self.vreg[vd] = u128::from_be_bytes(out);
            }
            1034 | 1098 => {
                // vmaxfp / vminfp
                let a = self.vreg[va].to_be_bytes();
                let b = self.vreg[vb].to_be_bytes();
                let mut out = [0u8; 16];
                for i in 0..4 {
                    let x = f32::from_bits(u32::from_be_bytes(a[i * 4..i * 4 + 4].try_into().unwrap()));
                    let y = f32::from_bits(u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()));
                    let z = if x.is_nan() {
                        y
                    } else if y.is_nan() {
                        x
                    } else if xo == 1034 {
                        x.max(y)
                    } else {
                        x.min(y)
                    };
                    out[i * 4..i * 4 + 4].copy_from_slice(&z.to_bits().to_be_bytes());
                }
                self.vreg[vd] = u128::from_be_bytes(out);
            }
            198 | 454 | 710 => {
                // vcmpeqfp / vcmpgefp / vcmpgtfp (dot handled below).
                let a = self.vreg[va].to_be_bytes();
                let b = self.vreg[vb].to_be_bytes();
                let mut out = [0u8; 16];
                for i in 0..4 {
                    let x = f32::from_bits(u32::from_be_bytes(a[i * 4..i * 4 + 4].try_into().unwrap()));
                    let y = f32::from_bits(u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()));
                    let r = match xo {
                        198 => x == y,
                        454 => x >= y,
                        _ => x > y,
                    };
                    let w: u32 = if r { 0xffff_ffff } else { 0 };
                    out[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
                }
                let result = u128::from_be_bytes(out);
                self.vreg[vd] = result;
                if cmp_rc {
                    let bytes = result.to_be_bytes();
                    let all_true = bytes.iter().all(|&b| b == 0xff);
                    let all_false = bytes.iter().all(|&b| b == 0);
                    let cr6 = if all_true {
                        0b1000
                    } else if all_false {
                        0b0010
                    } else {
                        0
                    };
                    self.set_cr_field(6, cr6);
                }
            }
            1540 => {
                // mfvscr: VSCR in the last word, upper 96 bits zero.
                self.vreg[vd] = u128::from(self.vscr);
            }
            1604 => {
                // mtvscr
                let v = (self.vreg[vb] & 0xffff_ffff) as u32;
                self.vscr = v & 0x0001_0001;
            }
            266 | 330 | 394 | 458 => {
                let name = match xo {
                    266 => "vrefp",
                    330 => "vrsqrtefp",
                    394 => "vexptefp",
                    _ => "vlogefp",
                };
                return Err(Error::Unsupported(format!(
                    "{name} at PC {pc:#x}: vector floating-point estimate is not implemented"
                )));
            }
            _ => {
                return Err(Error::Unsupported(format!(
                    "unsupported instruction {word:#010x} at PC {pc:#x} (primary opcode 4, extended opcode {xo})"
                )));
            }
        }
        if sat {
            self.vscr |= 1;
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

    // ----- single-precision floating point (opcode 59) ---------------------

    /// Single-precision arithmetic (`fadds`, `fsubs`, `fmuls`, `fdivs`,
    /// `fsqrts`, `fmadds`, `fmsubs`, `fnmadds`, `fnmsubs`): operands and
    /// results are rounded to f32 (nearest-even, like double arithmetic here);
    /// other FPSCR rounding modes fail loudly. `fres`/`frsqrte` are not
    /// implemented.
    fn op_fps(&mut self, word: u32, pc: u64) -> Result<()> {
        let frt = ((word >> 21) & 31) as usize;
        let fra = ((word >> 16) & 31) as usize;
        let frb = ((word >> 11) & 31) as usize;
        let frc = ((word >> 6) & 31) as usize;
        let xo5 = (word >> 1) & 0x1f;
        if (word & 1) != 0 {
            return Err(Error::Unsupported(format!(
                "floating-point instruction {word:#010x} at PC {pc:#x}: Rc=1 (CR1 update) is not implemented"
            )));
        }
        let fa = f64::from_bits(self.fpr[fra]) as f32;
        let fb = f64::from_bits(self.fpr[frb]) as f32;
        let fc = f64::from_bits(self.fpr[frc]) as f32;
        let result = match xo5 {
            21 => {
                self.require_rn0("fadds", pc)?;
                fa + fb
            }
            20 => {
                self.require_rn0("fsubs", pc)?;
                fa - fb
            }
            25 => {
                self.require_rn0("fmuls", pc)?;
                fa * fc
            }
            18 => {
                self.require_rn0("fdivs", pc)?;
                fa / fb
            }
            22 => {
                self.require_rn0("fsqrts", pc)?;
                fb.sqrt()
            }
            29 => {
                self.require_rn0("fmadds", pc)?;
                fa.mul_add(fc, fb)
            }
            28 => {
                self.require_rn0("fmsubs", pc)?;
                fa.mul_add(fc, -fb)
            }
            31 => {
                self.require_rn0("fnmadds", pc)?;
                -fa.mul_add(fc, fb)
            }
            30 => {
                self.require_rn0("fnmsubs", pc)?;
                -fa.mul_add(fc, -fb)
            }
            24 => {
                // fres: single-precision reciprocal estimate.
                self.require_rn0("fres", pc)?;
                1.0f32 / fb
            }
            26 => {
                // frsqrte(s): single-precision reciprocal square-root estimate.
                self.require_rn0("frsqrtes", pc)?;
                1.0f32 / fb.sqrt()
            }
            _ => {
                return Err(Error::Unsupported(format!(
                    "unsupported instruction {word:#010x} at PC {pc:#x} (primary opcode 59, extended opcode {xo5})"
                )));
            }
        };
        self.fpr[frt] = (f64::from(result)).to_bits();
        Ok(())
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
            24 => {
                // fre: double-precision reciprocal estimate.
                self.require_rn0("fre", pc)?;
                self.fpr[frt] = (1.0 / fb).to_bits();
                return Ok(());
            }
            26 => {
                // frsqrte: double-precision reciprocal square-root estimate.
                self.require_rn0("frsqrte", pc)?;
                self.fpr[frt] = (1.0 / fb.sqrt()).to_bits();
                return Ok(());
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
            814 | 815 => {
                // fctid / fctidz: double to signed 64-bit integer.
                let v = f64::from_bits(self.fpr[frb]);
                let rn = if xo10 == 815 {
                    1
                } else {
                    (self.fpscr & 3) as u32
                };
                let res: u64 = if v.is_nan() {
                    0x8000_0000_0000_0000
                } else {
                    let r = match rn {
                        0 => v.round_ties_even(),
                        1 => v.trunc(),
                        2 => v.ceil(),
                        _ => v.floor(),
                    };
                    if r >= 9223372036854775808.0 {
                        i64::MAX as u64
                    } else if r <= -9223372036854775808.0 {
                        i64::MIN as u64
                    } else {
                        (r as i64) as u64
                    }
                };
                self.fpr[frt] = res;
            }
            392 | 456 | 424 | 488 => {
                // frin / frip / friz / frim
                let v = f64::from_bits(self.fpr[frb]);
                let r = match xo10 {
                    392 => v.round_ties_even(),
                    456 => v.ceil(),
                    424 => v.trunc(),
                    _ => v.floor(),
                };
                self.fpr[frt] = r.to_bits();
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
    fn lwarx_and_stwcx_reserve_and_conditionally_store() {
        // lwarx r9,0,r3; stwcx. r4,0,r3; li r4,7; stwcx. r4,0,r3
        let mut cpu = machine_with(&[
            0x7d20_1828, 0x7c80_192d, 0x3880_0007, 0x7c80_192d,
        ]);
        cpu.gpr[3] = 0x10100;
        cpu.gpr[4] = 0xaabb_ccdd;
        cpu.memory.write_u32(0x10100, 0x1122_3344).unwrap();
        cpu.run(2).unwrap();
        assert_eq!(cpu.gpr[9], 0x1122_3344);
        assert_eq!(cpu.memory.read_u32(0x10100).unwrap(), 0xaabb_ccdd);
        assert_eq!(cpu.cr >> 28, 2, "first stwcx. sets CR0[EQ]");
        cpu.run(2).unwrap();
        assert_eq!(cpu.memory.read_u32(0x10100).unwrap(), 0xaabb_ccdd);
        assert_eq!(cpu.cr >> 28, 0, "second stwcx. without reservation fails");
        // A store to another address does not match the reservation.
        let mut cpu = machine_with(&[0x7c80_192d]);
        cpu.gpr[3] = 0x10100;
        cpu.gpr[4] = 1;
        cpu.memory.write_u32(0x10100, 0x55).unwrap();
        cpu.run(1).unwrap();
        assert_eq!(cpu.memory.read_u32(0x10100).unwrap(), 0x55);
        assert_eq!(cpu.cr >> 28, 0);
        // A failed stwcx. still clears the reservation.
        let mut cpu = machine_with(&[0x7d20_1828, 0x7c80_292d, 0x7c80_192d]);
        cpu.gpr[3] = 0x10100;
        cpu.gpr[4] = 0xaabb_ccdd;
        cpu.gpr[5] = 0x10200;
        cpu.memory.write_u32(0x10100, 0x1122_3344).unwrap();
        cpu.run(3).unwrap();
        assert_eq!(cpu.memory.read_u32(0x10100).unwrap(), 0x1122_3344);
        assert_eq!(cpu.cr >> 28, 0);
        // lwarx with EH=1 (Rc bit) fails loudly.
        let mut cpu = machine_with(&[0x7d20_1829]);
        cpu.gpr[3] = 0x10100;
        let err = cpu.step().unwrap_err().to_string();
        assert!(err.contains("lwarx with EH=1"), "{err}");
    }

    #[test]
    fn thread_switch_invalidates_lwarx_reservation() {
        // lwarx r9,0,r3; stwcx. r4,0,r3
        let mut cpu = machine_with(&[0x7d20_1828, 0x7c80_192d]);
        cpu.gpr[3] = 0x10100;
        cpu.gpr[4] = 0xaabb_ccdd;
        cpu.memory.write_u32(0x10100, 0x1122_3344).unwrap();
        cpu.run(1).unwrap();
        assert_eq!(cpu.reservation, Some(0x10100));
        // Add a second PPU thread whose code is `stw r5,0,r3` at 0x10400.
        cpu.memory.write_u32(0x10400, 0x90a3_0000).unwrap();
        let mut state = PpuCpuState::empty();
        state.pc = 0x10400;
        state.gpr[3] = 0x10100;
        state.gpr[5] = 0x55;
        state.lr = THREAD_EXIT_PC;
        cpu.threads.push(PpuThread {
            id: 2,
            priority: 100,
            status: PpuThreadStatus::Ready,
            state,
            exit_code: None,
            blocked_on: None,
        });
        cpu.switch_requested = true;
        cpu.run(1).unwrap();
        assert_eq!(cpu.memory.read_u32(0x10100).unwrap(), 0x55);
        cpu.switch_requested = true;
        cpu.run(1).unwrap();
        assert_eq!(
            cpu.memory.read_u32(0x10100).unwrap(),
            0x55,
            "stwcx. after another thread stored must fail"
        );
        assert_eq!(cpu.cr >> 28, 0, "failed stwcx. clears CR0[EQ]");
    }

    #[test]
    fn single_precision_arithmetic_uses_f32_rounding() {
        let single = |xo: u32, frt: u32, fra: u32, frb: u32, frc: u32| {
            (59 << 26) | (frt << 21) | (fra << 16) | (frb << 11) | (frc << 6) | (xo << 1)
        };
        // fadds f3,f1,f2; fmuls f4,f1,f2; fdivs f5,f1,f2; fsqrts f6,f2;
        // fmadds f7,f1,f2,f2; fmsubs f8,f1,f2,f2; fnmadds f9,f1,f2,f2;
        // fnmsubs f10,f1,f2,f2
        let mut cpu = machine_with(&[
            single(21, 3, 1, 2, 0),
            single(25, 4, 1, 0, 2),
            single(18, 5, 1, 2, 0),
            single(22, 6, 0, 2, 0),
            single(29, 7, 1, 2, 2),
            single(28, 8, 1, 2, 2),
            single(31, 9, 1, 2, 2),
            single(30, 10, 1, 2, 2),
        ]);
        cpu.fpr[1] = 0.1f64.to_bits();
        cpu.fpr[2] = 3.0f64.to_bits();
        cpu.run(8).unwrap();
        let f1 = 0.1f64 as f32;
        let f2 = 3.0f32;
        assert_eq!(f64::from_bits(cpu.fpr[4]), f64::from(f1 * f2));
        assert_eq!(f64::from_bits(cpu.fpr[5]), f64::from(f1 / f2));
        assert_eq!(f64::from_bits(cpu.fpr[6]), f64::from(f2.sqrt()));
        assert_eq!(f64::from_bits(cpu.fpr[7]), f64::from(f1.mul_add(f2, f2)));
        assert_eq!(f64::from_bits(cpu.fpr[8]), f64::from(f1.mul_add(f2, -f2)));
        assert_eq!(f64::from_bits(cpu.fpr[9]), f64::from(-f1.mul_add(f2, f2)));
        assert_eq!(f64::from_bits(cpu.fpr[10]), f64::from(-f1.mul_add(f2, -f2)));
        // f1*f2+f2 is 3.3000002, so fadds f3,f1,f2 must round that sum to f32.
        assert_eq!(f64::from_bits(cpu.fpr[3]), f64::from(f1 + f2));
        assert_ne!(f64::from_bits(cpu.fpr[3]), 0.1f64 + 3.0);

        // The observed instruction at PC 0xb79818: fmuls f12,f0,f0.
        let mut cpu = machine_with(&[0xed80_0032]);
        cpu.fpr[0] = 1.5f64.to_bits();
        cpu.run(1).unwrap();
        assert_eq!(f64::from_bits(cpu.fpr[12]), 2.25);

        // Non-default FPSCR rounding fails loudly for single precision too.
        let mut cpu = machine_with(&[single(21, 3, 1, 2, 0)]);
        cpu.fpscr = 1;
        let err = cpu.step().unwrap_err().to_string();
        assert!(err.contains("rounding mode 1"), "{err}");
        assert!(err.contains("fadds"), "{err}");

        // fres/frsqrtes compute single-precision estimates.
        let mut cpu = machine_with(&[single(24, 3, 0, 1, 0), single(26, 4, 0, 1, 0)]);
        cpu.fpr[1] = 4.0f64.to_bits();
        cpu.run(2).unwrap();
        assert_eq!(f64::from_bits(cpu.fpr[3]), f64::from(0.25f32));
        assert_eq!(f64::from_bits(cpu.fpr[4]), f64::from(0.5f32));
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

    #[test]
    fn vmx_load_store_arithmetic_permute_and_saturation() {
        let lvx = (31 << 26) | (1 << 21) | (4 << 16) | (103 << 1);
        let stvx = (31 << 26) | (2 << 21) | (5 << 16) | (231 << 1);
        let vaddubm = (4 << 26) | (3 << 21) | (1 << 16) | (2 << 11);
        let vaddsws = (4 << 26) | (4 << 21) | (1 << 16) | (2 << 11) | 896;
        let vsldoi = (4 << 26) | (5 << 21) | (1 << 16) | (2 << 11) | (4 << 6) | 44;
        let mut cpu = machine_with(&[lvx, stvx, vaddubm, vaddsws, vsldoi]);
        cpu.gpr[4] = 0x1010f; // low 4 bits are ignored by lvx/stvx
        cpu.gpr[5] = 0x10120;
        let bytes: [u8; 16] = [
            0x7f, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x01,
        ];
        let v2_bytes: [u8; 16] = [
            0, 0, 0, 0x01, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x7f,
        ];
        cpu.memory.write_bytes(0x10100, &bytes).unwrap();
        cpu.step().unwrap();
        assert_eq!(cpu.vreg[1], u128::from_be_bytes(bytes));
        assert_eq!(cpu.gpr[4], 0x1010f, "lvx must not update RA");
        cpu.vreg[2] = u128::from_be_bytes(v2_bytes);
        cpu.step().unwrap();
        assert_eq!(cpu.memory.read_bytes(0x10120, 16).unwrap(), v2_bytes);
        cpu.step().unwrap();
        let expected = [
            0x7f, 0xff, 0xff, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x80,
        ];
        assert_eq!(cpu.vreg[3], u128::from_be_bytes(expected));
        cpu.step().unwrap();
        assert_eq!(
            cpu.vreg[4],
            u128::from_be_bytes([0x7f, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x80])
        );
        assert_ne!(cpu.vscr & 1, 0, "vaddsws sets VSCR[SAT]");
        cpu.step().unwrap();
        assert_eq!(
            cpu.vreg[5],
            u128::from_be_bytes([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x01, 0, 0, 0, 0x01])
        );
        let _ = stvx;
    }

    #[test]
    fn mftb_movespr_and_fctidz_round_truncate() {
        // mftb r3,268 (TB low), mftb r4,269 (TBU), fctidz f3,f2
        let mftb = |rt: u32, tbr: u32| {
            (31 << 26) | (rt << 21) | ((tbr & 31) << 16) | (((tbr >> 5) & 31) << 11) | (371 << 1)
        };
        let fctidz = (63 << 26) | (3 << 21) | (2 << 11) | (815 << 1);
        let mut cpu = machine_with(&[mftb(3, 268), mftb(4, 269), fctidz]);
        cpu.fpr[2] = (-3.75f64).to_bits();
        cpu.run(3).unwrap();
        assert_ne!(cpu.gpr[3], 0);
        assert_eq!(cpu.gpr[4], 0, "time base upper half starts at zero");
        assert_eq!(cpu.fpr[3] as i64, -3);

        // Invalid TBR fails loudly.
        let mut cpu = machine_with(&[mftb(3, 300)]);
        let err = cpu.step().unwrap_err().to_string();
        assert!(err.contains("mftb") && err.contains("300"), "{err}");
    }
}
