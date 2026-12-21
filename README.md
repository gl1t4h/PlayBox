# TomBox — PlayStation 3 port

TomBox began as an Xbox Series X|S compatibility runtime for Windows PCs. This
branch resets that progress record and starts a port to the **PlayStation 3**.

## Status

The Xbox progress record (milestones, progress map, title notes) has been reset
and archived under `docs/xbox/`. The Xbox-era crates remain in the tree for
reference, but they are not part of the PS3 port.

The PS3 port is at the start of the work. What exists now:

| Area | State |
|---|---|
| PS3 disc image reader (UDF 2.50 hybrid + ISO9660 fallback) | implemented, unit-tested, run on the GTA IV PS3 disc |
| PARAM.SFO parser | implemented, unit-tested, run on the GTA IV PS3 disc |
| ELF64 big-endian PowerPC64 parser | implemented, unit-tested (synthetic fixture) |
| PS3 SELF parser and segment decryptor (`tombox_ps3::self_file`) | implemented, unit-tested (synthetic encrypted and zlib-compressed SELF), verified on the GTA IV `EBOOT.BIN` | SCE header, extended header, application info, ELF header/program headers/section headers, segment-info table; metadata-info block decrypted with AES-256-CBC (public APP loader ERK/RIV, key revision `0x0001`, self type 4); metadata headers and encrypted program sections decrypted with AES-128-CTR; zlib-compressed segments inflated; debug SELF (`0x8000`) read as plaintext; other self types or key revisions fail loudly |
| Disc, RAGE and SELF decryption (`tombox_ps3::crypto`, `disc`, `rpf`, `self_file`) | implemented, unit-tested (FIPS-197 and NIST vectors), verified on the GTA IV disc | AES-128/256, CBC, AES-128-CTR and AES-256-CBC in `crypto.rs`; disc sectors decrypted on read with a supplied 16-byte per-disc key (AES-128-CBC, sector-number IV); GTA IV RAGE table-of-contents decryption (16 x AES-256-ECB, public GTA IV key); raw/zlib DEFLATE for compressed RPF entries; SELF metadata and encrypted segments decrypted with the built-in public APP loader key revision `0x0001`. On the GTA IV disc with the public BLUS30127 disc key all 38 `.rpf` packages parse and files extract, and `EBOOT.BIN` SELF metadata plus its 5 encrypted segments decrypt |
| RAGE RPF2/RPF3 package parser (`tombox_ps3::rpf`) | implemented, unit-tested (synthetic fixtures), run on all 38 GTA IV `.rpf` packages | header, table of contents (RAGE-decrypted when tagged), directory tree, data extent checks, uncompressed and compressed (DEFLATE) binary files, `--rpf-extract`; `FileDecryptionTag` archives and RAGE resource entries fail loudly; RPF0/1/4+ unsupported |
| Boot preflight (`ps3-boot`) | implemented; fails loudly without the disc key (2 blockers) and passes on the GTA IV disc with the disc key (all steps Ok) |
| Cell PPE interpreter (big-endian PPC64, integer/FP/VMX subset) | implemented, unit-tested, runs the small test ELF | integer/FP subset plus AltiVec/VMX vector subset (`lvx`/`stvx`/element loads/stores, integer add/sub wrapping/saturating with VSCR[SAT], logical, pack/merge/splat, min/max, rotate/shift, multiply, compares with CR6 dot record, `vperm`/`vsel`/`vsldoi`, vector FP add/sub/max/min/compare, `vmaddfp`/`vnmsubfp`, `mfvscr`/`mtvscr`; vector estimates `vrefp`/`vrsqrtefp`/`vexptefp`/`vlogefp` fail loudly), `mftb` TB/TBU, VRSAVE, `fctid`/`fctidz`, `frin`/`frip`/`friz`/`frim`, exact `fre`/`fres`/`frsqrte`/`frsqrtes`; doubleword atomics and remaining VMX/PPE instructions fail loudly |
| Game execution (`tombox_ps3::exec`) | implemented, unit-tested on synthetic ISO, ELF and SELF images: loads `PS3_GAME/USRDIR/EBOOT.BIN` (plain ELF64 or SELF, plaintext/encrypted/zlib-compressed, `ET_EXEC`) and runs it on the PPE interpreter; the real GTA IV `EBOOT.BIN` payload loads (28,467,200 bytes mapped = `0x1b26000`, including import descriptors and the 1 MiB stack); its PS3 ELFv1 OPD entry resolves to PC `0x10230` / TOC `0x113b270`; with `ps3-run --max-steps 100000000`, execution reaches 70,839,954 instructions: `cellSpursCreateTask` starts the SPU task, the task sets event flag `0x195b400` and blocks in `WAIT_SIGNAL`, `cellSpursEventFlagWait` passes, `sysPrxForUser` `sys_ppu_thread_create` starts a second PPU thread (cooperative round-robin scheduler, own stack and TLS), `sys_fs` `cellFsStat`, `cellFsOpen`, `cellFsLseek` and `cellFsRead` use a minimal VFS (`/` and mounted device roots, with an attached disc image backing `/dev_bdvd`; the real EBOOT path `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` stats, opens from the disc as fd 3, `cellFsLseek(3, 0, SEEK_SET, &pos)` returns position 0, and `cellFsRead` reads from the descriptor offset and advances it), `cellSysutilRegisterCallback` registers the callback slots, `cellGcmSys` `cellGcmInit2_xB70B4AD3` initializes minimal RSX local-memory state (maps `0x301000` bytes at `0xC0000000`, writes `CellGcmContextData` at `0x6E000000` and stores it at `*context`, records `CellGcmConfig`), `cellGcmMapEaIoAddress` records the 208 MiB EA/IO page mapping (nonzero size and 1 MiB-aligned args required; range/EA-unmapped errors return `CELL_EINVAL`; overlapping remap fails loudly), `cellGcmGetConfiguration` returns void (writes the 24-byte big-endian `CellGcmConfig` to the guest pointer when initialized; no-op before init; invalid pointers fail loudly), `cellGcmGetControlRegister` returns the modeled control-register address `0x6E000040` (0 before init), `cellGcmGetLabelAddress` returns the mapped synthetic label slot `0x6E001000 + 0x10*index` (fails loudly before init), `cellVideoOutGetState` writes a modeled 16-byte `CellVideoOutState` (enabled, RGB, default 720p progressive 16:9 at 59.94 Hz before configure; recorded resolutionId/resolved aspect afterwards) and returns 0, `cellVideoOutGetResolution` writes a fixed modeled 4-byte `CellVideoOutResolution` (1280x720 for ID 2) from the RPCS3 table and returns 0, `cellVideoOutGetResolutionAvailability` returns boolean availability (1 only for primary output=0, resolutionId=720, aspect AUTO or 16:9; 0 for secondary and other modes; `UNSUPPORTED_VIDEO_OUT` `0x8002b225` for other videoOut), `cellVideoOutConfigure` validates the 16-byte config in RPCS3 order (null config, zero pitch, illegal resolutionId 0x92/0xa1, unsupported/stereo-disabled mode), records resolutionId/format/pitch and the resolved aspect (4:3 stays 4:3; AUTO or unknown becomes modeled 16:9), sets `requested_vsync=true`, returns 0 and updates the modeled primary state reported by `cellVideoOutGetState` (an unmapped 16-byte config fails loudly; no video backend), `cellGcmSetFlipMode(2)` records `requested_vsync=true` at 70,487,535 instructions, `cellGcmSetDisplayBuffer(0, 0x400000, 0x1400, 0x500, 0x2d0)` records display buffer 0 at 70,516,424 instructions, `cellVideoOutConfigure` then succeeds at 70,516,511 instructions, `cellGcmAddressToOffset(0xc0b08000, 0x40087604)` at 70,575,982 instructions maps the local-memory address to offset `0x00b08000` and returns 0, `cellSpursJobGuardInitialize(0x40087a00, 0x4008c080, 1, 0, 1)` at 70,639,516 instructions validates the job chain and clears/fills the 0x80-byte job guard and returns 0, `cellSpursJobGuardReset(0x4008c080)` at 70,639,533 instructions validates the 128-byte-aligned job guard, restores `ncount0` from `ncount1` and returns 0, `cellSpursRunJobChain(0x40087a00)` at 70,640,213 instructions validates the 0x110-byte job chain (`jmVer=2`, `workloadId=6`), sends the workload signal and wakes up the SPURS at `0x1939b80` (sets `handlerDirty=1` and returns 0; no signal bit is set because no workload state is registered by the model), and execution then stops loudly at 70,839,954 instructions with `unmapped memory write at 0xc0f08080` at PC `0x6fa398` (`std r7,0(r6)`, LR `0xa20174`) because the RSX local-memory address beyond the mapped `0x301000`-byte command buffer at `0xC0000000` is not mapped (not a missing import) |
| PS3 ET_EXEC PRX imports and HLE subset (`imports.rs`, `ppc.rs`) | implemented, unit-tested on synthetic process ELFs and observed on the real GTA IV EBOOT | parses `PT_PROC_PRX_PARAM` (`sys_proc_prx_param` magic `0x1b434cec`) -> libstub records (15 libraries, 194 imports on GTA IV); replaces every stub slot with a `{code, toc}` HLE descriptor at `0x3f000000`/`0x3f010000`; PS3 process-entry registers (argc/argv/envp/envc, main thread id, PT_TLS descriptor, r12 page size); HLE handlers for `sysPrxForUser` (`sys_initialize_tls`, `sys_lwmutex_*`, `sys_time_get_system_time`, `sys_ppu_thread_get_id`, `sys_ppu_thread_create` with OPD entry and per-thread stack/TLS, `sys_ppu_thread_exit`, `_sys_process_atexitspawn`, `_sys_process_at_Exitspawn`), `sys_net_initialize_network_ex`, `cellNetCtlInit`/`Term`/`GetState`, `cellSysmoduleLoadModule`/`UnloadModule`/`IsLoaded`, `cellSysutilRegisterCallback` (4 callback slots; slot >= 4 returns `CELL_SYSUTIL_ERROR_VALUE` `0x8002b102`; callbacks are stored, not invoked), `cellVideoOutGetState` (exported by `cellSysutil`; primary output `videoOut=0`, `deviceIndex=0` writes a modeled 16-byte big-endian `CellVideoOutState`: state enabled 0, colorSpace RGB 1, 6 reserved zero bytes, default resolutionId 720 (2), progressive scan 1, conversion none 0, default aspect 16:9 (2), 2 reserved zero bytes, refresh 59.94 Hz (1); reports the resolutionId and resolved aspect recorded by a successful `cellVideoOutConfigure` for primary device 0 (default 720p 16:9 before configure); returns 0; null state returns `ILLEGAL_PARAMETER` `0x8002b222` before other checks; primary `deviceIndex >= 1` or secondary returns `DEVICE_NOT_FOUND` `0x8002b224`; other `videoOut` returns `UNSUPPORTED_VIDEO_OUT` `0x8002b225`; unmapped 16-byte output fails loudly; high 32 bits ignored; no video backend), `cellVideoOutGetResolution` (exported by `cellSysutil`; `resolutionId` and 4-byte `CellVideoOutResolution` pointer in the low 32 bits of r3/r4, high 32 bits ignored; null pointer returns `ILLEGAL_PARAMETER` `0x8002b222` first; RPCS3 `_IntGetResolutionInfo` IDs write big-endian `u16 width`/`u16 height` and return 0 (720=2 -> 1280x720, 1080=1 -> 1920x1080, 480=4 -> 720x480, 576=5 -> 720x576, 0x0a-0x0d, raw 0x64/0x82/0x83/0x92/0xa1, 3D/dualview 0x81/0x88-0x8b/0x91/0x98-0x9b); unknown IDs return `ILLEGAL_PARAMETER` `0x8002b222` without writing; unmapped 4-byte output for a known ID fails loudly; no video backend), `cellVideoOutGetResolutionAvailability` (exported by `cellSysutil`; low 32 bits of r3-r6 are videoOut, resolutionId, aspect and option, high 32 bits and r7 ignored; valid videoOut returns a boolean in r3 (0 or 1), not an error; primary output=0 returns 1 only for resolutionId 720 (2) with aspect AUTO (0) or modeled 16:9 (2); all other resolution IDs/aspects and secondary output=1 return 0; other videoOut returns `UNSUPPORTED_VIDEO_OUT` `0x8002b225`; option ignored; stereo disabled so 3D/dualview IDs stay 0; no guest memory access; no video backend), `cellVideoOutConfigure` (exported by `cellSysutil`; `videoOut`, 16-byte `CellVideoOutConfiguration` pointer, `option` and `waitForEvent` in the low 32 bits of r3-r6, high 32 bits ignored; checks in RPCS3 order: null config returns `ILLEGAL_PARAMETER` `0x8002b222`, zero pitch `PARAMETER_OUT_OF_RANGE` `0x8002b223`, resolutionId 0x92/0xa1 `ILLEGAL_CONFIGURATION` `0x8002b221`, unknown ID or ID >= 0x81 with stereo disabled `UNSUPPORTED_DISPLAY_MODE` `0x8002b226`; success records resolutionId/format/pitch, resolves aspect (4:3 stays 4:3; AUTO or unknown becomes modeled 16:9), sets `requested_vsync=true` and returns 0; `videoOut`, `option`, `waitForEvent`, format and aspect are not validated and `option` is never dereferenced; `cellVideoOutGetState` then reports the recorded resolutionId and resolved aspect for primary device 0; unmapped 16-byte config fails loudly; no video backend), `cellGcmSys` `cellGcmInit2_xB70B4AD3` (minimal RSX local-memory init for `is_main_memory=0`: maps `4096 + max(cmdSize, 32768)` bytes at `0xC0000000`, writes `CellGcmContextData` `{begin=0xC0001000, end=0xC0007FFC, current=begin, callback=0}` at synthetic `0x6E000000`, initializes big-endian `CellGcmControl` (`put`/`get`/`ref` = `0x1000`/`0x1000`/`0xffffffff`) at `0x6E000040`, maps a zeroed synthetic label page at `0x6E001000` and stores the context pointer at `*context`, records `CellGcmConfig` (local/io address `0xC0000000`, local size from the SDK version, 650/500 MHz) and returns 0; `is_main_memory` nonzero fails loudly, null/misaligned context pointers return `INVALID_VALUE`/`INVALID_ALIGNMENT`, an unmapped pointer fails loudly, and an already-mapped target page or a mapping beyond the 256 MiB memory limit fails loudly before any page is mapped; no RSX device context, FIFO consumer or overflow callback exists and only the command-buffer range of local memory is mapped) and `cellGcmMapEaIoAddress` (RPCS3 `gcmMapEaIoAddress` + `sys_rsx_context_iomap` subset: nonzero `size` and 1 MiB-aligned `ea`/`io`/`size` else `FAILURE` `0x802100ff`; requires GCM init else `FAILURE`; `size <= 512 MiB`, `io + size <= 256 MiB`, EA range inside the 0xC00-page table and fully mapped guest memory else `CELL_EINVAL` `0x80010002`; records 1 MiB EA/IO page entries in 0xC00/0x200 u16 offset tables and returns 0; overlapping/duplicate remap fails loudly before changing state; no guest-visible offset table, address translation or unmap yet) and `cellGcmGetConfiguration` (RPCS3 void getter: when GCM is initialized, writes the 24-byte big-endian `CellGcmConfig` recorded by init to the guest pointer and leaves r3 unchanged; before init it is a no-op even for null/unmapped pointers; after init null, non-4-byte-aligned or unmapped 24-byte output ranges fail loudly with `Execution` because the API has no error return), `cellGcmGetControlRegister` (RPCS3 getter: no arguments; returns 0 before init; after init returns the modeled control-register address `0x6E000040` in r3 with the high 32 bits cleared, where big-endian `CellGcmControl` put/get/ref are initialized to `0x1000`/`0x1000`/`0xffffffff`; no RSX FIFO consumer exists so guest writes change memory only), `cellGcmGetLabelAddress` (RPCS3 getter: u8 index from the low 8 bits of r3; after init returns the synthetic label slot `0x6E001000 + 0x10*index` in r3 zero-extended, so all 256 indices are mapped 16-byte slots of plain writable guest memory; fails loudly before init because no label page is mapped; no RSX consumer reads or writes labels), `cellGcmSetFlipMode` (RPCS3 void setter: low 32 bits of r3 are mode; stores `requested_vsync = (mode == 2)` in a renderer boolean independent of GCM init and clears it for every other mode; high 32 bits ignored; leaves all 64 bits of r3 unchanged; no GCM init check, error return or guest memory access; no RSX backend consumes it), `cellGcmSetDisplayBuffer` (RPCS3 error_code setter: id in low 8 bits of r3, offset/pitch/width/height in low 32 bits of r4-r7; high bits ignored; id > 7 returns `CELL_GCM_ERROR_FAILURE` `0x802100ff`; after init records the four fields in one of eight internal `CellGcmDisplayInfo` slots, raises the display-buffer count to at least id + 1 and returns 0; a valid call before init fails loudly; no guest-visible display-info array or RSX consumer exists), `cellGcmAddressToOffset` (RPCS3 `error_code cellGcmAddressToOffset(u32 address, u32 *offset)`: `address` in the low 32 bits of r3 and output pointer in the low 32 bits of r4, high bits ignored; fails loudly before init because no offset table exists; when `address - local_address` (32-bit wrapping) is below `local_size` returns that local offset; otherwise looks up the 1 MiB EA page `address >> 20` in the 0xC00-entry `ea_to_io` table and returns `(io_page << 20) | (address & 0xFFFFF)` only when `io_page << 20` is below the modeled 256 MiB main-memory size `0x10000000`; an unmapped `0xffff` sentinel, an IO page at or above 256 MiB or an EA page outside the table returns `CELL_GCM_ERROR_FAILURE` `0x802100ff` without writing `*offset` and before any output-pointer check; on success writes the big-endian u32 offset, returns 0; a null or unmapped 4-byte output range on the success path fails loudly; no RSX IO space or consumer exists), `cellSpursJobGuardInitialize` (RPCS3 `error_code cellSpursJobGuardInitialize(CellSpursJobChain *jobChain, CellSpursJobGuard *jobGuard, u32 notifyCount, u8 requestSpuCount, u8 autoReset)`: low 32 bits of r3-r5 are the jobChain pointer, jobGuard pointer and notifyCount, and the low 8 bits of r6/r7 are requestSpuCount and autoReset, high bits ignored; null jobChain or jobGuard returns `CELL_SPURS_JOB_ERROR_NULL_POINTER` `0x80410a11` first, either pointer not 128-byte aligned returns `CELL_SPURS_JOB_ERROR_ALIGN` `0x80410a10`, then the mapped 0x110-byte job chain is checked and `workloadId` at +0x74 >= 32 returns `CELL_SPURS_JOB_ERROR_INVAL` `0x80410a02`; on success the mapped 0x80-byte job guard is zeroed and `ncount0` +0x00 and `ncount1` +0x04 are set to notifyCount, `jobChain` +0x08 to the job chain pointer, `requestSpuCount` +0x10 and `autoReset` +0x20 zero-extended to u32, `zero` +0x30 to 0, and the call returns 0; errors leave the job guard untouched; an unmapped or partially mapped job chain or job guard fails loudly with `Execution` before any write), `cellSpursRunJobChain` (RPCS3 `error_code cellSpursRunJobChain(CellSpursJobChain *jobChain)`: low 32 bits of r3 are the job chain pointer, high bits ignored; null -> `CELL_SPURS_JOB_ERROR_NULL_POINTER` `0x80410a11` first, not 128-byte aligned -> `CELL_SPURS_JOB_ERROR_ALIGN` `0x80410a10`, mapped 0x110-byte job chain required (else loud `Execution`), `workloadId` +0x74 >= 32 -> `CELL_SPURS_JOB_ERROR_INVAL` `0x80410a02`, `jmVer` +0x2d <= 1 -> `CELL_SPURS_JOB_ERROR_PERM` `0x80410a09`; then reads the big-endian u64 `spurs` pointer at +0x78 using the low 32 bits: a null or misaligned pointer returns the WakeUp policy error `0x80410811`/`0x80410810` unchanged, an aligned mapped pointer is required through +0xd70 (else loud `Execution`), performs `cellSpursSendWorkloadSignal` (ignored result: sets bit `0x8000 >> (wid % 16)` in `wklSignal1` +0x70 or `wklSignal2` +0x78 only when the workload is valid for `flags1` +0x74 / `SF1_32_WORKLOADS`, enabled in `wklEnabled` +0xb0, has no exception +0xd6c and is RUNNABLE=2 in `wklState1` +0x80 / `wklState2` +0xd0) and `cellSpursWakeUp` (nonzero exception -> `CELL_SPURS_JOB_ERROR_STAT` `0x80410a0f`, else sets `handlerDirty` +0xd64=1 and returns 0; `handlerWaiting` is left unchanged because no handler thread is modelled); the job-chain writer in the state model does not register workload/state entries and `cellSpursInitializeWithAttribute` zeroes the state bytes, so the real EBOOT has no signal bit set); `imports.rs` also names NIDs `0xe315a0b2` as `cellGcmGetConfiguration`, `0xa547adde` as `cellGcmGetControlRegister`, `0xf80196c1` as `cellGcmGetLabelAddress`, `0x887572d5` as `cellVideoOutGetState`, `0xe558748d` as `cellVideoOutGetResolution`, `0xa322db75` as `cellVideoOutGetResolutionAvailability`, `0x4ae8d215` as `cellGcmSetFlipMode`, `0xa53d12ae` as `cellGcmSetDisplayBuffer` (implemented), `0x0bae8772` as `cellSysutil` `cellVideoOutConfigure` (implemented), `0x21ac3697` as `cellGcmSys` `cellGcmAddressToOffset` (implemented), `0x68aaeba9` as `cellSpurs` `cellSpursJobGuardInitialize` (implemented), `0x00af2519` as `cellSpurs` `cellSpursJobGuardReset` (implemented) and `0xf31731bb` as `cellSpurs` `cellSpursRunJobChain` (implemented), `cellVideoOutSetGamma`, `sys_fs` `cellFsStat` (minimal VFS: `/` mode `IFDIR|0711` size 258 block size 512 uid/gid/time -1; mounted `/dev_bdvd` (block size 2048), `/app_home` (512) and `/dev_flash*` (8192) read-only with uid/gid -1, and `/dev_hdd0` (4096) writable with uid/gid 0, directory size equal to block size; paths below device roots return `CELL_ENOENT` when no backing file exists, unknown devices return `CELL_ENOTMOUNTED`; validates guest pointers and accepts paths up to 1024 bytes (1025 bytes return `CELL_ENAMETOOLONG`) and fills the 52-byte `CellFsStat`; when a disc image is attached (`Ppc64::set_disc_image`, `run_disc_with_key`, `ps3-run --disc`), `/dev_bdvd` files stat with the real size, read-only mode `IFREG|0444` and mount block size 2048; `cellFsOpen` validates `fd` and path, returns `CELL_EISDIR` for `/`, device roots and disc directories, opens `/dev_bdvd` files read-only from the attached disc and writes the next descriptor starting at 3, tracking the file size and initial offset 0; returns `CELL_ENOENT` for missing files or mounts without a backing store, and fails loudly for flags other than `CELL_FS_O_RDONLY = 0` or non-null `arg`/`size`; `cellFsLseek` (NID `0xa397d042`) validates `pos` (`CELL_EFAULT`), descriptor (`CELL_EBADF`), `whence` and resulting offset (`CELL_EINVAL`), supports `SEEK_SET`/`SEEK_CUR`/`SEEK_END` including seeking past EOF, writes the big-endian u64 new position and updates the descriptor offset, leaving both unchanged on errors; `cellFsRead` (NID `0x4d5ff8e2`) reads from the descriptor offset at the attached-disc path, bounds reads at EOF, advances the offset by the bytes read, validates `nread`/`buf`/descriptor (`CELL_EFAULT`/`CELL_EBADF`), zeroes `nread` on buffer/descriptor errors and leaves the offset unchanged), a `cellSpurs` subset (attribute/initialize, job-chain attribute initialize/halt-on-error/create, job-guard initialize/reset, taskset create, event-flag initialize/attach/set/wait/try-wait, task LS-pattern/context-size/generate-LS-pattern and create-task execution on the SPU interpreter) and all 38 public `cellSync` exports (`Mutex`, `Barrier`, `Rwm`, `Queue`, `LFQueue`: guest structure validation, RPCS3 error codes, single-thread operations/getters and LFQueue ANY2ANY low-level reserve/complete push/pop; four hidden `_cellSyncLFQueue...2` NIDs are implemented; blocking waits that would wait and waiter callbacks fail loudly; LFQueue event-queue attach/detach with `num > 0` fails loudly); malformed tables and unimplemented imports fail loudly with library/NID/stub/PC |
| LV2 syscalls (`lv2.rs`) and PPU threads (`ppc.rs`) | subset implemented: cooperative round-robin PPU threads with saved register state and 10,000-instruction time slice; per-thread stack (64 KiB-aligned region at `0x2000_0000`) and TLS block; syscalls pid, process/thread exit (41 ends one thread), thread get priority (48), sleep, time, semaphores (90-94, 114; syscall 92 blocks and 94 wakes waiting threads), `sys_spu_initialize`, memory allocate/free/get user memory size, TTY read/write; lwmutex lock blocks and unlock wakes waiters; every other syscall fails loudly with its number |
| RSX shader translation (`rsx.rs`) and shader precompilation (`shaders.rs`) | implemented subset: CgBinaryProgram vertex (7003) and fragment (7004) microcode to GLSL 330 text files and manifest; unsupported opcodes fail loudly; `.rpf` packages are not scanned |
| Windows launcher (`playbox-launcher`, MSI installer) | implemented, unit-tested; headless flows run on the GTA IV ISO; GUI built; exe and MSI signed with a self-signed certificate |
| SPU interpreter and SPURS task execution (`spu.rs`) | implemented subset, unit-tested, runs the first real SPURS task | integer SPU instruction subset (96 mnemonics, including `shufb`/`selb`, rotate/shift, compare/select, carry arithmetic, `mpyh`/`mpyu`, `gb`/`gbh`/`fsm`/`fsmh`, `cbx`/`chx`/`cwx`/`cdx`, `rotqby*`, direct and indexed local-store loads/stores), 256 KiB local store, 128 registers, MFC channels and DMA (`GET`/`PUT`/`GETLAR`/`PUTLLC`/`PUTLLUC`, tag and atomic status), SPURS syscalls `EXIT`, `YIELD`, `WAIT_SIGNAL`, `POLL`, `RECV_WKL_FLAG`; `cellSpursCreateTask` builds the task from its `TaskInfo` and ELF and runs it until it blocks or exits; unsupported instructions/channels/commands fail loudly |
| RSX GPU backend (command stream and drawing) | not started |
| PRX/NID system-library layer | partial: ET_EXEC import binding + small HLE subset; full PRX/NID libraries and `ET_DYN`/PRX loading not started |
| Audio, input, storage | not started |

**The test disc cannot run yet.** Without a disc key, `ps3-boot` stops at
two blockers on the provided GTA IV disc:

1. `EBOOT.BIN` is not a plaintext PS3 SELF or ELF file. It is encrypted
   retail disc data: sector 0 of the ISO lists the game-data sectors
   `0x69f..0x521840` as encrypted, and `EBOOT.BIN` starts at sector `0x517cba`
   (entropy 7.9998 bits/byte, first bytes `5d 20 2f 86 ...`).
2. All 38 `.rpf` packages (3 top-level: `audio.rpf`, `common.rpf`, `ps3.rpf`;
   35 under `PS3_GAME/USRDIR/ps3/audio/sfx/`) start in the same encrypted
   sector range, so they have no plaintext RPF header.

The disc key is not in the ISO image. `CLAUDE.md` rule 4 allows decryption for
local use but says not to publish decrypted game files on GitHub, so the key
must be supplied: `--dkey <32 hex digits | key file>` on `ps3-boot` /
`ps3-inspect` / `ps3-run` / `playbox-launcher --launch`, or the launcher's Disc key field.
With the public BLUS30127 disc key, `ps3-boot --dkey ...` reads the encrypted
sectors decrypted, opens **all 38 `.rpf` packages** (RAGE tables decrypted;
real trees, compressed files extract; extracted `data/gta4ps3.png` equals the
disc's plaintext `ICON0.PNG`), decrypts the `EBOOT.BIN` **SELF** metadata
(7 section entries, 52 keys) and its 5 AES-128-CTR encrypted segments with the
built-in public APP loader key (key revision `0x0001`), and loads the ELF
payload into PPE memory (28,467,200 bytes mapped = `0x1b26000`, entry
`0x10e6e20`, including import HLE pages and the 1 MiB stack). `ps3-boot` then
reports `RESULT: preflight passed` (exit 0).

The game still does not run. The ELF entry `0x10e6e20` is a PS3 ELFv1 OPD
descriptor; the loader resolves it to code `0x10230` and TOC `0x113b270`,
parses the EBOOT's `PT_PROC_PRX_PARAM` import table (15 libraries, 194
imports), sets up the PS3 process-entry registers and binds the import slots
to HLE descriptors. `ps3-run <eboot> --disc <iso> --dkey <spec> --max-steps 100000000` reaches 70,839,954
instructions (TLS/lwmutex/module/gamma/priority setup, a 208 MiB user memory
allocation, two `cellSpurs` set-up sequences, VMX/lvx code, single-precision
evaluations and FP estimates, `sys_spu_initialize`, job-chain, job-guard and
taskset creation, task LS-pattern and context-size calls,
`cellSpursCreateTask`).
The SPU interpreter runs the created task: it sets event flag `0x195b400`
with `GETLLAR`/`PUTLLC`, `cellSpursEventFlagWait` succeeds, and the task
blocks in the `WAIT_SIGNAL` syscall. `sysPrxForUser` `sys_ppu_thread_create`
then starts a second PPU thread with its own stack and TLS; the cooperative
scheduler blocks it on a semaphore and resumes it when the main thread
posts, and both threads run. With the disc attached (`ps3-run --disc ... --dkey ...`
or `run_disc_with_key`), the EBOOT stats, opens, seeks and reads
`/dev_bdvd/PS3_GAME/USRDIR/common.rpf` from the disc (`cellFsStat` reports
the file, `cellFsOpen` returns fd 3, `cellFsLseek(3, 0, SEEK_SET, &pos)`
returns position 0, `cellFsRead(3, buf, 0x14, &nread)` reads 20 bytes from
the descriptor offset and advances it). `cellSysutilRegisterCallback(0,
0x112ba48, 0x40003b10)` then returns 0 and stores slot 0.
`cellGcmInit2_xB70B4AD3(0x19f4e30, 0x300000, 0, 0, 0)` then returns 0: it
maps the command buffer at `0xC0000000` (`0x301000` bytes = 4 KiB reserved
header plus the `0x300000`-byte command size), writes `CellGcmContextData`
(`begin=0xC0001000`, `end=0xC0007FFC`, `current=begin`, `callback=0`) at
synthetic `0x6E000000` and stores that address at `*context`, and records
`CellGcmConfig` (local/io address `0xC0000000`, local size `0x0F200000` from
SDK `0x210001`, ioSize 0, 650/500 MHz).
`cellGcmMapEaIoAddress(0x40000000, 0, 0x0d000000)` then returns 0: it checks
the nonzero size and 1 MiB alignment of `ea`/`io`/`size`, the 256 MiB main-memory IO limit and
that the 208 MiB EA range at `0x40000000` is mapped, then records the 208
1 MiB page mappings in the internal EA/IO offset tables (IO 0..0xcf to EA
0x400..0x4cf). `cellGcmGetConfiguration(0x7ffefa48)` then returns void: it
writes the 24-byte big-endian `CellGcmConfig` recorded by init (local/io
address `0xC0000000`, local size `0x0F200000`, ioSize 0, 650/500 MHz) to
`0x7ffefa48` and leaves r3 unchanged. `cellGcmGetControlRegister()` then
returns the modeled control-register address `0x6E000040` in r3 (no
arguments; stub `0xe7662c`, HLE PC `0x3f010140`, LR `0xa15fd0`).
`cellGcmGetLabelAddress(0x40)` then returns the mapped label slot
`0x6E001400` in r3 (stub `0xe766ec`, HLE PC `0x3f010158`, LR `0xa16080`).
`cellSysutil` `cellVideoOutGetState(0, 0, 0x7ffefa18)` then returns 0 and
writes the modeled 16-byte `CellVideoOutState` (default 720p 16:9 before configure) to `0x7ffefa18` (stub
`0xe7680c`, HLE PC `0x3f01017c`, LR `0xa16278`; r3=0, r4=0, r5=`0x7ffefa18`,
r6=`0x11d6040`, r7=0). `cellVideoOutGetResolution(2, 0x7ffefa10)` then
returns 0 and writes the modeled 4-byte `CellVideoOutResolution` (1280x720)
to `0x7ffefa10` (stub `0xe768ec`, HLE PC `0x3f010198`, LR `0xa16288`; r3=2,
r4=`0x7ffefa10`, r5=`0x7ffefa18`, r6=`0x11d6040`, r7=0).
`cellVideoOutGetResolutionAvailability(0, 2, 2, 0)` at 70,487,443
instructions returns 1 (the modeled primary 720p 16:9 mode is available).
Execution reaches 70,487,535 instructions at `cellGcmSetFlipMode(2)` (stub
`0xe7658c`, HLE PC `0x3f01012c`, LR `0xa16464`; r3=2 (VSYNC), r4=`0x500`,
r5=`0x2d0`, r6=`0x19f4ebc`, r7=`0x19f4ec0`), which returns void and records
`requested_vsync=true`. Execution reaches 70,516,424 instructions at
`cellGcmSetDisplayBuffer(0, 0x400000, 0x1400, 0x500, 0x2d0)` (stub `0xe7660c`,
HLE PC `0x3f01013c`, LR `0xa1667c`; r3=0 id, r4=`0x400000` offset, r5=`0x1400`
pitch, r6=`0x500` width, r7=`0x2d0` height), which returns 0 and records
display buffer 0 (offset `0x400000`, pitch `0x1400`, width `0x500`, height
`0x2d0`, count 1). Execution reaches 70,516,511 instructions at
`cellVideoOutConfigure(0, 0x7ffefa28, 0, 1)` (stub `0xe7676c`, HLE PC
`0x3f010168`, LR `0xa16718`; r3=0 videoOut, r4=`0x7ffefa28` config pointer,
r5=0 option, r6=1 waitForEvent, r7=`0x2d0`), which no longer stops execution.
Execution continues 59,471 instructions to 70,575,982, where
`cellGcmAddressToOffset(0xc0b08000, 0x40087604)` (NID `0x21ac3697`, stub
`0xe7652c`, HLE PC `0x3f010120`, LR `0xa0a358`; r3=`0xc0b08000` address,
r4=`0x40087604` offset pointer, r5=`0x40087980`, r6=`0x40087980`,
r7=`0x40087940`, r8=`0x40087940`, r9=`0x40087600`, r10=`0x40087980`,
r11=`0x40087600`, r12=`0x3f000240`, r29=`0x400000`) is now accepted: the local
address maps to offset `0x00b08000`, written big-endian to `0x40087604`, and r3
returns 0. Execution continues 63,534 instructions to 70,639,516, where
`cellSpursJobGuardInitialize(0x40087a00, 0x4008c080, 1, 0, 1)` (NID `0x68aaeba9`,
stub `0xe76e8c`, HLE PC `0x3f01024c`, LR `0xa0a774`; r3=`0x40087a00` job chain
pointer, r4=`0x4008c080` job guard pointer, r5=1 notifyCount, r6=0
requestSpuCount, r7=1 autoReset, r8=4, r9=`0x7ffef950`, r10=5, r11=5,
r12=`0x3f000498`, r29=0) is accepted: the job chain `workloadId` is valid, the
0x80-byte job guard at `0x4008c080` is cleared and filled, and r3 returns 0.
Execution continues 17 instructions to 70,639,533, where
`cellSpursJobGuardReset(0x4008c080)` (NID `0x00af2519`, stub `0xe76d2c`, HLE PC
`0x3f010220`, LR `0xa0a72c`; r3=`0x4008c080` job guard pointer,
r4=`0x4008c080`, r5=0, r6=0, r7=1, r8=4, r9=`0x7ffef950`, r10=5, r11=5,
r12=`0x3f000440`, r29=0) is accepted: `ncount0` is restored from `ncount1` and
r3 returns 0. Execution continues 680 instructions to 70,640,213, where
`cellSpursRunJobChain(0x40087a00)` (NID `0xf31731bb`, stub `0xe7710c`, HLE PC
`0x3f01029c`, LR `0xa0a6b0`; r3=`0x40087a00` job chain pointer,
r4=`0x4008c800`, r5=0, r6=0, r7=1, r8=4, r9=`0x10`, r10=5, r11=5,
r12=`0x3f000538`, r29=`0x780`) is accepted: the job chain (`jmVer=2`,
`workloadId=6`) and SPURS pointer `0x1939b80` validate, `handlerDirty` becomes
1 and r3 returns 0 at 70,640,214 instructions (no signal bit is set because
the model registers no workload state, and no handler thread exists).
Execution continues 199,740 instructions to 70,839,954 and stops loudly at PC
`0x6fa398` (`std r7,0(r6)`, word `0xf8e60000`, LR `0xa20174`; r6=`0xc0f08080`
store address, r7=`0x81e9c00000000`) with
`execution error: unmapped memory write at 0xc0f08080`, exit 1: the RSX
local-memory address `0xc0000000 + 0xf08080` lies beyond the `0x301000` bytes
mapped by `cellGcmInit2_xB70B4AD3` at `0xC0000000` (the full `0x0F200000`
local size would exceed the modeled 256 MiB memory limit). This is not a
missing import; no next import NID is involved.
Most filesystem syscalls, LV2 event queues, the remaining PPU thread syscalls
(join/detach), most PRX/NID libraries and the RSX GPU backend are missing, so
GTA IV cannot run yet.

The disc metadata is valid: `PARAM.SFO` reports `Grand Theft Auto IV`
(`BLUS30127`, version 01.01, `BOOTABLE 1`). See `docs/GTA_IV_ANALYSIS.md`.

Even with a real, readable disc, TomBox's Xbox execution model does not apply
to PS3. The Cell PPE is 64-bit big-endian PowerPC (`EM_PPC64`), the SPUs are a
separate ISA, and the GPU is the RSX. The port now has a Cell PPE interpreter,
an LV2 syscall subset, game execution for `ET_EXEC` executables (plain ELF or
SELF with plaintext/encrypted/zlib-compressed segments), ET_EXEC PRX import
binding with a small HLE subset, and a subset RSX shader translator that
writes GLSL 330 text. It still needs the rest of the SPU instruction set,
the full SPURS runtime and most other PRX/NID libraries, LV2 event queues,
most filesystem syscalls and remaining thread syscalls, remaining PPE/VMX instructions and
doubleword atomics, an RSX GPU backend that consumes the translated shaders,
and many more LV2 syscalls; see `docs/ARCHITECTURE.md`.

## First instructions

`ps3-run` loads a plain ELF64 big-endian PowerPC64 (`ET_EXEC`) file or a PS3
SELF file (encrypted segments decrypted, compressed segments inflated) and
runs it on the Cell PPE interpreter. The test ELF
`crates/tombox-ps3/tests/fixtures/ppc64-sum.elf` (17 instructions) computes
1 + 2 + ... + 10, calls a function, stores the results and loops:

```
ps3-run crates/tombox-ps3/tests/fixtures/ppc64-sum.elf --max-steps 200
```

It stops after 200 instructions at PC `0x10034` with `r3 = 0x37` (55) and
`r7 = 7`; memory at `0x10100` holds 55 and at `0x10108` holds 7. `sc` calls
the LV2 syscall subset (`lv2.rs`); unsupported instructions, LV2 syscalls
outside the subset, traps, unmapped memory and privileged instructions fail
loudly with the PC and instruction word.

### Real GTA IV EBOOT trace and import binding

The first 38 instructions of the real `EBOOT.BIN` were traced:

- `0x10230` (entry code from the OPD at `0x10e6e20`) saves its OPD TOC in r2,
  sets up the stack and calls `0x10350`.
- `0x10350` moves the process-entry TLS descriptor to the `sys_initialize_tls`
  arguments and calls the import stub at `0xe7736c` (return address `0x103a8`).
- The trampoline at `0xe7736c` loads slot `0x1093c08` into r12 (it held
  `0xe7736c`, the unresolved stub's own address), stores r2 at `0x28(r1)`,
  loads the two words at `0xe7736c` into r0 (`0x39800000`) and r2
  (`0x658c0109`), executes `mtctr r0; bctr`, and fetches from unmapped
  `0x39800000`. `0x39800000` was not an address: it is the first word
  (`li r12,0`) of the stub code. The full 38-step trace is recorded in
  `docs/GTA_IV_ANALYSIS.md`.
- The slot belongs to `sysPrxForUser` NID `0x744680a2` (`sys_initialize_tls`).

The loader now parses `PT_PROC_PRX_PARAM` (`sys_proc_prx_param` magic
`0x1b434cec`) and its libstub records, replaces each slot with a `{code, toc}`
descriptor pointing at an HLE trap PC, sets the PS3 process-entry registers
(r3-r6 argc/argv/envp/envc, r7 thread id, r8-r10 `PT_TLS` vaddr/filesz/memsz,
r12 `0x100000`), and implements `sys_initialize_tls` (maps the TLS block at
`0x0e000000`, copies the TLS template, zeroes the tail, sets r13 =
`0x0e007000`). Startup HLE handlers also include lwmutex
create/lock/trylock/unlock/destroy, `sys_time_get_system_time`,
`sys_ppu_thread_get_id`, `cellSysmoduleLoadModule`/`UnloadModule`/`IsLoaded`,
`cellVideoOutSetGamma`, and a minimal `cellSpurs` subset
(`_cellSpursAttributeInitialize`, `cellSpursAttributeSetNamePrefix`,
`cellSpursAttributeSetSpuThreadGroupType`,
`cellSpursInitializeWithAttribute`: fills the guest attribute/CellSpurs
structures, without SPU threads, semaphores or event queues); `lwarx`/`stwcx.`
are implemented with a single-thread reservation (`ldarx`/`stdcx.` fail
loudly). LV2 syscalls include 48 (`sys_ppu_thread_get_priority`), 352
(`sys_memory_get_user_memory_size`) and 348/349 `sys_memory_allocate`/`free`
(256 MiB virtual user pool at `0x4000_0000`, 213 MiB total, 1 MiB or 64 KiB
page flags); single-precision arithmetic (opcode 59: `fadds`, `fsubs`,
`fmuls`, `fdivs`, `fsqrts`, `fmadds`, `fmsubs`, `fnmadds`, `fnmsubs`) uses
f32 rounding (`fres`/`frsqrte` fail loudly). Unknown imports fail loudly with
the library, NID, stub address and HLE PC.

## Launcher (Windows)

`playbox-launcher` is the Windows launcher for TomBox. Download the MSI
installer from the GitHub releases page
(<https://github.com/gl1t4h/PlayBox/releases>). It installs for the current
user (no administrator rights), and its "Destination Folder" page lets you
choose the install folder.

1. Press **Browse...** or type the folder that holds your PS3 ISO image, then
   press **Use Folder**. The launcher saves the folder and lists its `.iso`
   files.
2. Choose the ISO in **Game ISO**.
3. Optional: paste the 32-hex-digit disc key (or a path to a `.dkey` / key
   file) into **Disc key (optional)**. With the key, retail PS3 disc sectors
   are decrypted while reading, so the preflight can open RAGE packages and
   decrypt the `EBOOT.BIN` SELF metadata and segments (built-in public APP
   loader key). The key is stored only in your local `launcher.conf`.
4. Choose when shaders compile:
   - **Compile Shaders Now** translates the disc's RSX shaders to GLSL text in
     `%LOCALAPPDATA%\PlayBox\shader-cache` before launch.
   - **Compile shaders on launch** makes **Launch Game** run the shader step
     right before the launch attempt.
5. Press **Launch Game**. If "Compile shaders on launch" is ticked, the
   launcher compiles the shaders first and stops on a shader error. It then
   runs the PS3 boot preflight and, when the preflight passes, loads
   `PS3_GAME/USRDIR/EBOOT.BIN` (decrypting SELF segments and inflating
   compressed segments when needed) and runs it on the Cell PPE interpreter
   with the LV2 syscall subset. The log shows the preflight steps, TTY output, the
   instruction count and the result. In `--launch` mode the exit code is the
   game's exit code (low 8 bits) after a normal game exit, and 1 for every
   other outcome.

**What works and what fails loudly.** See `docs/COMPATIBILITY.md` for the full
list. The short version:

- **Game execution** runs plain ELF64 big-endian `ET_EXEC` executables and
  SELF wrappers around them, including retail SELF files with AES-128-CTR
  encrypted segments and zlib-compressed segments (built-in public APP loader
  key revision `0x0001`). SELF files with another self type or key revision,
  PRX/`ET_DYN` modules, SPU code, unimplemented PRX/NID imports (the error
  names the library, NID, stub and HLE PC) and LV2 syscalls outside the subset
  stop the run with an explicit error. A run also stops at the
  50,000,000-instruction limit (`RunLimitReached`). PPU threads run
  cooperatively on one host thread with a 10,000-instruction time slice;
  there is no RSX drawing, input, audio or storage yet. On the GTA IV
  `EBOOT.BIN` the decrypted ELF payload loads (28,467,200 bytes mapped), the OPD
  entry resolves to PC `0x10230` with TOC `0x113b270`, the 15-library/194-import
  table is bound to HLE descriptors, and `ps3-run --max-steps 100000000`
  reaches 70,839,954 instructions (including VMX/AltiVec code, FP estimates, the `cellSpurs`
  job-chain/job-guard/taskset/event-flag/task set-up and `cellSyncMutexInitialize`).
  The SPU interpreter runs the created SPURS task, which sets event flag
  `0x195b400` and blocks in `WAIT_SIGNAL`; `cellSpursEventFlagWait` passes.
  `sys_ppu_thread_create` then starts a second PPU thread; the main thread and
  the worker block and wake on semaphores. With the disc attached (`--disc`
  for `ps3-run`, and via `run_disc_with_key`), the run calls
  `sys_fs` `cellFsStat`, `cellFsOpen`, `cellFsLseek` and `cellFsRead` for
  `/dev_bdvd/PS3_GAME/USRDIR/common.rpf`; the attached disc reports the real
  file, `cellFsOpen` returns fd 3, `cellFsLseek` returns position 0 and
  `cellFsRead` reads 20 bytes from the descriptor offset and advances it, then
  `cellSysutilRegisterCallback` succeeds, `cellGcmInit2_xB70B4AD3` completes
  the minimal local-memory GCM initialization (maps `0x301000` bytes at
  `0xC0000000`, writes `CellGcmContextData` at `0x6E000000` and stores it at
  `*context`, records `CellGcmConfig`), `cellGcmMapEaIoAddress` records the
  0x0d000000-byte mapping at `0x40000000` to IO 0 and returns 0,
  `cellGcmGetConfiguration` writes the recorded 24-byte config to the guest
  pointer, `cellGcmGetControlRegister` returns the modeled control-register
  address `0x6E000040`, `cellGcmGetLabelAddress(0x40)` returns the label slot
  `0x6E001400`, `cellVideoOutGetState(0, 0, 0x7ffefa18)` returns 0 and writes
  the modeled 16-byte state (default 720p 16:9 before configure),
  `cellVideoOutGetResolution(2, 0x7ffefa10)`
  returns 0 and writes the modeled 4-byte 1280x720 resolution,
  `cellVideoOutGetResolutionAvailability(0, 2, 2, 0)` returns 1 at
  70,487,443 instructions, `cellGcmSetFlipMode(2)` records
  `requested_vsync=true` at 70,487,535 instructions, `cellGcmSetDisplayBuffer`
  records display buffer 0 at 70,516,424 instructions,
  `cellVideoOutConfigure(0, 0x7ffefa28, 0, 1)` at 70,516,511 instructions no
  longer stops execution, `cellGcmAddressToOffset(0xc0b08000, 0x40087604)`
  succeeds at 70,575,982 instructions (writes offset `0x00b08000` and returns
  0), `cellSpursJobGuardInitialize(0x40087a00, 0x4008c080, 1, 0, 1)` succeeds
  at 70,639,516 instructions (clears/fills the 0x80-byte job guard and returns
  0), `cellSpursJobGuardReset(0x4008c080)` succeeds at 70,639,533 instructions
  (restores `ncount0` from `ncount1` and returns 0),
  `cellSpursRunJobChain(0x40087a00)` succeeds at 70,640,213 instructions
  (validates the job chain and SPURS pointer, sets `handlerDirty=1` and returns
  0 at 70,640,214; no workload signal bit is set because the model registers
  no workload state), and the run continues 199,740 instructions to
  70,839,954 where it stops loudly at PC `0x6fa398` (`std r7,0(r6)`) with
  `unmapped memory write at 0xc0f08080`: RSX local memory beyond the mapped
  `0x301000`-byte command buffer is not mapped (not a missing import). The launcher uses the
  50,000,000-step default limit,
  so headless `--launch --dkey ...` stops with `RunLimitReached { steps:
  50000000 }` (PC `0x988c04`, exit 1) before both `cellSpurs` calls.
- **Shader precompilation** scans `EBOOT.BIN` (up to 64 MiB) and loose
  `.vpo`, `.fpo`, `.cgb`, `.sprx`, `.self`, `.elf` and `.bin` files (up to
  16 MiB each) for CgBinaryProgram blobs (vertex profile 7003, fragment
  profile 7004). It translates all of them to GLSL 330, writes one
  `<vp|fp>-<sha256>.glsl` file per distinct program plus `manifest.txt`, and
  writes nothing if any shader uses an unsupported feature (the error names
  the source, program kind and instruction count). `.rpf` packages are not
  scanned yet: the RPF parser exists (`rpf.rs`), but shader precompilation
  does not read package contents yet. A disc with no CgBinaryProgram shader
  fails with an explicit error.
- **Decryption** (`tombox_ps3::crypto`, `disc.rs`, `rpf.rs`, `self_file.rs`):
  retail PS3 images store part of the disc in encrypted 2048-byte sectors
  (AES-128-CBC, IV = sector number, 16-byte per-disc key). Give the key with
  `--dkey` (or the launcher field) and file reads decrypt those sectors. The
  RAGE RPF parser decrypts a tagged table of contents with the public GTA IV
  RAGE cipher (16 x AES-256-ECB per block), inflates compressed entries (raw
  DEFLATE or zlib) and reads uncompressed binary entries. The SELF parser
  decrypts metadata with AES-256-CBC and AES-128-CTR and encrypted segments
  with AES-128-CTR using the built-in public APP loader key revision `0x0001`,
  and inflates zlib-compressed segments; other self types or key revisions
  fail loudly. Archives with a non-zero `FileDecryptionTag` and RAGE resource
  entries fail loudly.
- **RAGE package parser** (`tombox_ps3::rpf`): reads RPF2 (GTA IV) and RPF3
  (GTA IV audio) archives: header, table of contents, directory tree, data
  extent checks and binary files. `ps3-inspect --dkey <key> --rpf <disc-path>`
  lists a package's files; `--rpf-extract <rpf-path> <inner-path> <out>`
  writes one (decompressed) file locally. Tested with synthetic archives and
  with all 38 packages of the GTA IV disc.
- **GTA IV test disc**: without a disc key `EBOOT.BIN` and all 38 `.rpf`
  packages read as ciphertext, so `--launch` reports `PreflightBlocked(2)`,
  `--compile-shaders` fails with "no RSX shader programs found", and
  `--launch --compile-shaders-on-launch` stops with `ShaderCompileFailed`.
  With the public BLUS30127 disc key (`--dkey <32 hex digits>`), the preflight
  opens all 38 `.rpf` packages, decrypts the `EBOOT.BIN` SELF metadata and 5
  encrypted segments with the built-in public APP loader key, and loads the
  ELF payload: all steps are Ok and `ps3-boot` exits 0. `--launch --dkey ...`
  passes preflight, resolves the entry OPD descriptor (`0x10e6e20` -> PC
  `0x10230`, r2/TOC `0x113b270`), binds the import table and stops at the
  launcher's 50,000,000-instruction limit (`RunLimitReached { steps: 50000000 }`,
  PC `0x988c04`, exit 1). With   `ps3-run --max-steps 100000000`, execution reaches
  70,839,954 instructions; the SPU task sets event flag `0x195b400` and blocks
  in `WAIT_SIGNAL`, `sys_ppu_thread_create` starts a second PPU thread, then
  `sys_fs` `cellFsStat`, `cellFsOpen`, `cellFsLseek` and `cellFsRead` handle
  `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` from the attached disc (`cellFsOpen`
  returns fd 3, `cellFsLseek` returns position 0, `cellFsRead` reads 20 bytes
  from the descriptor offset and advances it), `cellSysutilRegisterCallback`
  succeeds,   `cellGcmInit2_xB70B4AD3` completes the minimal local-memory GCM
  initialization, `cellGcmMapEaIoAddress` records the 208 MiB EA/IO page
  mapping and returns 0, `cellGcmGetConfiguration` writes the recorded
  24-byte config to the guest pointer, `cellGcmGetControlRegister` returns
  `0x6E000040`, `cellGcmGetLabelAddress(0x40)` returns `0x6E001400`,
  `cellVideoOutGetState(0, 0, 0x7ffefa18)` returns 0 and writes the modeled
  16-byte state, `cellVideoOutGetResolution(2, 0x7ffefa10)` returns 0 and
  writes the modeled 4-byte 1280x720 resolution,
  `cellVideoOutGetResolutionAvailability(0, 2, 2, 0)` returns 1,
  `cellGcmSetFlipMode(2)` records `requested_vsync=true` at 70,487,535
  instructions, `cellGcmSetDisplayBuffer(0, 0x400000, 0x1400, 0x500, 0x2d0)`
  records display buffer 0 at 70,516,424 instructions, `cellVideoOutConfigure`
  is accepted at 70,516,511 instructions, `cellGcmAddressToOffset(0xc0b08000,
  0x40087604)` succeeds at 70,575,982 instructions (writes offset `0x00b08000`
  and returns 0), `cellSpursJobGuardInitialize(0x40087a00, 0x4008c080, 1, 0, 1)`
  succeeds at 70,639,516 instructions, `cellSpursJobGuardReset(0x4008c080)`
  succeeds at 70,639,533 instructions, `cellSpursRunJobChain(0x40087a00)`
  succeeds at 70,640,213 instructions (returns 0 at 70,640,214, setting
  `handlerDirty=1`; no signal bit is set because no workload state is
  registered by the model), and execution continues 199,740 instructions
  before failing loudly with `ExecutionFailed` after 70,839,954 instructions
  at PC `0x6fa398` (`std r7,0(r6)`) with `unmapped memory write at
  0xc0f08080` (RSX local memory beyond the mapped `0x301000`-byte command
  buffer; not a missing import), exit 1.
  No PS3 game has run yet; execution is tested
  with synthetic ELF, SELF and ISO images built inside the test suite.

Settings are saved to `%APPDATA%\PlayBox\launcher.conf` (including the optional
disc key). Without `--dkey`, headless `--launch` uses the disc key saved in
`launcher.conf`. Headless modes:

```
playbox-launcher --scan <folder>
playbox-launcher --compile-shaders <iso>
playbox-launcher --launch <iso> [--compile-shaders-on-launch] [--dkey <spec>]
```

## Build

```
cargo build --release -p tombox-ps3
cargo test --release -p tombox-ps3
cargo test --release -p tombox-launcher
```

To build the Windows MSI installer (needs WiX Toolset v6, its UI extension
`wix extension add -g WixToolset.UI.wixext/6.0.2`, and `signtool.exe` from the
Windows SDK):

```
./tools/create-self-signed-cert.sh      # once per PC: create and trust the cert
./tools/build-launcher-msi.sh
```

`tools/build-launcher-msi.sh` builds the release exe, signs the exe, builds
the MSI with WiX and signs the MSI (SHA-256, RFC 3161 timestamp). The MSI is
written to `target/msi/PlayBoxLauncher-0.1.0-x64.msi`. Set
`PLAYBOX_SKIP_SIGN=1` to build unsigned artifacts.

**Signing.** The exe and MSI are signed with a self-signed code-signing
certificate (`CN=PlayBox`, RSA-3072, SHA-256, 3 years). The public certificate
is `installer/playbox-codesign.cer`; the private key stays in the current
user's key store and is never written to the repository.
`tools/create-self-signed-cert.sh` (Git Bash, openssl and the .NET Framework
`csc.exe`, which compiles `tools/CertStoreTool.cs` into a temporary folder)
adds the certificate and private key to `CurrentUser\My` and the public
certificate to `CurrentUser\Root` and `CurrentUser\TrustedPublisher`; Windows
shows a security confirmation dialog for the Root store add. `install` keeps
the existing certificate when it is already installed and trusted; run
`remove` first to replace it. The script also takes `status`, `trust` and
`remove`. `tools/sign-artifact.sh <file>` signs and
verifies artifacts (`PLAYBOX_SIGN_CERT_SUBJECT`, `PLAYBOX_SIGN_CERT_SHA1`,
`PLAYBOX_SIGNTOOL`, `PLAYBOX_TIMESTAMP_URL` override the defaults). On a PC
that does not trust the certificate, Windows shows an unknown publisher;
trust `installer/playbox-codesign.cer` in the current user's Root and
TrustedPublisher stores (or import it with `certmgr.msc`) to show PlayBox as
the publisher.

## Usage

```
ps3-inspect <disc.iso> [--tree] [--sfo] [--eboot] [--all] [--depth N] [--file <path>]
            [--rpf <path>] [--rpf-extract <rpf-path> <inner-path> <out>]
            [--extract <path> <out>] [--dkey <spec>]
ps3-boot <disc.iso> [--dkey <spec>]
ps3-run <elf-or-self-file> [--disc <iso>] [--dkey <spec>] [--max-steps N]
```

`--dkey` takes 32 hexadecimal digits or a path to a key file (16 raw bytes or
32 hex digits). `ps3-inspect` reads the disc filesystem and prints facts;
`--rpf <path>` parses an RPF2/RPF3 package on the disc and lists its files;
`--rpf-extract` and `--extract` write a file locally (decrypted/decompressed).
`ps3-boot` runs the boot preflight and exits non-zero when a required platform
layer is missing. `ps3-run` runs a plain ELF64 PPC64 file or a PS3 SELF file
(decrypting SELF segments when needed) on the Cell PPE interpreter and exits
non-zero when an instruction or system layer is not supported. `--disc <iso>`
attaches an ISO as the guest `/dev_bdvd` mount (`--dkey <spec>` decrypts
encrypted disc sectors) for `sys_fs` `cellFsStat`/`cellFsOpen`/`cellFsLseek`; `--dkey`
requires `--disc`.

Example on the test disc (the key is the public BLUS30127 disc key; decrypted
output goes only to local files, never to this repository):

```
ps3-boot "GTAIV/Grand Theft Auto IV (USA) (En,Fr,De,Es,It).iso" --dkey 80004375BD894862186281CA9305C377
ps3-inspect "GTAIV/Grand Theft Auto IV (USA) (En,Fr,De,Es,It).iso" --dkey 80004375BD894862186281CA9305C377 --rpf PS3_GAME/USRDIR/ps3.rpf
```

## Repository layout

```
crates/tombox-ps3       PS3 port foundation (disc, SFO, ELF, SELF, RPF parser, PPE interpreter, LV2 subset, game execution, RSX shader translator, boot preflight, shader precompile)
crates/tombox-launcher  Windows launcher (game folder, ISO list, shader step, launch, CLI modes)
crates/tombox-pe        Xbox-era PE32+ parser (legacy, not used by the PS3 port)
crates/tombox-cli       Xbox-era pe-inspect (legacy)
crates/tombox-archive   ZIP64 inspector (legacy)
crates/tombox-rpf       Xbox-era RAGE package inspector (legacy)
crates/tombox-viewer    Xbox-era shader test harness (legacy)
crates/tombox-disasm    x86-64 disassembler front end (legacy)
crates/tombox-xshader   Xbox RDNA2 shader translator (legacy)
crates/compat/*         Xbox compatibility DLLs (legacy)
analysis/               Xbox-era fixtures and inspection output (legacy)
docs/                   PS3 port documents
docs/xbox/              archived Xbox progress record and documents
installer/              WiX v6 MSI definition for the launcher
tools/                  MSI build and signing scripts (build-launcher-msi.sh, sign-artifact.sh, create-self-signed-cert.sh, CertStoreTool.cs) and Xbox-era scripts (legacy)
ue/                     Xbox-era Unreal level import plugin (legacy)
```

## Documentation

- `AI_README.md` — handoff guide for the next AI model: paths, workflow, checks, commits and releases
- `docs/ARCHITECTURE.md` — why the Xbox model does not transfer and the PS3 port design
- `docs/PS3_RESEARCH.md` — PS3 platform facts with evidence tags and references
- `docs/COMPATIBILITY.md` — subsystem status matrix
- `docs/TECHNICAL_DEBT.md` — gaps, parser limits and unverified assumptions
- `docs/DEVELOPMENT_LOG.md` — chronological record of work, commands and results
- `docs/DECISIONS.md` — architecture decision records
- `docs/GTA_IV_ANALYSIS.md` — analysis of the first test disc

## Scope and legal

Interoperability research on discs and binaries the user is authorised to
analyse.

- Decryption for local use is allowed (`CLAUDE.md` rule 4); publishing
  decrypted game files on GitHub is not. The tools decrypt only when you
  supply the disc key (or use the public GTA IV RAGE key for RPF tables of
  contents), and extracted files are written only where you ask. Decrypted
  game data is never committed to this repository.
- The SELF parser decrypts SELF metadata and segments only for the published
  APP loader key revision `0x0001`; other self types or key revisions fail
  loudly. SELF signatures and hashes are not verified. The RPF parser does
  not extract RAGE resource entries and refuses archives whose
  `FileDecryptionTag` marks file payloads encrypted.
- Game executables and assets are not distributed with this project.
- Not affiliated with Microsoft, Sony or any game publisher. PlayStation, PS3
  and Xbox are trademarks of their owners.
