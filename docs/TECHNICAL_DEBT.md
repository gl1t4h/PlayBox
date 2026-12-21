# Technical Debt / Known Gaps / Unverified Assumptions

Honest ledger for the PS3 port. Updated continuously.

## Not implemented

- **Cell SPU emulation**: integer interpreter subset implemented in `spu.rs`
  (96 mnemonics, local store, MFC channels/DMA, SPURS syscalls; one task at a
  time). Not implemented: FP/decimal/remaining vector instructions, SPU JIT,
  scheduler/multi-task context switching, SPURS wakeup/signalling
  (`_cellSpursSendSignal`, PPU-to-SPU event notification), workload-flag
  handling beyond blocking, and LV2 event queues. See "SPU interpreter
  (`spu.rs`)" below.
- **Cell PPE interpreter gaps**: see "PPE interpreter (`ppc.rs`)" below.
- **LV2 syscalls beyond the subset** (filesystem, event queues, remaining
  PPU thread syscalls such as join/detach/yield, mutex/cond/rwlock, SPU, PRX,
  RSX, ...): not implemented. See "LV2 syscall subset (`lv2.rs`)" below.
- **PRX / NID system-library layer**: partial. `ET_EXEC` `PT_PROC_PRX_PARAM`
  libstub import slots are parsed and bound to HLE descriptors (`imports.rs`),
  and a small HLE subset is implemented (`sys_initialize_tls`, `sys_lwmutex_*`,
  `sys_time_get_system_time`, `sys_ppu_thread_get_id`,
  `sys_ppu_thread_create` with OPD entry and per-thread stack/TLS,
  `sys_ppu_thread_exit`, atexit handlers,
  `sys_net_initialize_network_ex`, `cellNetCtl*`, `cellSysmodule*`,
  `cellSysutilRegisterCallback` (4 callback slots; stores `(func, userdata)`;
  slot >= 4 returns `CELL_SYSUTIL_ERROR_VALUE` `0x8002b102`; callbacks are
  stored, not invoked), `cellGcmSys` `cellGcmInit2_xB70B4AD3` (minimal RSX
  local-memory init: maps `4096 + max(cmdSize, 32768)` bytes at `0xC0000000`,
  writes `CellGcmContextData` `{begin=0xC0001000, end=0xC0007FFC,
  current=begin, callback=0}` at synthetic `0x6E000000`, initializes
  big-endian `CellGcmControl` (`put`/`get`/`ref` =
  `0x1000`/`0x1000`/`0xffffffff`) at `0x6E000040`, stores the context pointer
  at `*context`, records `CellGcmConfig`; `is_main_memory` nonzero, unmapped
  pointers, already-mapped target pages and mappings beyond the 256 MiB memory
  limit fail loudly; null/misaligned context pointers return
  `INVALID_VALUE`/`INVALID_ALIGNMENT`; no RSX device context, FIFO consumer,
  overflow callback or full local-memory mapping), `cellGcmSys`
  `cellGcmMapEaIoAddress` (RPCS3 page-map subset: nonzero `size` and
  1 MiB-aligned `ea`/`io`/`size`, and initialized GCM else `CELL_GCM_ERROR_FAILURE`
  `0x802100ff`; `size <= 512 MiB`, `io + size <= 256 MiB`, EA range inside
  the 0xC00-page table and mapped guest memory else `CELL_EINVAL`
  `0x80010002`; records 1 MiB EA/IO page entries in 0xC00/0x200 u16 tables
  and returns 0; overlapping/duplicate remap fails loudly before state
  changes; no guest-visible offset table, address translation or unmap yet),
  `cellGcmSys` `cellGcmGetConfiguration` (RPCS3 void getter: after init writes
  the 24-byte big-endian `CellGcmConfig` to the guest pointer and leaves r3
  unchanged; before init it is a no-op even for null/unmapped pointers; after
  init null, non-4-byte-aligned or unmapped 24-byte output ranges fail loudly
  with `Execution`),
  `cellGcmSys` `cellGcmGetControlRegister` (RPCS3 getter: no arguments;
  returns 0 before init; after init returns the modeled control-register
  address `0x6E000040` in r3 zero-extended, where big-endian
  `CellGcmControl` put/get/ref are initialized to
  `0x1000`/`0x1000`/`0xffffffff` by init; no RSX FIFO consumer exists),
  `cellGcmSys` `cellGcmGetLabelAddress` (RPCS3 getter: u8 index from the low
  8 bits of r3; after init returns the synthetic label slot
  `0x6E001000 + 0x10*index` in r3 zero-extended, 256 mapped 16-byte slots of
  plain writable guest memory; init maps the zeroed label page and accounts
  for it in the memory limit and overlap checks; fails loudly before init;
  no RSX consumer reads or writes labels),
  `cellGcmSys` `cellGcmSetFlipMode` (RPCS3 void setter: low 32 bits of r3 are
  mode; stores `requested_vsync = (mode == 2)` in a renderer boolean
  independent of GCM init and clears it for other modes; high 32 bits ignored;
  leaves all 64 bits of r3 unchanged; no GCM init check, error return or guest
  memory access; no RSX backend consumes it),
  `cellGcmSys` `cellGcmSetDisplayBuffer` (RPCS3 error_code setter: u8 id in
  low 8 bits of r3, u32 offset/pitch/width/height in low 32 bits of r4-r7;
  high bits ignored; id > 7 returns `CELL_GCM_ERROR_FAILURE` `0x802100ff`;
  after init records the four fields in one of eight internal
  `CellGcmDisplayInfo` slots, raises the display-buffer count to at least
  `id + 1` and returns 0; a valid call before init fails loudly; no
  guest-visible display-info array or RSX consumer exists),
  `cellSysutil` `cellVideoOutGetState` (RPCS3/PSL1GHT getter: u32 videoOut,
  u32 deviceIndex, 16-byte `CellVideoOutState *state`; null state returns
  `ILLEGAL_PARAMETER` `0x8002b222` first; primary `videoOut=0` has one device,
  secondary has zero; out-of-range deviceIndex or secondary returns
  `DEVICE_NOT_FOUND` `0x8002b224`; other videoOut returns
  `UNSUPPORTED_VIDEO_OUT` `0x8002b225`; primary device 0 writes a modeled
  big-endian state (default enabled=0, RGB=1, zero reserved, 720p
  resolutionId=2, progressive scanMode=1, conversion=0, 16:9 aspect=2, zero
  reserved, 59.94 Hz refreshRates=1; after a successful `cellVideoOutConfigure`
  it reports the recorded resolutionId and resolved aspect) and returns 0;
  unmapped 16-byte output fails loudly; high 32 bits ignored; no video backend),
  `cellSysutil` `cellVideoOutGetResolution` (RPCS3 `_IntGetResolutionInfo`
  lookup: u32 resolutionId and 4-byte `CellVideoOutResolution *resolution` in
  the low 32 bits of r3/r4; null pointer returns `ILLEGAL_PARAMETER`
  `0x8002b222` first; known IDs write big-endian `u16 width`/`u16 height` and
  return 0 (720=2 -> 1280x720, 1080=1 -> 1920x1080, 480=4 -> 720x480,
  576=5 -> 720x576, 0x0a-0x0d, raw 0x64/0x82/0x83/0x92/0xa1, 3D/dualview
  0x81/0x88-0x8b/0x91/0x98-0x9b); unknown IDs return `ILLEGAL_PARAMETER`
  `0x8002b222` without writing; unmapped 4-byte output for a known ID fails
  loudly; high 32 bits ignored; no video backend),
  `cellSysutil` `cellVideoOutGetResolutionAvailability` (RPCS3 boolean
  availability: low 32 bits of r3-r6 are u32 videoOut, resolutionId, aspect and
  option; high 32 bits and r7 ignored; valid videoOut returns 0/1 in r3, 1
  only for primary output=0 with resolutionId 720 (2) and aspect AUTO (0) or
  modeled 16:9 (2); all other resolution IDs/aspects and secondary output=1
  return 0; other videoOut returns `UNSUPPORTED_VIDEO_OUT` `0x8002b225`;
  option ignored; stereo disabled so 3D/dualview modes stay 0; no guest memory
  access; no video backend),
  `cellSysutil` `cellVideoOutConfigure` (RPCS3 error_code config setter: low
  32 bits of r3-r6 are u32 videoOut, 16-byte big-endian
  `CellVideoOutConfiguration` pointer, option and waitForEvent; high bits
  ignored; null config returns `ILLEGAL_PARAMETER` `0x8002b222` first; zero
  pitch returns `PARAMETER_OUT_OF_RANGE` `0x8002b223`; resolutionId 0x92/0xa1
  returns `ILLEGAL_CONFIGURATION` `0x8002b221`; unknown ID or ID >= 0x81 with
  stereo disabled returns `UNSUPPORTED_DISPLAY_MODE` `0x8002b226`; success
  records resolutionId/format/pitch and resolves aspect (4:3 stays 4:3, AUTO
  or unknown becomes modeled 16:9), sets `requested_vsync=true`, returns 0 and
  updates the resolutionId/aspect `cellVideoOutGetState` reports for primary
  device 0; `videoOut`, `option`, `waitForEvent`, format and aspect are not
  validated and `option` is never dereferenced; unmapped 16-byte config fails
  loudly; no video backend),
  `cellVideoOutSetGamma`, a `cellSpurs` subset (attribute/initialize,
  job-chain, taskset, event-flag and task bookkeeping) plus all 38 public
  `cellSync` exports and the four hidden `_cellSyncLFQueue...2` NIDs: `Mutex`,
  `Barrier`, `Rwm`, `Queue` and `LFQueue`; LFQueue ANY2ANY low-level push/pop
  and the `cellSpursEventFlagSet`/`Wait`/`TryWait` handlers are implemented,
  while blocking waits and waiter callbacks fail loudly, as does event-queue
  attach/detach with `num > 0`; `cellSpursCreateTask` now builds the task and
  runs it on the SPU interpreter until it blocks or exits, so the created task
  sets event flag `0x195b400` and `cellSpursEventFlagWait` passes). Most
  PRX/NID libraries fail loudly with library, NID, name, stub and HLE PC; the
  `sys_fs` `cellFsStat`/`cellFsOpen`/`cellFsLseek`/`cellFsRead` are implemented
  with a minimal VFS: `/` is a directory
  (`IFDIR|0711`, size 258, block size 512, uid/gid/time -1); device roots are
  directories whose size equals their block size: `/dev_bdvd` (2048),
  `/app_home` (512) and `/dev_flash`, `/dev_flash2`, `/dev_flash3` (8192) are
  read-only with uid/gid -1, and `/dev_hdd0` (4096) is writable with
  uid/gid 0; paths below a device root return `CELL_ENOENT` when no backing
  file exists, and unknown devices return `CELL_ENOTMOUNTED`; guest pointers
  and paths up to 1024 bytes (1025 bytes return `CELL_ENAMETOOLONG`) are
  validated. When a disc image is attached (`Ppc64::set_disc_image`,
  `run_disc_with_key`, `ps3-run --disc`), `/dev_bdvd` files stat from the disc
  (read-only `IFREG|0444` with real size, or `IFDIR|0555` with mount block
  size), and `sys_fs` `cellFsOpen` (NID `0x718bf5f8`) validates `fd` and path,
  returns `CELL_EISDIR` for `/`, device roots and disc directories, opens
  `/dev_bdvd` files read-only from the attached disc, writes the next
  descriptor starting at 3 and tracks its size and initial offset 0, returns
  `CELL_ENOENT` for missing files or mounts without a backing store, and fails
  loudly for flags other than `CELL_FS_O_RDONLY = 0` or non-null
  `arg`/`size`; `sys_fs` `cellFsLseek` (NID `0xa397d042`) validates `pos`
  (8 mapped bytes, `CELL_EFAULT`), descriptor (`CELL_EBADF`), `whence` and
  resulting offset (`CELL_EINVAL`), supports `SEEK_SET`/`SEEK_CUR`/`SEEK_END`
  and seeking past EOF, writes the big-endian u64 position and updates the
  descriptor offset (both unchanged on errors); `sys_fs` `cellFsRead` (NID
  `0x4d5ff8e2`) validates `nread` (8 mapped bytes, `CELL_EFAULT`, untouched
  on error), null `buf` (`CELL_EFAULT`), descriptor (`CELL_EBADF`) and the
  buffer range for the bytes available (`CELL_EFAULT`), zeroes `nread` on
  buffer/descriptor errors, reads from the descriptor offset using its stored
  disc-relative path (`DiscImage::read_range`), stops at EOF, advances the
  offset by the bytes read and returns 0; zero-byte and EOF reads set
  `nread = 0` without touching `buf` or the offset. `cellSysutilRegisterCallback`
  stores its callback and userdata in slot 0. `cellGcmInit2_xB70B4AD3` maps
  `0x301000` bytes at `0xC0000000`, writes `CellGcmContextData` at
  `0x6E000000`, `CellGcmControl` at `0x6E000040` and the label page at
  `0x6E001000`, stores the context at `*context` and records `CellGcmConfig`.
  `cellGcmMapEaIoAddress` records the 208 MiB EA/IO page mapping,
  `cellGcmGetConfiguration` writes the recorded 24-byte config to the guest
  pointer, `cellGcmGetControlRegister` returns `0x6E000040`,
  `cellGcmGetLabelAddress` returns the mapped label slot `0x6E001000 +
  0x10*index` (fails loudly before init), `cellVideoOutGetState` writes the
  modeled 16-byte primary state (default 720p 16:9, updated by configure) and
  returns 0, `cellVideoOutGetResolution` writes the modeled 4-byte 1280x720
  resolution and returns 0, `cellVideoOutGetResolutionAvailability` returns 1
  for the modeled primary 720p 16:9 mode at 70,487,443 instructions,
  `cellGcmSetFlipMode(2)` records `requested_vsync=true` at 70,487,535
  instructions, `cellGcmSetDisplayBuffer` records display buffer 0 at
  70,516,424 instructions, `cellVideoOutConfigure` at 70,516,511 instructions
  no longer blocks, `cellGcmAddressToOffset` succeeds at 70,575,982
  instructions (writes local offset `0x00b08000` and returns 0),
  `cellSpursJobGuardInitialize` succeeds at 70,639,516 instructions
  (clears/fills the 0x80-byte job guard and returns 0),
  `cellSpursJobGuardReset` succeeds at 70,639,533 instructions (restores
  `ncount0` from `ncount1` and returns 0), `cellSpursRunJobChain(0x40087a00)`
  succeeds at 70,640,213 instructions (validates the job chain and SPURS
  pointer, sets `handlerDirty=1` and returns 0 at 70,640,214; no workload
  signal bit is set because the model registers no workload state), and the
  real EBOOT now stops after 70,839,954 instructions at PC `0x6fa398`
  (`std r7,0(r6)`) with `unmapped memory write at 0xc0f08080` because RSX
  local memory beyond the `0x301000` bytes mapped at `0xC0000000` is not
  mapped (not a missing import), and because most
  filesystem imports, the remaining `cellGcmSys` path, RSX local-memory
  mapping, `cellSysutilCheckCallback` /callback delivery,
  event queues, remaining PPU thread syscalls and the SPURS wakeup/scheduling
  path are not implemented.
  `ET_DYN`/PRX loading, module export tables and relocations are not
  implemented. See "PPE interpreter (`ppc.rs`)" below.
- **RSX GPU backend** (command stream decoding, resources, host renderer that
  compiles and draws with the translated GLSL, presentation): not started.
- **RSX shader translation beyond the subset**: texture fetches, KIL,
  packs/unpacks, derivatives, flow control, fp16 registers, condition codes,
  indexed constants and vertex branches/calls fail loudly. See "RSX shader
  translation (`rsx.rs`)" below.
- **Shaders inside `.rpf` packages**: `shaders.rs` does not read `.rpf`
  files yet, although the RPF parser (`rpf.rs`) exists; only `EBOOT.BIN` and
  loose files are scanned.
- **SELF features beyond APP key revision 0x0001**: other self types
  (including NPDRM) or key revisions fail loudly; SELF signature/SHA-1/HMAC
  verification is not implemented. See "SELF (`self_file.rs`)" below.
- **RAGE RPF beyond table/TOC decryption**: RPF2/RPF3 headers, tables of
  contents (decrypted with the GTA IV RAGE cipher when tagged), directory
  trees, uncompressed binary files and DEFLATE-compressed binary entries
  (`inflate.rs`) are handled (`rpf.rs`). RAGE resource entries are not
  extracted, RPF3 name hashes are not resolved to real names, archives with a
  non-zero `FileDecryptionTag` are refused, and RPF0/RPF1/RPF4+ are not
  supported. Disc-sector decryption uses a user-supplied per-disc key; the
  key is not in the image.
- **Audio, input, save data, networking**: not started.

## Parser limits and assumptions

### Disc reader (`disc.rs`)

- UDF partition maps: physical (type 1) and metadata (type 2) are supported.
  Virtual, sparable and other map types fail with an explicit unsupported
  error.
- Metadata partition mapping rule (blocks below the metadata file size map
  through the metadata file; blocks at or above it map directly to the physical
  partition) is observed on one disc (GTA IV BLUS30127). It matches the UDF
  2.50 metadata partition model but has not been checked on a second disc.
- UDF File Entries: tags 261 (File Entry) and 266 (Extended File Entry).
  Allocation descriptor types 0 (recorded), 1/2 (not recorded, zero-filled) and
  3 (long_ad) are handled. Extended attributes are skipped by length.
- UDF directory sizes and file reads are capped (16 MiB for directories,
  caller-provided limit for files) before allocation. `DiscImage::read_range`
  reads up to a caller-provided length at a byte offset across UDF/ISO9660
  extents; each extent is assumed contiguous (as in the existing prefix
  reader), and an offset past end of file fails loudly.
- ISO9660 fallback: ASCII names, multi-extent merging. No Rock Ridge, Joliet or
  El Torito support.
- Path lookup is case-insensitive ASCII; `..` is rejected.
- Disc-sector decryption (`DiscImage::open_with_key`): requires a 16-byte
  disc key (32 hex digits or a 16-byte/32-hex key file). The key is checked
  only indirectly (a wrong key gives wrong plaintext; the preflight and RPF
  parser then fail loudly). The sector 0 region table must be valid when a
  key is supplied. Decryption applies to whole 2048-byte sectors in encrypted
  regions; reads that are not sector-aligned decrypt the whole sector and
  return the requested slice. IV = 12 zero bytes || big-endian sector number
  (confirmed on the GTA IV disc: decrypted RPF/SELF headers parse and extracted
  files match plaintext files on the same disc).

### PARAM.SFO (`sfo.rs`)

- Formats `0x0204` (UTF-8 string) and `0x0404` (u32) are decoded; other formats
  are preserved as raw bytes.
- Keys and strings must be valid UTF-8; invalid data fails loudly.

### ELF (`elf.rs`)

- Reads headers only (ELF header, program headers, section headers, section
  names). No symbol table, relocation, dynamic section or PRX module-info
  parsing yet.
- Requires ELF64, big-endian, `EM_PPC64`. Other machines/encodings are rejected
  with an explicit message.
- Extended section numbering (`e_shnum == 0` / `e_shstrndx == SHN_XINDEX`) is
  not handled.

### SELF (`self_file.rs`)

- Parses the full wrapper: SCE header, extended header, application info
  (`self_type`, `auth_id`, vendor, version), ELF header, program headers,
  section headers and segment-info table. SHDR string-table offsets resolve
  against `header_len` (SELF offset = `header_len + ELF offset`), but section
  header parsing is best-effort for inspection (a structural parse error is
  recorded in `notes`, not fatal; loading uses program headers and metadata).
  In the retail GTA IV EBOOT the SHDR table (32 entries) parses structurally
  but its string table has no valid plaintext section names (stripped/
  obfuscated); `parse_shdrs` decodes invalid UTF-8 lossily, so the resulting
  names are not meaningful.
- Loader keys: built in only for self type 4 (APP), key revision `0x0001`,
  using the published APP loader ERK/RIV (RPCS3 `Crypto/key_vault.cpp`,
  scetool, psdevwiki; loader format constants in `self_file.rs`). Other self
  types (including NPDRM self type 8) or key revisions fail with an
  unsupported error. The `loader_keys` method is the single place for key
  selection.
- Metadata decryption: 0x40-byte `metadata_info` at `0x20 + metadata_offset`
  (AES-256-CBC with ERK/RIV; key/IV zero padding is checked and non-zero
  padding fails loudly), then headers from `0x20 + metadata_offset + 0x40` to
  `header_len` (AES-128-CTR, 128-bit big-endian counter). Parses the 0x20-byte
  metadata header, `section_count` 0x30-byte section headers and `key_count`
  16-byte key/IV entries with bounds checks (counts, table end, section data
  ranges within the file, key/IV indices for encrypted sections).
- Segment decryption: metadata sections with `type == 2` map to program header
  `program_idx` (duplicate or out-of-range indices fail); `encrypted == 3`
  decrypts with AES-128-CTR using `key_idx`/`iv_idx`; `encrypted == 1` is
  plaintext; other flags fail. `compressed == 2` inflates zlib and requires
  exactly `p_filesz` bytes (256 MiB cap); `compressed == 1` is plain;
  plaintext program data shorter than `p_filesz` fails. Every `PT_LOAD` with
  `p_filesz > 0` must have a metadata program section. Metadata section types
  other than 2 (for example the plaintext section-header table type 1) are
  parsed and bounds-checked but not loaded.
- Debug SELF (`key_revision == 0x8000`) has no metadata; it copies segments
  from the segment-info table and inflates zlib segments to exactly
  `p_filesz`.
- Not implemented: SELF signature/SHA-1/HMAC verification (only metadata
  padding and structure validity are checked, so a wrong key or corrupted
  payload is detected only by the loud structural/inflate/loader errors);
  NPDRM and other loader key sets; mapping OS-specific program headers
  (only `PT_LOAD` is mapped by `ppc.rs`; `PT_TLS` is read as a template for
  `sys_initialize_tls`, and `PT_PROC_PARAM`/`PT_PROC_PRX_PARAM` are parsed by
  process/import setup; other OS header types are not mapped).
- The boot preflight reads the full `EBOOT.BIN` up to the 64 MiB loader limit
  (no 1 MiB prefix), so the 32 real section headers parse; the segment-info
  table entry count is assumed to equal `e_phnum` (documented on psdevwiki:
  one entry per ELF program header).
- Real GTA IV EBOOT: metadata 7 sections, 52 keys; sections 0-4 program
  sections for phdrs 0-4 (`encrypted=3`, `compressed=1`; sizes `0x1074c48`,
  `0x11a17c`, 0, 0, 0); section 5 type 3 plain; section 6 type 1 plain
  (0x800-byte section-header table); 5 encrypted segments decrypted, 0
  zlib-compressed; 32 section headers parse structurally (names not meaningful
  as noted above). Tested with synthetic encrypted and zlib-compressed SELF
  fixtures, malformed metadata/section/bounds cases and the real GTA IV EBOOT.

### PPE interpreter (`ppc.rs`)

- Supported subset: integer arithmetic and carry/overflow, compares, logical,
  rotate/shift (word and doubleword; word rotates follow the 64-bit ROTL32
  and MASK(MB+32, ME+32) rules), branches (`b`, `bc`, `bclr`, `bcctr`), CR
  logical ops, `mcrf`, big-endian integer loads/stores (byte, halfword, word,
  doubleword, byte-reversed, indexed and update forms), D-form floating-point
  loads/stores and basic arithmetic/compare/conversion, `mfspr`/`mtspr` for
  LR, CTR, XER and VRSAVE, `mftb` TB/TBU, `mfcr`/`mtcrf`, and cache/sync hints
  as no-ops. `mullw` writes the full 64-bit product of the low-order 32 bits. Store-with-update
  forms and FP load-with-update forms are invalid only for RA=0, so RA=RS
  (`stwu`/`stdu` prologues) and RA=FRT (`lfsu f1,4(r1)`) are valid; integer
  load-with-update forms reject RA=0 or RA=RT.
- Floating point: `frsp`, `fctiw` and `fcfid` honor FPSCR[RN]; `fctiwz`
  truncates. `stfs`/`stfsu` use the Power ISA `SINGLE` storage conversion:
  the fraction is truncated regardless of FPSCR[RN], values with double
  exponents 874..=896 are denormalized, larger magnitudes copy the
  exponent/fraction bits as the ISA defines (wrapping for out-of-range
  values), and values below the denormal range store ±0 (an ISA-undefined
  result). Double arithmetic (`fadd`, `fsub`, `fmul`, `fdiv`, `fsqrt`, fused
  multiply-add) and single-precision arithmetic (opcode 59: `fadds`, `fsubs`,
  `fmuls`, `fdivs`, `fsqrts`, `fmadds`, `fmsubs`, `fnmadds`, `fnmsubs`, using
  f32 rounding) support only round-to-nearest-even and fail loudly for other
  RN modes. `fctiw`/`fctiwz` saturate to `0x7fff_ffff`/`0x8000_0000`
  and map NaN to `0x8000_0000`; `fctid`/`fctidz` convert to signed 64-bit
  integers (truncation for `fctidz`, FPSCR[RN] for `fctid`), `frin`/`frip`/
  `friz`/`frim` round to integer, and `fre`/`fres`/`frsqrte`/`frsqrtes`
  compute exact double/single reciprocal and reciprocal-square-root estimates
  with f32/f64 rounding. AltiVec/VMX uses 128-bit big-endian vector registers
  (`vreg: [u128; 32]`, `vscr: u32`, `vrsave: u32`): `lvx`/`lvxl`/`stvx`/
  `stvxl` mask EA low 4 bits, `lvsl`/`lvsr`, element loads/stores, wrapping
  and saturating integer add/sub (VSCR[SAT]), logical, pack/merge/splat,
  min/max, rotate/shift, multiply, compares with CR6 dot record,
  `vperm`/`vsel`/`vsldoi`, vector FP add/sub/max/min/compare,
  `vmaddfp`/`vnmsubfp` and `mfvscr`/`mtvscr`; vector estimates `vrefp`,
  `vrsqrtefp`, `vexptefp`, `vlogefp` fail loudly. FPSCR exception flags and
  traps (VX/FEX/FX/OX/UX/ZX) are not modelled.
- `mfocrf` is decoded as `mfcr` (all CR fields are returned; the ISA leaves
  the unselected bits undefined).
- Fails loudly: `sc` outside the LV2 subset, privileged instructions (`mfmsr`,
  `mtmsr`, `rfi`, TLB ops), doubleword and other atomic reservations
  (`ldarx`, `stdcx.`; word `lwarx`/`stwcx.` are implemented with a
  single-thread reservation and `lwarx` EH=1 fails loudly), VMX instructions
  outside the implemented subset (estimates `vrefp`, `vrsqrtefp`, `vexptefp`,
  `vlogefp` and other opcodes/forms), other SPRs, `dcbz`, indexed
  floating-point loads/stores, FP `Rc=1`, `lmw`/`stmw`, non-default FPSCR
  rounding for arithmetic, invalid forms (`mulh*` with OE=1, integer load
  update with RA=0 or RA=RT, store or FP load update with RA=0), taken traps,
  division by zero or signed overflow with OE=0, unmapped memory, and every
  unsupported opcode. Division by zero or signed overflow with OE=1 sets
  OV/SO and leaves RT unchanged (the ISA leaves RT undefined).
- No exceptions/interrupts, MMU/address translation, alignment exceptions
  (unaligned multi-byte accesses succeed), privilege levels, multi-threading
  inside the PPE core. SPU execution is a separate single-task interpreter in
  `spu.rs`. PPU threads run cooperatively on one host thread (no true
  parallelism, no preemption, 10,000-instruction time slice; per-thread
  register state, stack and TLS; blocking semaphore and lwmutex waits). Real
  EBOOT execution now passes the VMX `lvx`, SPURS event-wait, thread-create,
  filesystem seek/read, `cellSysutilRegisterCallback`,
  `cellGcmInit2_xB70B4AD3`, `cellGcmMapEaIoAddress`,
  `cellGcmGetConfiguration`, `cellGcmGetControlRegister`,
  `cellGcmGetLabelAddress`, `cellGcmSetFlipMode`, `cellGcmSetDisplayBuffer`,
  `cellGcmAddressToOffset`, `cellVideoOutGetState`, `cellVideoOutGetResolution`,
  `cellVideoOutGetResolutionAvailability` and `cellVideoOutConfigure` gaps
  (availability called at 70,487,443 instructions, `cellGcmSetFlipMode` at
  70,487,535, `cellGcmSetDisplayBuffer` at 70,516,424, `cellVideoOutConfigure`
  at 70,516,511, `cellGcmAddressToOffset` at 70,575,982,
  `cellSpursJobGuardInitialize` at 70,639,516, `cellSpursJobGuardReset` at
  70,639,533; 70,839,954 instructions executed) and stops loudly at PC
  `0x6fa398` (`std r7,0(r6)`) with `unmapped memory write at 0xc0f08080`
  (RSX local memory beyond the `0x301000` bytes mapped at `0xC0000000`; not a
  missing import) after `sys_fs`
  `cellFsStat`, `cellFsOpen`, `cellFsLseek` and
  `cellFsRead` handle `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` from the attached
  disc (`cellFsOpen` returns fd 3, `cellFsLseek` writes position 0,
  `cellFsRead` reads 20 bytes and advances the offset),
  `cellSysutilRegisterCallback` stores slot 0, `cellGcmInit2_xB70B4AD3` maps
  its command buffer, writes `CellGcmContextData`, initializes `CellGcmControl`
  at `0x6E000040`, maps the label page at `0x6E001000` and records
  `CellGcmConfig`, `cellGcmMapEaIoAddress` records
  the 208 MiB EA/IO page mapping, `cellGcmGetConfiguration` writes the recorded
  24-byte config to the guest pointer, `cellGcmGetControlRegister` returns
  `0x6E000040`, `cellGcmGetLabelAddress` returns the mapped slot
  `0x6E001000 + 0x10*index`, `cellGcmSetFlipMode(2)` records
  `requested_vsync=true` at 70,487,535 instructions, `cellGcmSetDisplayBuffer`
  records display buffer 0 at 70,516,424 instructions, `cellVideoOutGetState`
  writes the modeled 16-byte primary state (default 720p 16:9, updated by
  configure) and returns 0, `cellVideoOutGetResolution` writes the modeled
  4-byte 1280x720 resolution and returns 0,
  `cellVideoOutGetResolutionAvailability` returns 1 for the modeled primary
  720p 16:9 mode, `cellVideoOutConfigure` at 70,516,511 instructions no longer
  blocks, `cellGcmAddressToOffset` succeeds at 70,575,982 instructions (local
  address `0xc0b08000` maps to offset `0x00b08000`, returns 0),
  `cellSpursJobGuardReset` succeeds at 70,639,533 instructions (restores
  `ncount0` from `ncount1` and returns 0), `cellSpursRunJobChain(0x40087a00)`
  succeeds at 70,640,213 instructions (validates the job chain and SPURS
  pointer, sets `handlerDirty=1` and returns 0 at 70,640,214; no workload
  signal bit is set because the model registers no workload state), and the
  run stops at PC `0x6fa398` (`std r7,0(r6)`) with `unmapped memory write at
  0xc0f08080` after 70,839,954 instructions (RSX local memory beyond the mapped
  `0x301000`-byte command buffer; not a missing import).
- `ppc.rs` is one large module; load/store handling uses shared helpers
  (`gpr_load`, `gpr_store`, `fp_load`, `fp_store`), but splitting
  memory/integer/FP code is future cleanup.
- `Ppc64::load_elf` accepts only plain ELF64 `ET_EXEC` `PT_LOAD` segments;
  `Ppc64::load_self` decrypts/decompresses a SELF payload and loads the
  `ET_EXEC` segments (`load_self_payload` reuses an already decrypted
  payload). If `e_entry` is inside a non-executable `PT_LOAD` segment the
  loader treats it as a PS3 ELFv1 OPD descriptor (`u32` code address, `u32`
  TOC value) and sets PC/r2 from it; the real GTA IV EBOOT entry `0x10e6e20`
  resolves to PC `0x10230` and r2/TOC `0x113b270`. PS3 Cell process entry
  (`ELFOSABI_CELL_LV2` or SCE headers) sets stack/argv/envp (frame 0x80,
  `argv[0]="/dev_bdvd/PS3_GAME/USRDIR/EBOOT.BIN"`, r3=1, r4=argv, r5=envp,
  r6=0, r7=1, r8-r10 = PT_TLS vaddr/filesz/memsz, r12=0x100000), reads
  `PT_PROC_PARAM` (`0x60000001`, magic `0x13bcc5f6`) primary_prio into
  `Lv2::main_thread_priority`, and parses `PT_PROC_PRX_PARAM` (`0x60000002`,
  magic `0x1b434cec`) libstub records into HLE descriptors (`imports.rs`):
  each stub slot is replaced with `{HLE_CODE_BASE + 4*i, 0}` at
  `0x3f000000`/`0x3f010000` (up to 512 imports; mapped HLE pages count toward
  mapped bytes: real EBOOT 28,467,200 bytes = `0x1b26000` including HLE
  pages and the 1 MiB stack). `Ppc64::step` intercepts HLE trap PCs and
  dispatches implemented HLE handlers; unknown imports fail loudly with
  library, NID, name, stub and HLE PC. Real EBOOT: 15 libraries, 194 imports,
  70,839,954 instructions: the SPURS task created by `cellSpursCreateTask`
  runs on the SPU interpreter, sets event flag `0x195b400` and blocks in
  `WAIT_SIGNAL`; `cellSpursEventFlagWait` passes, `sys_ppu_thread_create`
  creates a worker PPU thread with its own stack and TLS, `sys_fs` `cellFsStat`,
  `cellFsOpen`, `cellFsLseek` and `cellFsRead` handle
  `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` from the attached disc (`cellFsOpen`
  returns fd 3, `cellFsLseek` writes position 0, `cellFsRead` reads 20 bytes
  and advances the offset), `cellSysutilRegisterCallback` stores slot 0,
  `cellGcmInit2_xB70B4AD3` maps `0x301000` bytes at `0xC0000000`, writes
  `CellGcmContextData` at `0x6E000000`, initializes `CellGcmControl` at
  `0x6E000040`, maps the label page at `0x6E001000` and stores the context at
  `*context`, records `CellGcmConfig`,
  `cellGcmMapEaIoAddress` records the 208 MiB EA/IO page mapping,
  `cellGcmGetConfiguration` writes the recorded 24-byte config to the guest
  pointer, `cellGcmGetControlRegister` returns `0x6E000040`,
  `cellGcmGetLabelAddress(0x40)` returns `0x6E001400`, `cellVideoOutGetState`
  writes the modeled 16-byte primary state (default 720p 16:9, updated by
  configure) and returns 0, `cellVideoOutGetResolution(2, 0x7ffefa10)` writes
  the modeled 4-byte 1280x720 resolution and returns 0,
  `cellVideoOutGetResolutionAvailability(0, 2, 2, 0)` returns 1 for the
  modeled primary 720p 16:9 mode at 70,487,443 instructions,
  `cellGcmSetFlipMode(2)` records `requested_vsync=true` at 70,487,535
  instructions, `cellGcmSetDisplayBuffer` records display buffer 0 at
  70,516,424 instructions, `cellVideoOutConfigure` at 70,516,511 instructions
  no longer blocks, `cellGcmAddressToOffset` succeeds at 70,575,982
  instructions (writes local offset `0x00b08000` and returns 0),
  `cellSpursJobGuardInitialize` succeeds at 70,639,516 instructions
  (clears/fills the 0x80-byte job guard and returns 0),
  `cellSpursJobGuardReset` succeeds at 70,639,533 instructions (restores
  `ncount0` from `ncount1` and returns 0), `cellSpursRunJobChain(0x40087a00)`
  succeeds at 70,640,213 instructions (validates the job chain and SPURS
  pointer, sets `handlerDirty=1` and returns 0 at 70,640,214; no workload
  signal bit is set), and execution continues 199,740 instructions to
  70,839,954 where it fails loudly at PC `0x6fa398` (`std r7,0(r6)`) with
  `unmapped memory write at 0xc0f08080` (RSX local memory beyond the mapped
  `0x301000`-byte command buffer; not a missing import). The `cellSpurs` subset validates
  attribute/CellSpurs/taskset/event-flag/job-chain/task pointers, alignment,
  revision, `nSpus` 1..=8, prefix <= 15 bytes and group type 0/0x18, fills the
  guest structures (handler thread sentinels `0x0000_0000_ffff_ffff`), creates
  job chains, tasksets and task slots, implements event-flag
  initialize/attach/set/wait/try-wait, `cellSpursJobGuardInitialize` (RPCS3
  pointer/alignment/workloadId validation; clears/fills the 0x80-byte job
  guard), `cellSpursJobGuardReset` (RPCS3 pointer/alignment validation; copies
  `ncount1` to `ncount0` only), `cellSpursRunJobChain` (RPCS3 job-chain
  pointer/alignment/workloadId/jmVer validation, ignored
  `cellSpursSendWorkloadSignal` and `cellSpursWakeUp` with `handlerDirty=1`
  or `STAT` on an exception; no workload state is registered by the model) and task LS-pattern helpers, and
  `cellSpursCreateTask` builds the task from its `TaskInfo` and ELF and runs
  it on the SPU interpreter until it blocks or exits; it does not create SPU
  threads or LV2 event queues, and blocking event-flag waits without a ready
  event fail loudly. Unmapped pointers fail
  loudly. All 38 public `cellSync` exports are implemented for the
  single-thread model, following RPCS3 `cellSync.h`/`cellSync.cpp`: `Mutex`
  (`Initialize`, `Lock`, `TryLock`, `Unlock`; `{rel, acq}` counter),
  `Barrier` (`Initialize`, `Notify`, `TryNotify`, `Wait`, `TryWait`;
  `{value, count}` counter), `Rwm` (`Initialize`, `Read`, `TryRead`, `Write`,
  `TryWrite`; 16-byte 16-byte-aligned structure, reader/writer control word,
  128-byte-aligned buffer, size a multiple of 128 up to 0x4000 including 0),
  `Queue` (`Initialize`, `Push`, `TryPush`, `Pop`, `TryPop`, `Peek`, `TryPeek`,
  `Size`, `Clear`; 32-byte 32-byte-aligned structure with packed ring control
  words and reserved u64, depth any nonzero u32, size any multiple of 16
  including 0), and `LFQueue`
  (`Initialize`, `Clear`, `Size`, `Depth`, `GetDirection`, `GetEntrySize`,
  `GetSignalAddress`, `AttachLv2EventQueue`, `DetachLv2EventQueue`,
  `GetPushPointer`, `CompletePushPointer`, `PushBody`, `GetPopPointer`,
  `CompletePopPointer`, `PopBody`; 128-byte-aligned 0x80-byte structure,
  directions SPU2PPU/PPU2SPU/ANY2ANY, SDK version read from `PT_PROC_PARAM`
  for the init/stat checks). Error codes match RPCS3 (`0x80410101` AGAIN,
  `0x80410102` INVAL, `0x80410109` PERM, `0x8041010a` BUSY, `0x8041010c`
  ABORT, `0x8041010f` STAT, `0x80410110` ALIGN, `0x80410111` NULL).
  Blocking calls that would have to wait (`cellSyncMutexLock` on a held
  mutex, `cellSyncBarrierWait`/`Notify` when they would block, blocking
  `Rwm`/`Queue`/`LFQueue` push/pop/peek/body calls), waiter callbacks and
  LFQueue event-queue attach/detach with `num > 0` fail loudly with
  `Error::Unsupported` instead of spinning or faking success. The four
  hidden `_cellSyncLFQueue...2` NIDs implement the ANY2ANY reserve/complete
  push/pop algorithm modelled on libsre (push1/pop1 ring heads and tails,
  completion bitmaps, 15-slot waiter lanes); a reserve that would block fails
  loudly unless event-queue mode on an unattached queue returns STAT, and a
  completion that must wake a waiter fails loudly without a store. LFQueue
  pointer/body completion is a single-pass update (no CAS retry loop); loud
  errors do not store partial push2/pop2/push1/pop1 or RWM control-word
  updates, and invalid/misaligned/unmapped guest ranges fail loudly.
  `ET_DYN`/PRX loading, relocations, dynamic linking and module export tables
  are not implemented. The stack is a fixed 1 MiB region below `STACK_TOP`.
- PRX import parser limits: only `ET_EXEC` `PT_PROC_PRX_PARAM` libstub records
  are supported; validation covers header magic/size, record count, library
  name and NID/stub/slot ranges, mapped slots, and at most 512 imports. The
  full 0x20-byte stub trampoline body is not validated; only the slot word is
  read/patched. Overlapping or duplicate imports share an HLE descriptor per
  import index; no module IDs or real PRX link map exist.
- The interpreter is single-threaded and has no code cache; cache management
  instructions are no-ops.

### LV2 syscall subset (`lv2.rs`)

- Implemented: 1 `sys_process_getpid` (returns 1); 3, 22, 26 process exit;
  41 `sys_ppu_thread_exit` (ends the current PPU thread; main thread exit ends
  the process); 90-94, 114
  semaphore create/destroy/wait/trywait/post/get_value (in-memory semaphores;
  syscall 92 blocks the calling thread when the value is 0 with timeout 0 and
  syscall 94 wakes blocked waiters; timed waits fail loudly); 141/142
  microsecond/second sleep (blocks the host thread); 144 timezone (writes 0,
  0); 145 current UTC time; 147 timebase frequency (79,800,000); 149 system
  time in microseconds since start; 169 `sys_spu_initialize` (validates raw
  SPU count <= 5 and records limits, no SPUs created); 48
  `sys_ppu_thread_get_priority` (looks up any live PPU thread id; main
  thread uses PT_PROC_PARAM priority, default 1000; unknown id `CELL_ESRCH`;
  null/unmapped pointer `CELL_EFAULT`); 348
  `sys_memory_allocate` and 349 `sys_memory_free`; 352
  `sys_memory_get_user_memory_size` (writes total 213 MiB and available minus
  heap use; null/unmapped `CELL_EFAULT`); 402 `sys_tty_read` (always 0 bytes);
  403 `sys_tty_write`.
- Calling convention: syscall number in r11, arguments in r3-r10, result in
  r3. Errors are 32-bit `CELL_E*` codes (`CELL_EINVAL` 0x80010002,
  `CELL_ENOMEM` 0x80010004, `CELL_ESRCH` 0x80010005, `CELL_EDEADLK`
  0x80010008, `CELL_EPERM` 0x80010009, `CELL_EBUSY` 0x8001000a,
  `CELL_EFAULT` 0x8001000d, `CELL_EKRESOURCE` 0x80010011); there is no
  CR0.SO error flag. The HLE lwmutex subset uses the same PS3 error codes and
  a 24-byte guest structure (owner `0xffffffff` when free, current PPU
  thread id when held; attribute validation protocol 1/2/4 and recursive
  0x10/0x20; recursive locks increment `recursive_count`; `trylock` returns
  EDEADLK on a non-recursive relock; `lock` blocks when another thread owns
  the mutex and `unlock` wakes waiters; unlock checks the owner and returns
  EPERM when not owned).
- User heap: 256 MiB virtual 1M-page pool at `0x4000_0000`, 213 MiB user
  total. `sys_memory_allocate` flags 0 or `0x400` use 1 MiB alignment, `0x200`
  uses 64 KiB alignment, other flags return `CELL_EINVAL`; size 0 or not a
  multiple of the alignment returns `CELL_EALIGN` (`0x8001_0010`); requests
  over the remaining 213 MiB or past the pool end return `CELL_ENOMEM`.
  Allocations bump forward only; `sys_memory_free` removes the allocation
  record but leaves the pages mapped (no unmap, no address reuse). TTY output
  is buffered up to 4 MiB per run, with a 1 MiB per-call cap.
- PPU threads are cooperative and share one PPE register bank through
  save/restore: `sysPrxForUser` `sys_ppu_thread_create` (main thread id 1,
  new ids from 2) resolves the OPD entry `{code, rtoc}`, allocates a 64 KiB
  aligned stack from `0x2000_0000` and a TLS block after the main TLS area
  (once `sys_initialize_tls` has run), sets r1=stack top-0x70, r2=rtoc,
  r3=arg, r4=0, LR=`0x3f020000`, writes the id and schedules the thread.
  `sysPrxForUser` `sys_ppu_thread_exit`, syscall 41 and a `blr` to the
  synthetic exit PC end one thread; main thread exit ends the process. A
  cooperative round-robin scheduler runs ready threads with a 10,000-step
  quantum; blocked threads retry their syscall/import after wakeup. There is
  no join/detach/yield, timed wait, priority preemption or parallel execution.
  Filesystem, event queue, SPU, PRX and RSX syscalls are not implemented; any
  other syscall fails loudly with its number and the first four arguments.

### Game execution (`exec.rs`)

- `run_disc`/`run_disc_with_key` read `PS3_GAME/USRDIR/EBOOT.BIN` (loader
  limit 64 MiB; optional per-disc key) and run it with `run_bytes`;
  `load_executable` accepts a plain ELF64 big-endian `ET_EXEC` or a SELF
  (plaintext, encrypted and/or zlib-compressed segments; built-in APP loader
  key revision `0x0001`), reports how many encrypted segments were decrypted
  and compressed segments inflated, then maps it with
  `Ppc64::load_self_payload`. Unsupported SELF key revisions/self types,
  `ET_DYN`/PRX modules and other payloads fail loudly.
- A run ends on an exit syscall (`RunStop::Exited(code)`) or after the
  instruction limit (`RunStop::StepLimit`; the launcher passes 50,000,000).
  PPU threads run cooperatively with a 10,000-instruction round-robin time
  slice and blocking semaphore/lwmutex waits; one SPURS task can run on the
  SPU interpreter until it blocks or exits. PRX imports are resolved through
  a small HLE dispatch subset (TLS, lwmutex, system time, thread id/create/
  exit, sysmodule load/unload/is-loaded, video gamma, `cellVideoOutGetState`,
  `cellVideoOutConfigure`, `cellGcmSys` `cellGcmInit2_xB70B4AD3` minimal
  local-memory init,
  `cellGcmMapEaIoAddress` page-map recording, `cellGcmGetConfiguration`,
  `cellGcmGetControlRegister`, `cellGcmGetLabelAddress`, `cellGcmSetFlipMode`,
  `cellGcmSetDisplayBuffer`, minimal cellSpurs
  including `cellSpursCreateTask` SPU
  task execution and all 38 exported
  cellSync functions); any
  other import fails loudly with library, NID, stub and HLE PC. TTY bytes are
  decoded as UTF-8 with replacement characters.
- Tested with synthetic ELF, SELF and ISO images (hello program with TTY
  output and exit code, plaintext SELF, encrypted SELF, encrypted+zlib SELF,
  encrypted disc with key, memory allocate/free, zero-size allocation error,
  unknown syscall error, step limit, non-executable EBOOT.BIN, PS3 OPD entry,
  PS3 process entry imports/PT_TLS/PT_PROC_PARAM with lwmutex/sysmodule HLE,
  fail-loud unknown PRX import, malformed PRX import tables). On the real GTA
  IV disc, `run_disc_with_key` loads the decrypted EBOOT payload, resolves
  entry `0x10e6e20` to PC `0x10230` / TOC `0x113b270`, binds 15 libraries /
  194 imports, and with a 100,000,000-step limit reaches 70,839,954 instructions (including a 208 MiB
  `sys_memory_allocate`, VMX/lvx code, FP estimates, `sys_spu_initialize`,
  the `cellSpurs` job-chain/job-guard/taskset/event-flag/task set-up and
  `cellSpursCreateTask`). The created SPU task sets event flag `0x195b400`,
  `cellSpursEventFlagWait` passes and the task blocks in `WAIT_SIGNAL`;
  `sysPrxForUser` `sys_ppu_thread_create` creates a second PPU thread, the
  scheduler blocks and wakes it on semaphores, `sys_fs` `cellFsStat`,
  `cellFsOpen`, `cellFsLseek` and `cellFsRead` handle
  `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` from the attached disc (`cellFsOpen`
  returns fd 3, `cellFsLseek` writes position 0, `cellFsRead` reads 20 bytes
  and advances the offset), `cellSysutilRegisterCallback` stores slot 0,
  `cellGcmInit2_xB70B4AD3` maps `0x301000` bytes at `0xC0000000`, writes
  `CellGcmContextData` at `0x6E000000`, initializes `CellGcmControl` at
  `0x6E000040`, maps the label page at `0x6E001000` and stores the context at
  `*context`, records `CellGcmConfig`,
  `cellGcmMapEaIoAddress` records the 208 MiB EA/IO page mapping,
  `cellGcmGetConfiguration` writes the recorded 24-byte config to the guest
  pointer, `cellGcmGetControlRegister` returns `0x6E000040`,
  `cellGcmGetLabelAddress(0x40)` returns `0x6E001400`,
  `cellVideoOutGetState` writes the modeled 16-byte primary state (default
  720p 16:9, updated by configure) and returns 0, `cellVideoOutGetResolution`
  writes the modeled 4-byte 1280x720 resolution and returns 0,
  `cellVideoOutGetResolutionAvailability(0, 2, 2, 0)` returns 1 for the
  modeled primary 720p 16:9 mode at 70,487,443 instructions,
  `cellGcmSetFlipMode(2)` records `requested_vsync=true` at 70,487,535
  instructions, `cellGcmSetDisplayBuffer` records display buffer 0 at
  70,516,424 instructions, `cellVideoOutConfigure` at 70,516,511 instructions
  no longer blocks, `cellGcmAddressToOffset` succeeds at 70,575,982
  instructions (writes local offset `0x00b08000` and returns 0),
  `cellSpursJobGuardInitialize` succeeds at 70,639,516 instructions
  (clears/fills the 0x80-byte job guard and returns 0),
  `cellSpursJobGuardReset` succeeds at 70,639,533 instructions (restores
  `ncount0` from `ncount1` and returns 0), `cellSpursRunJobChain(0x40087a00)`
  succeeds at 70,640,213 instructions (validates the job chain and SPURS
  pointer, sets `handlerDirty=1` and returns 0 at 70,640,214; no workload
  signal bit is set), and the run then fails loudly after 70,839,954
  instructions at PC `0x6fa398` (`std r7,0(r6)`) with `unmapped memory write
  at 0xc0f08080` (RSX local memory beyond the mapped `0x301000`-byte command
  buffer; not a missing import) with
  `ExecutionFailed` and exit 1. The
  launcher uses the 50,000,000 default limit and stops with `RunLimitReached {
  steps: 50000000 }` at PC `0x988c04` (exit 1) before that stop. Only those
  70,839,954 instructions of the real game have executed with `--max-steps
  100000000`.

### RSX shader translation (`rsx.rs`) and precompilation (`shaders.rs`)

- `rsx.rs` parses big-endian CgBinaryProgram blobs for profiles 7003
  (vertex) and 7004 (fragment): 32-byte header, 24-byte profile domain header
  and microcode at `ucode_offset`/`ucode_size` (limit 1 MiB, 1024
  instructions). Layouts follow public documentation and RPCS3's
  `CgBinaryProgram.h`, `RSXVertexProgram.h` and `RSXFragmentProgram.h`.
- Vertex subset: NOP, MOV, MUL, ADD, MAD, DP3, DPH, DP4, DST, MIN, MAX, SLT,
  SGE, FRC, FLR, SEQ, SFL, SGT, SLE, SNE, STR, SSG (vector) and NOP, MOV,
  RCP, RCC, RSQ, EXP, LOG, LG2, EX2, SIN, COS (scalar), with swizzles,
  negate, abs, write masks, saturate and static constants below 468. Not
  supported (loud error): ARL, TXL, LIT, branches/calls/stack ops, relative
  constant addressing and condition-code registers (`cond_test_enable` with
  `cond != 7`, or any instruction with `cond_update`). Outputs are the 22
  registers `o[0..21]`; all 22 are initialized to `vec4(0, 0, 0, 1)` before
  the program runs, like RPCS3.
- Fragment subset: NOP, MOV, MUL, ADD, MAD, DP3, DP4, DST, MIN, MAX, SLT,
  SGE, SLE, SGT, SNE, SEQ, FRC, FLR, RCP, RSQ, EX2, LG2, LRP, STR, SFL, COS,
  SIN, DP2, DIV with swizzles, negate, abs, write masks, scale, saturate,
  precision clamps and inline 4-lane constants. Destination precision clamps
  and source precision modifiers use GLSL helpers that mirror RPCS3's
  FragmentProgramDecompiler: `_pb_precision_clamp` flushes NaNs, -0 and
  denormals to +0 before clamping (FIXED12 -2..2, FIXED9 -1..1, SATURATE
  0..1), `_pb_f16_quantize` is the HALF source modifier (10-bit mantissa,
  |x| >= 65536 to signed infinity) and `_pb_f16_32_clamp` is the HALF
  destination clamp (flushes denormals, |x| >= 65536 to signed infinity).
  MIN, MAX, FRC, LG2, COS and SIN are exempt from the destination clamp,
  like RPCS3. Not supported (loud error): TEX/TXP/TXD/TXB/TXL, KIL, a
  non-zero pixel-kill header flag, depth replacement (non-zero
  `depth_replace`), packs/unpacks, derivatives, flow control, fp16 registers,
  condition-code registers, partial `exec_if` predication, indexed attribute
  reads, perspective-corrected texture coordinates. Registers are f32
  `R0`-`R47`.
- Simplifications: fragment inputs COL0/COL1 are clamped to [0, 1]; texcoord
  2D/point-sprite masks depend on RSX state that is not in the
  CgBinaryProgram and are not applied; the output is GLSL 330 source text
  only (not compiled or checked by a GLSL compiler, not linked or drawn;
  this includes the emitted precision helper functions). Attribute/uniform
  bindings are left to a future host renderer. `rsx.rs` is one large module
  (parser, translator and tests) like `ppc.rs`; split it when the RSX command
  stream or more opcodes are added.
- `shaders.rs` scans `EBOOT.BIN` (up to 64 MiB) and loose `.vpo .fpo .cgb
  .sprx .self .elf .bin` files (up to 16 MiB each) for the big-endian
  profile magic. `.rpf` packages are not scanned. All found shaders must
  translate or the call fails loudly (naming source, kind and instruction
  count) and writes nothing. On success it writes one `<vp|fp>-<sha256>.glsl`
  per distinct kind+microcode pair plus `manifest.txt`; duplicates share a
  file. Tested with synthetic blobs only; no real game shader has been seen
  yet.

### RAGE RPF archive (`rpf.rs`)

- Format sources: GTAMods "RPF archive", Swage `rpf.md`,
  ThirteenAG GTAIV.EFLC.FusionFix `rpfloader.ixx` and the `rage-rpf` crate.
  Header: magic `RPF2`/`RPF3`, table-of-contents size, entry count, unknown
  word, header decryption tag, and (GTA IV, offset 20) `FileDecryptionTag`.
  Table of contents at `0x800`: `entry_count` 16-byte entries, then the RPF2
  name table. RPF3 has no name table: entries carry 32-bit name hashes and the
  parser shows them as `0xXXXXXXXX` placeholders.
- Entry words: name offset/hash; size (binary) or on-disk size (resource) or
  flags (directory); offset, or content index with bit 31 = directory; last
  word with bit 31 = resource, bit 30 = compressed, low 30 bits = size in
  archive (binary), entry count (directory) or resource flags. For resource
  entries the low byte of the offset word is the resource type and the stored
  size is the second word.
- Byte order: big-endian (PS3) is tried first; little-endian (PC) is accepted
  when the big-endian fields are implausible and the little-endian fields are
  plausible. If both interpretations are plausible, a failed table parse is
  retried in the other order; a both-orders-plausible little-endian archive is
  covered by a test. Caps: `1..=16,777,216` entries and a table of contents up
  to 256 MiB.
- Strict validation (checked against synthic fixtures and all 38 retail GTA
  IV packages): entry 0 is the root directory; every entry is reachable from
  the root exactly once (no cycles, shared children, or orphan entries);
  directory child ranges are inside the entry table; nesting depth is at most
  64 levels (bounds path building in `files()` on hostile archives); RPF2
  names are NUL-terminated UTF-8 without `/`, `\`, `.`, `..` or control
  characters, except that the root directory may be named `/` (observed on
  the GTA IV disc); uncompressed binary entries must have on-disk size equal
  to size; data ranges must start after the table of contents and end inside
  the archive size. One helper (`checked_data_range`) owns these range checks
  for both `validate_extents` and `read`. Overlapping file ranges are not
  checked.
- Mask conflict: directory `entries_count` is read from the low 30 bits
  (Swage, `rage-rpf`); ThirteenAG FusionFix masks `0x0FFFFFFF` (28 bits). The
  parser uses 30 bits; retail GTA IV archives with small counts parse with it,
  but no archive on the disc has a directory count above `0x0FFFFFFF`, so the
  conflict is not settled by them.
- Table of contents encryption: a non-zero header tag (retail GTA IV archives:
  `0xffffffff`) makes `RpfArchive::parse` decrypt the `toc_size` bytes at
  `0x800` with the GTA IV RAGE cipher (16 chained AES-256-ECB operations per
  16-byte block, public GTA IV key, trailing partial block untouched).
  Verified against all 38 GTA IV packages and by extracting files.
- `RpfArchive::read` refuses archives with `FileDecryptionTag` non-zero, RAGE
  resource entries (`not extracted yet`) and deflate data that is malformed or
  does not inflate to exactly the entry's uncompressed size. Uncompressed
  binary entries return the stored bytes; compressed binary entries are
  inflated (`inflate.rs`: raw DEFLATE, or zlib if a valid zlib header is
  present; bounded by the expected size). `find` walks the tree directly (no
  full path list allocation).
- `RpfArchive::from_disc` is the one disc loader, used by the boot preflight
  and `ps3-inspect --rpf`: read a 64 KiB prefix, reject data without an `RPF`
  + digit magic (size, first bytes, entropy), refuse `FileDecryptionTag`
  non-zero, refuse tables over 64 MiB, refuse tables that extend past the
  file, re-read up to the TOC end when it is larger than the prefix, parse
  (decrypting a tagged TOC) and validate extents against the file size.
  `parse(&[u8])` copies its input; a disc-loaded archive keeps only the
  prefix or TOC bytes, so `read` on it fails with "extends past the available
  ... bytes" for file data beyond that buffer. `ps3-inspect --rpf-extract`
  therefore reads the whole package (up to 1 GiB) before extracting.
- Tests (synthetic RPF2/RPF3 archives from `test_support.rs`, plus the GTA IV
  retail disc for the preflight and `ps3-inspect`): `rpf.rs` unit tests cover
  big-endian, little-endian, both-orders-plausible, RAGE-encrypted TOC, root
  named `/`, RPF3 hashes, `FileDecryptionTag`, compressed entries (raw
  DEFLATE, zlib, wrong size, corrupt), resource entries, malformed
  trees/names/ranges, depth limit. `boot.rs` tests cover plaintext OK, file
  encryption tag and corrupt TOC, malformed header, 5000-entry TOC re-read,
  truncated and oversized tables, and an encrypted synthetic ISO read with and
  without a disc key (and with a wrong key).

### Boot preflight (`boot.rs`)

- Checks `PS3_DISC.SFB`, `PARAM.SFO`, the sector 0 disc encryption region
  table, `.rpf` headers anywhere under `PS3_GAME/USRDIR` (recursive walk; 38
  packages on the test disc), `EBOOT.BIN` and the execution backend.
- `DiscRegions` (`disc.rs`) parses the sector 0 region table (big-endian
  unencrypted region count at offset 0, boundaries at offsets 12, 16, 20 ...;
  the final boundary is the last sector index). `parse_opt` returns `None` for
  a zero count (plain, decrypted or synthetic image) and an error for a
  non-zero malformed table. The preflight reports a `disc encryption` step:
  `Ok` with the ranges (printed `[start, end)`, so the last region ends at
  `total_sectors`), `Skipped` when absent, `Failed` with the parse error when
  malformed. With a disc key the step says the key was supplied and encrypted
  sectors are decrypted; without one, packages or `EBOOT.BIN` starting in an
  encrypted range keep the range in the failure message and name `--dkey` as
  the way to supply the key; with a key applied the message says the sectors
  were read with the supplied key but the data still has no plaintext header
  (wrong key or another layer).
- The `RAGE packages` step uses the RPF parser's disc loader
  (`RpfArchive::from_disc` in `rpf.rs`): the header, table of contents (RAGE
  TOC decryption when tagged) and tree are parsed, data extents are checked
  against the file size, and the step reports version, entry count and file
  counts. Encrypted file payloads, malformed headers/trees, truncated or
  oversized TOCs and data without an `RPF` + digit magic fail with the
  reason. On the GTA IV disc with the disc key all 38 packages are Ok.
- The EBOOT step reads the full `EBOOT.BIN` (64 MiB limit), parses SELF,
  decrypts metadata and segments, inflates zlib segments and loads the ELF
  payload via `Ppc64::load_self_payload` to validate it; it reports SELF/app
  info, section info, metadata section/key counts, decrypted/inflated segment
  counts and mapped bytes, and fails loudly with the real decrypt/inflate/load
  error. On the GTA IV disc with the disc key all steps are Ok (EBOOT: 7
  metadata sections, 52 keys, 5 encrypted segments decrypted, 0 compressed,
  `0x1b26000` bytes mapped) and `ps3-boot` exits 0; without the key 2 blockers
  remain. Loading also binds PS3 process-entry imports (PT_PROC_PRX_PARAM ->
  HLE descriptors), so malformed import tables fail preflight loudly; it does
  not fail on imports that lack an HLE handler (those fail at call time).
- The "execution backend" step is Ok for an `ET_EXEC` plain ELF or SELF whose
  payload loaded and fails for `ET_DYN`/PRX modules or unloadable executables.
  It does not check relocations or whether every import has an HLE handler: a
  real title still stops on its first unimplemented import or unsupported
  feature (observed: 70,839,954 instructions from PC `0x10230`; the SPURS task
  signals `cellSpursEventFlagWait` and blocks, `sys_ppu_thread_create` starts
  a worker PPU thread, `sys_fs` `cellFsStat`, `cellFsOpen`, `cellFsLseek` and
  `cellFsRead` succeed for `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` from the
  attached disc (fd 3, seek position 0, 20 bytes read),
  `cellSysutilRegisterCallback` stores slot 0, `cellGcmInit2_xB70B4AD3`
  completes the minimal local-memory GCM initialization,
  `cellGcmMapEaIoAddress` records the 208 MiB EA/IO page mapping,
  `cellGcmGetConfiguration` writes the recorded 24-byte config to the guest
  pointer, `cellGcmGetControlRegister` returns `0x6E000040`,
  `cellGcmGetLabelAddress(0x40)` returns `0x6E001400`,
  `cellVideoOutGetState` writes the modeled 16-byte primary state (default
  720p 16:9, updated by configure) and returns 0, `cellVideoOutGetResolution`
  writes the modeled 4-byte 1280x720 resolution and returns 0,
  `cellVideoOutGetResolutionAvailability` returns 1 for the modeled primary
  720p 16:9 mode at 70,487,443 instructions, `cellGcmSetFlipMode(2)` records
  `requested_vsync=true` at 70,487,535 instructions, `cellGcmSetDisplayBuffer`
  records display buffer 0 at 70,516,424 instructions, `cellVideoOutConfigure`
  at 70,516,511 instructions no longer blocks, `cellGcmAddressToOffset`
  succeeds at 70,575,982 instructions (writes local offset `0x00b08000` to
  `0x40087604`, returns 0), `cellSpursJobGuardInitialize` succeeds at
  70,639,516 instructions (clears/fills the 0x80-byte job guard and returns
  0), `cellSpursJobGuardReset` succeeds at 70,639,533 instructions (restores
  `ncount0` from `ncount1` and returns 0), `cellSpursRunJobChain` succeeds at
  70,640,213 instructions (sets `handlerDirty=1`, returns 0 at 70,640,214; no
  workload signal bit), then the run stops after 70,839,954 instructions at PC
  `0x6fa398` (`std r7,0(r6)`) with `unmapped memory write at 0xc0f08080`
  (RSX local memory beyond the mapped `0x301000`-byte command buffer; not a
  missing import)).

### Launcher (`tombox-launcher`)

- `playbox-launcher` saves the game folder, selected ISO, the "compile
  shaders on launch" flag and the optional disc key in
  `%APPDATA%\PlayBox\launcher.conf` (local user configuration; the key is
  never committed). Folder scanning reads only direct-child `.iso` files, not
  subfolders. `--launch ... --dkey <spec>` overrides the saved key; without
  `--dkey`, headless `--launch` uses the key saved in `launcher.conf`. An
  invalid key stops the launch with `InvalidDiscKey`. The GUI Disc key field
  (masked, saved on every change) was added but not clicked/viewed.
- "Compile Shaders Now" and "compile shaders on launch" call
  `tombox_ps3::shaders::precompile` with `%LOCALAPPDATA%\PlayBox\shader-cache`
  and log the found/compiled counts, cache files and manifest. A disc with no
  CgBinaryProgram shader (like the test disc), `.rpf`-only shaders or
  any untranslatable shader fails loudly; with "compile shaders on launch" on,
  a failed shader step stops the launch.
-   "Launch Game" runs `tombox_ps3::boot::preflight_with_key` and shows its steps and
  blockers. When the preflight passes it calls
  `tombox_ps3::run_disc_with_key` with the disc key (50,000,000-instruction
  limit), logs `[tty]` lines, instruction count and `GameExited { code, steps }`
  or `RunLimitReached { steps }`, or `ExecutionFailed` with the error. The
  headless `--launch` command exits with the game exit code (low 8 bits) for
  `GameExited` and 1 for every other outcome. On the GTA IV disc with the
  disc key, `--launch --dkey ...` passes preflight, resolves the OPD entry
  (`0x10e6e20` -> PC `0x10230`, TOC `0x113b270`), binds 15 libraries / 194
  imports and stops at the 50,000,000 instruction limit (PC `0x988c04`,
  `RunLimitReached { steps: 50000000 }`, exit 1). With `ps3-run --max-steps
  100000000`, execution reaches 70,839,954 instructions: the SPU task signals
  `cellSpursEventFlagWait` and blocks in `WAIT_SIGNAL`,
  `sys_ppu_thread_create` starts a worker PPU thread, `sys_fs` `cellFsStat`,
  `cellFsOpen`, `cellFsLseek` and `cellFsRead` handle
  `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` from the attached disc (`cellFsOpen`
  returns fd 3, `cellFsLseek` returns position 0, `cellFsRead` reads 20 bytes
  and advances the offset), `cellSysutilRegisterCallback` stores slot 0,
  `cellGcmInit2_xB70B4AD3` completes the minimal local-memory GCM
  initialization, `cellGcmMapEaIoAddress` records the 208 MiB EA/IO page
  mapping, `cellGcmGetConfiguration` writes the recorded 24-byte config to the
  guest pointer, `cellGcmGetControlRegister` returns `0x6E000040`,
  `cellGcmGetLabelAddress(0x40)` returns `0x6E001400`, `cellVideoOutGetState`
  writes the modeled 16-byte primary state (default 720p 16:9, updated by
  configure) and returns 0, `cellVideoOutGetResolution` writes the modeled
  4-byte 1280x720 resolution and returns 0,
  `cellVideoOutGetResolutionAvailability` returns 1 for the modeled primary
  720p 16:9 mode at 70,487,443 instructions, `cellGcmSetFlipMode(2)` records
  `requested_vsync=true` at 70,487,535 instructions, `cellGcmSetDisplayBuffer`
  records display buffer 0 at 70,516,424 instructions, `cellVideoOutConfigure`
  at 70,516,511 instructions no longer blocks, `cellGcmAddressToOffset`
  succeeds at 70,575,982 instructions (writes local offset `0x00b08000` and
  returns 0), `cellSpursJobGuardInitialize` succeeds at 70,639,516
  instructions (clears/fills the 0x80-byte job guard and returns 0),
  `cellSpursJobGuardReset` succeeds at 70,639,533 instructions (restores
  `ncount0` from `ncount1` and returns 0), `cellSpursRunJobChain` succeeds at
  70,640,213 instructions (sets `handlerDirty=1`, returns 0 at 70,640,214; no
  workload signal bit), then the run reports `ExecutionFailed` after
  70,839,954 instructions at PC `0x6fa398` (`std r7,0(r6)`) with `unmapped
  memory write at 0xc0f08080` (RSX local memory beyond the mapped
  `0x301000`-byte command buffer; not a missing import), exit 1.
  The GUI controls and the run
  path were not clicked/viewed in the GUI; headless flows and unit tests cover
  them.
- The GUI (eframe/egui with glow, rfd folder dialog) window was viewed: all
  controls, the status line and the startup notice are visible. No automated
  test clicks its controls. The core logic and headless modes have unit
  tests.
- The MSI (`installer/PlayBoxLauncher.wxs`) is per-user (no admin rights),
  x64, installs under `%LOCALAPPDATA%\PlayBox` by default with a
  `WixUI_InstallDir` page to choose another folder, and adds a Start menu
  shortcut. The wizard pages were confirmed by decompiling the MSI, and
  silent install with `INSTALLFOLDER=` was tested; the wizard pages were not
  clicked.
- The exe and MSI are signed with a self-signed code-signing certificate
  (`CN=PlayBox`, RSA-3072, SHA-256, 3 years, SHA-1 thumbprint
  `DEC177E31D2FA2CA963E809B420E9711B8EE5317`) with an RFC 3161 timestamp.
  `tools/create-self-signed-cert.sh` creates and trusts the certificate for
  the current user (`CurrentUser\My`, `Root`, `TrustedPublisher`); Windows
  shows a confirmation dialog for the Root add. `install` keeps the existing
  certificate when `installer/playbox-codesign.cer` is already installed and
  trusted (run `remove` first to replace it), and installing or trusting a
  certificate removes other `CN=PlayBox` certificates with a different
  thumbprint from those three current-user stores. The private key stays in the
  user's key store and is never committed; only the public certificate
  `installer/playbox-codesign.cer` is. Other PCs show an unknown publisher
  until that certificate is trusted there (or the artifacts are re-signed with
  a CA-issued certificate). `PLAYBOX_SKIP_SIGN=1` builds unsigned artifacts.
  Silent install to a chosen directory and uninstall were re-tested for the
  signed MSI: install writes the signed exe and Start menu shortcut, uninstall
  removes the exe and the product registration and exits 0. On this PC the
  Start menu shortcut and `HKCU\Software\PlayBox\Launcher` stayed behind
  because an earlier test install of the previous MSI left a stale product
  registration that makes Windows Installer treat the shared components as
  still in use (the uninstall log says "Disallowing uninstallation of
  component ... since another client exists"); that stale key could not be
  removed (access denied).

## Test disc caveat

The provided GTA IV PS3 ISO is a retail disc dump (same size, title data and
file tree as Redump BLUS30127 v01.01). Its metadata (`PARAM.SFO`,
`PS3_DISC.SFB`, PNG/AT3/PUP headers) is plaintext and valid, but its game data
is in the disc's encrypted sector range: the sector 0 region table lists
sectors `0x69f..0x521840` as encrypted, and `EBOOT.BIN` (sector `0x517cba`),
all 38 `.rpf` files (3 top-level plus 35 under `ps3/audio/sfx/`) and the
`.img`/`.bik` files start in that range. Their data is high-entropy and has no
plaintext SELF, ELF or RPF header. Retail `EBOOT.BIN` is also a SELF container
with encrypted segments, and PS3 RPF payloads are RAGE-encrypted. The disc key
is not in the image; with the public BLUS30127 disc key supplied via `--dkey`
the disc sectors decrypt, all 38 `.rpf` packages parse (RAGE TOCs decrypted,
compressed files inflate; extracted compressed `gta4ps3.png` equals the disc's
plaintext `ICON0.PNG`), the `EBOOT.BIN` SELF metadata (7 sections, 52 keys) and
5 encrypted segments decrypt with the built-in public APP loader key revision
`0x0001`, and the ELF payload loads into PPE memory (28,467,200 bytes mapped =
`0x1b26000`, entry `0x10e6e20`, an OPD descriptor resolved to PC `0x10230` /
TOC `0x113b270`). Process entry, PT_TLS and the 15-library/194-import PRX
libstub table are parsed and bound to HLE descriptors. `ps3-boot --dkey`
passes preflight (exit 0). `ps3-run --max-steps 100000000` reaches execution
and runs 70,839,954 real instructions (including VMX/lvx code, FP estimates,
`sys_spu_initialize`,
the `cellSpurs` job-chain/job-guard/taskset/event-flag/task set-up,
`cellSpursCreateTask`, `cellSyncMutexInitialize`, the first SPURS task on
the SPU interpreter and the first worker PPU thread): the task sets event
flag `0x195b400`, lets `cellSpursEventFlagWait` succeed and blocks in
`WAIT_SIGNAL`, `sys_ppu_thread_create` runs a second PPU thread with
semaphore blocking/wakeup, `sys_fs` `cellFsStat`, `cellFsOpen`,
`cellFsLseek` and `cellFsRead` handle `/dev_bdvd/PS3_GAME/USRDIR/common.rpf`
from the attached disc (`cellFsOpen` returns fd 3, `cellFsLseek` returns
position 0, `cellFsRead` reads 20 bytes and advances the offset),
`cellSysutilRegisterCallback` stores slot 0, `cellGcmInit2_xB70B4AD3`
completes the minimal local-memory GCM initialization (maps `0x301000` bytes
at `0xC0000000`, writes `CellGcmContextData` at `0x6E000000`, initializes
`CellGcmControl` at `0x6E000040`, maps the label page at `0x6E001000` and
stores the context at `*context`, records `CellGcmConfig`),
`cellGcmMapEaIoAddress` records the 208 MiB EA/IO page mapping,
`cellGcmGetConfiguration` writes the recorded 24-byte config to the
guest pointer, `cellGcmGetControlRegister` returns `0x6E000040`,
`cellGcmGetLabelAddress(0x40)` returns `0x6E001400`, `cellVideoOutGetState`
writes the modeled 16-byte primary state (default 720p 16:9, updated by
configure) and returns 0, `cellVideoOutGetResolution` writes the modeled
4-byte 1280x720 resolution and returns 0,
`cellVideoOutGetResolutionAvailability` returns 1 for the modeled primary
720p 16:9 mode at 70,487,443 instructions, `cellGcmSetFlipMode(2)` records
`requested_vsync=true` at 70,487,535 instructions, `cellGcmSetDisplayBuffer`
records display buffer 0 at 70,516,424 instructions, `cellVideoOutConfigure`
at 70,516,511 instructions no longer blocks, `cellGcmAddressToOffset`
succeeds at 70,575,982 instructions (writes local offset `0x00b08000` and
returns 0), `cellSpursJobGuardInitialize` succeeds at 70,639,516 instructions
(clears/fills the 0x80-byte job guard and returns 0), `cellSpursJobGuardReset`
succeeds at 70,639,533 instructions (restores `ncount0` from `ncount1` and
returns 0), `cellSpursRunJobChain` succeeds at 70,640,213 instructions (sets
`handlerDirty=1`, returns 0 at 70,640,214; no workload signal bit), then
execution stops loudly after 70,839,954 instructions at PC `0x6fa398` (`std
r7,0(r6)`) with `unmapped memory write at 0xc0f08080` (RSX local memory
beyond the mapped `0x301000`-byte command buffer; not a missing import); the launcher uses the
50,000,000 default limit and stops with `RunLimitReached { steps: 50000000 }`
at PC `0x988c04` (exit 1) before that stop. The rest of the game has not
executed yet, and the interpreter is
otherwise tested with the hand-built fixture, synthetic ELF/SELF tests, PPU
thread semaphore tests, `sys_fs`
`cellFsStat`/`cellFsOpen`/`cellFsLseek`/`cellFsRead` tests and SPU unit tests.
GTA IV still needs most filesystem imports, the remaining `cellGcmSys` path
(report addresses, RSX I/O space/reverse translation/unmap),
`cellSysutilCheckCallback` /callback delivery and the RSX display/flip path
(RSX local-memory mapping beyond the `0x301000`-byte command buffer; the next
blocker is a non-import write error),
LV2 event queues, remaining PPU thread syscalls, the SPURS scheduling/wakeup
path and remaining SPU instructions, most `cellSpurs`/other PRX/NID HLE
libraries, remaining PPE/VMX instructions and doubleword atomics, and RSX
GPU emulation. Rule
4 allows decryption for local use; decrypted game files must not be committed
or published in the repository.

## Legacy Xbox code

The Xbox-era crates, `analysis/`, `tools/` and `ue/` remain in the tree for
reference. They are not part of the PS3 port and are not used by
`crates/tombox-ps3`. Their old progress record is archived under `docs/xbox/`.
