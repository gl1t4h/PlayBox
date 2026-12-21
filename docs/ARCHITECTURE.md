# Architecture — PlayStation 3 port

> Status: design record for the PS3 port. The Xbox-era architecture is archived
> in `docs/xbox/ARCHITECTURE.md`.

## Why the Xbox model does not transfer

TomBox's Xbox Series X|S runtime works because Xbox game code is native x86-64
and its graphics API is a variant of Direct3D 12. The PS3 is different at every
one of those boundaries:

| Layer | Xbox Series X|S (TomBox) | PlayStation 3 (this port) |
|---|---|---|
| CPU | AMD Zen 2, x86-64, little-endian | Cell BE: one 64-bit big-endian PowerPC PPE (2 threads) + 8 SPUs (7 usable, 6 for games) |
| Execution model | Run game code natively on the host CPU | Must emulate or recompile PPC64 big-endian and SPU code |
| GPU | RDNA 2, Direct3D 12.x | RSX (NV47/7800-class), 256 MB GDDR3, custom command stream |
| Executable | PE32+ (x86-64) | SELF wrapper around ELF64 big-endian `EM_PPC64`; PRX modules |
| Imports | Named DLL imports | PRX libraries resolved by 32-bit NIDs |
| Shaders | DXBC containers with RDNA2 machine code | RSX shader programs |
| System services | GDK DLLs (`xgameruntime`, `d3d12_xs`, ...) | LV2 syscalls and cellOS PRX libraries |
| Disc | Loose files / package | Hybrid ISO9660 + UDF 2.50 with Metadata Partition |

Consequence: the PS3 port is an emulator-style runtime with high-level
emulation of system libraries, not a native-execution shim. The Xbox loader,
D3D12.x wrapper and RDNA2 shader translator are not reused by the PS3 path.

## Planned layers

```
┌──────────────────────────────────────────────────────────────────────┐
│ host process (Windows x64)                                           │
│                                                                      │
│  ┌──────────────┐   ┌──────────────────┐   ┌──────────────────────┐  │
│  │ disc image   │──▶│ executable loader│──▶│ CPU: Cell PPE + SPUs │  │
│  │ UDF / ISO    │   │ SELF / ELF / PRX │   │ interpreter / JIT    │  │
│  └──────────────┘   └────────┬─────────┘   └──────────┬───────────┘  │
│                              │                        │ syscalls     │
│                     ┌────────▼─────────┐   ┌──────────▼───────────┐  │
│                     │ PRX / NID layer  │──▶│ LV2 + cellOS HLE     │  │
│                     │ module registry  │   │ (fs, pad, audio, ...)│  │
│                     └──────────────────┘   └──────────┬───────────┘  │
│                                                       │             │
│                     ┌──────────────────┐   ┌──────────▼───────────┐  │
│                     │ host services    │◀──│ RSX GPU backend      │  │
│                     │ window/input/fs  │   │ command stream +     │  │
│                     │ audio/clock      │   │ shader translation   │  │
│                     └──────────────────┘   └──────────────────────┘  │
└──────────────────────────────────────────────────────────────────────┘
```

### 1. Disc image layer — implemented

`crates/tombox-ps3/src/disc.rs` reads PS3 disc images directly:

- UDF 2.50: anchor (sector 256), volume descriptor sequence, partition
  descriptor, logical volume descriptor, physical and metadata partition maps,
  metadata file File Entry, File Set Descriptor, FIDs, File Entries (tags 261
  and 266), short and long allocation descriptors, OSTA names.
- ISO9660 fallback: primary volume descriptor, directory records, multi-extent
  file merging.
- Metadata partition rule observed on the GTA IV disc: virtual blocks below the
  metadata file size map through the metadata file extents; blocks at or above
  it map directly to the physical partition.
- Sector 0 disc encryption region table (`DiscRegions`): count, boundaries and
  encrypted/unencrypted sector ranges.
- Disc-sector decryption (`crypto.rs`, `DiscKey`, `DiscImage::open_with_key`):
  with a supplied 16-byte per-disc key (32 hex digits or key file), every read
  decrypts the 2048-byte sectors that sector 0 marks as encrypted
  (AES-128-CBC, IV = 12 zero bytes || big-endian sector number, chaining reset
  per sector). Without a key the image is read as stored. The key is not in the
  image and is never committed.

### 2. Executable and package layer — parsers and SELF decryption implemented

- `sfo.rs`: `PARAM.SFO` (title, title ID, version, bootable flag, ...).
- `elf.rs`: ELF64 big-endian `EM_PPC64` header, program headers, section
  headers and section names.
- `self_file.rs`: SELF wrapper (SCE header, extended header, application
  info, embedded ELF header, program headers, section headers resolved against
  `header_len`, segment-info table) and payload decryptor. Metadata-info block
  (64 bytes at `0x20 + metadata_offset`) is decrypted with AES-256-CBC using
  the public APP loader ERK/RIV for self type 4 / key revision `0x0001`, with
  zero-padding validation; metadata headers (to `header_len`) are decrypted
  with AES-128-CTR and parsed into the metadata header, section entries and
  key/IV table. Program sections (`section_type == 2`) map to program headers
  by `program_idx`; `encrypted == 3` decrypts with AES-128-CTR key/IV entries,
  `compressed == 2` inflates zlib to exactly `p_filesz`. Debug SELF (`0x8000`)
  has no metadata and reads stored plaintext/zlib segments. Other self types
  or key revisions fail loudly; SELF signatures/hashes are not verified.
- `crypto.rs`: zero-dependency AES-128/AES-256 (FIPS-197), CBC mode for both
  key sizes, AES-128-CTR (128-bit big-endian counter increment), and the GTA
  IV RAGE block cipher (16 chained AES-256-ECB operations per 16-byte block).
  Checked against FIPS-197 and NIST SP 800-38A vectors.
- `inflate.rs`: zero-dependency DEFLATE decoder (stored, fixed and dynamic
  Huffman blocks) plus zlib wrapper/Adler-32 check, bounded by the expected
  output size.
- `rpf.rs`: RAGE package (RPF2/RPF3) archives: header (magic, TOC size, entry
  count, header/file decryption tags), table of contents at `0x800`, RPF2 name
  table or RPF3 name hashes, directory tree validation (one tree from root
  entry 0, no cycles, depth limit 64, root may be named `/`), data extent
  checks against the archive size, and file reads. Big-endian (PS3) and
  little-endian (PC) header fields with a retry in the other order when both
  look plausible. A non-zero header decryption tag (retail GTA IV: `0xffffffff`)
  makes the parser decrypt the TOC with the public GTA IV RAGE key. Binary
  entries are returned as stored or inflated (raw DEFLATE or zlib) with the
  decompressed size checked against the entry size. Archives with
  `FileDecryptionTag` non-zero, RAGE resource entries, RPF0/1/4+ and malformed
  packages fail loudly. Not yet: resource extraction, RPF3 hash-to-name lookup,
  file-payload decryption for `FileDecryptionTag` archives, RPF4+.
- `imports.rs`: PS3 `ET_EXEC` import binding. Parses `PT_PROC_PRX_PARAM`
  (`sys_proc_prx_param`, magic `0x1b434cec`), its libstub records (library
  name, NID table, stub table) and validates bounds, counts, magic, pointers
  and slot mapping. The real GTA IV EBOOT has 15 libraries and 194 imports.
  Each libstub slot is replaced with a synthetic `{code, toc}` descriptor
  pointing at an HLE trap PC; NID names are mapped for diagnostics.
- Not yet: `ET_DYN`/PRX module loading, PRX module info and export tables,
  relocation tables, more HLE libraries.

### 3. Boot preflight — implemented

`boot.rs` walks the boot chain and reports each step:

1. Open the disc image.
2. Check `PS3_DISC.SFB`.
3. Parse `PS3_GAME/PARAM.SFO`.
4. Read the sector 0 disc encryption region table and report the encrypted and
   unencrypted sector ranges plus whether a disc key was supplied and applied:
   `Ok` when present, `Skipped` when sector 0 has a zero region count, `Failed`
   with the parse error when a non-zero table is malformed. With a disc key,
   the preflight opens the image with `DiscImage::open_with_key`, so all later
   reads of encrypted sectors are decrypted.
5. Parse the `.rpf` packages in `PS3_GAME/USRDIR` with the RPF2/RPF3 parser
   (header, table of contents with GTA IV RAGE decryption, tree, data
   extents); encrypted or malformed packages fail with the reason, and if the
   packages start in an encrypted disc range the failure message says whether
   a key was applied.
6. Identify `PS3_GAME/USRDIR/EBOOT.BIN` (SELF, ELF or unknown payload), read
   the full file up to the 64 MiB loader limit; if it starts in an encrypted
   range, the failure message names the range and whether a key was applied.
   For SELF, decrypt the metadata and segments, inflate zlib-compressed
   segments and load the ELF payload into PPE memory to validate it; report
   metadata/section/key counts, decrypted/inflated segment counts and mapped
   bytes. Loading also validates/binds PS3 process entry data (PT_TLS,
   PT_PROC_PARAM, PT_PROC_PRX_PARAM imports -> HLE descriptors), so a
   malformed import table fails preflight loudly. Unsupported self types or
   key revisions and decrypt/decompress/load errors fail loudly with the real
   error.
7. Check the executable for the execution backend: a plain ELF or SELF
   `ET_EXEC` whose payload loads is Ok; `ET_DYN`/PRX modules and unloadable
   executables fail loudly with the reason.

The preflight never claims a game can run when a required layer is missing.

### 4. CPU layer — PPE interpreter started

- `ppc.rs`: Cell PPE interpreter for 64-bit big-endian PowerPC. It implements
  integer arithmetic (carry/overflow), compares, logical and rotate/shift
  instructions (including the 64-bit ROTL32/MASK rules for word rotates),
  branches (`b`, `bc`, `bclr`, `bcctr`), CR logical ops, big-endian integer
  loads/stores (byte, halfword, word, doubleword, byte-reversed, indexed and
  update forms), D-form floating-point loads/stores and basic arithmetic/
  compare/conversion, and `mfspr`/`mtspr` for LR, CTR and XER.
- `Ppc64::load_elf`: loads plain ELF64 PPC64 `ET_EXEC` `PT_LOAD` segments,
  maps a 1 MiB stack and sets PC to the entry point; if `e_entry` lies in a
  non-executable `PT_LOAD` segment it is read as a PS3 ELFv1 OPD descriptor
  (`u32` code address, `u32` TOC value) and PC/r2 are set from it. `load_self`:
  parses a SELF, decrypts/decompresses its payload and loads the `ET_EXEC`
  ELF segments (`load_self_payload` reuses an already decrypted payload).
  PS3 process setup (`ELFOSABI_CELL_LV2` or SCE headers): stack frame with
  `argv[0]="/dev_bdvd/PS3_GAME/USRDIR/EBOOT.BIN"` (r3=1, r4=argv, r5=envp,
  r6=0), r7=1 (main thread id), r8-r10 = PT_TLS vaddr/filesz/memsz, r12 =
  `0x100000`; `PT_PROC_PARAM` (magic `0x13bcc5f6`) `primary_prio` feeds
  `Lv2::main_thread_priority`. `PT_PROC_PRX_PARAM` import tables are bound to
  synthetic `{code, toc}` HLE descriptors at `0x3f000000` / code `0x3f010000`
  (up to 512 imports; real EBOOT: 15 libraries, 194 imports). `Ppc64::step`
  intercepts HLE trap PCs and dispatches to the HLE handlers. The real GTA IV
  EBOOT entry `0x10e6e20` is an OPD descriptor and resolves to PC `0x10230`
  and r2/TOC `0x113b270` (28,467,200 bytes mapped = `0x1b26000` including HLE
  pages and the stack); execution reaches 70,839,954 instructions (VMX/AltiVec
  subset, `mftb`, FP estimates and FP convert/round instructions,
  `sys_spu_initialize`, the `cellSpurs` set-up calls including
  `cellSpursJobGuardInitialize`, `cellSpursJobGuardReset` and
  `cellSpursRunJobChain` and the first
  SPURS task on the SPU interpreter); the task signals
  `cellSpursEventFlagWait` and
  blocks in `WAIT_SIGNAL`, `sysPrxForUser` `sys_ppu_thread_create` then
  creates a second PPU thread (OPD entry, own stack/TLS, cooperative
  round-robin scheduler); with the disc attached (`run_disc_with_key`),
  `sys_fs` `cellFsStat`, `cellFsOpen`, `cellFsLseek` and `cellFsRead` handle
  `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` from the disc (`cellFsOpen` returns
  fd 3, `cellFsLseek(3, 0, SEEK_SET, &pos)` returns 0, `cellFsRead` reads 20
  bytes and advances the offset), and `cellSysutilRegisterCallback` registers
  its callback slots. `cellGcmInit2_xB70B4AD3` then completes the minimal
  local-memory GCM initialization (maps `0x301000` bytes at `0xC0000000`,
  writes `CellGcmContextData` at `0x6E000000` and stores it at `*context`,
  initializes `CellGcmControl` at `0x6E000040`, maps the label page at
  `0x6E001000` and records `CellGcmConfig`), `cellGcmMapEaIoAddress` records
  the `0x40000000`/IO 0/`0x0d000000` 1 MiB page mapping,
  `cellGcmGetConfiguration` writes the 24-byte config to the guest pointer,
  `cellGcmGetControlRegister` returns `0x6E000040`, `cellGcmGetLabelAddress`
  returns `0x6E001400` for index `0x40`, `cellVideoOutGetState` writes the
  modeled 16-byte primary `CellVideoOutState` (default 720p 16:9 before
  configure; recorded resolutionId/resolved aspect afterwards) and returns 0,
  `cellVideoOutGetResolution` writes the modeled 4-byte 1280x720
  `CellVideoOutResolution` and returns 0,
  `cellVideoOutGetResolutionAvailability` returns 1 for the modeled primary
  720p 16:9 mode at 70,487,443 instructions, `cellGcmSetFlipMode(2)` records
  `requested_vsync=true` at 70,487,535 instructions, `cellGcmSetDisplayBuffer`
  records display buffer 0 at 70,516,424 instructions, `cellVideoOutConfigure`
  at 70,516,511 instructions no longer stops execution, `cellGcmAddressToOffset`
  succeeds at 70,575,982 instructions (writes local offset `0x00b08000` to
  `0x40087604`, returns 0),
  `cellSpursJobGuardInitialize(0x40087a00, 0x4008c080, 1, 0, 1)` succeeds at
  70,639,516 instructions (clears/fills the 0x80-byte job guard and returns
  0), `cellSpursJobGuardReset(0x4008c080)` succeeds at 70,639,533 instructions
  (restores `ncount0` from `ncount1` and returns 0),
  `cellSpursRunJobChain(0x40087a00)` at 70,640,213 instructions validates the
  job chain (`jmVer=2`, `workloadId=6`) and SPURS pointer `0x1939b80`, sends
  the workload signal (ignored result) and wakes up (sets `handlerDirty=1` and
  returns 0 at 70,640,214; no signal bit is set because the model registers no
  workload state), and execution continues 199,740 instructions to 70,839,954
  where it stops loudly at PC `0x6fa398` (`std r7,0(r6)`, LR `0xa20174`) with
  `unmapped memory write at 0xc0f08080`: RSX local memory beyond the
  `0x301000` bytes mapped at `0xC0000000` is not mapped (not a missing import;
  no next import NID).
  PPU threads: `threads` holds saved per-thread register state, priority,
  exit code and block reason; the main thread is id 1 at index 0. New threads
  use ids from 2, map a 64 KiB-aligned stack from `0x2000_0000` and, after
  `sys_initialize_tls`, their own TLS block after the main TLS area; r3=arg,
  r4=0, r2=TOC from the OPD entry, r1=stack top - 0x70 and LR is a synthetic
  exit PC (`0x3f020000`) for `blr` returns. `run()` uses a cooperative
  round-robin scheduler with a 10,000-instruction quantum; `sys_ppu_thread_exit`
  (syscall 41, HLE import or `blr` return) ends one thread and the main thread
  exit ends the process. `sys_semaphore_wait` (92) and `sys_lwmutex_lock` block
  the calling thread and retry on wake; `sys_semaphore_post` (94) and
  `sys_lwmutex_unlock` wake them. There is no preemption, join/detach or
  timed wait yet.
  Supported VMX: 128-bit big-endian vector registers, `lvx`/`stvx`/
  `lvsl`/`lvsr`/element loads and stores, wrapping and saturating integer
  add/sub with VSCR[SAT], logical, pack/merge/splat, min/max, rotate/shift,
  multiply, compares with CR6 dot record, `vperm`/`vsel`/`vsldoi`, vector FP
  add/sub/max/min/compare, `vmaddfp`/`vnmsubfp` and `mfvscr`/`mtvscr`;
  vector estimates (`vrefp`, `vrsqrtefp`, `vexptefp`, `vlogefp`) fail loudly.
  `lwarx`/`stwcx.` are implemented with a single-thread reservation
  (`ldarx`/`stdcx.` still fail loudly); single-precision arithmetic (opcode 59:
  `fadds`, `fsubs`, `fmuls`, `fdivs`, `fsqrts`, `fmadds`, `fmsubs`, `fnmadds`,
  `fnmsubs`) uses f32 rounding and requires round-to-nearest-even.
  `ET_DYN`/PRX files are rejected until relocation and a module layer exist.
- `sc` (syscall) dispatches to the LV2 subset in `lv2.rs` with the syscall
  number in r11 and arguments in r3-r10; the result goes to r3. `run()` stops
  when a process/thread exit syscall sets the exit code.
- Fail-loud gaps: `sc` outside the LV2 subset, privileged instructions
  (`mfmsr`, `mtmsr`, `rfi`, TLB ops), doubleword atomic reservations
  (`ldarx`, `stdcx.`), VMX instructions outside the implemented subset,
  other SPRs, `dcbz`, indexed FP loads/stores, FP `Rc=1`,
  `lmw`/`stmw`, non-default FPSCR rounding for arithmetic, invalid forms
  (`mulh*` OE=1, integer load update RA=0/RA=RT, store or FP load update
  RA=0), and every unsupported opcode. FPSCR exception flags/traps and
  alignment exceptions are not modelled (unaligned accesses succeed);
  `frsp`/`fctiw`/`fcfid` honor FPSCR[RN] and `stfs`/`stfsu` use the ISA
  truncating `SINGLE` conversion.
- SPUs (`spu.rs`): integer SPU interpreter subset (96 mnemonics, including
  `shufb`/`selb`, rotate/shift, compare/select, carry arithmetic,
  `mpyh`/`mpyu`, `gb`/`gbh`/`fsm`/`fsmh`, `cbx`/`chx`/`cwx`/`cdx`,
  `rotqby*`, direct and indexed local-store loads/stores), 256 KiB local
  store, 128 vector registers in local-store byte order, flat direct LS
  copies for aligned quadword loads/stores, MFC channels 16-24/27/28/30 and
  commands `GET`/`PUT`/`GETLAR`/`PUTLLC`/`PUTLLUC` (PUTLLC checks memory
  against the GETLLAR reservation snapshot), tag and atomic status, and the
  SPURS syscalls `EXIT`, `YIELD`, `WAIT_SIGNAL`, `POLL`, `RECV_WKL_FLAG` at
  LS PC `0xA70`. `SpuTask::from_taskset` loads the task ELF and plants the
  `SpursTasksetContext` at LS `0x2700`; `cellSpursCreateTask` runs the task
  until it blocks or exits (20,000,000-instruction budget). One task at a
  time; unsupported instructions, channels and commands fail loudly; no
  scheduler, JIT, LV2 event queues or PPU-to-SPU wakeup path yet.
- Test ELF: `crates/tombox-ps3/tests/fixtures/ppc64-sum.elf` (17 instructions)
  runs on the interpreter; see `ps3-run`.

### 4a. LV2 system layer — small subset

`lv2.rs` implements a fail-loud subset of LV2 syscalls (numbers from psdevwiki
"LV2 Functions and Syscalls" and RPCS3's syscall table):

| No. | Syscall | Behaviour |
|---|---|---|
| 1 | `sys_process_getpid` | returns 1 |
| 3, 22, 26 | process exit | records the exit code and stops the CPU |
| 41 | `sys_ppu_thread_exit` | ends the current PPU thread (main thread ends the process); other threads switch out cooperatively |
| 48 | `sys_ppu_thread_get_priority` | looks up any live PPU thread id (main thread uses PT_PROC_PARAM priority, default 1000); unknown id `CELL_ESRCH`; null/unmapped pointer `CELL_EFAULT` |
| 90-94, 114 | semaphore create/destroy/wait/trywait/post/get_value | in-memory semaphores; protocol 1/2, count bounds; syscall 92 blocks the calling thread when value 0 (timeout 0 only; timed waits fail loudly), syscall 94 wakes blocked waiters |
| 141, 142 | `sys_timer_usleep`, `sys_timer_sleep` | host sleep |
| 144 | `sys_time_get_timezone` | writes 0 and 0 |
| 145 | `sys_time_get_current_time` | host UTC seconds and nanoseconds; `CELL_EFAULT` for null or unmapped pointers |
| 147 | `sys_time_get_timebase_frequency` | returns 79,800,000 |
| 149 | `sys_time_get_system_time` | microseconds since start |
| 169 | `sys_spu_initialize` | validates raw SPU count <= 5 and records SPU limits (no SPUs) |
| 348, 349 | `sys_memory_allocate`, `sys_memory_free` | 256 MiB virtual 1M-page user pool at `0x4000_0000`, 213 MiB user total; flags 0 or `0x400` = 1 MiB alignment, `0x200` = 64 KiB alignment, other flags `CELL_EINVAL`; zero or misaligned size `CELL_EALIGN`; bump allocation only, free removes the record only (no unmap or reuse) |
| 352 | `sys_memory_get_user_memory_size` | writes total 213 MiB and available memory minus heap use |
| 402 | `sys_tty_read` | reports 0 bytes read |
| 403 | `sys_tty_write` | appends bytes to the TTY buffer (4 MiB cap) |

Errors use 32-bit `CELL_E*` codes in r3 (`CELL_EINVAL`, `CELL_ENOMEM`,
`CELL_EFAULT`, `CELL_ESRCH`). Every other syscall fails loudly with the number
and the first arguments. PPU thread create/exit and cooperative blocking
semaphore/lwmutex waits are implemented in `ppc.rs`; other thread syscalls
(join/detach/yield), filesystem, event queues, SPU, PRX and RSX syscalls are
not implemented.

### 4b. Game execution — `exec.rs`

`run_disc(iso, max_steps)` and `run_disc_with_key(iso, key, max_steps)` open
the disc (with the optional per-disc key), read `PS3_GAME/USRDIR/EBOOT.BIN`
(limit 64 MiB), load it with `load_executable` (plain ELF or SELF; plaintext,
encrypted and zlib-compressed SELF segments are supported) and run it on the
PPE interpreter with the LV2 subset. `run_bytes` does the same for bytes.
`RunReport` reports the executable format, instructions executed, PC at stop,
TTY output and `RunStop::Exited(code)` or `RunStop::StepLimit`. The default
limit is 50,000,000 instructions. Unsupported SELF key revisions/self types,
`ET_DYN`/PRX modules, malformed import tables, unimplemented PRX imports
(error names library, NID, stub and HLE PC), non-executable `EBOOT.BIN` files
and unknown syscalls fail loudly. On the real GTA IV EBOOT the loader
succeeds, the OPD entry resolves to PC `0x10230` / TOC `0x113b270`, 194
imports are bound, and the run reaches 70,839,954 instructions: the SPURS
created by `cellSpursCreateTask` runs on the SPU interpreter, sets event flag
`0x195b400`, lets `cellSpursEventFlagWait` succeed and blocks in the
`WAIT_SIGNAL` syscall; `sysPrxForUser` `sys_ppu_thread_create` then creates a
second PPU thread, the cooperative scheduler blocks and wakes it on
semaphores, `sys_fs` `cellFsStat`, `cellFsOpen`, `cellFsLseek` and
`cellFsRead` handle `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` from the attached
disc (`cellFsOpen` returns fd 3, `cellFsLseek` writes position 0, `cellFsRead`
reads from the descriptor offset and advances it), `cellSysutilRegisterCallback`
stores its callback slots, `cellGcmInit2_xB70B4AD3` completes the minimal
local-memory GCM initialization (maps `0x301000` bytes at `0xC0000000`,
writes `CellGcmContextData` at `0x6E000000` and stores it at `*context`,
initializes `CellGcmControl` at `0x6E000040`, maps the label page at
`0x6E001000` and records `CellGcmConfig`), `cellGcmMapEaIoAddress` records
the 208 MiB EA-to-IO page mapping, `cellGcmGetConfiguration` writes the
recorded 24-byte config to the guest pointer, `cellGcmGetControlRegister`
returns the modeled control-register address `0x6E000040`,
`cellGcmGetLabelAddress` returns `0x6E001400` for index `0x40`,
`cellVideoOutGetState` writes the modeled 16-byte primary state (default 720p
16:9, updated by a successful `cellVideoOutConfigure`) and returns 0,
`cellVideoOutGetResolution` writes the modeled 4-byte 1280x720 resolution and
returns 0, `cellVideoOutGetResolutionAvailability` returns 1 for the modeled
primary 720p 16:9 mode at 70,487,443 instructions, `cellGcmSetFlipMode(2)`
records `requested_vsync=true` at 70,487,535 instructions,
`cellGcmSetDisplayBuffer` records display buffer 0 at 70,516,424 instructions,
`cellVideoOutConfigure` at 70,516,511 instructions no longer stops execution,
`cellGcmAddressToOffset` succeeds at 70,575,982 instructions (writes local
offset `0x00b08000` to `0x40087604`, returns 0),
`cellSpursJobGuardInitialize` succeeds at 70,639,516 instructions
(clears/fills the 0x80-byte job guard and returns 0),
`cellSpursJobGuardReset(0x4008c080)` succeeds at 70,639,533 instructions
(restores `ncount0` from `ncount1` and returns 0), `cellSpursRunJobChain(0x40087a00)`
succeeds at 70,640,213 instructions (validates the job chain and SPURS pointer,
sets `handlerDirty=1` and returns 0 at 70,640,214; no workload signal bit is
set because the model registers no workload state), and the run continues
199,740 instructions to 70,839,954 where it stops loudly at PC `0x6fa398`
(`std r7,0(r6)`) with `unmapped memory write at 0xc0f08080` (RSX local memory
beyond the `0x301000` bytes mapped at `0xC0000000`; not a missing import).

### 5. PRX / NID system-library layer — ET_EXEC imports and HLE subset implemented

- `PT_PROC_PRX_PARAM` / libstub parsing (`imports.rs`) and slot patching for
  `ET_EXEC` executables: each import slot becomes a `{code, toc}` descriptor
  whose code PC is an HLE trap intercepted by `Ppc64::step`.
- Implemented HLE handlers: `sysPrxForUser` `sys_initialize_tls`,
  `sys_lwmutex_create/lock/trylock/unlock/destroy` (24-byte model; owner
  `0xffffffff` free, per-thread owner id, attribute validation, recursive
  count, trylock/unlock error codes; lock blocks and unlock wakes waiters),
  `sys_time_get_system_time`, `sys_ppu_thread_get_id` (current thread id),
  `sys_ppu_thread_create` (validates arguments, resolves the OPD entry,
  allocates stack and TLS, writes the thread id and schedules the thread) and
  `sys_ppu_thread_exit` (ends the current thread),
  `_sys_process_atexitspawn`/`_sys_process_at_Exitspawn`; `sys_fs`
  `cellFsStat` (minimal VFS: `/` is a directory `IFDIR|0711` with size 258,
  block size 512 and uid/gid/time -1; device roots are directories whose
  size equals their block size: `/dev_bdvd` (block size 2048), `/app_home`
  (512) and `/dev_flash`, `/dev_flash2`, `/dev_flash3` (8192) are read-only
  with uid/gid -1, and `/dev_hdd0` (4096) is writable with uid/gid 0; paths
  below device roots return `CELL_ENOENT` when no backing file exists;
  unknown devices return `CELL_ENOTMOUNTED`; validates pointers, accepts
  paths up to 1024 bytes (1025 bytes return `CELL_ENAMETOOLONG`) and
  fills the 52-byte big-endian `CellFsStat`; when a disc image is attached
  (`Ppc64::set_disc_image`, `run_disc_with_key`, `ps3-run --disc`), paths
  below `/dev_bdvd` stat the disc file (mode `IFREG|0444` with real size, or
  `IFDIR|0555` with the mount block size), `sys_fs` `cellFsOpen` (validates
  `fd` and path, returns `CELL_EISDIR` for `/`, device roots and disc
  directories, opens `/dev_bdvd` files read-only from the attached disc,
  writes the next descriptor starting at 3 and tracks its size and offset 0;
  returns `CELL_ENOENT` for missing files and mounts without a backing store;
  flags other than `CELL_FS_O_RDONLY = 0` or non-null `arg`/`size` fail
  loudly), `sys_fs` `cellFsLseek` (validates `pos` for 8 mapped bytes
  (`CELL_EFAULT`), descriptor (`CELL_EBADF`), `whence` and resulting offset
  (`CELL_EINVAL`); supports `SEEK_SET`/`SEEK_CUR`/`SEEK_END`, allows seeking
  past EOF, writes the big-endian u64 absolute position and updates the
  descriptor offset; `pos` and the offset stay unchanged on errors), `sys_fs`
  `cellFsRead` (validates `nread` 8 mapped bytes (`CELL_EFAULT`), null `buf`
  (`CELL_EFAULT`), descriptor (`CELL_EBADF`), then the buffer range for the
  bytes available (`CELL_EFAULT`); reads from the descriptor offset using its
  stored disc-relative path, stops at EOF, advances the offset by the bytes
  read, writes the big-endian u64 byte count to `nread` and returns 0;
  zero-byte reads set `nread = 0` without touching `buf` or the offset;
  buffer/descriptor errors zero `nread` and leave the offset unchanged;
  invalid `nread` is left untouched), `sys_net`
  `sys_net_initialize_network_ex`; `cellNetCtlInit`/`Term`/`GetState`;
  `cellSysmodule` load/unload/is-loaded; `cellSysutil` `cellSysutilRegisterCallback`
  (stores `(func, userdata)` in 4 callback slots; slot >= 4 returns
  `CELL_SYSUTIL_ERROR_VALUE` `0x8002b102`; callbacks are stored, not invoked);
  `cellGcmSys` `cellGcmInit2_xB70B4AD3` (minimal RSX local-memory init for
  `is_main_memory=0`: maps `4096 + max(cmdSize, 32768)` bytes at `0xC0000000`
  (`0x301000` on the real EBOOT), writes `CellGcmContextData`
  `{begin=0xC0001000, end=0xC0007FFC, current=begin, callback=0}` at synthetic
  `0x6E000000`, stores that pointer at `*context`, records `CellGcmConfig`
  (local/io address `0xC0000000`, local size from the SDK version, 650/500 MHz)
  and returns 0; `is_main_memory` nonzero fails loudly, null/misaligned context
  pointers return `INVALID_VALUE`/`INVALID_ALIGNMENT`, an unmapped pointer
  fails loudly, and an already-mapped target page or mapping beyond the 256 MiB
  memory limit fails loudly before mapping; no RSX device context, FIFO
  consumer or overflow callback exists, and the control register is only a
  three-word `CellGcmControl` block at `0x6E000040`; no full local-memory
  mapping exists);
  `cellGcmSys` `cellGcmMapEaIoAddress` (RPCS3 page-map subset: nonzero `size`
  and 1 MiB-aligned `ea`/`io`/`size`, and initialized GCM else `FAILURE` `0x802100ff`;
  `size <= 512 MiB`, `io + size <= 256 MiB`, EA range inside the `0xC00`-page
  table and mapped guest memory else `CELL_EINVAL` `0x80010002`; records
  1 MiB page entries in `ea_to_io`/`io_to_ea` offset tables and returns 0;
  overlapping/duplicate remap fails loudly before state changes; no
  guest-visible offset table, address translation or unmap exists);
  `cellGcmSys` `cellGcmGetConfiguration` (RPCS3 void getter: writes the
  24-byte big-endian `CellGcmConfig` recorded by init to the guest pointer and
  leaves r3 unchanged; before init it is a no-op even for null/unmapped
  pointers; after init null, non-4-byte-aligned or unmapped 24-byte output
  ranges fail loudly with `Execution` because the function has no error
  return);
  `cellGcmSys` `cellGcmGetControlRegister` (RPCS3 getter: no arguments;
  returns 0 before init; after init returns the modeled control-register
  address `0x6E000040` in r3 zero-extended, where big-endian
  `CellGcmControl` put/get/ref are initialized to
  `0x1000`/`0x1000`/`0xffffffff` by init; no RSX FIFO consumer exists, so
  guest accesses change memory only);
  `cellGcmSys` `cellGcmGetLabelAddress` (RPCS3 getter: u8 index from the low
  8 bits of r3; after init returns the synthetic label slot
  `0x6E001000 + 0x10*index` in r3 zero-extended, 256 mapped 16-byte slots of
  plain writable guest memory; init maps the zeroed label page and accounts
  for it in the memory limit and overlap checks; fails loudly before init;
  no RSX consumer reads or writes labels);
  `cellGcmSys` `cellGcmSetFlipMode` (RPCS3 void setter: low 32 bits of r3
  are mode; stores `requested_vsync = (mode == 2)` in a renderer boolean
  independent of GCM init and clears it for other modes; high 32 bits ignored;
  leaves all 64 bits of r3 unchanged; no GCM init check, error return or guest
  memory access; no RSX backend consumes it);
  `cellGcmSys` `cellGcmSetDisplayBuffer` (RPCS3 error_code setter: u8 id in
  low 8 bits of r3, u32 offset/pitch/width/height in low 32 bits of r4-r7;
  high bits ignored; id > 7 returns `CELL_GCM_ERROR_FAILURE` `0x802100ff`;
  after init records the four fields in one of eight internal
  `CellGcmDisplayInfo` slots, raises the display-buffer count to at least
  `id + 1` and returns 0; a valid call before init fails loudly; no
  guest-visible display-info array or RSX consumer exists);
  `cellGcmSys` `cellGcmAddressToOffset` (RPCS3 `error_code
  cellGcmAddressToOffset(u32 address, u32 *offset)`: address in the low 32 bits
  of r3 and output pointer in the low 32 bits of r4, high bits ignored; fails
  loudly before init because no offset table exists; maps
  `address - local_address` when that 32-bit wrapping subtraction is below
  `local_size`; otherwise looks up the 1 MiB EA page `address >> 20` in the
  `0xC00`-entry `ea_to_io` table and accepts `(io_page << 20) | (address &
  0xFFFFF)` only when `io_page << 20` is below the modeled 256 MiB main-memory
  size `0x10000000`; an unmapped `0xffff` sentinel, an IO page at or above
  256 MiB or an EA page outside the table returns `CELL_GCM_ERROR_FAILURE`
  `0x802100ff` without writing `*offset` and before any output-pointer check;
  on success writes the big-endian u32 offset and returns 0; a null or
  unmapped 4-byte output range on the success path fails loudly; no RSX IO
  space or consumer exists);
  `cellSysutil` `cellVideoOutGetState` (RPCS3/PSL1GHT getter: u32 videoOut,
  u32 deviceIndex, 16-byte `CellVideoOutState *state`; null state returns
  `ILLEGAL_PARAMETER` `0x8002b222` first; primary `videoOut=0` has one device,
  secondary `videoOut=1` has zero; out-of-range deviceIndex or secondary
  returns `DEVICE_NOT_FOUND` `0x8002b224`; other videoOut returns
  `UNSUPPORTED_VIDEO_OUT` `0x8002b225`; primary device 0 writes a modeled
  big-endian state (default enabled=0, RGB=1, zero reserved, 720p
  resolutionId=2, progressive scanMode=1, conversion=0, 16:9 aspect=2, zero
  reserved, 59.94 Hz refreshRates=1; after a successful `cellVideoOutConfigure`
  it reports the recorded resolutionId and resolved aspect) and returns 0;
  unmapped 16-byte output fails loudly; no video output backend exists);
  `cellSysutil` `cellVideoOutGetResolution` (RPCS3 `_IntGetResolutionInfo`
  lookup: u32 resolutionId and 4-byte `CellVideoOutResolution *resolution` in
  the low 32 bits of r3/r4; null pointer returns `ILLEGAL_PARAMETER`
  `0x8002b222` first; known IDs write big-endian `u16 width`/`u16 height` and
  return 0 (720=2 -> 1280x720 plus the other RPCS3 table IDs); unknown IDs
  return `ILLEGAL_PARAMETER` `0x8002b222` without writing; unmapped 4-byte
  output for a known ID fails loudly; no video backend exists);
  `cellSysutil` `cellVideoOutGetResolutionAvailability` (RPCS3 boolean
  availability: low 32 bits of r3-r6 are u32 videoOut, resolutionId, aspect and
  option; high 32 bits and r7 ignored; valid videoOut returns 0/1 in r3, 1
  only for primary output=0 with resolutionId 720 (2) and aspect AUTO (0) or
  modeled 16:9 (2); all other resolution IDs/aspects and secondary output=1
  return 0; other videoOut returns `UNSUPPORTED_VIDEO_OUT` `0x8002b225`;
  option ignored; stereo disabled so 3D/dualview modes stay 0; no guest memory
  access; no video backend exists);
  `cellSysutil` `cellVideoOutConfigure` (RPCS3 error_code config setter: u32
  videoOut, 16-byte `CellVideoOutConfiguration *config`, option and waitForEvent
  in the low 32 bits of r3-r6, high bits ignored; checks in RPCS3 order: null
  config returns `ILLEGAL_PARAMETER` `0x8002b222` first, zero pitch returns
  `PARAMETER_OUT_OF_RANGE` `0x8002b223`, resolutionId 0x92/0xa1 returns
  `ILLEGAL_CONFIGURATION` `0x8002b221`, unknown ID or ID >= 0x81 with stereo
  disabled returns `UNSUPPORTED_DISPLAY_MODE` `0x8002b226`; success records
  resolutionId/format/pitch and resolves aspect (4:3 stays 4:3; AUTO or unknown
  becomes modeled 16:9), sets `requested_vsync=true`, returns 0, and updates the
  modeled resolutionId/aspect reported by `cellVideoOutGetState` for primary
  device 0; `videoOut`, `option`, `waitForEvent`, format and aspect are not
  validated and `option` is never dereferenced; unmapped 16-byte config fails
  loudly; no video backend exists);
  `cellSysutilAvconfExt` `cellVideoOutSetGamma`;
  `cellSpurs` `cellSpursJobGuardInitialize` (RPCS3 error_code wrapper: low
  32 bits of r3-r5 are jobChain/jobGuard/notifyCount and low 8 bits of r6/r7
  are requestSpuCount/autoReset, high bits ignored; null jobChain or jobGuard
  returns `CELL_SPURS_JOB_ERROR_NULL_POINTER` `0x80410a11` first, either
  pointer not 128-byte aligned returns `CELL_SPURS_JOB_ERROR_ALIGN`
  `0x80410a10`, then the mapped 0x110-byte job chain is checked and
  `workloadId` at +0x74 >= 32 returns `CELL_SPURS_JOB_ERROR_INVAL`
  `0x80410a02`; success zeroes the mapped 0x80-byte job guard and writes
  `ncount0` +0x00 and `ncount1` +0x04 = notifyCount, `jobChain` +0x08,
  `requestSpuCount` +0x10 and `autoReset` +0x20 as u32, `zero` +0x30 = 0, and
  returns 0; errors leave the guard untouched; unmapped/partially mapped
  jobChain or jobGuard fails loudly with `Execution` before any write);
  `cellSpurs` `cellSpursJobGuardReset` (RPCS3 error_code wrapper: low 32 bits
  of r3 are the job guard pointer, high bits ignored; null pointer returns
  `CELL_SPURS_JOB_ERROR_NULL_POINTER` `0x80410a11` first, pointer not 128-byte
  aligned returns `CELL_SPURS_JOB_ERROR_ALIGN` `0x80410a10`, then the mapped
  0x80-byte job guard is required (unmapped fails loudly with `Execution`);
  success writes `ncount0` +0x00 from `ncount1` +0x04 big-endian, leaves all
  other guard bytes untouched and returns 0); `cellSpurs` `cellSpursRunJobChain`
  (RPCS3 error_code wrapper: low 32 bits of r3 are the job chain pointer, high
  bits ignored; null -> `CELL_SPURS_JOB_ERROR_NULL_POINTER` `0x80410a11` first,
  not 128-byte aligned -> `CELL_SPURS_JOB_ERROR_ALIGN` `0x80410a10`, mapped
  0x110-byte job chain required (else loud `Execution`), `workloadId` +0x74
  >= 32 -> `CELL_SPURS_JOB_ERROR_INVAL` `0x80410a02`, `jmVer` +0x2d <= 1 ->
  `CELL_SPURS_JOB_ERROR_PERM` `0x80410a09`; reads big-endian u64 `spurs` +0x78
  using low 32 bits: null/misaligned -> policy errors `0x80410811`/`0x80410810`
  unchanged, aligned mapped pointer required through +0xd70 (else loud
  `Execution`), performs `cellSpursSendWorkloadSignal` with its result ignored
  (sets bit `0x8000 >> (wid % 16)` in `wklSignal1` +0x70 or `wklSignal2` +0x78
  only for a valid enabled runnable workload with no exception) and
  `cellSpursWakeUp` (nonzero exception -> `CELL_SPURS_JOB_ERROR_STAT`
  `0x80410a0f`; else sets `handlerDirty` +0xd64=1 and returns 0; `handlerWaiting`
  left unchanged, no handler thread; the model registers no workload state);
  `cellSpurs` subset:
  attribute/initialize,
  job-chain attribute initialize/halt-on-error/create, job-guard initialize/reset/run-chain, taskset create,
  event-flag initialize/attach/wait/try-wait, task LS-pattern/context-size/
  generate-LS-pattern, and `cellSpursCreateTask` (fills and validates guest
  structures, builds the task from its `TaskInfo` and ELF, runs it on the SPU
  interpreter until it blocks or exits; the task signals the event flag that
  lets `cellSpursEventFlagWait` pass; no LV2 event-queue backend, scheduler or
  wakeup path yet; a blocking event-flag wait without a ready event fails
  loudly); all 38 public
  `cellSync` exports plus the four hidden `_cellSyncLFQueue...2` NIDs (`Mutex`,
  `Barrier`, `Rwm`, `Queue`, `LFQueue`: structure validation, RPCS3 error
  codes, single-thread operations/getters, SDK-version-dependent LFQueue init,
  LFQueue ANY2ANY low-level reserve/complete push/pop; blocking waits and
  waiter callbacks fail loudly; LFQueue event-queue attach/detach with
  `num > 0` fails loudly).
- Unknown NIDs fail loudly with library, NID, name, stub and HLE PC. The
  real EBOOT calls `cellGcmSys` `cellGcmSetFlipMode` (NID `0x4ae8d215`, stub
  `0xe7658c`, HLE PC `0x3f01012c`, LR `0xa16464`; r3=2 (VSYNC), r4=`0x500`,
  r5=`0x2d0`, r6=`0x19f4ebc`, r7=`0x19f4ec0`) at 70,487,535 instructions, which
  records `requested_vsync=true` and leaves r3 unchanged, then
  `cellGcmSetDisplayBuffer` (NID `0xa53d12ae`, stub `0xe7660c`, HLE PC
  `0x3f01013c`, LR `0xa1667c`; r3=0 id, r4=`0x400000` offset, r5=`0x1400` pitch,
  r6=`0x500` width, r7=`0x2d0` height) at 70,516,424 instructions, which returns
  0 and records display buffer 0, then `cellSysutil` `cellVideoOutConfigure` at
  70,516,511 instructions (stub `0xe7676c`, HLE PC `0x3f010168`, LR `0xa16718`;
  r3=0 videoOut, r4=`0x7ffefa28` config pointer, r5=0 option, r6=1 waitForEvent,
  r7=`0x2d0`) is accepted and no longer blocks, `cellGcmSys`
  `cellGcmAddressToOffset` (NID `0x21ac3697`, stub `0xe7652c`, HLE PC
  `0x3f010120`, LR `0xa0a358`; r3=`0xc0b08000` address, r4=`0x40087604` offset
  pointer, r5=`0x40087980`, r6=`0x40087980`, r7=`0x40087940`) succeeds at
  70,575,982 instructions (writes local offset `0x00b08000` to `0x40087604`,
  returns 0), `cellSpurs` `cellSpursJobGuardInitialize` (NID `0x68aaeba9`, stub
  `0xe76e8c`, HLE PC `0x3f01024c`, LR `0xa0a774`; r3=`0x40087a00` job chain
  pointer, r4=`0x4008c080` job guard pointer, r5=1 notifyCount, r6=0
  requestSpuCount, r7=1 autoReset) succeeds at 70,639,516 instructions
  (clears/fills the 0x80-byte job guard and returns 0),
  `cellSpursJobGuardReset` (NID `0x00af2519`, stub `0xe76d2c`, HLE PC
  `0x3f010220`, LR `0xa0a72c`; r3=`0x4008c080` job guard pointer,
  r4=`0x4008c080`, r5=0, r6=0, r7=1, r8=4, r9=`0x7ffef950`, r10=5, r11=5,
  r12=`0x3f000440`, r29=0) succeeds at 70,639,533 instructions (restores
  `ncount0` from `ncount1` and returns 0), and `cellSpurs` `cellSpursRunJobChain`
  (NID `0xf31731bb`, stub `0xe7710c`, HLE PC `0x3f01029c`, LR `0xa0a6b0`;
  r3=`0x40087a00` job chain pointer, r4=`0x4008c800`, r5=0, r6=0, r7=1, r8=4,
  r9=`0x10`, r10=5, r11=5, r12=`0x3f000538`, r29=`0x780`) succeeds at
  70,640,213 instructions: it validates the job chain (`jmVer=2`,
  `workloadId=6`) and SPURS pointer `0x1939b80`, sends the workload signal
  (ignored result; no signal bit is set because the model registers no
  workload state) and wakes up (sets `handlerDirty=1`; returns 0 at 70,640,214
  instructions). Execution continues 199,740 instructions to 70,839,954 and
  stops loudly at PC `0x6fa398` (`std r7,0(r6)`, LR `0xa20174`;
  r6=`0xc0f08080` store address, r7=`0x81e9c00000000`) with
  `unmapped memory write at 0xc0f08080`: RSX local memory beyond the
  `0x301000` bytes mapped at `0xC0000000` is not mapped (not a missing import;
  no next import NID).
  The call sequence begins after the SPU task sets event flag
  `0x195b400`, blocks in `WAIT_SIGNAL`, the first worker PPU thread blocks and
  wakes on semaphores, `sys_fs` `cellFsStat`, `cellFsOpen`, `cellFsLseek` and
  `cellFsRead` handle `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` from the attached
  disc (`cellFsOpen` returns fd 3, `cellFsLseek` returns position 0,
  `cellFsRead` reads 20 bytes and advances the offset),
  `cellSysutilRegisterCallback` stores its callback slots, and
  `cellGcmInit2_xB70B4AD3` maps `0x301000` bytes at `0xC0000000`, writes
  `CellGcmContextData` at `0x6E000000`, stores it at `*context`,
  initializes `CellGcmControl` at `0x6E000040`, maps the label page at
  `0x6E001000` and records `CellGcmConfig`,
  then `cellGcmMapEaIoAddress` records the `0x40000000`/IO 0/`0x0d000000` page
  mapping and returns 0, `cellGcmGetConfiguration` writes the recorded 24-byte
  config to `0x7ffefa48` and returns void, `cellGcmGetControlRegister`
  returns `0x6E000040`, `cellGcmGetLabelAddress(0x40)` returns
  `0x6E001400`, `cellVideoOutGetState(0, 0, 0x7ffefa18)` returns 0 after
  writing the modeled 16-byte state (default 720p 16:9 before configure),
  `cellVideoOutGetResolution(2,
  0x7ffefa10)` returns 0 after writing the modeled 4-byte 1280x720
  resolution, and `cellVideoOutGetResolutionAvailability(0, 2, 2, 0)` returns
  1 for the modeled primary 720p 16:9 mode at 70,487,443 instructions.
  `imports.rs` names `cellGcmSys` NID `0xb70b4ad3` as
  `cellGcmInit2_xB70B4AD3`, NID `0x63441cb4` as `cellGcmMapEaIoAddress`, NID
  `0xe315a0b2` as `cellGcmGetConfiguration`, NID `0xa547adde` as
  `cellGcmGetControlRegister`, NID `0xf80196c1` as `cellGcmGetLabelAddress`,
  `cellSysutil` NID `0x887572d5` as `cellVideoOutGetState`, NID `0xe558748d` as
  `cellVideoOutGetResolution`, NID `0xa322db75` as
  `cellVideoOutGetResolutionAvailability`, `cellGcmSys` NID `0x4ae8d215` as
  `cellGcmSetFlipMode`, `cellGcmSys` NID `0xa53d12ae` as
  `cellGcmSetDisplayBuffer` (implemented), `cellSysutil` NID `0x0bae8772` as
  `cellVideoOutConfigure` (implemented), `cellGcmSys` NID `0x21ac3697` as
  `cellGcmAddressToOffset` (implemented), `cellSpurs` NID `0x68aaeba9` as
  `cellSpursJobGuardInitialize` (implemented), `cellSpurs` NID `0x00af2519`
  as `cellSpursJobGuardReset` (implemented) and `cellSpurs` NID `0xf31731bb`
  as `cellSpursRunJobChain` (implemented).
- Not started: `ET_DYN`/PRX loading, export tables, relocation tables, the
  remaining SPURS scheduling/wakeup runtime, most `sys_fs`/filesystem imports,
  `cellSysutilCheckCallback`/callback delivery, the remaining `cellGcmSys`
  path (report addresses, main-memory RSX I/O space/reverse
  translation/unmap, overflow callback), and most other `cellSpurs`/PRX/NID
  HLE libraries (next blocker is non-import RSX local-memory mapping beyond
  the `0x301000` bytes mapped at `0xC0000000`),
  remaining PPU thread syscalls
  (join/detach/yield) and LV2 event queues.

### 6. RSX GPU backend — shader translation implemented; command stream not started

- `rsx.rs`: parses big-endian CgBinaryProgram shader blobs (profiles 7003
  vertex and 7004 fragment: 32-byte header, profile domain header, RSX/NV47
  microcode) and translates a documented opcode subset to GLSL 330 text:
  vertex vector/scalar arithmetic, dot products, compares, min/max/frac/floor
  and basic scalar ops; all 22 outputs `o[0..21]` start as `vec4(0, 0, 0, 1)`;
  fragment arithmetic, dot products, compares, LRP, RCP/RSQ/EX2/LG2, SIN/COS,
  DIV, swizzles, negate, abs, write masks, scale, saturate, precision clamps
  and inline 4-lane constants. Destination precision clamps and source
  precision modifiers use GLSL helpers that mirror RPCS3's
  FragmentProgramDecompiler (`_pb_precision_clamp`, `_pb_f16_quantize`,
  `_pb_f16_32_clamp`); MIN, MAX, FRC, LG2, COS and SIN are exempt from the
  destination clamp, like RPCS3. Texture fetches (TEX/TXP/TXD/TXB/TXL), KIL,
  a non-zero pixel-kill header flag, depth replacement (`depth_replace`),
  packs/unpacks, derivatives, flow control, fp16 registers, condition-code
  registers (including any vertex `cond_update`), indexed constant reads,
  vertex branches/calls and other unsupported opcodes fail loudly with the
  opcode name and instruction index. The translator emits GLSL text only;
  it does not compile or draw with it.
- `shaders.rs`: `precompile(iso, cache_dir)` scans `EBOOT.BIN` (up to 64 MiB)
  and loose `.vpo .fpo .cgb .sprx .self .elf .bin` files (up to 16 MiB each)
  for CgBinaryProgram profile magic, translates every shader found and writes
  `<vp|fp>-<sha256>.glsl` (deduped by kind and microcode) plus `manifest.txt`.
  No shaders found, or any untranslatable shader, fails loudly and writes
  nothing. `.rpf` packages are not scanned yet: the RPF parser exists in
  `rpf.rs`, but shader precompilation does not read package contents yet.
- Not started: RSX command buffers and method calls, resources, a host GPU
  backend (Vulkan or Direct3D 12) that compiles and draws with the GLSL, and
  presentation.

### 7. Host services — not started

Window, input, audio, storage and timing behind host-agnostic interfaces.

### 8. Windows launcher — implemented

`crates/tombox-launcher` builds `playbox-launcher.exe`:

- saves a game folder and selected ISO in `%APPDATA%\PlayBox\launcher.conf`
  and scans the folder for direct-child `.iso` files;
- calls `tombox_ps3::shaders::precompile` for "Compile Shaders Now" and for
  the "compile shaders on launch" option and writes the GLSL cache and
  manifest to `%LOCALAPPDATA%\PlayBox\shader-cache`; a shader step that fails
  stops the launch and shows the error;
- calls `tombox_ps3::boot::preflight_with_key` on launch (with the saved or `--dkey` disc key) and shows its real steps and
  blockers; when the preflight passes it calls
  `tombox_ps3::run_disc_with_key` with the key (50 million instruction limit)
  and logs TTY output, instruction count and
  `GameExited { code, steps }` or `RunLimitReached { steps }`, or
  `ExecutionFailed` with the error;
- is packaged as a per-user x64 MSI (WiX v6, `WixUI_InstallDir`, so the user
  can choose the install folder) by `tools/build-launcher-msi.sh`, which signs
  the exe and the MSI with `tools/sign-artifact.sh` using the self-signed
  `CN=PlayBox` certificate created and trusted by
  `tools/create-self-signed-cert.sh`.

## Design rules

1. **Fail loud.** Unsupported relocations, imports, partition maps, encryption
   or instructions produce an explicit error naming the feature.
2. **Evidence-gated.** Build each subsystem from observed disc/binary facts and
   documented formats. Do not invent structures.
3. **Zero-dependency parsers.** Untrusted game images are parsed by small,
   bounds-checked, auditable Rust modules.
4. **Host code behind interfaces.** Keep OS/GPU specifics behind traits so the
   core stays testable.
5. **Independently testable.** Each subsystem ships with synthetic fixtures and
   tests before game integration.

## Data flow to "first frame" (target path)

1. Open the disc image and read `PARAM.SFO`. — done
2. Locate and parse `EBOOT.BIN` (SELF or ELF) and the RPF2/RPF3 packages. — done for plain data and, with the disc key, for the retail test disc: disc sectors are decrypted on read, all 38 `.rpf` packages parse (RAGE TOC decrypted, compressed files inflate), and the `EBOOT.BIN` SELF metadata (7 sections, 52 keys) plus 5 encrypted segments decrypt with the built-in public APP loader key revision `0x0001` (0 compressed segments)
3. Load the ELF segments and PRX dependencies. — plain ELF64 ET_EXEC and SELF payload loading done, including the real `EBOOT.BIN` payload (28,467,200 bytes mapped = `0x1b26000`); ET_EXEC PRX import tables are parsed and bound to HLE descriptors; loaded PRX/`ET_DYN` dependencies not started
4. Start the Cell PPE at the entry point with the LV2 environment. — PPE interpreter (including VMX subset, `mftb`, FP estimates), ET_EXEC/SELF loader with PS3 OPD entry resolution, PS3 process-entry registers/TLS, LV2 syscall subset and cooperative PPU thread execution done; real EBOOT execution resolves entry `0x10e6e20` to PC `0x10230` / TOC `0x113b270`, binds 15 libraries / 194 imports, reaches 70,839,954 instructions (including the first SPURS task on the SPU interpreter, which signals `cellSpursEventFlagWait` and blocks in `WAIT_SIGNAL`, the first worker PPU thread with semaphore blocking/wakeup, and `sys_fs` `cellFsStat`/`cellFsOpen`/`cellFsLseek`/`cellFsRead` handling `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` from the attached disc), `cellSysutilRegisterCallback` succeeds, `cellGcmInit2_xB70B4AD3` completes the minimal local-memory GCM initialization, `cellGcmMapEaIoAddress` records the 208 MiB EA/IO page mapping, `cellGcmGetConfiguration` writes the recorded 24-byte config to the guest pointer, `cellGcmGetControlRegister` returns the modeled control-register address `0x6E000040`, `cellGcmGetLabelAddress(0x40)` returns the mapped label slot `0x6E001400`, `cellVideoOutGetState` writes the modeled 16-byte primary state (default 720p 16:9 before configure) and returns 0, `cellVideoOutGetResolution` writes the modeled 4-byte 1280x720 resolution and returns 0, `cellVideoOutGetResolutionAvailability` returns 1 for the modeled primary 720p 16:9 mode at 70,487,443 instructions, `cellGcmSetFlipMode(2)` records `requested_vsync=true` at 70,487,535 instructions, `cellGcmSetDisplayBuffer` records display buffer 0 at 70,516,424 instructions, `cellVideoOutConfigure` at 70,516,511 instructions no longer stops execution, `cellGcmAddressToOffset` succeeds at 70,575,982 instructions (writes local offset `0x00b08000` to `0x40087604` and returns 0), `cellSpursJobGuardInitialize` succeeds at 70,639,516 instructions (clears/fills the 0x80-byte job guard and returns 0), `cellSpursJobGuardReset` (NID `0x00af2519`, stub `0xe76d2c`, HLE PC `0x3f010220`) succeeds at 70,639,533 instructions (restores `ncount0` from `ncount1` and returns 0), `cellSpursRunJobChain(0x40087a00)` succeeds at 70,640,213 instructions (validates the job chain and SPURS pointer, sets `handlerDirty=1` and returns 0 at 70,640,214; no workload signal bit is set), and execution continues 199,740 instructions to 70,839,954 where it stops loudly at PC `0x6fa398` (`std r7,0(r6)`) with `unmapped memory write at 0xc0f08080` (RSX local memory beyond the mapped `0x301000`-byte command buffer at `0xC0000000`; not a missing import)
5. Serve syscalls and PRX imports from HLE libraries. — LV2 subset done (including semaphores, cooperative PPU thread create/exit/blocking and `sys_spu_initialize`); ET_EXEC import HLE subset done (TLS, lwmutex, system time, thread id/create/exit, atexit, `sys_fs` `cellFsStat`/`cellFsOpen`/`cellFsLseek`/`cellFsRead` minimal VFS with attached-disc `/dev_bdvd` read and descriptor offsets, net init/netctl, sysmodule, video gamma, cellSysutilRegisterCallback, minimal `cellGcmSys` `cellGcmInit2_xB70B4AD3` local-memory init, `cellGcmMapEaIoAddress` page-map recording, `cellGcmGetConfiguration` config copy, `cellGcmGetControlRegister` control-register address return, `cellGcmGetLabelAddress` label-slot return, `cellGcmSetFlipMode` requested-vsync boolean recording, `cellGcmSetDisplayBuffer` display-buffer slot/count recording, `cellGcmAddressToOffset` local/EA-to-IO offset translation, `cellSpursJobGuardInitialize`/`cellSpursJobGuardReset`/`cellSpursRunJobChain` job-guard validation/initialization/reset and job-chain run, `cellVideoOutConfigure` config validation/recording, `cellVideoOutGetState` modeled state return, `cellVideoOutGetResolution` modeled resolution return, `cellVideoOutGetResolutionAvailability` modeled primary availability return, cellSpurs attribute/job-chain/taskset/event-flag/task bookkeeping and `cellSpursCreateTask` SPU task execution, all 38 public cellSync exports plus hidden ...2 NIDs with ANY2ANY low-level push/pop; blocking waits/waiter callbacks fail loudly); remaining `sys_fs`/filesystem imports, RSX local-memory mapping beyond the `0x301000`-byte command buffer, the remaining `cellGcmSys` path (report addresses, main-memory RSX I/O space/reverse translation/unmap, overflow callback) and `cellSysutil` callbacks and the RSX display/flip path (next blocker is a non-import RSX local-memory write error), LV2 event queues, SPURS scheduling/wakeup, remaining thread syscalls and most other PRX/NID libraries are not started
6. Initialize the RSX GPU backend and present the first frame. — CgBinaryProgram to GLSL 330 text translation done; command stream, host GPU backend and presentation not started
