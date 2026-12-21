# CLAUDE.md — TomBox PlayStation 3 port

## Mission

Port TomBox to the PlayStation 3. The first test target is the PS3 disc
`Grand Theft Auto IV (USA)` (`BLUS30127`) at
`C:\Users\shyew\Downloads\PlayBox\GTAIV\Grand Theft Auto IV (USA) (En,Fr,De,Es,It).iso`.

TomBox began as an Xbox Series X|S compatibility runtime for Windows x64. That
progress record was reset on 2026-12-18 and archived under `docs/xbox/`. The
Xbox-era crates stay in the tree as legacy reference; they are not part of the
PS3 port.

## Platform facts that drive the design

- PS3 CPU: Cell Broadband Engine. One 64-bit big-endian PowerPC PPE (2 threads)
  and eight SPUs (seven usable, six available to games). The SPU ISA is separate.
- PS3 GPU: RSX (NV47/7800-class), 256 MB GDDR3.
- PS3 executables: SELF wrapper around ELF64 big-endian `EM_PPC64` (21);
  `ET_EXEC` for applications, `ET_DYN` for PRX modules. PRX imports use 32-bit
  NIDs resolved against system libraries.
- PS3 discs: hybrid ISO9660 + UDF 2.50 with a Metadata Partition.
- TomBox's Xbox model (native x86-64 execution, D3D12.x shim) does not apply to
  PS3. PS3 code needs CPU emulation (PPE + SPUs), an RSX GPU backend and a
  PRX/NID system-library layer.

## Non-negotiable rules

1. Evidence over confidence. Tag claims: observed, documented, inferred,
   hypothesis, implemented, compiles, unit-tested, integration-tested, verified.
2. No fake progress. No stubs reported as done, no hardcoded success, no tests
   that only check that the program builds, no silent failure handling.
3. Fail loud. Unsupported features produce an explicit error naming the feature.
4. You are absolutley allowed to decrypt files if needed. Only thing is do not give decrypted files to github users (you can give decrypted items from the launcher)
5. Preserve the user's work. Do not delete legacy code or data without need.
6. Keep game data out of source control.

## Current state (2026-12-19)

- `crates/tombox-ps3`: disc reader (UDF 2.50 + ISO9660), PARAM.SFO, ELF64 PPC64,
  SELF parser/decryptor (`self_file.rs`: metadata AES-256-CBC with the public
  APP loader ERK/RIV, metadata headers and segments AES-128-CTR, zlib
  decompression, debug plaintext SELF), Cell PPE interpreter (`ppc.rs`), LV2
  syscall subset (`lv2.rs`), game execution (`exec.rs`: `EBOOT.BIN` ->
  `run_disc`/`run_disc_with_key`/`run_bytes`),
  RSX CgBinaryProgram parsing and GLSL 330 translation (`rsx.rs`), shader
  precompilation (`shaders.rs`: scans EBOOT.BIN and loose files, writes
  `<vp|fp>-<sha256>.glsl` + `manifest.txt`), AES-128/256, CBC, AES-128-CTR,
  AES-256-CBC and the GTA IV RAGE block cipher (`crypto.rs`), disc-sector
  decryption on read with a supplied per-disc key (`disc.rs`: `DiscKey`,
  `DiscImage::open_with_key`),
  RAGE package parser/reader (`rpf.rs`: RPF2/RPF3 header, table of contents
  with GTA IV RAGE decryption when tagged, directory tree, data extent checks,
  uncompressed and DEFLATE-compressed binary files; `FileDecryptionTag`
  archives and RAGE resource entries fail loudly), PS3 ET_EXEC PRX import
  parsing/binding (`imports.rs`: `PT_PROC_PRX_PARAM` / `sys_proc_prx_param`
  libstub records, NID names, HLE descriptor layout; 15 libraries / 194
  imports on the GTA IV EBOOT; malformed tables fail loudly), fail-loud boot
  preflight. 249 unit tests and 4 integration tests pass.
- `ps3-inspect` (`--dkey`, `--rpf`, `--rpf-extract`, `--extract`, `--eboot`),
  `ps3-boot` (`--dkey`) and `ps3-run` (plain ELF or SELF) binaries.
- `crates/tombox-launcher`: Windows launcher (`playbox-launcher.exe`, eframe
  GUI + headless flags) with a saved game folder, `.iso` list, "Compile
  Shaders Now", "Compile shaders on launch" and "Launch Game". Launch calls
  `tombox_ps3::boot::preflight_with_key` (with the saved or `--dkey` disc
  key), then `tombox_ps3::run_disc_with_key` (passing the key) with the LV2
  subset and reports TTY output, exit code or step limit; shader compilation
  calls `tombox_ps3::shaders::precompile` into
  `%LOCALAPPDATA%\PlayBox\shader-cache`; optional Disc key field / `--dkey`
  flag saved in `launcher.conf`. 11 unit tests. Packaged as a
  per-user MSI with a user-selectable install folder
  (`installer/PlayBoxLauncher.wxs`, `tools/build-launcher-msi.sh`); the exe
  and MSI are signed with a self-signed `CN=PlayBox` certificate
  (`tools/create-self-signed-cert.sh`, `tools/sign-artifact.sh`,
  `installer/playbox-codesign.cer`).
- Cell PPE interpreter: integer, branch, integer load/store, floating-point
  and AltiVec/VMX vector subset for plain ELF64 PPC64 `ET_EXEC` (big-endian
  `u128` vector registers; `lvx`/`lvxl`/`stvx`/`stvxl`, `lvsl`/`lvsr`, element
  loads/stores, integer wrapping/saturating add/sub with VSCR[SAT], logical,
  pack/merge/splat, min/max, rotate/shift, multiply, compares with CR6 dot
  record, `vperm`/`vsel`/`vsldoi`, vector FP add/sub/max/min/compare,
  `vmaddfp`/`vnmsubfp`, `mfvscr`/`mtvscr`; vector estimates `vrefp`,
  `vrsqrtefp`, `vexptefp`, `vlogefp` fail loudly; single precision opcode 59
  uses f32 rounding; `fre`/`fres`/`frsqrte`/`frsqrtes` compute exact rounded
  estimates; `fctid`/`fctidz`, `frin`/`frip`/`friz`/`frim`, `mftb` TB/TBU and
  VRSAVE implemented). Runs the 17-instruction test ELF
  `crates/tombox-ps3/tests/fixtures/ppc64-sum.elf` (sum 1..10 = 55, function
  call, store, loop). PS3 Cell process-entry setup (`ELFOSABI_CELL_LV2` or SCE
  headers): stack frame, `argv[0]`, r3-r6, r7 = main thread id, r8-r10 PT_TLS
  vaddr/filesz/memsz, r12 = 0x100000; PT_PROC_PARAM primary_prio; import slots
  patched with `{code, toc}` HLE descriptors (`0x3f000000`/`0x3f010000`, up to
  512 imports). HLE imports implemented: `sys_initialize_tls` (TLS block at
  `0x0e000000`, r13 = `0x0e007000`), `sys_lwmutex_*`, `sys_time_get_system_time`,
  `sys_ppu_thread_get_id`, `sys_ppu_thread_create` (OPD entry, stack/TLS
  allocation, cooperative round-robin scheduler with 10,000-instruction time
  slice), `sys_ppu_thread_exit` (plus syscall 41 thread exit and `blr` return
  via a synthetic exit PC), `_sys_process_atexitspawn`/`_sys_process_at_Exitspawn`,
  `sys_net_initialize_network_ex`, `cellNetCtlInit`/`Term`/`GetState`,
  `cellSysmoduleLoadModule`/`UnloadModule`/`IsLoaded`, `cellVideoOutGetState`
  (modeled primary 16-byte state, default 720p/16:9 and updated by a
  successful `cellVideoOutConfigure`; null -> `ILLEGAL_PARAMETER`, bad
  device/secondary -> `DEVICE_NOT_FOUND`, other videoOut ->
  `UNSUPPORTED_VIDEO_OUT`; unmapped output fails loudly), `cellVideoOutGetResolution`
  (RPCS3 `_IntGetResolutionInfo` lookup table; null pointer ->
  `ILLEGAL_PARAMETER` first; known IDs write big-endian `u16` width/height and
  return 0; unknown IDs -> `ILLEGAL_PARAMETER` without writing; unmapped
  output fails loudly), `cellVideoOutConfigure` (16-byte big-endian config
  validation in RPCS3 order: null config -> `ILLEGAL_PARAMETER` 0x8002b222,
  zero pitch -> `PARAMETER_OUT_OF_RANGE` 0x8002b223, resolutionId 0x92/0xa1 ->
  `ILLEGAL_CONFIGURATION` 0x8002b221, unknown or >= 0x81 stereo-disabled ->
  `UNSUPPORTED_DISPLAY_MODE` 0x8002b226; success records
  resolutionId/format/pitch and resolves aspect (4:3 stays 4:3, AUTO/unknown
  -> modeled 16:9), sets `requested_vsync=true` and returns 0; unmapped
  config fails loudly; no video backend), `cellGcmAddressToOffset` (RPCS3
  `error_code cellGcmAddressToOffset(u32 address, u32 *offset)`: low 32 bits of
  r3/r4 are address/output pointer, high bits ignored; fails loudly before init;
  maps `address - local_address` when the 32-bit wrapping difference is below
  `local_size`; otherwise reads the 1 MiB EA page `address >> 20` from the
  `0xC00`-entry `ea_to_io` table and accepts `(io_page << 20) | (address &
  0xFFFFF)` only when `io_page << 20` is below the modeled 256 MiB main-memory
  size; an unmapped `0xffff` sentinel, an IO page at or above 256 MiB or an EA
  page outside the table returns `CELL_GCM_ERROR_FAILURE` `0x802100ff` without
  writing `*offset` and before output-pointer checks; on success writes the
  big-endian u32 offset, returns 0; a null or unmapped 4-byte output range on
  the success path fails loudly; no RSX IO space or consumer),
  `cellSpursJobGuardInitialize` (RPCS3 `error_code
  cellSpursJobGuardInitialize(CellSpursJobChain *jobChain, CellSpursJobGuard
  *jobGuard, u32 notifyCount, u8 requestSpuCount, u8 autoReset)`: low 32 bits of
  r3-r5 are jobChain/jobGuard/notifyCount and low 8 bits of r6/r7 are
  requestSpuCount/autoReset, high bits ignored; null jobChain or jobGuard ->
  `CELL_SPURS_JOB_ERROR_NULL_POINTER` `0x80410a11`, either pointer not
  128-byte aligned -> `CELL_SPURS_JOB_ERROR_ALIGN` `0x80410a10`, then a mapped
  0x110-byte job chain is checked and `workloadId` at +0x74 >= 32 ->
  `CELL_SPURS_JOB_ERROR_INVAL` `0x80410a02`; success zeroes the mapped
  0x80-byte job guard and writes `ncount0` +0x00 and `ncount1` +0x04 =
  notifyCount, `jobChain` +0x08, `requestSpuCount` +0x10 and `autoReset` +0x20
  as u32, `zero` +0x30 = 0 and returns 0; errors leave the guard untouched;
  unmapped/partially mapped jobChain or jobGuard fails loudly), `cellSpursJobGuardReset`
  (RPCS3 `error_code cellSpursJobGuardReset(CellSpursJobGuard *jobGuard)`: low
  32 bits of r3 are the job guard pointer, high bits ignored; null pointer ->
  `CELL_SPURS_JOB_ERROR_NULL_POINTER` `0x80410a11` first, pointer not 128-byte
  aligned -> `CELL_SPURS_JOB_ERROR_ALIGN` `0x80410a10`, then a mapped 0x80-byte
  job guard is required (else loud `Execution`); success writes `ncount0` +0x00
  from `ncount1` +0x04 big-endian and returns 0, leaving all other guard bytes
  untouched), `cellSpursRunJobChain` (RPCS3 `error_code
  cellSpursRunJobChain(CellSpursJobChain *jobChain)`: low 32 bits of r3 are
  the job chain pointer, high bits ignored; null -> `CELL_SPURS_JOB_ERROR_NULL_POINTER`
  `0x80410a11` first, not 128-byte aligned -> `CELL_SPURS_JOB_ERROR_ALIGN`
  `0x80410a10`, mapped 0x110-byte job chain required (else loud `Execution`),
  `workloadId` +0x74 >= 32 -> `CELL_SPURS_JOB_ERROR_INVAL` `0x80410a02`,
  `jmVer` +0x2d <= 1 -> `CELL_SPURS_JOB_ERROR_PERM` `0x80410a09`; then reads
  big-endian u64 `spurs` +0x78 using the low 32 bits: null/misaligned ->
  WakeUp policy errors `0x80410811`/`0x80410810` unchanged, aligned mapped
  pointer required through +0xd70 (else loud `Execution`),
  `cellSpursSendWorkloadSignal` result ignored (sets bit `0x8000 >> (wid % 16)`
  in `wklSignal1` +0x70 or `wklSignal2` +0x78 only when the workload is valid
  under `flags1` +0x74 / `SF1_32_WORKLOADS`, enabled in `wklEnabled` +0xb0, has
  no exception +0xd6c and is RUNNABLE=2 in `wklState1` +0x80 / `wklState2`
  +0xd0), and `cellSpursWakeUp` (nonzero exception -> `CELL_SPURS_JOB_ERROR_STAT`
  `0x80410a0f`; else sets `handlerDirty` +0xd64=1 and returns 0; `handlerWaiting`
  is unchanged because no handler thread exists; the model's job-chain writer
  registers no workload/state entries and initialization zeroes state bytes),
  `cellVideoOutSetGamma`,
  a `cellSpurs` subset (`_cellSpursAttributeInitialize`, name prefix, thread
  group type, `cellSpursInitializeWithAttribute`, job-chain attribute
  initialize/halt-on-error/create, job-guard initialize/reset/run-chain, taskset create, event-flag
  initialize/attach/wait/try-wait, task LS-pattern, and `cellSpursCreateTask`
  which builds the task from its `TaskInfo` and ELF and runs it on the SPU
  interpreter in `spu.rs` until it blocks or exits; the interpreter has a
  96-mnemonic integer SPU subset, 256 KiB local store, 128 registers, MFC DMA
  and atomic commands, and SPURS `EXIT`/`YIELD`/`WAIT_SIGNAL`/`POLL`/
  `RECV_WKL_FLAG` syscalls; no LV2 event-queue backend and one task at a time),
  and all 38 public `cellSync`
  exports plus four hidden `_cellSyncLFQueue...2` NIDs (`Mutex`, `Barrier`,
  `Rwm`, `Queue`, `LFQueue`: structure validation and error codes, single-thread
  operations/getters, LFQueue ANY2ANY low-level reserve/complete push/pop;
  blocking calls that would wait and waiter callbacks fail loudly with
  `Error::Unsupported`; `cellSyncLFQueueInitialize` uses the guest SDK version
  from `PT_PROC_PARAM`); word atomic reservations `lwarx`/`stwcx.` (single-thread
  reservation; `ldarx`/`stdcx.` unsupported); unknown imports fail loudly with
  library, NID, stub and HLE PC. `sc` dispatches to `lv2.rs` (syscalls 1, 3, 22,
  26, 41, 48, 90-94, 114, 141, 142, 144, 145, 147, 149, 169, 348, 349, 352,
  402, 403); `run()` stops when the guest exits. Other syscalls, unsupported
  instructions, SPRs, invalid forms and non-default FPSCR rounding for
  arithmetic fail loudly; FPSCR exception flags and alignment exceptions are
  not modelled.
- Test disc: metadata valid (GTA IV, BLUS30127, BOOTABLE 1) and the image is a
  retail disc dump. Its game data is encrypted at the disc sector layer
  (sector 0 region table: sectors 0x69f..0x521840 encrypted; EBOOT.BIN at
  sector 0x517cba and all 38 .rpf packages start there), with nested SELF and
  RAGE layers. The disc key is not in the image; with the public BLUS30127
  disc key (`--dkey`, verified on this disc) all 38 `.rpf` packages parse
  (little-endian RPF2/RPF3, RAGE-encrypted TOC, tag `0xffffffff`; compressed
  files extract; `ps3.rpf` has 988 entries / 864 files) and `EBOOT.BIN` reads
  as a SELF v2 wrapper (ELF64 ET_EXEC, entry `0x10e6e20`, 8 program headers,
  32 section headers, 8 segments, 5 encrypted). The SELF metadata decrypts
  (7 sections, 52 keys) and the 5 encrypted segments decrypt with the built-in
  public APP loader key revision 0x0001 (0 zlib-compressed segments); the ELF
  payload loads into PPE memory with the 1 MiB stack (28,467,200 bytes mapped =
  0x1b26000: ELF segments + stack + HLE descriptor/stub pages). The ELF entry
  0x10e6e20 is a PS3 ELFv1 OPD descriptor; the loader resolves it to PC 0x10230
  and TOC r2 0x113b270, binds 15 libraries / 194 PRX imports (PT_PROC_PRX_PARAM
  libstub) to HLE descriptors and sets PS3 process-entry registers/PT_TLS.
  `ps3-boot --dkey` passes preflight (exit 0). `ps3-run <eboot> --disc <iso>
  --dkey <spec> --max-steps 100000000` reaches 70,839,954 instructions: TLS, lwmutex, module load/unload,
  gamma, priority, user memory size, a 208 MiB `sys_memory_allocate`
  (`0x40000000`, flags `0x400`), two `cellSpurs` set-up sequences, VMX/lvx code,
  single-precision FP estimates, `sys_spu_initialize`, the `cellSpurs` job-chain
  and taskset set-up, task LS-pattern/context-size calls and
  `cellSpursCreateTask`. The task starts on the SPU interpreter: it sets event
  flag `0x195b400` with `GETLLAR`/`PUTLLC`, then registers its wait slot in
  event flag `0x195b380` and blocks in the `WAIT_SIGNAL` syscall. The PPU
  `cellSpursEventFlagWait` succeeds. `sysPrxForUser` `sys_ppu_thread_create`
  (NID `0x24a1ea07`) then creates a second PPU thread from its OPD entry with
  its own 64 KiB-aligned stack and TLS block; the cooperative round-robin
  scheduler blocks that thread on a semaphore and resumes it when the main
  thread posts. With the disc attached (`run_disc_with_key` or
  `ps3-run --disc ... --dkey ...`), the EBOOT stats, opens, seeks and reads
  `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` from the disc (`cellFsStat` reports
  the real file size, `cellFsOpen` returns fd 3, `cellFsLseek(3, 0, SEEK_SET,
  &pos)` returns position 0, `cellFsRead(3, buf, 0x14, &nread)` reads 20 bytes
  from the descriptor offset and advances it). `cellSysutilRegisterCallback(0,
  0x112ba48, 0x40003b10)` then returns 0 and stores slot 0.
  `cellGcmInit2_xB70B4AD3(0x19f4e30, 0x300000, 0, 0, 0)` then returns 0: it
  maps `0x301000` bytes at `0xC0000000` (4 KiB reserved header plus the
  `0x300000`-byte command size), writes `CellGcmContextData`
  (`begin=0xC0001000`, `end=0xC0007FFC`, `current=begin`, `callback=0`) at
  synthetic `0x6E000000` and stores that address at `*context`, and records
  `CellGcmConfig` (local/io address `0xC0000000`, local size `0x0F200000` from
  SDK `0x210001`, ioSize 0, 650/500 MHz).
  `cellGcmMapEaIoAddress(0x40000000, 0, 0x0d000000)` then returns 0: it
  checks the nonzero size and 1 MiB alignment of `ea`/`io`/`size`, the 256 MiB IO limit and the mapped
  208 MiB EA range, then records the 208 1 MiB page mappings in the internal
  EA/IO offset tables (IO 0..0xcf -> EA 0x400..0x4cf).
  `cellGcmGetConfiguration(0x7ffefa48)` then returns void and writes the
  24-byte big-endian `CellGcmConfig` recorded by init to `0x7ffefa48`.
  `cellGcmGetControlRegister()` then returns the modeled control-register
  address `0x6E000040` in r3 (no arguments; stub `0xe7662c`, HLE PC
  `0x3f010140`, LR `0xa15fd0`). `cellGcmGetLabelAddress(0x40)` then returns
  the mapped label slot `0x6E001400` in r3 (stub `0xe766ec`, HLE PC
  `0x3f010158`, LR `0xa16080`). `cellSysutil` `cellVideoOutGetState(0, 0,
  0x7ffefa18)` then returns 0 and writes the modeled 16-byte
  `CellVideoOutState`, default 720p 16:9 before configure (stub `0xe7680c`,
  HLE PC `0x3f01017c`, LR `0xa16278`; r3=0, r4=0, r5=`0x7ffefa18`,
  r6=`0x11d6040`, r7=0).
  `cellVideoOutGetResolution(2, 0x7ffefa10)` then returns 0 and writes the
  modeled 4-byte `CellVideoOutResolution` (1280x720) to `0x7ffefa10` (stub
  `0xe768ec`, HLE PC `0x3f010198`, LR `0xa16288`; r3=2, r4=`0x7ffefa10`,
  r5=`0x7ffefa18`, r6=`0x11d6040`, r7=0).
  `cellVideoOutGetResolutionAvailability(0, 2, 2, 0)` at 70,487,443
  instructions returns 1 (the modeled primary 720p 16:9 mode is available);
  the stub is `0xe7688c`, HLE PC `0x3f01018c`, LR `0xa16300`. Execution
  reaches 70,487,535 instructions at `cellGcmSetFlipMode(2)` (stub `0xe7658c`,
  HLE PC `0x3f01012c`, LR `0xa16464`; r3=2 (VSYNC), r4=`0x500`, r5=`0x2d0`,
  r6=`0x19f4ebc`, r7=`0x19f4ec0`), which records `requested_vsync=true` and
  leaves r3 unchanged. Execution reaches 70,516,424 instructions at
  `cellGcmSetDisplayBuffer(0, 0x400000, 0x1400, 0x500, 0x2d0)` (stub `0xe7660c`,
  HLE PC `0x3f01013c`, LR `0xa1667c`; r3=0 id, r4=`0x400000` offset, r5=`0x1400`
  pitch, r6=`0x500` width, r7=`0x2d0` height), which returns 0 and records
  display buffer 0 (offset `0x400000`, pitch `0x1400`, width `0x500`, height
  `0x2d0`, count 1). The next call, `cellVideoOutConfigure(0, 0x7ffefa28, 0, 1)`
  at 70,516,511 instructions (stub `0xe7676c`, HLE PC `0x3f010168`, LR
  `0xa16718`; r3=0 videoOut, r4=`0x7ffefa28` config pointer, r5=0 option,
  r6=1 waitForEvent, r7=`0x2d0`) is accepted and no longer blocks. Execution
  continues 59,471 instructions to 70,575,982, where `cellGcmAddressToOffset`
  (NID `0x21ac3697`, stub `0xe7652c`, HLE PC `0x3f010120`, LR `0xa0a358`;
  r3=`0xc0b08000` address, r4=`0x40087604` offset pointer, r5=`0x40087980`,
  r6=`0x40087980`, r7=`0x40087940`, r8=`0x40087940`, r9=`0x40087600`,
  r10=`0x40087980`, r11=`0x40087600`, r12=`0x3f000240`, r29=`0x400000`) now
  returns 0 and writes local offset `0x00b08000` to `0x40087604`. Execution
  continues 63,534 instructions to 70,639,516, where
  `cellSpursJobGuardInitialize(0x40087a00, 0x4008c080, 1, 0, 1)` (NID
  `0x68aaeba9`, stub `0xe76e8c`, HLE PC `0x3f01024c`, LR `0xa0a774`;
  r3=`0x40087a00` job chain pointer, r4=`0x4008c080` job guard pointer, r5=1
  notifyCount, r6=0 requestSpuCount, r7=1 autoReset, r8=4, r9=`0x7ffef950`,
  r10=5, r11=5, r12=`0x3f000498`, r29=0) is accepted: the 0x80-byte job guard is
  cleared and filled and r3 returns 0. Execution continues 17 instructions to
  70,639,533, where `cellSpursJobGuardReset(0x4008c080)` (NID `0x00af2519`, stub
  `0xe76d2c`, HLE PC `0x3f010220`, LR `0xa0a72c`; r3=`0x4008c080` job guard
  pointer, r4=`0x4008c080`, r5=0, r6=0, r7=1, r8=4, r9=`0x7ffef950`, r10=5,
  r11=5, r12=`0x3f000440`, r29=0) is accepted: `ncount0` is restored from
  `ncount1` and r3 returns 0. Execution continues 680 instructions to
  70,640,213, where `cellSpursRunJobChain(0x40087a00)` (NID `0xf31731bb`, stub
  `0xe7710c`, HLE PC `0x3f01029c`, LR `0xa0a6b0`; r3=`0x40087a00` job chain
  pointer, r4=`0x4008c800`, r5=0, r6=0, r7=1, r8=4, r9=`0x10`, r10=5, r11=5,
  r12=`0x3f000538`, r29=`0x780`) is accepted: the job chain (`jmVer=2`,
  `workloadId=6`) and SPURS pointer `0x1939b80` validate, `handlerDirty`
  becomes 1 and r3 returns 0 at 70,640,214 instructions (no workload signal
  bit is set because the model registers no workload state; no handler thread
  exists). Execution continues 199,740 instructions to 70,839,954 and stops
  loudly at PC `0x6fa398` (`std r7,0(r6)`, LR `0xa20174`; r6=`0xc0f08080`
  store address, r7=`0x81e9c00000000`) with `execution error: unmapped memory
  write at 0xc0f08080`, exit 1: RSX local memory beyond the `0x301000` bytes
  mapped at `0xC0000000` is not mapped (not a missing import; no next import
  NID).
  Without the disc key the preflight still reports 2 blockers. Rule 4
  allows decryption for local use; decrypted game files are never committed or
  published.
- Not started: SPU tasks beyond the first integer-subset task, SPURS
  task/job scheduling and wakeup (`_cellSpursSendSignal`, PPU-to-SPU event
  notification) and LV2 event queues, remaining PPU thread syscalls
  (join/detach/yield/etc.), LV2 mutex/cond/rwlock and most filesystem
  syscalls (only a minimal `sys_fs` `cellFsStat`/`cellFsOpen`/`cellFsLseek`/`cellFsRead` VFS plus disc-backed `/dev_bdvd` file reads with descriptor offsets is implemented), most other
  `cellSpurs`/cellSysutil/PRX/NID HLE libraries, remaining
  VMX/PPE instructions and doubleword atomics, ET_DYN/PRX loading, RAGE
  resource extraction, RPF3 hash-to-name lookup, shader scanning inside
  `.rpf` packages, RSX GPU command stream and drawing, audio, input and
  storage.

## Next steps

1. Continue real `EBOOT.BIN` execution: the SPU task signals
   `cellSpursEventFlagWait` and blocks in `WAIT_SIGNAL`; after creating its
   first worker PPU thread and handling `sys_fs` `cellFsStat`/`cellFsOpen`/
   `cellFsLseek`/`cellFsRead` with a minimal VFS (`/dev_bdvd` backed by the
   attached disc image), `cellSysutilRegisterCallback` registers its callback
   slots (callbacks are stored, not invoked yet), `cellGcmInit2_xB70B4AD3`
   completes the minimal local-memory GCM initialization,
   `cellGcmMapEaIoAddress` records the 208 MiB EA/IO page mapping,
   `cellGcmGetConfiguration` writes the recorded 24-byte config,
   `cellGcmGetControlRegister` returns the modeled control-register address
   `0x6E000040`, `cellGcmGetLabelAddress` returns a mapped synthetic label
   slot (`0x6E001000 + 0x10*index`), `cellVideoOutGetState` writes the modeled
   16-byte primary state (default 720p 16:9 before configure) and returns 0,
   `cellVideoOutGetResolution`
   returns 0 with the modeled 4-byte 1280x720 resolution,
   `cellVideoOutGetResolutionAvailability` returns 1 for the modeled primary
   720p 16:9 mode at 70,487,443 instructions, `cellGcmSetFlipMode(2)` records
   `requested_vsync=true` at 70,487,535 instructions, `cellGcmSetDisplayBuffer`
   records display buffer 0 at 70,516,424 instructions,
   `cellVideoOutConfigure(0, 0x7ffefa28, 0, 1)` at 70,516,511 instructions no
   longer stops execution, `cellGcmAddressToOffset(0xc0b08000, 0x40087604)`
   succeeds at 70,575,982 instructions (returns 0 and writes offset
   `0x00b08000`),
   `cellSpursJobGuardInitialize(0x40087a00, 0x4008c080, 1, 0, 1)` succeeds at
   70,639,516 instructions (clears/fills the 0x80-byte job guard and returns
   0), `cellSpursJobGuardReset(0x4008c080)` succeeds at 70,639,533
   instructions (restores `ncount0` from `ncount1` and returns 0),
   `cellSpursRunJobChain(0x40087a00)` succeeds at 70,640,213 instructions
   (validates the job chain and SPURS pointer, sets `handlerDirty=1` and
   returns 0 at 70,640,214; no workload signal bit is set), and the EBOOT now
   stops after 70,839,954 instructions at PC `0x6fa398` (`std r7,0(r6)`) with
   `unmapped memory write at 0xc0f08080`: RSX local memory beyond the mapped
   `0x301000`-byte command buffer is not mapped. There is no next import NID.
   Implement RSX local-memory mapping/limit (so local addresses across the full
   `0x0F200000` local size are mapped), `cellSysutilCheckCallback`/callback
   delivery, the remaining `cellGcmSys`
   path (report addresses, main-memory RSX I/O space/address translation/
   unmap, command-buffer overflow callback) and the
   needed `sys_fs` close imports,
   then
   remaining PPU thread syscalls
   (join/detach), LV2 event queues, the SPURS wakeup/signalling path
   (`_cellSpursSendSignal` / PPU-to-SPU event notification, workload flags)
   and remaining startup HLE imports; validate shader translation on real
   payloads.
2. Add remaining PRX/NID HLE libraries (skip/fail-loud only where justified);
   parse ET_DYN/PRX module info and NID import/export tables; add ET_DYN/PRX
   loading with relocations.
3. Scan shader files inside RPF2/RPF3 packages from `shaders.rs` (the RPF
   parser now decrypts TOCs and reads/inflates binary entries; shader
   precompilation does not read package contents yet).
4. Expand the Cell PPE interpreter (exceptions, doubleword atomics, remaining
   VMX/PPE instructions), LV2 syscalls (threads, event queues, `sys_fs` filesystem) and
   the SPU interpreter (remaining SPU instructions and SPURS scheduling).
5. Feed the translated GLSL 330 shaders to an RSX GPU backend (command stream
   decoding, drawing).
6. Keep docs synchronized with the implementation.
