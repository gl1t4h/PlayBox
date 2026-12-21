# PlayStation 3 Platform Research

**Evidence tags.** `[OBS]` observed in the test disc or binary · `[DOC]`
authoritative public documentation · `[PUB]` credible public/community
documentation · `[INF]` inferred from multiple observations · `[HYP]`
hypothesis to verify.

## 1. CPU and execution model

- `[DOC]` The Cell Broadband Engine has one 64-bit PowerPC Processing Element
  (PPE) with two hardware threads and eight Synergistic Processing Elements
  (SPUs). One SPU is disabled for yield and one is reserved for the OS, leaving
  seven usable and six available to games. The PPE is big-endian.
  (psdevwiki CELL BE; Wikipedia PlayStation 3 technical specifications)
- `[DOC]` The SPU has its own instruction set and a 256 KiB local store; it is
  not PowerPC code.
- `[INF]` An x86-64 CPU cannot execute PPC64 big-endian or SPU instructions.
  PS3 game code therefore needs CPU emulation or recompilation. TomBox's Xbox
  model (native x86-64 execution) does not apply.

## 2. GPU

- `[PUB]` The RSX is an NVIDIA/Sony GPU of the NV47/7800 class with 256 MB
  GDDR3. It consumes a PS3-specific command stream and shader programs, not
  Direct3D 12 or DXBC. (psdevwiki RSX)
- `[PUB]` PS3 shaders are compiled by Sony's Cg compiler into CgBinaryProgram
  blobs. Profile 7003 (`sce_vp_rsx`) is a vertex program and 7004
  (`sce_fp_rsx`) a fragment program. The blob starts with a 32-byte
  big-endian header (size, revision, parameter count, instruction count,
  register count, attribute masks, output-from-H0, depth replace, pixel kill,
  ucode offset/size) followed by a 24-byte profile domain header; the
  microcode is a sequence of 16-byte instructions (four 32-bit words) with an
  inline 16-byte constant after instructions that read a constant source.
  (RPCS3 `CgBinaryProgram.h`, `RSXVertexProgram.h`, `RSXFragmentProgram.h`;
  psdevwiki RSX)

## 3. Executables: SELF and ELF64

- `[PUB]` PS3 executables are ELF64, big-endian (`ELFDATA2MSB`), machine
  `EM_PPC64` (21). `ET_EXEC` (2) is used for applications; `ET_DYN` (3) for PRX
  modules. (PPC ELF64 ABI; psdevwiki SELF - SPRX)
- `[PUB]` A retail executable is wrapped in a SELF (Signed ELF). The plaintext
  wrapper starts with a 0x20-byte SCE header:

  | Offset | Size | Field |
  |---|---|---|
  | 0x00 | 4 | magic `SCE\0` (`0x53434500`) |
  | 0x04 | 4 | version (2 for PS3) |
  | 0x08 | 2 | key revision / attribute (`0x8000` = fake/debug) |
  | 0x0A | 2 | header type (1 = SELF) |
  | 0x0C | 4 | metadata offset |
  | 0x10 | 8 | header length |
  | 0x18 | 8 | data length |

- `[PUB]` The extended header at 0x20 is 0x50 bytes and holds absolute file
  offsets: extended header version (3 for PS3), program identification header,
  ELF header, program headers, section headers, segment extended header
  (segment info), version header, supplemental header offset and size.
- `[PUB]` The segment extended header table has one 0x20-byte entry per ELF
  program header: data offset u64, data size u64, compression u32 (1 = plain,
  2 = zlib), unknown u32, encryption u64 (0 = unrequested, 1 = completed,
  2 = requested). (psdevwiki SELF - SPRX; scetool `sce.h`)
- `[PUB]` The ELF header, program headers, section headers and segment info
  table are in the plaintext wrapper. `PT_LOAD` payloads may be AES-encrypted
  and/or zlib-compressed.
- `[PUB]` Retail SELF metadata (RPCS3 `Crypto/unself.cpp` and `key_vault.cpp`,
  scetool `sce.h`/`keys.h`, psdevwiki): at `0x20 + metadata_offset` is a
  0x40-byte `metadata_info` block encrypted with AES-256-CBC using the loader
  ERK (32 bytes) and RIV (16 bytes) selected by the application-info
  `self_type` and key revision; the decrypted block holds a 16-byte AES-128
  key, 16 zero padding bytes, a 16-byte counter IV and 16 zero padding bytes.
  From `0x20 + metadata_offset + 0x40` to `header_len`, metadata headers are
  encrypted with AES-128-CTR (counter starts at the IV, increments big-endian
  after each block, trailing partial block XORed for its length). The
  decrypted metadata header is 0x20 bytes big-endian (`signature_input_length`
  u64, `unknown1` u32, `section_count` u32, `key_count` u32,
  `opt_header_size` u32, `unknown2` u32, `unknown3` u32), followed by
  `section_count` 0x30-byte section headers (`data_offset` u64, `data_size`
  u64, `type` u32, `program_idx` u32, `hashed` u32, `sha1_idx` u32,
  `encrypted` u32, `key_idx` u32, `iv_idx` u32, `compressed` u32) and
  `key_count` 16-byte key/IV entries. Program sections have `type == 2`;
  `encrypted == 3` selects AES-128-CTR with `key_idx`/`iv_idx`,
  `encrypted == 1` is plaintext; `compressed == 2` is zlib; section data
  offsets are SELF file offsets (`header_len + ELF offset`). Published APP
  loader key for key revision `0x0001` (self type 4 / APP): ERK
  `79481839C406A632BDB4AC093D73D99AE1587F24CE7E69192C1CD0010274A8AB`, RIV
  `6F0F25E1C8C4B7AE70DF968B04521DDA` (loader format constants in
  `self_file.rs`).
- `[PUB]` PRX modules embed module info in the first `PT_LOAD` segment and
  import/export libraries by 32-bit NIDs. (psdevwiki PRX, NID)
- `[OBS]` The test disc's `EBOOT.BIN` does not start with `SCE\0` or `\x7fELF`;
  its first 1 MiB has entropy 7.9998 bits/byte. It lies in the disc's encrypted
  sector range (section 5), so neither a SELF header nor the payload is in the
  clear on the retail image. With the disc key (section 5) the same file
  starts with `SCE\0`: SELF v2, key revision `0x0001`, header type 1, extended
  header v3, ELF at `0x90`, PHDR at `0xd0`, segment info at `0x290`, metadata
  offset `0x410`, header 2432 bytes, data 18,466,440 bytes; ELF64 `ET_EXEC`
  big-endian PowerPC64 (EM_PPC64), entry `0x10e6e20`, 8 program headers; of the
  8 segment-info entries 5 have encryption field 1 (AES-CTR encrypted segment
  payloads, decrypted in `self_file.rs`) and all 8 have compression field 1
  (plain), 3 have encryption field 0.
- `[OBS]` Real GTA IV EBOOT SELF decryption (2026-12-19): application info at
  `0x70` has `self_type` 4 (APP), auth id `0x1010000001000003`, vendor
  `0x01000002`, version `0x0001000000000000`; the section header table (32
  entries at SELF `0x119c808`) parses structurally, but its string table
  (`shstrtab` at SELF `0x119c6c6`) has no valid plaintext section names
  (stripped/obfuscated; decoded lossily with replacement characters). The
  metadata-info zero-padding check passes with the published APP revision 1
  ERK/RIV; decrypted metadata has 7 sections and 52 keys: sections 0-4 are
  type 2 program sections for program headers 0-4 with `encrypted=3`,
  `compressed=1` (sizes `0x1074c48`, `0x11a17c`, 0, 0, 0); section 5 is
  `type=3`, `program_idx=30`, plain, size `0x1bca`; section 6 is `type=1`,
  `program_idx=3`, plain, size `0x800` (the 32 section headers). The 5
  encrypted segments decrypt (0 zlib-compressed segments).
  `ps3-boot --dkey` reports `RESULT: preflight passed` and mapped 28,467,200
  bytes (`0x1b26000`, including HLE descriptor/stub pages and the 1 MiB
  stack). ELF entry `0x10e6e20` is a PS3 ELFv1 OPD descriptor `{u32 code =
  0x10230, u32 TOC = 0x113b270}`; the loader resolves it to PC `0x10230` and
  r2 `0x113b270`, binds the 15-library/194-import PRX table to HLE descriptors
  and sets up process entry/PT_TLS. `ps3-run --max-steps 100000000` reaches
  70,839,954 instructions (including a 208 MiB `sys_memory_allocate`,
  VMX/AltiVec code, FP estimates, `sys_spu_initialize`, the `cellSpurs`
  job-chain/job-guard/taskset/event-flag/task set-up and one
  `cellSyncMutexInitialize` call); the launcher uses the 50,000,000 default
  limit and stops with `RunLimitReached { steps: 50000000 }` at PC `0x988c04`.
  `cellSpursCreateTask` starts the task on the SPU interpreter (`spu.rs`): the
  task sets event flag `0x195b400` with `GETLLAR`/`PUTLLC`, blocks in the
  SPURS `WAIT_SIGNAL` syscall, and `cellSpursEventFlagWait` passes.
  `sysPrxForUser` `sys_ppu_thread_create` then creates a worker PPU thread
  from its OPD entry with its own stack and TLS; the cooperative scheduler
  blocks it on a semaphore and resumes it after the main thread posts. The
  EBOOT then stats, opens, seeks and reads
  `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` from the attached disc (minimal VFS;
  `cellFsOpen` returns fd 3, `cellFsLseek` writes position 0, `cellFsRead`
  reads 20 bytes from the descriptor offset and advances it),
  `cellSysutilRegisterCallback(0, 0x112ba48, 0x40003b10)` returns 0 and stores
  slot 0, `cellGcmInit2_xB70B4AD3(0x19f4e30, 0x300000, 0, 0, 0)` returns 0
  after mapping `0x301000` bytes at `0xC0000000`, writing `CellGcmContextData`
  at synthetic `0x6E000000`, initialized `CellGcmControl` at `0x6E000040`
  (`put`/`get`/`ref` = `0x1000`/`0x1000`/`0xffffffff`) and a zeroed synthetic
  label page at `0x6E001000`, storing the context at `*context` and recording
  `CellGcmConfig`,
  `cellGcmMapEaIoAddress(0x40000000, 0, 0x0d000000)` returns 0 after
  recording the mapped EA/IO pages, `cellGcmGetConfiguration(0x7ffefa48)`
  returns void after writing the 24-byte recorded `CellGcmConfig` to
  `0x7ffefa48`, `cellGcmGetControlRegister()` returns the modeled
  control-register address `0x6E000040` in r3,
  `cellGcmGetLabelAddress(0x40)` returns the mapped label slot `0x6E001400`
  in r3, `cellVideoOutGetState(0, 0, 0x7ffefa18)` returns 0 and writes the
  modeled 16-byte primary `CellVideoOutState` (default 720p 16:9, updated by
  `cellVideoOutConfigure`),
  `cellVideoOutGetResolution(2, 0x7ffefa10)` returns 0 and writes the modeled
  4-byte `CellVideoOutResolution` (1280x720), and
  `cellVideoOutGetResolutionAvailability(0, 2, 2, 0)` at 70,487,443
  instructions returns 1 for the modeled primary 720p 16:9 mode.
  `cellGcmSetFlipMode(2)` at 70,487,535 instructions (stub `0xe7658c`, HLE PC
  `0x3f01012c`, LR `0xa16464`; r3=2 (VSYNC), r4=`0x500`, r5=`0x2d0`,
  r6=`0x19f4ebc`, r7=`0x19f4ec0`) returns void and records
  `requested_vsync=true`. Execution continues 28,889 instructions to 70,516,424
  at `cellGcmSetDisplayBuffer(0, 0x400000, 0x1400, 0x500, 0x2d0)` (stub
  `0xe7660c`, HLE PC `0x3f01013c`, LR `0xa1667c`; r3=0 id, r4=`0x400000`
  offset, r5=`0x1400` pitch, r6=`0x500` width, r7=`0x2d0` height), which
  records display buffer 0 and returns 0. Execution continues 87 instructions
  to 70,516,511 at `cellVideoOutConfigure(0, 0x7ffefa28, 0, 1)` (stub
  `0xe7676c`, HLE PC `0x3f010168`, LR `0xa16718`; r3=0 videoOut,
  r4=`0x7ffefa28` configuration pointer, r5=0 option, r6=1 waitForEvent,
  r7=`0x2d0`), which no longer stops execution. Execution continues 59,471
  instructions to 70,575,982, where `cellGcmAddressToOffset(0xc0b08000,
  0x40087604)` (NID `0x21ac3697`, stub `0xe7652c`, HLE PC `0x3f010120`, LR
  `0xa0a358`; r3=`0xc0b08000` address, r4=`0x40087604` offset pointer,
  r5=`0x40087980`, r6=`0x40087980`, r7=`0x40087940`, r8=`0x40087940`,
  r9=`0x40087600`, r10=`0x40087980`, r11=`0x40087600`, r12=`0x3f000240`,
  r29=`0x400000`) succeeds: the local-memory address maps to offset
  `0x00b08000`, written big-endian to `0x40087604`, and r3 returns 0.
  Execution continues 63,534 instructions to 70,639,516, where
  `cellSpursJobGuardInitialize(0x40087a00, 0x4008c080, 1, 0, 1)` (NID
  `0x68aaeba9`, stub `0xe76e8c`, HLE PC `0x3f01024c`, LR `0xa0a774`;
  r3=`0x40087a00` job chain pointer, r4=`0x4008c080` job guard pointer, r5=1
  notifyCount, r6=0 requestSpuCount, r7=1 autoReset, r8=4, r9=`0x7ffef950`,
  r10=5, r11=5, r12=`0x3f000498`, r29=0) succeeds: the 0x80-byte job guard at
  `0x4008c080` is cleared and filled and r3 returns 0. Execution continues 17
  instructions to 70,639,533, where `cellSpursJobGuardReset(0x4008c080)` (NID
  `0x00af2519`, stub `0xe76d2c`, HLE PC `0x3f010220`, LR `0xa0a72c`;
  r3=`0x4008c080` job guard pointer, r4=`0x4008c080`, r5=0, r6=0, r7=1, r8=4,
  r9=`0x7ffef950`, r10=5, r11=5, r12=`0x3f000440`, r29=0) succeeds: the
  0x80-byte job guard `ncount0` is restored from `ncount1` and r3 returns 0.
  Execution continues 680 instructions to 70,640,213, where `cellSpurs` `cellSpursRunJobChain(0x40087a00)` (NID `0xf31731bb`,
  stub `0xe7710c`, HLE PC `0x3f01029c`, LR `0xa0a6b0`; r3=`0x40087a00` job
  chain pointer, r4=`0x4008c800`, r5=0, r6=0, r7=1, r8=4, r9=`0x10`, r10=5,
  r11=5, r12=`0x3f000538`, r29=`0x780`) succeeds: the job chain has `jmVer=2`
  at +0x2d, `workloadId=6` at +0x74 and the SPURS pointer `0x1939b80` at +0x78;
  the modeled SPURS at `0x1939b80` has `flags1=0`, `wklEnabled=0xffff`,
  `exception=0`, `handlerWaiting=0` and `wklState1[6]=0`, so no workload
  signal bit is set, `handlerDirty` becomes 1 and r3 returns 0 at 70,640,214
  instructions. Execution continues 199,740 instructions to 70,839,954 and
  stops loudly at PC `0x6fa398` (`std r7,0(r6)`, LR `0xa20174`;
  r6=`0xc0f08080`, r7=`0x81e9c00000000`) with `unmapped memory write at
  0xc0f08080`: RSX local memory beyond the `0x301000` bytes mapped at
  `0xC0000000` is not mapped (not a missing import; no next import NID).
  The earlier VMX `lvx` stop at PC `0xa92244`, the 38-instruction unmapped
  read at `0x39800000` (unresolved `sysPrxForUser` `sys_initialize_tls` stub
  slot, see section 8), the `cellSpursEventFlagWait` stop, the
  `sys_ppu_thread_create` stop, the `cellFsLseek` stop, the `cellFsRead` stop,
  the `cellSysutilRegisterCallback` stop, the `cellGcmInit2_xB70B4AD3` stop,
  the   `cellGcmGetLabelAddress` stop, the `cellVideoOutGetState` stop, the
  `cellVideoOutGetResolution` stop, the
  `cellVideoOutGetResolutionAvailability` stop, the `cellGcmSetFlipMode` stop,
  the `cellGcmSetDisplayBuffer` stop, the `cellVideoOutConfigure` stop, the
  `cellGcmAddressToOffset` stop, the `cellSpursJobGuardInitialize` stop and
  the `cellSpursJobGuardReset` stop are resolved (70,639,533 instructions now
  continue to the `cellSpursRunJobChain` call at 70,640,213 and the
  non-import unmapped write stop at 70,839,954).

## 4. PARAM.SFO

- `[OBS]` The test disc's `PS3_GAME/PARAM.SFO` (1,040 bytes) has magic bytes
  `00 50 53 46` (`\0PSF`), version `0x00000101`, key table start 212, data
  table start 336, 12 entries. All integers are little-endian.
- `[DOC]` Entry layout (16 bytes): key offset u16, data format u16, data length
  u32, data max length u32, data offset u32. Format `0x0204` is a NUL-terminated
  UTF-8 string (length includes the NUL); `0x0404` is a 32-bit unsigned integer.
  (psdevwiki PARAM.SFO)
- `[OBS]` Observed values: `TITLE` = "Grand Theft Auto IV", `TITLE_ID` =
  "BLUS30127", `VERSION` = "01.01", `APP_VER` = "01.00", `PS3_SYSTEM_VER` =
  "02.1700", `BOOTABLE` = 1, `CATEGORY` = "DG", `PARENTAL_LEVEL` = 9,
  `RESOLUTION` = 29, `SOUND_FORMAT` = 263.

## 5. Disc layout

- `[DOC]` PS3 game discs use `PS3_DISC.SFB` at the root, `PS3_GAME/PARAM.SFO`
  and `PS3_GAME/USRDIR/EBOOT.BIN`. (psdevwiki PS3_DISC.SFB, disc template)
- `[OBS]` The test disc is a hybrid ISO9660 + UDF image. The UDF filesystem is
  authoritative:
  - Anchor Volume Descriptor Pointer at sector 256 (tag id 2, version 3).
  - Main volume descriptor sequence at sector 32: PVD (id 1), PD (id 5), LVD
    (id 6), terminator (id 8).
  - Partition Descriptor: partition 0 starts at sector 416, length 5,510,847
    sectors.
  - Logical Volume Descriptor: 2048-byte blocks, two partition maps:
    map 0 = physical partition, map 1 = metadata partition
    (`*UDF Metadata Partition`), metadata file location 0, mirror 5,510,816,
    no bitmap, allocation unit 32, alignment unit 32.
  - Metadata file: File Entry at partition block 0, 524,288 bytes (256 blocks)
    starting at partition block 32.
  - File Set Descriptor at metadata block 0; root directory File Entry at
    metadata block 2; root directory data (FIDs) at metadata block 3.
  - File Entries in the metadata partition use short allocation descriptors.
    Blocks below the metadata file size (256) map through the metadata file;
    blocks at or above it map directly to the physical partition. This is how
    `PARAM.SFO` (block 289 -> sector 705) and `EBOOT.BIN` (block 5,339,930 ->
    sector 5,340,346) resolve.
- `[OBS]` ISO9660 directory records agree with the UDF file locations for the
  files checked. Large files use multi-extent records (`CNT.bik`, `weazel.bik`).
- `[PUB]` Some sector ranges of a PS3 Blu-ray disc are encrypted at the block
  device layer, not per file. Sector 0 holds the region table: a big-endian
  `u32` count of unencrypted regions, two zero words, then boundaries at
  offsets 12, 16, 20 ...; regions alternate unencrypted/encrypted and the last
  boundary is the last sector index. Each encrypted 2048-byte sector is
  AES-128-CBC with the per-disc key and a sector-number IV; the key comes from
  the disc's hidden area (IRD file / `.dkey`) and is not in the image.
  (psdevwiki "Bluray disc"; RPCS3 ISO loader and `.dkey` handling; Redump)
- `[OBS]` Observed on the test disc: 2 unencrypted regions with boundaries
  `0x69f`, `0x521840`, `0x54185f` (last sector). The metadata sectors
  (`PS3_DISC.SFB`, `PARAM.SFO`, icons, ...) are in `0x0..0x69f` in the clear;
  the update region `0x521840..0x54185f` starts with the plaintext `SCEUF` PUP
  header; the game-data range `0x69f..0x521840` holds `EBOOT.BIN` (sector
  `0x517cba`), all 38 `.rpf` packages and all `.img`/`.bik` files and is
  encrypted. The image matches the Redump entry for BLUS30127 v01.01 (size,
  file tree).
- `[OBS]` Disc-sector decryption verified on 2026-12-19: with the public
  BLUS30127 v01.01 disc key (16 bytes, supplied through `--dkey`, never
  stored in the image), decrypting 2048-byte sectors with AES-128-CBC, IV = 12
  zero bytes || big-endian sector number, turns the first bytes of `EBOOT.BIN`
  into `SCE\0` (SELF v2), `audio.rpf`/`common.rpf`/`ps3.rpf` into `RPF2` and
  the 35 `ps3/audio/sfx/*.rpf` packages into `RPF3`/valid RAGE archives; all
  38 packages parse after the nested RAGE TOC step. Decryption applies to the
  sectors inside the sector-0 encrypted range only; the plaintext metadata
  sectors stay plaintext.

## 6. RAGE packages (GTA IV)

- `[PUB]` GTA IV uses RAGE package (`.rpf`) archives. The RPF2/RPF3 header is
  20 bytes: magic u32 (`RPF2` = `52 50 46 32`, `RPF3` = `52 50 46 33`), TOC
  size u32, entry count i32, unknown i32, header decryption tag u32. GTA IV
  (RPF2) adds a `FileDecryptionTag` u32 at offset 20 (24-byte header); non-zero
  means file contents are encrypted, and a non-zero header decryption tag
  means the table of contents is encrypted. Community sources assign RPF2 to
  GTA IV and RPF3 to GTA IV Audio / MCLA; confirm per archive. (GTAMods RPF
  archive; Swage `rpf.md`; ThirteenAG GTAIV.EFLC.FusionFix `rpfloader.ixx`;
  `rage-rpf` `archive.rs`)
- `[OBS]` On the decrypted retail PS3 disc (2026-12-19): the three top-level
  packages (`audio.rpf`, `common.rpf`, `ps3.rpf`) are `RPF2` with
  **little-endian** header/TOC fields (not big-endian), root directory name
  `/`, header decryption tag `0xffffffff` and `FileDecryptionTag` 0; the 35
  `ps3/audio/sfx/*.rpf` packages are `RPF3`, also little-endian (hashed
  names); `audio.rpf` is RPF2, not RPF3. Header examples (after disc decryption): `audio.rpf`
  `52 50 46 32 00 08 00 00 0c 00 00 00 00 00 00 00 ff ff ff ff 00 00 00 00`
  (TOC size 2048, 12 entries, tag `0xffffffff`, file tag 0); `common.rpf` TOC
  0x4800, 477 entries; `ps3.rpf` TOC 0x7000, 988 entries. Directory entries'
  count words decode with the low 30 bits on these archives (no count above
  `0x0FFFFFFF` occurs, so the 28-bit variant is not ruled out).
- `[PUB]` The table of contents starts at `0x800`: `entry_count` entries of
  16 bytes, then (RPF2 only) a NUL-terminated name table. Entry words: name
  offset (RPF2) or 32-bit name hash (RPF3); size (binary), on-disk size
  (resource) or flags (directory); offset, or content index with bit 31 set
  for a directory; last word with bit 31 set for a resource, bit 30 set for
  compression, and the low bits holding the size in the archive (binary), the
  entry count (directory) or resource flags. Entry 0 is the root directory;
  each directory lists contiguous child entries. RPF3 is the same layout with
  hashed names. Fields use the archive's byte order: big-endian on the PS3,
  little-endian on the PC; the PS3 order is an inference from the Cell PPE
  being big-endian, but retail GTA IV PS3 archives are observed to be
  little-endian (next bullets), so the parser detects the order from the
  header fields instead of assuming one. (Swage `rpf.md`; ThirteenAG
  GTAIV.EFLC.FusionFix `rpfloader.ixx`; `rage-rpf` `archive.rs`)
- `[OBS]` On the test disc, all 38 `.rpf` files (3 top-level plus 35 under
  `ps3/audio/sfx/`) start in the encrypted sector range; without a disc key
  they do not start with `RPF` + digit and their first 64 KiB have entropy
  7.9966 to 7.9977 bits/byte. After disc-sector decryption all 38 have an
  `RPF` + digit magic; with the TOC decrypted (next bullet) all 38 parse:
  `common.rpf` 477 entries / 461 files (333 compressed), `ps3.rpf` 988 / 864
  (174 compressed, 685 RAGE resources), `audio.rpf` 12 / 10. Compressed
  entries are raw DEFLATE (no zlib header in the entries checked), and
  inflated `ps3.rpf:data/gta4ps3.png` (9415 bytes) equals the disc's plaintext
  `PS3_GAME/ICON0.PNG` byte for byte (extraction check 2026-12-19).
- `[OBS]` Observed RAGE TOC cipher on this disc: with header tag `0xffffffff`,
  the TOC bytes at `0x800` are split into 16-byte blocks, each decrypted by
  16 chained AES-256-ECB operations with the public GTA IV RAGE key
  (`1AB56FED...07565D`); the plaintext TOC of all 38 packages parses
  (little-endian names table for RPF2 starting `"/\0stream.ini\0..."`; RPF3
  hashed names). The tables of contents are RAGE-encrypted, file payloads are
  not (`FileDecryptionTag` 0 in the sampled archives).

## 7. LV2 syscalls

- `[PUB]` A PS3 system call uses the `sc` instruction. The syscall number is
  in r11, arguments in r3-r10, and the result is returned in r3. Error results
  are 32-bit `CELL_E*` codes (for example `0x80010002` = CELL_EINVAL); the PS3
  kernel does not use the PowerPC Linux CR0.SO error convention. (psdevwiki
  "LV2 Functions and Syscalls"; RPCS3 syscall table)
- `[PUB]` Numbers used by this port: 1 `sys_process_getpid`; 3, 22, 26
  process exit; 41 `sys_ppu_thread_exit`; 48
  `sys_ppu_thread_get_priority`; 141 `sys_timer_usleep`; 142
  `sys_timer_sleep`; 144 `sys_time_get_timezone`; 145
  `sys_time_get_current_time`; 147 `sys_time_get_timebase_frequency`; 149
  `sys_time_get_system_time`; 348 `sys_memory_allocate`; 349
  `sys_memory_free`; 352 `sys_memory_get_user_memory_size`; 402
  `sys_tty_read`; 403 `sys_tty_write`. PS3 timebase frequency is 79.8 MHz.
  (psdevwiki "LV2 Functions and Syscalls"; RPCS3)

## 8. Real EBOOT trace, process entry and PRX imports (2026-12-19)

- `[OBS]` First 38 instructions of the decrypted retail `EBOOT.BIN` (PPE
  interpreter trace): entry OPD `0x10e6e20` -> PC `0x10230` / TOC `0x113b270`;
  `0x10230` saves the TOC, builds a stack frame and calls `0x10350`; `0x10350`
  loads the TLS descriptor from the process entry (r8-r10) and calls import
  stub `0xe7736c` (return `0x103a8`). The stub trampoline at `0xe7736c` loads
  slot `0x1093c08`, which held the unresolved stub's own address `0xe7736c`;
  it stores r2 at `0x28(r1)`, loads the two words at `0xe7736c` into r0
  (`0x39800000`) and r2 (`0x658c0109`), executes `mtctr r0; bctr`, and fetches
  from unmapped `0x39800000`. `0x39800000` was the first word (`li r12,0`) of
  the stub code, not an address. The full 38-step trace is recorded in
  `docs/GTA_IV_ANALYSIS.md`. The slot belongs to `sysPrxForUser` NID
  `0x744680a2` (`sys_initialize_tls`).
- `[OBS]` `EBOOT.BIN` program headers include `PT_TLS` (vaddr `0x1135648`,
  filesz 8, memsz `0x898`), `PT_PROC_PARAM` (`0x60000001`, magic
  `0x13bcc5f6`, `primary_prio` 0x800) and `PT_PROC_PRX_PARAM` (`0x60000002`,
  magic `0x1b434cec`). The PRX param has 15 libstub records and 194 imports
  (e.g. `sysPrxForUser`, `cellSysmodule`, `cellSysutilAvconfExt`, `cellSpurs`);
  libstub records carry library name, NID table and stub table; each stub
  starts with a 0x20-byte unresolvable trampoline and its slot is a pair of
  words (`slot0` = stub address before binding, `slot1` = metadata).
- `[OBS]` With import slots bound to `{code, toc}` HLE descriptors
  (`0x3f000000`/`0x3f010000`) and process-entry registers set, execution runs
  3387 instructions (mapped bytes 28,467,200 = `0x1b26000`, including HLE
  pages and the 1 MiB stack) and reaches observed imports in order:
  `sys_initialize_tls` -> `sys_lwmutex_create` -> syscall 352
  (`sys_memory_get_user_memory_size`) -> `sys_time_get_system_time` ->
  `sys_ppu_thread_get_id` -> `cellSysmoduleLoadModule(0x31)` ->
  `cellVideoOutSetGamma(0, 1.2f)` -> `cellSysmoduleUnloadModule(0x31)` ->
  syscall 48 (`sys_ppu_thread_get_priority`) -> `cellSpurs` NID `0x95180230`
  (`_cellSpursAttributeInitialize`) at stub `0xe76f8c`, HLE PC `0x3f01026c`,
  LR `0x95c744`; that import was the first unimplemented import and now fails
  loudly only if a later handler is missing. (Updated 2026-12-19 after cellSpurs
  HLE: see section 8a.)
- `[PUB]` PS3 process entry registers (Cell LV2): r3=argc, r4=argv, r5=envp,
  r6=envc, r7=main PPU thread id, r8/r9/r10 = PT_TLS vaddr/filesz/memsz, r12
  = page size (`0x100000`). Stack layout at entry: frame 0x80, argv pointer
  and envp pointer, `argv[0]` = executable path. (RPCS3 PPU module entry;
  psdevwiki ELF/PRX notes)

## 8a. cellSpurs HLE, LV2 memory layout and next stop (2026-12-19)

- `[OBS]` Real EBOOT: `sys_memory_allocate(size=0xd000000 [208 MiB],
  flags=0x400, &out)` at PC `0x10b34` returns `CELL_OK` and address
  `0x40000000`. The previous 64 MiB heap returned `CELL_ENOMEM`, left the
  output address 0, and the guest later wrote through `r7=0x10` at PC
  `0x961084` (`unmapped memory write at 0x14`).
- `[PUB]` PS3/RPCS3 user memory: 213 MiB user total, 1M-page pool mapped at
  `0x4000_0000` (256 MiB virtual range here); `SYS_MEMORY_PAGE_SIZE_1M`
  `0x400` (default 1 MiB align), `SYS_MEMORY_PAGE_SIZE_64K` `0x200` (64 KiB
  align). Misaligned or zero size returns `CELL_EALIGN` `0x8001_0010`; other
  flags `CELL_EINVAL`; exceeding user memory or the pool `CELL_ENOMEM`.
  (RPCS3 `sys_memory.cpp`, psdevwiki LV2)
- `[PUB]` cellSpurs parameter structures (RPCS3 `cellSpurs` headers):
  `CellSpursAttribute` is `0x200` bytes (`revision` +0x0, `sdkVersion` +0x4,
  `nSpus` +0x8, `spuPriority` +0xc, `ppuPriority` +0x10, `exitIfNoWork`
  +0x14, `prefix` +0x15, `prefixSize` +0x24, flags +0x28); `CellSpurs` is
  `0x1000` bytes (`0x2000` for SPURS2 when flag bit 4 is set). Implemented
  functions: `_cellSpursAttributeInitialize` (0x9518_0230),
  `cellSpursAttributeSetNamePrefix` (0x0752_9113, max 15 bytes),
  `cellSpursAttributeSetSpuThreadGroupType` (0xa839_a4d9, type 0 or 0x18),
  `cellSpursInitializeWithAttribute` (0xaa62_69a8, revision <= 2, attribute
  8-byte aligned, `CellSpurs` 128-byte aligned, fills the guest flags,
  prefix, priorities and system-service/workload bookkeeping fields). The
  model does not create SPU threads, semaphores or event queues, and does not
  run SPU or workload code.
- `[OBS]` After the cellSpurs calls the guest executes single-precision
  arithmetic (`fmuls f12,f0,f0`, word `0xed800032` at PC `0xb79818`).
  Single-precision arithmetic primary opcode 59 is now implemented (`fadds`,
  `fsubs`, `fmuls`, `fdivs`, `fsqrts`, `fmadds`, `fmsubs`, `fnmadds`,
  `fnmsubs`, f32 rounding, round-to-nearest-even only; `fres`/`frsqrte` fail
  loudly).
- `[PUB]` `cellSync` `cellSyncMutexInitialize` (NID `0xa9072dee`, stub
  `0xe7726c`, HLE PC `0x3f0102cc`, LR `0xb3b1c4`): `CellSyncMutex` is a
  4-byte, 4-byte-aligned `{u16 rel, u16 acq}` control counter (RPCS3
  `cellSync.h` `CHECK_SIZE_ALIGN(CellSyncMutex, 4, 4)`). RPCS3
  `cellSyncMutexInitialize` returns `CELL_SYNC_ERROR_NULL_POINTER`
  `0x80410111` for a null pointer, `CELL_SYNC_ERROR_ALIGN` `0x80410110` for
  a misaligned pointer, exchanges the control word with 0 (`{0, 0}`) and
  returns `CELL_OK`.
- `[OBS]` The real EBOOT calls   `cellSyncMutexInitialize` once at step
  1,981,052 (`r3=0x19bcf1c`, stub `0xe7726c`, HLE PC `0x3f0102cc`; the
  4-byte counter was already 0 and the handler returns 0). The earlier VMX
  `lvx` stop at PC `0xa92244` (1,983,320 instructions) is resolved; the guest
  later reaches `cellSpursEventFlagWait` at step 4,036,871; the first SPU task
  did not run yet. It is now resolved (see section 8b).
- `[PUB]` ps3ida `fnids.idh` lists 42 `cellSync` NIDs: 38 public exports
  (`Mutex` 4, `Barrier` 5, `Rwm` 5, `Queue` 9, `LFQueue` 15) and four hidden
  ANY2ANY helpers (`_cellSyncLFQueueGetPushPointer2` `0x6bb4ef9d`,
  `_cellSyncLFQueueCompletePushPointer2` `0x35bbdad2`,
  `_cellSyncLFQueueGetPopPointer2` `0x46356fe0`,
  `_cellSyncLFQueueCompletePopPointer2` `0x7a51deee`). RPCS3 `cellSync.h`
  defines the guest structures: `CellSyncMutex` 4 bytes `{rel:u16, acq:u16}`;
  `CellSyncBarrier` 4 bytes `{value:u16, count:u16}`; `CellSyncRwm` 16 bytes,
  16-byte aligned `{readers:u16, writers:u16, size:u32, buffer:u64 pointer}`
  (128-byte-aligned buffer, size a multiple of 128 up to `0x4000`, 0 allowed);
  `CellSyncQueue` 32 bytes, 32-byte aligned (two packed `(flag<<24)|value`
  control words, size, depth, buffer pointer, reserved u64 at `0x18`; depth any
  nonzero u32, size any multiple of 16 including 0, no upper cap in the
  initializer); `CellSyncLFQueue` 128 bytes (pop1/push1
  `{h1,h2,h3,h4}`/`{h5,h6,h7,h8}` u16 fields, size, depth, 16-byte-aligned
  buffer pointer with bit 0 as the ANY2ANY marker, four 1-byte `bs` fields,
  direction, `v1`, `init`, push2/pop2 u16 pack words, 15-entry handshake
  arrays, 64-bit event-queue signal address, `v2`, event-queue id). RPCS3
  `cellSync.cpp` provides the error codes (`0x80410101` AGAIN, `0x80410102`
  INVAL, `0x80410109` PERM, `0x8041010a` BUSY, `0x8041010c` ABORT,
  `0x8041010f` STAT, `0x80410110` ALIGN, `0x80410111` NULL), the LFQueue init
  gate (`init == 2` validate, `init != 0` -> STAT when SDK > `0x17ffff`, and an
  all-zero queue requirement for that SDK version), and the pointer/body
  completion algorithms. RPCS3 registers the four hidden `...2` helpers as
  TODO stubs returning `CELL_OK`; this port implements them with an ANY2ANY
  reserve/complete algorithm modelled on RPCS3/libsre queue layout (in-flight
  counters, push/pop pointer packs, waiter checks) and fails loudly only when
  a reserve would have to block for room/data or wake waiters. The real EBOOT
  later reaches `cellSpursEventFlagWait` (event flag `0x195b400`, events
  `0x0000`, mask `0xffff`, step 4,036,871); with the SPU interpreter it passes
  after 4,037,066 instructions, and with PPU thread support the run reaches
  4,041,953 instructions at `sys_fs` `cellFsStat`; after the minimal
  `cellFsStat` VFS the run reaches 4,043,028 instructions at `cellFsOpen` (see
  section 8c); with `cellFsOpen`   support (section 8d) it reaches 4,045,103
  instructions at `cellFsLseek`; with `cellFsLseek` support (section 8e) it
  reaches 4,045,120 instructions at `cellFsRead`; with `cellFsRead` support
  (section 8f) it reaches 70,484,554 instructions at `cellSysutil`
  `cellSysutilRegisterCallback`; with `cellSysutilRegisterCallback` support
  (section 8g) it reaches 70,486,573 instructions at `cellGcmSys`
  `cellGcmInit2_xB70B4AD3`; with `cellGcmInit2_xB70B4AD3` support
  (section 8h) it reaches 70,486,597 instructions at `cellGcmSys`
  `cellGcmMapEaIoAddress`.
- `[OBS]` After VMX, `mftb`, `fctidz`, `stvewx`, FP estimates and
  `sys_spu_initialize`, the real EBOOT calls `cellSpurs` attribute/job-chain/
  taskset/event-flag/task functions (`_cellSpursJobChainAttributeInitialize`,
  `cellSpursJobChainAttributeSetHaltOnError`,
  `cellSpursCreateJobChainWithAttribute`, `cellSpursCreateTaskset`,
  `_cellSpursEventFlagInitialize`, `cellSpursEventFlagAttachLv2EventQueue`,
  `cellSpursTaskGetReadOnlyAreaPattern`, `cellSpursTaskGenerateLsPattern`,
  `cellSpursCreateTask`).
- `[OBS]` The created SPU task runs on the SPU interpreter (`spu.rs`): it does
  `GETLLAR`/`PUTLLC` on event flag `0x195b400`, sets bit 0 (`0x0001`), does
  `GETLLAR`/`PUTLLC` on event flag `0x195b380`, and blocks in SPURS syscall 2
  (  `WAIT_SIGNAL`, signalled = 0). `cellSpursEventFlagWait` returns with events
  `0x0001`. `sysPrxForUser` `sys_ppu_thread_create` (NID `0x24a1ea07`, stub
  `0xe772ec`, HLE PC `0x3f0102d8`, 4,037,066 instructions; r3=0x7ffefa58,
  r4=0x1128b00 OPD entry, r5=0x193ac94, r6=0x7fe, r7=0x8000, r8=1,
  LR=0x962a1c) creates PPU thread 2. Its OPD descriptor resolves to code
  `0x1128b00`'s word pair (the thread entry), stack base `0x20000000`, TLS
  block after the main TLS area; the worker waits on semaphore `0x96000100`,
  blocks cooperatively, the main thread posts it, and both threads run. The
  next stop at 4,041,953 instructions is `sys_fs` `cellFsStat` (NID
  `0x7de6dced`, stub `0xe76a4c`, HLE PC `0x3f0101c4`, LR `0x981078`); r3 =
  `0x7ffeead4` path pointer, r4 = `0x7ffeeaa0` stat output pointer, r13 =
  `0x0e007000` (main TLS). After the minimal `cellFsStat` VFS (section 8c)
  returns `CELL_ENOENT` for the `common.rpf` path, execution continues to
  4,043,028 instructions and stops at `sys_fs` `cellFsOpen` (NID
  `0x718bf5f8`, stub `0xe76a2c`, HLE PC `0x3f0101c0`, LR `0x981474`). With the
  disc attached and `cellFsOpen` support (section 8d), the EBOOT opens
  `common.rpf` (fd 3) and reaches 4,045,103 instructions at `sys_fs`
  `cellFsLseek` (NID `0xa397d042`, stub `0xe76a8c`, HLE PC `0x3f0101cc`, LR
  `0x980994`). With `cellFsLseek` support (section 8e), `cellFsLseek(3, 0,
  SEEK_SET, 0x7ffeec78)` writes position 0, and execution reaches 4,045,120
  instructions at `sys_fs` `cellFsRead` (NID `0x4d5ff8e2`, stub `0xe769ec`,
  HLE PC `0x3f0101b8`, LR `0x9809ec`, r3=3, r4=`0x7ffef020`, r5=`0x14`,
  r6=`0x7ffeec70`). With `cellFsRead` support (section 8f), the read succeeds
  and execution continues to 70,484,554 instructions at `cellSysutil`
  `cellSysutilRegisterCallback` (NID `0x9d98afa0`, stub `0xe7686c`, HLE PC
  `0x3f010188`, LR `0xa27f24`; r3=0 slot, r4=`0x112ba48` callback,
  r5=`0x40003b10` userdata, r6=0, r7=`0x6e`, r8=`0x6e`, r9=`0xf1bf10`,
  r10=`0x40003ca0`, r11=`0x77`). With `cellSysutilRegisterCallback` support
  (section 8g) it continues to 70,486,573 instructions at `cellGcmSys` NID
  `0xb70b4ad3` (`cellGcmInit2_xB70B4AD3`, stub `0xe7664c`, HLE PC
  `0x3f010144`, LR `0xa15f78`; r3=`0x19f4e30` context, r4=`0x300000` command
  size, r5=0 I/O size, r6=0 I/O address, r7=0 is-main-memory). With
  `cellGcmInit2_xB70B4AD3` support (section 8h) it continues to 70,486,597
  instructions at `cellGcmSys` NID `0x63441cb4` (`cellGcmMapEaIoAddress`, stub
  `0xe765ac`, HLE PC `0x3f010130`, LR `0xa15fb4`; r3=`0x40000000` main-memory
  address, r4=0 I/O offset, r5=`0x0d000000` 208 MiB size, r6=0, r7=0).
- `[OBS]` `CellSpurs` handler thread fields `ppu0`/`ppu1` (offsets `0xd20`/
  `0xd28`) hold the 64-bit value `0x0000_0000_ffff_ffff` (RPCS3 writes
  `0xffffffffull`), and `nSpus` must be 1..=8 (this port validates it instead
  of truncating to `u8`).

## 8b. SPU interpreter and PPU threads (2026-12-20)

- `[IMP]` `spu.rs`: 96-mnemonic integer SPU interpreter subset, 256 KiB local
  store, 128 registers, MFC channels and `GET`/`PUT`/`GETLAR`/`PUTLLC`/
  `PUTLLUC`, and SPURS syscalls `EXIT`/`YIELD`/`WAIT_SIGNAL`/`POLL`/
  `RECV_WKL_FLAG`. `cellSpursCreateTask` runs one task until it blocks or
  exits; FP/decimal/remaining vector instructions, task scheduling, SPURS
  wakeup and LV2 event queues are not implemented and fail loudly.
- `[IMP]` `ppc.rs`: cooperative PPU threads. `sysPrxForUser`
  `sys_ppu_thread_create` reads the OPD entry `{code, rtoc}`, allocates a
  64 KiB-aligned stack from `0x2000_0000` and a TLS block after the main TLS
  area, sets r1=stack top-0x70, r2=rtoc, r3=arg, r4=0, LR=`0x3f020000`; the
  scheduler switches ready threads round-robin every 10,000 instructions.
  Thread exit uses syscall 41, HLE `sys_ppu_thread_exit` or `blr` return;
  semaphore wait/post (syscalls 92/94) and lwmutex lock/unlock block and wake
  threads. Join/detach/yield and timed waits are not implemented.
- `[OBS]` Real EBOOT: 4,041,953 instructions; the worker thread blocks on
  semaphore `0x96000100` and wakes after the main thread posts it; the next
  stop is `sys_fs` `cellFsStat` (NID `0x7de6dced`, stub `0xe76a4c`, HLE PC
  `0x3f0101c4`). After the minimal `cellFsStat` VFS (section 8c) the run
  continues to 4,043,028 instructions at `cellFsOpen`; after `cellFsOpen`
  support (section 8d) it reaches 4,045,103 instructions at `cellFsLseek`;
  after `cellFsLseek` support (section 8e) it reaches 4,045,120 instructions
  at `cellFsRead`; after `cellFsRead` support (section 8f) it reaches
  70,484,554 instructions at `cellSysutil` `cellSysutilRegisterCallback`;
  after `cellSysutilRegisterCallback` support (section 8g) it reaches
  70,486,573 instructions at `cellGcmSys` `cellGcmInit2_xB70B4AD3`; after
  `cellGcmInit2_xB70B4AD3` support (section 8h) it reaches 70,486,597
  instructions at `cellGcmSys` `cellGcmMapEaIoAddress`.

## 8c. Minimal `sys_fs` `cellFsStat` (2026-12-20)

- `[DOC]` `sys_fs` export `cellFsStat` is NID `0x7de6dced`. Its guest
  `CellFsStat` is 52 bytes, 4-byte aligned, big-endian: `mode` s32 at `0x00`,
  `uid` s32 at `0x04`, `gid` s32 at `0x08`, `atime` s64 at `0x0c`, `mtime`
  s64 at `0x14`, `ctime` s64 at `0x1c`, `size` u64 at `0x24`, `blksize` u64
  at `0x2c` (RPCS3 `sys_fs.h`, `docs.rs` `ps3-sys` layout assertions). Mode
  bits: `CELL_FS_S_IFDIR = 0040000`, `CELL_FS_S_IFREG = 0100000`; errors:
  `CELL_EFAULT = 0x8001000d`, `CELL_ENOENT = 0x80010006`,
  `CELL_ENAMETOOLONG = 0x80010034`, `CELL_ENOTMOUNTED = 0x8001003a` (RPCS3
  `ErrorCodes.h`). RPCS3 `sys_fs_stat`: `/` is a directory with mode
  `IFDIR|0711`, uid/gid/time -1, size 258, block size 512; device mounts are
  directories with write bits removed on read-only mounts, uid/gid -1 when
  `no_uid_gid` is set, directory size equal to the mount block size (RPCS3
  mount definitions use block sizes `/dev_bdvd` 2048, `/app_home` 512,
  `/dev_flash`, `/dev_flash2`, `/dev_flash3` 8192 and `/dev_hdd0` 4096);
  unmounted devices return `CELL_ENOTMOUNTED`; relative paths return
  `CELL_ENOENT`; `CELL_FS_MAX_FS_PATH_LENGTH` is 1024 and RPCS3
  `translate_to_str` uses `max_length = 1025`, so a 1024-byte path is accepted
  and paths of 1025 bytes return `CELL_ENAMETOOLONG`.
- `[IMP]` `ppc.rs` `sys_fs` `cellFsStat`: validates the stat buffer (52 mapped
  bytes) and path pointer (EFAULT), reads up to 1024 bytes before NUL
  (ENAMETOOLONG at 1025 bytes), rejects non-absolute paths (ENOENT), models `/`
  and mounted device roots `/dev_bdvd`, `/app_home`, `/dev_flash`,
  `/dev_flash2`, `/dev_flash3` (read-only, uid/gid -1) and `/dev_hdd0`
  (writable, uid/gid 0) with times -1, directory size equal to block size and
  RPCS3 mount block sizes (`/dev_bdvd` 2048, `/app_home` 512, `/dev_flash*`
  8192, `/dev_hdd0` 4096). Paths below a device root return `CELL_ENOENT`
  at this stop (no disc or HDD files are exposed yet; section 8d adds
  attached-disc `/dev_bdvd` lookup); unknown devices return `CELL_ENOTMOUNTED`.
- `[OBS]` Real EBOOT: `cellFsStat` is called with r3=`0x7ffeead4` pointing at
  `/dev_bdvd/PS3_GAME/USRDIR/common.rpf`, r4=`0x7ffeeaa0` (stat output), LR
  `0x981078`, at 4,041,953 instructions. The minimal VFS returns `CELL_ENOENT`
  (the path is below `/dev_bdvd`, and no disc file VFS exists yet), leaving
  the stat buffer untouched. The EBOOT ignores the missing stat and continues
  to `cellFsOpen` (NID `0x718bf5f8`, stub `0xe76a2c`, HLE PC `0x3f0101c0`, LR
  `0x981474`) at 4,043,028 instructions with r3=`0x7ffeeb94` (path pointer),
  r4=0 (flags), r5=`0x7ffeeb90` (fd output), r6=0, r7=0. `cellFsOpen` is the
  next unimplemented import.
- `[TEST]` Three `exec::tests` unit tests cover the root/device-root stat
  fields (including `/dev_flash2`/`/dev_flash3` and per-mount block sizes),
  missing/unmounted/relative paths, the 1024-byte accepted and 1025-byte
  rejected boundaries, untouched stat bytes on errors, and
  null/unmapped/cross-page guest pointers (198 unit tests and 4 integration
  tests pass after section 8d).

## 8d. Minimal `sys_fs` `cellFsOpen` with attached-disc `/dev_bdvd` (2026-12-20)

- `[DOC]` `sys_fs` export `cellFsOpen` is NID `0x718bf5f8` (real EBOOT stub
  `0xe76a2c`). Signature: `int cellFsOpen(const char *path, int flags, u32 *fd,
  const void *arg, u64 size)`. Flags: `CELL_FS_O_RDONLY = 0`, `O_WRONLY = 1`,
  `O_RDWR = 2`, `O_ACCMODE = 3`, `O_CREAT = 0100`, `O_EXCL = 0200`,
  `O_TRUNC = 01000`, `O_APPEND = 02000`, `O_MSELF = 010000`. RPCS3
  `cellFsOpen` returns `CELL_EFAULT` for a null `fd` and delegates to
  `sys_fs_open`; directories return `CELL_EISDIR`, missing files
  `CELL_ENOENT`, writes to read-only mounts `CELL_EPERM`; descriptors start
  after stdio (3). Error codes: `CELL_EFAULT = 0x8001000d`,
  `CELL_ENOENT = 0x80010006`, `CELL_EISDIR = 0x80010012`,
  `CELL_ENAMETOOLONG = 0x80010034`, `CELL_ENOTMOUNTED = 0x8001003a`.
- `[OBS]` Returning `CELL_ENOENT` for the real EBOOT's `cellFsOpen` did not
  continue cleanly: after 4,043,086 instructions the guest crashed at PC
  `0x44923c` with `unmapped memory write at 0x0`. The open wrapper at
  `0x981474` returns -1 (leaving r29=0); the caller at `0x449b4c` calls
  `0x44920c` with r3=0, which stores r31=0 through itself (`0x44923c: stw
  r31,0(r31)`). The EBOOT requires `cellFsOpen` to succeed for
  `/dev_bdvd/PS3_GAME/USRDIR/common.rpf`.
- `[IMP]` `disc.rs` adds `DiscImage::try_stat`, which maps only
  `Error::Format("path not found:...")` to `Ok(None)` and propagates other
  disc errors. `ppc.rs` stores an optional shared disc (`SharedDisc`, an
  `Rc<RefCell<DiscImage>>` with a custom `Debug`) so `Ppc64` stays
  `Debug + Clone`; `Ppc64::set_disc_image` attaches it; `exec.rs`
  `run_disc_with_key` attaches the opened disc before execution; `ps3-run`
  adds `--disc <iso>` and `--dkey <spec>` (the key requires `--disc`).
- `[IMP]` `ppc.rs` `sys_fs` `cellFsOpen`: validates the 4-byte `fd` output
  (`CELL_EFAULT`), then fails loudly (`Error::Unsupported`) for flags other
  than `CELL_FS_O_RDONLY = 0` or non-null `arg`/`size` before path
  resolution. It reads the path up to 1024 bytes, returns `CELL_ENOENT` for
  relative/empty paths, `CELL_ENOTMOUNTED` for unknown devices and
  `CELL_EISDIR` for `/`, device roots and disc directories. `/dev_bdvd` files
  that exist on the attached disc allocate the next descriptor starting at 3
  and write it to `fd`; disc directories return `CELL_EISDIR`; missing files
  and paths on mounts without a backing store return `CELL_ENOENT` without
  changing `fd`. `cellFsStat` reports attached-disc `/dev_bdvd` files as
  `IFREG|0444` with the real size, uid/gid -1 and mount block size 2048, and
  directories as `IFDIR|0555` with size 2048.
- `[TEST]` Five new `exec::tests` tests plus one `disc::tests` test:
  `hle_cell_fs_open_validates_guest_pointers_and_arguments` (including
  unsupported flags/arguments on `/`),
  `hle_cell_fs_open_reports_missing_directory_and_unmounted_paths`,
  `hle_cell_fs_open_and_stat_use_attached_disc` (temporary ISO with
  `PS3_GAME/USRDIR/common.rpf`: open -> fd 3, directory -> EISDIR, missing ->
  ENOENT, stat mode `0o100444`, uid/gid -1, size 4, blksize 2048),
  `hle_cell_fs_open_allocates_sequential_descriptors` (two disc files -> fds
  3 then 4),
  `run_disc_attaches_disc_image_for_sys_fs_open_lseek_and_read` (synthetic
  EBOOT opens, seeks and reads `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` via
  `run_disc` and exits with the first word `RAGE`) and
  `try_stat_reports_files_directories_and_missing_paths`. Existing `cellFsStat`
  tests were updated for the disc-backed behavior; 198 unit tests and 4
  integration tests pass.
- `[OBS]` Real EBOOT: `ps3-run /tmp/playbox-eboot.bin --disc <gta4 iso> --dkey
  <dkey> --max-steps 100000000` stats and opens
  `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` from the attached disc, then stops
  after 4,045,103 instructions at `sys_fs` `cellFsLseek` (NID `0xa397d042`,
  stub `0xe76a8c`, HLE PC `0x3f0101cc`, LR `0x980994`): r3=3 (opened fd),
  r4=0 (offset 0), r5=0 (whence `SEEK_SET`), r6=`0x7ffeec78` (position output
  pointer), r7=`0x14`. `cellFsLseek` is the next unimplemented import.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `crates/tombox-ps3/src/boot.rs` preflight
  wording, `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-023).

## 8e. Minimal `sys_fs` `cellFsLseek` with per-descriptor offsets (2026-12-20)

- `[DOC]` `sys_fs` export `cellFsLseek` is NID `0xa397d042` (real EBOOT stub
  `0xe76a8c`). Signature: `int cellFsLseek(int fd, s64 offset, int whence,
  u64 *pos)` (RPCS3 `cellFs.cpp`/`sys_fs.cpp`). Whence values:
  `CELL_FS_SEEK_SET = 0`, `CELL_FS_SEEK_CUR = 1`, `CELL_FS_SEEK_END = 2`.
  RPCS3 `cellFsLseek` returns `CELL_EFAULT` for a null `pos` and delegates to
  `sys_fs_lseek`, which returns `CELL_EBADF = 0x8001002a` for an invalid
  descriptor, `CELL_EINVAL = 0x80010002` for an unknown whence or a negative
  resulting offset, writes the resulting absolute u64 offset to `pos` on
  success and leaves it unchanged on errors. Seeking past end of file is
  allowed.
- `[IMP]` `ppc.rs` stores each `cellFsOpen` descriptor in an `open_files`
  map with the file size captured at open time and the current byte offset
  (initial 0); descriptors remain sequential from 3. `cellFsLseek` validates
  `pos` (8 mapped bytes, `CELL_EFAULT`), the descriptor (`CELL_EBADF`), then
  `whence` and the resulting offset (`CELL_EINVAL` for an unknown whence or a
  negative/overflowing result); it writes the big-endian u64 position,
  updates the descriptor offset and returns 0. On every error `pos` and the
  descriptor offset are unchanged; descriptors track offsets independently.
  `imports.rs` also names `sys_fs` NID `0x4d5ff8e2` as `cellFsRead` for the
  next fail-loud error.
- `[TEST]` Three new `exec::tests` tests:
  `hle_cell_fs_lseek_repositions_open_disc_file` (fd 3 from `common.rpf`,
  8 seeks covering initial offset 0, `SEEK_SET`/`SEEK_CUR`/`SEEK_END`,
  negative offsets and past-EOF positions),
  `hle_cell_fs_lseek_validates_pointer_fd_whence_and_ranges` (fd 3 before
  open, null/unmapped/cross-page `pos`, fds 0/4/99, invalid whences 3 and
  `0xffff_ffff`, negative results, `pos` untouched, cross-page partial store
  absent, failed seeks leave the descriptor offset unchanged) and
  `hle_cell_fs_lseek_tracks_descriptors_independently` (two disc files with
  sizes 4 and 8, alternating seeks on fds 3 and 4). The synthetic EBOOT test
  `run_disc_attaches_disc_image_for_sys_fs_open_lseek_and_read` also seeks and
  reads fd 3 after opening via `run_disc`. 201 unit tests and 4 integration
  tests pass.
- `[OBS]` Real EBOOT: after `cellFsOpen` returns fd 3, `cellFsLseek` is called
  at 4,045,103 instructions with r3=3, r4=0 (`SEEK_SET`), r5=0,
  r6=`0x7ffeec78` (u64 position output), LR `0x980994`; it succeeds and
  writes position 0. Execution then stops after 4,045,120 instructions at
  `sys_fs` NID `0x4d5ff8e2` (`cellFsRead`, stub `0xe769ec`, HLE PC
  `0x3f0101b8`, LR `0x9809ec`): r3=3 (fd), r4=`0x7ffef020` (buffer), r5=`0x14`
  (20 bytes), r6=`0x7ffeec70` (bytes-read output), r7=`0x14`.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DEVELOPMENT_LOG.md`,
  `crates/tombox-ps3/src/boot.rs` preflight wording, `installer/notice.rtf`
  and `docs/DECISIONS.md` (PS3-ADR-024).

## 8f. Minimal `sys_fs` `cellFsRead` from descriptor offsets (2026-12-20)

- `[DOC]` `sys_fs` export `cellFsRead` is NID `0x4d5ff8e2` (real EBOOT stub
  `0xe769ec`). Signature: `int cellFsRead(int fd, void *buf, u64 nbytes,
  u64 *nread)` (RPCS3 `cellFs.cpp`/`sys_fs.cpp`). RPCS3 `cellFsRead` delegates to
  `sys_fs_read` (passing a dummy count pointer when `nread` is null);
  `sys_fs_read` returns `CELL_EFAULT = 0x8001000d` for a null `buf` (writing
  0 to `nread`), `CELL_EBADF = 0x8001002a` for an invalid descriptor (writing
  0 to `nread`), sets `nread = 0` and returns 0 for a zero-byte read, reads at
  most up to end of file, writes the byte count to `nread`, returns 0, and
  stops at EOF (a read at or past EOF returns 0 with `nread = 0`). Seeking
  past EOF is allowed by `cellFsLseek`; a later read returns 0.
- `[IMP]` `ppc.rs` `CellFsOpenFile` now stores the disc-relative path in
  addition to the open-time size and current offset. `disc.rs` adds
  `DiscImage::read_range(path, offset, len)` for ISO9660 and UDF (UDF
  `read_extents_at` is offset-aware, handles recorded and sparse extents, and
  fails loudly for missing paths, directories or an offset past end of file).
  `hle_cell_fs_read` validates `nread` first (8 mapped bytes, `CELL_EFAULT`,
  left untouched), then a null `buf` (`CELL_EFAULT`), then the descriptor
  (`CELL_EBADF`), then computes `want = min(nbytes, size - offset)` and checks
  the buffer range for `want` bytes (`CELL_EFAULT`). On the null-buffer,
  descriptor and buffer-range errors it writes `nread = 0` and leaves `buf`
  (except for no partial write) and the descriptor offset unchanged. A
  zero-byte read (non-null `buf`) and an EOF/past-EOF read write `nread = 0`
  without touching `buf` or the offset. Otherwise it reads `want` bytes from
  the shared attached disc using the stored path and offset, copies them to
  `buf`, advances the descriptor offset by the bytes read, writes the
  big-endian u64 byte count to `nread` and returns 0. Descriptors keep
  independent offsets. This port requires a mapped `nread` pointer (unlike
  RPCS3's dummy-pointer wrapper for null `nread`). `imports.rs` names
  `cellSysutil` NID `0x9d98afa0` as `cellSysutilRegisterCallback` for the
  next fail-loud error.
- `[TEST]` Three new `exec::tests` tests:
  `hle_cell_fs_read_uses_descriptor_offset_and_advances` (fd 3 reads "RA",
  an 8-byte request gets the remaining 2 bytes "GE" at EOF, EOF read returns
  0 with `nread = 0`, `SEEK_SET` 1 then read "AG", seek past EOF returns 0,
  zero-byte read returns 0 without touching `buf`, and fd 4 reads 8 bytes at
  offset 2046 across a 2048-byte sector boundary and advances to 2054),
  `hle_cell_fs_read_validates_pointers_fd_and_nbytes` (unopened fd; null,
  unmapped and cross-page `nread` left untouched; null/unmapped/cross-page/
  oversized buffers return `CELL_EFAULT` with `nread = 0`; fds 0/4/99 return
  `CELL_EBADF`; zero-byte null buffer `CELL_EFAULT`; valid zero-byte read
  succeeds; failed reads leave the offset unchanged) and
  `hle_cell_fs_read_tracks_descriptor_offsets_independently` (two disc files,
  alternating reads on fds 3 and 4). The synthetic EBOOT test
  `run_disc_attaches_disc_image_for_sys_fs_open_lseek_and_read` opens, seeks
  and reads 4 bytes via `run_disc` and exits with the first word `0x52414745`
  ("RAGE"); `disc::tests::udf_read_range_uses_file_offset_and_reports_errors`
  covers UDF `read_range` at non-zero offsets and its past-EOF/missing/
  directory errors. 205 unit tests and 4 integration tests pass.
- `[OBS]` Real EBOOT: `ps3-run /tmp/playbox-eboot.bin --disc <gta4 iso> --dkey
  <dkey> --max-steps 100000000` calls `cellFsRead(3, 0x7ffef020, 0x14,
  0x7ffeec70)` at 4,045,120 instructions; it reads 20 bytes from
  `common.rpf` at descriptor offset 0 and advances fd 3 to offset `0x14`.
  Execution continues to 70,484,554 instructions and stops loudly at
  `cellSysutil` NID `0x9d98afa0` (`cellSysutilRegisterCallback`, stub
  `0xe7686c`, HLE PC `0x3f010188`, LR `0xa27f24`): r3=0 (slot), r4=`0x112ba48`
  (callback), r5=`0x40003b10` (userdata), r6=0, r7=`0x6e`, r8=`0x6e`,
  r9=`0xf1bf10`, r10=`0x40003ca0`, r11=`0x77`; r13=`0x0e007000` (main TLS).
  This import is the next blocker.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DEVELOPMENT_LOG.md`,
  `crates/tombox-ps3/src/boot.rs` preflight wording, `installer/notice.rtf`
  and `docs/DECISIONS.md` (PS3-ADR-025).

## 8g. Minimal `cellSysutil` `cellSysutilRegisterCallback` (2026-12-20)

- `[DOC]` `cellSysutil` export `cellSysutilRegisterCallback` is NID
  `0x9d98afa0` (real EBOOT stub `0xe7686c`). Signature:
  `int cellSysutilRegisterCallback(u32 slot, CellSysutilCallback func, void *userdata)`
  with 4 callback slots (0-3); a slot >= 4 returns
  `CELL_SYSUTIL_ERROR_VALUE = 0x8002b102` (RPCS3 `cellSysutil.cpp` /
  `cellSysutil.h`; community NID table). RPCS3 registers the slots and has a
  separate check/dispatch path.
- `[IMP]` `ppc.rs` adds `Ppc64::sysutil_callbacks: [Option<(u64, u64)>; 4]`
  and stores `(func, userdata)` in the selected slot, truncating both guest
  pointers to their low 32 bits (`gpr[4] as u32 as u64`, `gpr[5] as u32 as
  u64`); no guest memory is read and no callback is invoked yet. A slot >= 4
  returns `CELL_SYSUTIL_ERROR_VALUE` and leaves all slots unchanged.
  `imports.rs` names `cellGcmSys` NID `0xb70b4ad3` as
  `cellGcmInit2_xB70B4AD3` for the next fail-loud error (RPCS3 registers it
  as `cellGcmInit2_xB70B4AD3(context, cmdSize, ioSize, ioAddress,
  is_main_memory)`).
- `[TEST]` Two new `exec::tests` tests:
  `hle_cell_sysutil_register_callback_stores_and_overwrites_slots` (registers
  slots 0-3 with distinct callback/userdata pairs, overwrites slot 2, calls
  slot 1 with high 32 bits set in r4/r5 and checks that only the low 32 bits
  are stored, exits with code 0, and checks the stored pairs in
  `sysutil_callbacks`) and
  `hle_cell_sysutil_register_callback_rejects_slots_above_three` (slots 4, 5
  and `0xffff_ffff` return `0x8002b102` and leave slot 0 unchanged). 207 unit
  tests and 4 integration tests pass.
- `[OBS]` Real EBOOT: after `cellFsRead` reads 20 bytes, the EBOOT calls
  `cellSysutilRegisterCallback(0, 0x112ba48, 0x40003b10)` at 70,484,554
  instructions; it returns 0 and stores slot 0. Execution continues to
  70,486,573 instructions and stops loudly at `cellGcmSys` NID `0xb70b4ad3`
  (`cellGcmInit2_xB70B4AD3`, stub `0xe7664c`, HLE PC `0x3f010144`, LR
  `0xa15f78`): r3=`0x19f4e30` (context), r4=`0x300000` (cmdSize), r5=0
  (ioSize), r6=0 (ioAddress), r7=0 (is_main_memory). This import is the next
  blocker.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DEVELOPMENT_LOG.md`,
  `crates/tombox-ps3/src/boot.rs` preflight wording, `installer/notice.rtf`
  and `docs/DECISIONS.md` (PS3-ADR-026).

## 8h. Minimal `cellGcmSys` `cellGcmInit2_xB70B4AD3` (2026-12-20)

- `[DOC]` `cellGcmSys` NID `0xb70b4ad3` is RPCS3's
  `cellGcmInit2_xB70B4AD3(ppu, vm::pptr<CellGcmContextData> context, u32
  cmdSize, u32 ioSize, u32 ioAddress, b8 is_main_memory)` (real EBOOT stub
  `0xe7664c`, HLE PC `0x3f010144`), which calls `cellGcmInitInternal`. With
  `is_main_memory == 0`, RPCS3 overrides `ioAddress` to the RSX local-memory
  base `0xC0000000`, uses `gcmGetLocalMemorySize(sdk_version)` (SDK
  `0x210001` -> `0x0F200000` = 242 MiB; thresholds `0x220000` -> `0x0F900000`,
  `0x200000` -> `0x0F200000`, `0x190000` -> `0x0EA00000`, `0x180000` ->
  `0x0E800000`, else `0x0E000000`), records `CellGcmConfig` (localAddress and
  ioAddress `0xC0000000`, localSize as above, ioSize, memoryFrequency
  `650000000`, coreFrequency `500000000`), sets `CellGcmContextData` fields
  (`begin = base + 4096`, `end = base + 32*1024 - 4`, `current = begin`,
  `callback = cellGcmCallback`) and writes the context address to `*context`;
  it returns `CELL_OK`. `CellGcmContextData` is four big-endian u32s
  (`begin`, `end`, `current`, `callback`); `CellGcmConfig` is six big-endian
  u32s. RPCS3 does no explicit argument validation and maps the full local
  memory; it also allocates an RSX device context/FIFO and starts an interrupt
  thread, none of which exists in this port. RPCS3 `cellGcmSys.h` error codes:
  `INVALID_VALUE = 0x80210003`, `INVALID_ALIGNMENT = 0x80210004`, `FAILURE =
  0x802100ff`.
- `[IMP]` `ppc.rs` adds `Ppc64::gcm: Option<CellGcmState>` (`CellGcmConfig`
  and context address; the context data lives in guest memory at
  `context_addr`) and dispatches `(cellGcmSys, 0xb70b4ad3)` to
  `hle_cell_gcm_init2`. The minimal
  local-memory path maps `4096 + max(cmdSize, 32768)` bytes at `0xC0000000`
  (`0x301000` bytes for the real `cmdSize = 0x300000`) and one context page at
  synthetic `0x6E000000` (outside the user heap pool and local memory); it
  writes `CellGcmContextData` `{begin=0xC0001000, end=0xC0007FFC,
  current=0xC0001000, callback=0}` there (no overflow callback exists), stores
  `0x6E000000` at `*context` (low 32 bits of r3), records `CellGcmConfig` and
  returns 0. `is_main_memory != 0` fails loudly with `Error::Unsupported`
  because main-memory RSX I/O mapping is not implemented; a null context
  pointer returns `CELL_GCM_ERROR_INVALID_VALUE`, a misaligned pointer returns
  `CELL_GCM_ERROR_INVALID_ALIGNMENT`, and an unmapped pointer fails loudly
  with `Error::Execution`. An already-mapped page in either target range, or a
  mapping that would exceed the 256 MiB memory budget, fails loudly before
  any page is mapped (no partial mapping). The handler does not create an RSX
  device context, FIFO/control register, interrupt thread or full 242 MiB
  local memory mapping. `imports.rs` also names NID `0x63441cb4` as
  `cellGcmMapEaIoAddress` for the next fail-loud error.
- `[TEST]` Three new `exec::tests` tests:
  `hle_cell_gcm_init2_writes_context_and_config` (high 32 bits of r3 ignored,
  `*context` pointer, big-endian `CellGcmContextData`, mapped/writable command
  buffer boundary, next page unmapped, state context address and
  `CellGcmConfig`), `hle_cell_gcm_init2_validates_pointer_and_rejects_main_memory`
  (null -> `0x80210003`, misaligned -> `0x80210004`, unmapped -> loud
  `Execution` error, `is_main_memory=1` -> loud `Unsupported` error with no
  mapping or pointer write), and
  `hle_cell_gcm_init2_handles_edge_cmd_sizes_sdk_io_and_failures` (SDK
  thresholds and negative fallback, small `cmdSize` 32 KiB fallback, nonzero
  `ioSize`, local/context page collisions, and oversized `cmdSize` exceeding
  the 256 MiB budget with no partial mapping). 210 unit tests and 4
  integration tests pass.
- `[OBS]` Real EBOOT: `cellGcmInit2_xB70B4AD3(0x19f4e30, 0x300000, 0, 0, 0)`
  is called at 70,486,573 instructions and returns 0. Execution continues to
  70,486,597 instructions and stops loudly at `cellGcmSys` NID `0x63441cb4`
  (`cellGcmMapEaIoAddress`, stub `0xe765ac`, HLE PC `0x3f010130`, LR
  `0xa15fb4`): r3=`0x40000000` (aligned main-memory address), r4=0 (I/O
  offset), r5=`0x0d000000` (208 MiB, aligned size), r6=0, r7=0. This import is
  the next blocker. A rerun after the collision/budget hardening reaches the
  same stop.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DEVELOPMENT_LOG.md`, `docs/PS3_RESEARCH.md`
  (section 8h), `crates/tombox-ps3/src/boot.rs` preflight wording,
  `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-027).

## 8i. Minimal cellGcmSys cellGcmMapEaIoAddress (2026-12-20)

- `[DOC]` RPCS3 `cellGcmSys.cpp` (`cellGcmMapEaIoAddress`) forwards to
  `sys_rsx_context_iomap` in `sys_rsx.cpp`. It returns `CELL_GCM_ERROR_FAILURE`
  (`0x802100ff`) when `size` is zero, `ea`/`io`/`size` is not 1 MiB aligned
  (mask `0xFFFFF`), or the GCM context is not initialized (`ea` and `io` may
  be zero). `sys_rsx_context_iomap`
  returns `CELL_EINVAL` (`0x80010002`) when `size > 0x20000000`,
  `io + size > main_mem_size` (256 MiB default) or EA pages are not mapped;
  a valid call fills the per-1 MiB-page `offsetTable.ioAddress` (0xC00
  entries, EA page -> IO page) and `offsetTable.eaAddress` (0x200 entries,
  IO page -> EA page).
- `[IMP]` `cellGcmMapEaIoAddress` (NID `0x63441cb4`) is dispatched in
  `ppc.rs`; `CellGcmState` keeps internal `ea_to_io` (0xC00) and `io_to_ea`
  (0x200) `u16` tables initialized to `0xFFFF`. The handler validates the
  RPCS3 errors, adds 32-bit `ea + size` overflow, table-bound and full
  `hle_range_mapped` EA-range checks (`CELL_EINVAL`), rejects overlapping or
  duplicate remap loudly with `Error::Unsupported` before any state change,
  records the 1 MiB page entries and returns 0. No guest-visible offset
  table, address translation, IO space or unmap exists.
- `[IMP]` `imports.rs` adds `NID_CELL_GCM_GET_CONFIGURATION = 0xe315a0b2`
  mapped to `cellGcmGetConfiguration` for the next fail-loud error.
- `[TEST]` Two new tests:
  `hle_cell_gcm_map_ea_io_address_records_pages` (two mappings plus an
  `ea=0`/`io=0` mapping, EA/IO table entries, gaps and untouched sentinels,
  exit 0) and
  `hle_cell_gcm_map_ea_io_address_validates_args_and_rejects_overlap` (call
  before init and zero size or misaligned `ea`/`io`/`size` -> `0x802100ff`;
  IO/size/EA/overflow range and unmapped-EA errors -> `0x80010002` with
  tables unchanged; EA-only and IO-only overlapping remap -> loud
  `Unsupported` with tables unchanged). 212 unit
  tests and 4 integration tests pass.
- `[OBS]` Real EBOOT: `cellGcmMapEaIoAddress(0x40000000, 0, 0x0d000000)` at
  70,486,597 instructions returns 0. Execution continues to 70,486,611
  instructions and stops loudly at `cellGcmSys` NID `0xe315a0b2`
  (`cellGcmGetConfiguration`, stub `0xe766cc`, HLE PC `0x3f010154`, LR
  `0xa15fc8`): r3=`0x7ffefa48` (output `CellGcmConfig*`), r4=0,
  r5=`0x0d000000`, r6=0, r7=0. This import is the next blocker.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DEVELOPMENT_LOG.md`, `docs/PS3_RESEARCH.md`
  (section 8i), `crates/tombox-ps3/src/boot.rs` preflight wording,
  `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-028).

## 8j. Minimal cellGcmSys cellGcmGetConfiguration (2026-12-20)

- `[DOC]` RPCS3 `cellGcmSys.cpp` (`cellGcmGetConfiguration(vm::ptr<CellGcmConfig>
  config)`) returns void. When the GCM context is initialized
  (`lv2_context_id != umax`) it writes `current_config` to `config`; otherwise
  it writes nothing. `GCM.h` defines big-endian `CellGcmConfig` with six `u32`
  fields in order: `localAddress`, `ioAddress`, `localSize`, `ioSize`,
  `memoryFrequency`, `coreFrequency` (24 bytes).
- `[IMP]` `cellGcmGetConfiguration` (NID `0xe315a0b2`) is dispatched in
  `ppc.rs`; the handler returns void (leaves r3 unchanged), is a no-op before
  GCM init even for null/unmapped pointers, and after init validates the
  32-bit guest pointer (non-null, 4-byte aligned, mapped 24-byte range; else
  loud `Error::Execution` because the API has no error return), then writes
  the six big-endian fields recorded by `cellGcmInit2_xB70B4AD3`.
- `[IMP]` `imports.rs` adds `NID_CELL_GCM_GET_CONTROL_REGISTER = 0xa547adde`
  named `cellGcmGetControlRegister` for the next fail-loud error.
- `[TEST]` Two new tests:
  `hle_cell_gcm_get_configuration_writes_config_after_init` (non-default SDK
  and nonzero ioSize, high 32 bits of r3 ignored, 24-byte big-endian layout
  with 8-byte sentinel after it, exit code equals the low 32 bits of the
  unchanged r3 `0x11f00`, recorded config sizes/context unchanged) and
  `hle_cell_gcm_get_configuration_handles_uninitialized_and_invalid_pointers`
  (no-op before init for mapped and unmapped pointers, null/misaligned/
  unmapped pointers after init -> loud `Execution`, and a 24-byte range
  crossing from mapped into unmapped memory -> loud error with no partial
  write). 214 unit tests and 4 integration tests pass.
- `[OBS]` Real EBOOT: `cellGcmGetConfiguration(0x7ffefa48)` at 70,486,611
  instructions returns void and writes the recorded config. Execution
  continues to 70,486,622 instructions and stops loudly at `cellGcmSys` NID
  `0xa547adde` (`cellGcmGetControlRegister`, stub `0xe7662c`, HLE PC
  `0x3f010140`, LR `0xa15fd0`; r3=`0x7ffefa48`, r4=0, r5=`0x0d000000`, r6=0,
  r7=0). This import is the next blocker.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DEVELOPMENT_LOG.md`, `docs/PS3_RESEARCH.md`
  (section 8j), `crates/tombox-ps3/src/boot.rs` preflight wording,
  `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-029).

## 8k. Minimal cellGcmSys cellGcmGetControlRegister (2026-12-20)

- `[DOC]` RPCS3 `cellGcmSys.cpp` (`u32 cellGcmGetControlRegister()`) takes no
  arguments and returns `gcm_config.gcm_info.control_addr`; `gcm_config`
  zero-initializes `gcm_info`, so the return value is 0 before init. RPCS3
  `cellGcmInitInternal` sets `gcm_info.control_addr =
  _cellGcmGetContext()->fifo.dma_address`, then adds `0x40` to offset
  `CellGcmControl` from `RsxDmaControl`. `GCM.h` defines `CellGcmControl` as
  three big-endian `u32` fields `put`, `get`, `ref` (12 bytes).
- `[DOC]` RPCS3 `cellGcmInitInternal` sends `SYS_RSX_CONTEXT_ATTR_CMD_FIFO_RESET`
  with GET/PUT `0x1000` (the command-buffer begin is local base + `0x1000`),
  and `sys_rsx_context_allocate` zeroes the DMA control and notes that `ref`
  is set later to -1 by `cellGcmSys`. The PSL1GHT `gcm_sys.h` header documents
  `CellGcmControl.ref` with initial value `0xFFFFFFFF` (old RPCS3x also
  initialized `ref = -1`).
- `[IMP]` Because this emulator has no RSX DMA-control allocation, the
  control register lives at offset `0x40` in the existing synthetic context
  page: `CELL_GCM_CONTROL_ADDR = 0x6E000000 + 0x40 = 0x6E000040` (`ppc.rs`).
  `cellGcmInit2_xB70B4AD3` initializes the three big-endian words to
  `put = 0x1000`, `get = 0x1000`, `ref = 0xffffffff`, and records
  `control_addr` in `CellGcmState`. The handler for NID `0xa547adde` returns 0
  in r3 before init and, after init, the recorded `control_addr` in r3 with
  the high 32 bits cleared. It has no pointer arguments and cannot fail.
  There is no RSX FIFO consumer, so guest reads/writes to `put`/`get`/`ref`
  change guest memory only and no interrupt, flip or command executes.
- `[IMP]` `imports.rs` adds next NID `0xf80196c1` named
  `cellGcmGetLabelAddress` for the next fail-loud error (not implemented).
- `[TEST]` Two new tests:
  `hle_cell_gcm_get_control_register_returns_initialized_control_address` (init
  then guest code saves the control words, writes a `ref` sentinel
  `0x11223344`, calls the getter with garbage r3 and stores the full 64-bit
  r3; exit code equals low 32 bits `0x6E000040` and the stored r3 is
  zero-extended; saved initial words are big-endian `put`/`get` = `0x1000`,
  `ref` = `0xffffffff`; the address is mapped and the `ref` sentinel is
  unchanged after the call; state records `context_addr`/`control_addr`) and
  `hle_cell_gcm_get_control_register_before_init_returns_zero` (garbage r3
  before init returns 0, GCM remains uninitialized and the synthetic page is
  not mapped). 216 unit tests and 4 integration tests pass.
- `[OBS]` Real EBOOT: `cellGcmGetControlRegister()` returns `0x6E000040` in
  r3 after the earlier stop at 70,486,622 instructions. Execution continues
  to 70,486,737 instructions and stops loudly at `cellGcmSys` NID
  `0xf80196c1` (`cellGcmGetLabelAddress`, stub `0xe766ec`, HLE PC
  `0x3f010158`, LR `0xa16080`; r3=0x40, r4=1, r5=1, r6=`0x19f9db0`, r7=1).
  This import is the next blocker.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DEVELOPMENT_LOG.md`, `docs/PS3_RESEARCH.md`
  (section 8k), `crates/tombox-ps3/src/boot.rs` preflight wording,
  `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-030).

## 8l. Minimal cellGcmSys cellGcmGetLabelAddress (2026-12-20)

- `[DOC]` RPCS3 `cellGcmSys.cpp` defines
  `u32 cellGcmGetLabelAddress(u8 index)` and returns
  `_cellGcmGetContext()->fw.label_addr + 0x10 * index` with no range check or
  error return. RPCS3 `sys_rsx_context_allocate` allocates a 0x300000-byte DMA
  area, sets `*lpar_reports = dma_address + 0x200000` and
  `ctx->fw.label_addr = *lpar_reports`; RPCS3 `sys_rsx.h` lays out
  `RsxReports` as `semaphore[1024]`, `notify[64]`, `report[2048]`, so the 256
  possible `u8` label indices address 16-byte slots in the first 0x1000 bytes
  of the reports page.
- `[DOC]` PSL1GHT `gcm_sys.h` declares `u32* gcmGetLabelAddress(const u8
  index)` ("Pointer to the label address"). The low 8 bits of r3 carry the
  index; upper r3 bits are ignored.
- `[IMP]` Because there is no RSX reports allocation, the synthetic layout
  adds a zeroed reports/label page at `CELL_GCM_LABEL_ADDR = 0x6E001000`
  (`CELL_GCM_CONTEXT_ADDR + PAGE_SIZE`) with `CELL_GCM_LABEL_STRIDE = 0x10`
  and `CellGcmState.label_addr`. `cellGcmInit2_xB70B4AD3` maps this page in
  addition to local memory and the context page, includes it in the 256 MiB
  memory-limit accounting (two synthetic pages) and fails loudly before any
  mapping if the label page is already mapped. The handler for NID
  `0xf80196c1` reads `index = self.gpr[3] as u8`, returns
  `label_addr + 0x10 * index` in r3 zero-extended, and every `u8` index
  resolves to a mapped 16-byte slot in `0x6E001000..=0x6E001FF0`. RPCS3 has
  no init guard; this emulator fails loudly with `Error::Execution` before
  init because no label page is mapped. Labels are plain writable guest
  memory: no RSX consumer reads or writes them and no label event fires.
- `[IMP]` `imports.rs` marks `NID_CELL_GCM_GET_LABEL_ADDRESS` implemented and
  adds next NID `0x887572d5` from `cellSysutil` as `cellVideoOutGetState`
  (RPCS3 `cellVideoOut.cpp` `cellSysutil_VideoOut_init` registers
  `REG_FUNC(cellSysutil, cellVideoOutGetState)`; psdevwiki `Nids.txt` maps
  `0x887572d5` to `cellVideoOutGetState`; not implemented yet).
- `[TEST]` Two new tests:
  `hle_cell_gcm_get_label_address_returns_mapped_u8_slots_after_init` (init
  then guest calls with garbage high r3 bits for indices 0, 0x40 and 0xff;
  stored full 64-bit r3 values are zero-extended `0x6E001000`, `0x6E001400`
  and `0x6E001FF0`; exit code equals low 32 bits `0x6E001FF0`; label slot 0
  and the last slot read back zeroed and mapped; guest `stw` writes
  `0xcafebabe` to slot 0x40 and reads it back; state records
  `context_addr`/`control_addr`/`label_addr`) and
  `hle_cell_gcm_get_label_address_before_init_fails_loudly` (call before init
  -> `Error::Execution` naming `cellGcmGetLabelAddress` and "GCM is not
  initialized"; GCM stays `None` and `0x6E001000` stays unmapped).
  `hle_cell_gcm_init2_writes_context_and_config` now also checks the label
  page is mapped/zeroed with the next page unmapped and records `label_addr`;
  `hle_cell_gcm_init2_handles_edge_cmd_sizes_sdk_io_and_failures` checks an
  already-mapped label page fails loudly before any mapping and a near-limit
  `cmdSize` where local memory plus the context page fit but the label page
  exceeds the 256 MiB limit fails before mapping. 218 unit tests and 4
  integration tests pass.
- `[OBS]` Real EBOOT: `cellGcmGetLabelAddress(0x40)` at 70,486,737
  instructions returns `0x6E001400` in r3 (stub `0xe766ec`, HLE PC
  `0x3f010158`, LR `0xa16080`; r3=0x40, r4=1, r5=1, r6=`0x19f9db0`, r7=1).
  Execution continues to 70,487,361 instructions and stops loudly at
  `cellSysutil` NID `0x887572d5` (`cellVideoOutGetState`, stub `0xe7680c`,
  HLE PC `0x3f01017c`, LR `0xa16278`; r3=0, r4=0, r5=`0x7ffefa18`,
  r6=`0x11d6040`, r7=0). This import is the next blocker.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DEVELOPMENT_LOG.md`, `docs/PS3_RESEARCH.md`
  (section 8l), `crates/tombox-ps3/src/boot.rs` preflight wording,
  `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-031).

## 8m. Minimal cellSysutil cellVideoOutGetState (2026-12-20)

- `[DOC]` RPCS3 `cellVideoOut.cpp` exports `cellVideoOutGetState` from
  `cellSysutil` (`cellSysutil_VideoOut_init` registers
  `REG_FUNC(cellSysutil, cellVideoOutGetState)`); psdevwiki `Nids.txt` and
  ps3ida `fnids.idh` map NID `0x887572d5` to `cellVideoOutGetState`. Signature:
  `s32 cellVideoOutGetState(u32 videoOut, u32 deviceIndex, CellVideoOutState
  *state)` (PSL1GHT `video.h`: `videoGetState`). RPCS3 returns
  `CELL_VIDEO_OUT_ERROR_ILLEGAL_PARAMETER` `0x8002b222` for a null state before
  other checks; `cellVideoOutGetNumberOfDevice(PRIMARY)=1`,
  `SECONDARY=0`, and an invalid output returns a negative error code; a
  negative count or `deviceIndex >= count` returns
  `CELL_VIDEO_OUT_ERROR_DEVICE_NOT_FOUND` `0x8002b224`; the primary case fills
  the 16-byte `CellVideoOutState` and returns 0. `CellVideoOutState` layout
  (RPCS3 `cellVideoOut.h` and PSL1GHT `video.h` agree): `u8 state`, `u8
  colorSpace`, `u8 reserved[6]`, display mode `u8 resolutionId`, `u8 scanMode`,
  `u8 conversion`, `u8 aspect`, `u8 reserved[2]`, `u16 refreshRates`
  (big-endian on PS3).
- `[DOC]` Enum value caveat: RPCS3 defines
  `CELL_VIDEO_OUT_OUTPUT_STATE_ENABLED = 0`, `DISABLED = 1`, `PREPARING = 2`,
  `CELL_VIDEO_OUT_COLOR_SPACE_RGB = 1`, `RESOLUTION_720 = 2`,
  `SCAN_MODE_PROGRESSIVE = 1`, `DISPLAY_CONVERSION_NONE = 0`,
  `ASPECT_16_9 = 2` and `REFRESH_RATE_59_94HZ = 1`. PSL1GHT `video.h` defines
  `VIDEO_STATE_DISABLED 0`/`VIDEO_STATE_ENABLED 1` in conflict, but its
  `videoTest` sample checks `state.state != 0` as the enabled test, agreeing
  with RPCS3's ENABLED=0; PSL1GHT also defines `VIDEO_COLOR_RGB 0x01`,
  `VIDEO_RESOLUTION_720 2`, `VIDEO_ASPECT_16_9 2` and
  `VIDEO_REFRESH_59_94HZ 0x01`. The model uses RPCS3's values.
- `[IMP]` Handler `hle_cell_video_out_get_state` in `ppc.rs` and dispatch arm
  for NID `0x887572d5`: low 32 bits of r3/r4/r5 are `videoOut`, `deviceIndex`
  and the state pointer (high 32 bits ignored). A null state returns
  `ILLEGAL_PARAMETER` before checking videoOut/deviceIndex. `videoOut=0`
  primary has one device, `videoOut=1` secondary has zero; an out-of-range
  `deviceIndex` or secondary returns `DEVICE_NOT_FOUND`. `videoOut` other
  than 0/1 returns `UNSUPPORTED_VIDEO_OUT` `0x8002b225` (RPCS3's device-count
  check collapses an invalid output's negative count into `DEVICE_NOT_FOUND`;
  this model returns the API's unsupported-output error, matching the switch
  default and existing `cellVideoOutSetGamma` behavior). Primary device 0
  writes a fixed 16-byte big-endian modeled state at the pointer and returns
  0: enabled=0, RGB=1, six reserved zero bytes, resolutionId=2 (720),
  scanMode=1 (progressive), conversion=0 (none), aspect=2 (16:9), two reserved
  zero bytes, refreshRates=1 (59.94 Hz). An unmapped 16-byte output range
  fails loudly with `Error::Execution`. There is no video backend or display
  configuration, so the state is a constant primary model. `imports.rs` marks
  the NID implemented and adds next NID `0xe558748d` from `cellSysutil` as
  `cellVideoOutGetResolution` (RPCS3 `cellVideoOut.cpp`; not implemented yet).
- `[TEST]` Three new tests:
  `hle_cell_video_out_get_state_writes_modeled_primary_state` (primary
  videoOut=0, deviceIndex=0, garbage high 32 bits in r3-r5; exit 0; 16 state
  bytes match the modeled layout and trailing 8 sentinel bytes are untouched);
  `hle_cell_video_out_get_state_validates_parameters` (null state ->
  ILLEGAL_PARAMETER even with invalid videoOut; primary deviceIndex
  1/0xffffffff and secondary -> DEVICE_NOT_FOUND; videoOut 2/0xffffffff ->
  UNSUPPORTED_VIDEO_OUT; each error leaves 24 sentinel bytes unchanged); and
  `hle_cell_video_out_get_state_unmapped_state_fails_loudly` (primary at
  `0x20000000` -> `Error::Execution` naming `cellVideoOutGetState` and "is not
  mapped"; and at `0x11ff8`, where the first 8 bytes are mapped and the last 8
  cross into unmapped page `0x12000`, -> the same error with the mapped bytes
  untouched). 221 unit tests and 4 integration tests pass.
- `[OBS]` Real EBOOT: `cellSysutil` `cellVideoOutGetState(0, 0, 0x7ffefa18)` at
  70,487,361 instructions (stub `0xe7680c`, HLE PC `0x3f01017c`, LR `0xa16278`;
  r3=0, r4=0, r5=`0x7ffefa18`, r6=`0x11d6040`, r7=0) returns 0 and writes the
  fixed modeled state. Execution continues to 70,487,374 instructions (13 more
  instructions) and stops loudly at `cellSysutil` NID `0xe558748d`
  (`cellVideoOutGetResolution`, stub `0xe768ec`, HLE PC `0x3f010198`, LR
  `0xa16288`; r3=2, r4=`0x7ffefa10`, r5=`0x7ffefa18`, r6=`0x11d6040`, r7=0).
  This import is the next blocker.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DEVELOPMENT_LOG.md`, `docs/PS3_RESEARCH.md`
  (section 8m), `crates/tombox-ps3/src/boot.rs` preflight wording,
  `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-032).

## 8n. Minimal cellSysutil cellVideoOutGetResolution (2026-12-20)

- `[DOC]` RPCS3 `cellVideoOut.cpp` exports `cellVideoOutGetResolution` from
  `cellSysutil` (`REG_FUNC(cellSysutil, cellVideoOutGetResolution).flag(MFF_PERFECT)`);
  psdevwiki `Nids.txt` / the psdevwiki VSH export list and ps3ida `fnids.idh`
  map NID `0xe558748d` to `cellVideoOutGetResolution`. Signature:
  `s32 cellVideoOutGetResolution(u32 resolutionId, CellVideoOutResolution
  *resolution)` (PSL1GHT `video.h`: `s32 videoGetResolution(s32 resolutionId,
  videoResolution *resolution)`). RPCS3 returns
  `CELL_VIDEO_OUT_ERROR_ILLEGAL_PARAMETER` `0x8002b222` for a null output
  pointer before checking `resolutionId`; `_IntGetResolutionInfo` maps known
  IDs and returns `0x8002b222` for any other ID without dereferencing the
  output; on a known ID it writes `CellVideoOutResolution` and returns 0.
  RPCS3 `cellVideoOut.h` defines `struct CellVideoOutResolution { be_t<u16>
  width; be_t<u16> height; }` (4 bytes, big-endian); PSL1GHT `video.h` defines
  the same 4-byte `videoResolution { u16 width; u16 height; }`. The EBOOT
  passes resolutionId 2 (720p, from the modeled `CellVideoOutState` and PSL1GHT
  `VIDEO_RESOLUTION_720 = 2`).
- `[DOC]` RPCS3 `_IntGetResolutionInfo` table (ID -> width x height):
  `0x01` 1920x1080 (`1080`), `0x02` 1280x720 (`720`), `0x04` 720x480 (`480`),
  `0x05` 720x576 (`576`), `0x0a` 1600x1080, `0x0b` 1440x1080, `0x0c`
  1280x1080, `0x0d` 960x1080, `0x64` 1360x768 (raw ID with no enum name),
  `0x81` 1280x1470 (720 3D frame packing), `0x82` 1920x1080 (raw), `0x83`
  1920x2205 (raw), `0x88` 1024x1470 (1024x720 3D), `0x89` 960x1470 (960x720
  3D), `0x8a` 800x1470 (800x720 3D), `0x8b` 640x1470 (640x720 3D), `0x91`
  1280x1470 (720 dualview/simulview), `0x92` 1920x1080 (raw), `0x98`
  1024x1470 (1024x720 dualview), `0x99` 960x1470 (960x720 dualview), `0x9a`
  800x1470 (800x720 dualview), `0x9b` 640x1470 (640x720 dualview), `0xa1`
  1920x1080 (raw); all other IDs return `0x8002b222`.
- `[IMP]` Handler `hle_cell_video_out_get_resolution` in `ppc.rs` and dispatch
  arm for NID `0xe558748d`: low 32 bits of r3/r4 are `resolutionId` and the
  output pointer (high 32 bits and r5-r7 ignored). Null pointer returns
  `ILLEGAL_PARAMETER` `0x8002b222` before any lookup. A known ID writes 4
  big-endian bytes (`u16 width`, `u16 height`) to guest memory and returns 0;
  an unknown ID returns `ILLEGAL_PARAMETER` `0x8002b222` without dereferencing
  the pointer or writing guest memory. An unmapped 4-byte output range for a
  known ID fails loudly with `Error::Execution`. There is no video backend or
  configured display state; the table is a pure lookup matching RPCS3.
  `imports.rs` marks the NID implemented and adds next NID `0xa322db75` from
  `cellSysutil` as `cellVideoOutGetResolutionAvailability` (RPCS3
  `cellVideoOut.cpp` registers it; not implemented yet).
- `[TEST]` Four new tests:
  `hle_cell_video_out_get_resolution_writes_modeled_resolution` (720p ID 2
  with garbage high r3/r4 bits and ignored r5-r7; exit 0; 4 bytes
  `[0x05, 0x00, 0x02, 0xd0]` = 1280x720 big-endian; trailing 4 sentinel bytes
  untouched), `hle_cell_video_out_get_resolution_maps_supported_ids` (all 23
  RPCS3 table IDs), `hle_cell_video_out_get_resolution_validates_parameters`
  (null pointer -> `ILLEGAL_PARAMETER` even with undefined ID; unknown IDs 0,
  3, 0x63, 0x80, 0x9c, 0xffffffff -> `ILLEGAL_PARAMETER`; an unknown ID with
  an unmapped pointer still returns `ILLEGAL_PARAMETER` because RPCS3 does not
  dereference on lookup failure; 24 sentinel bytes untouched), and
  `hle_cell_video_out_get_resolution_unmapped_resolution_fails_loudly` (known
  ID 2 at wholly unmapped `0x20000000` and at `0x11ffe`, where 2 bytes are
  mapped and 2 cross into unmapped page `0x12000`, -> `Error::Execution` naming
  `cellVideoOutGetResolution` and "is not mapped"; mapped bytes untouched;
  exit code unset). 225 unit tests and 4 integration tests pass.
- `[OBS]` Real EBOOT: `cellSysutil` `cellVideoOutGetResolution(2, 0x7ffefa10)`
  at 70,487,374 instructions (stub `0xe768ec`, HLE PC `0x3f010198`, LR
  `0xa16288`; r3=2, r4=`0x7ffefa10`, r5=`0x7ffefa18`, r6=`0x11d6040`, r7=0)
  returns 0 and writes the modeled 4-byte 1280x720 resolution. Execution
  continues 69 instructions to 70,487,443 and stops loudly at `cellSysutil`
  NID `0xa322db75` (`cellVideoOutGetResolutionAvailability`, stub `0xe7688c`,
  HLE PC `0x3f01018c`, LR `0xa16300`; r3=0 videoOut primary, r4=2
  resolutionId 720, r5=2 aspect 16:9, r6=0 option, r7=0). This import is the
  next blocker.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DEVELOPMENT_LOG.md`, `docs/PS3_RESEARCH.md`
  (section 8n), `crates/tombox-ps3/src/boot.rs` preflight wording,
  `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-033).

## 8o. Minimal cellSysutil cellVideoOutGetResolutionAvailability (2026-12-20)

- `[DOC]` RPCS3 `cellVideoOut.cpp` exports
  `cellVideoOutGetResolutionAvailability` from `cellSysutil` in
  `cellSysutil_VideoOut_init` (`REG_FUNC(cellSysutil,
  cellVideoOutGetResolutionAvailability)`); ps3ida `fnids.idh` and the
  psdevwiki VSH export list map NID `0xa322db75` to
  `cellVideoOutGetResolutionAvailability`. Signature:
  `s32 cellVideoOutGetResolutionAvailability(u32 videoOut, u32 resolutionId,
  u32 aspect, u32 option)`. RPCS3 returns a boolean result through r3/not_an_error
  (0 or 1), not an error, for valid `videoOut`. For `CELL_VIDEO_OUT_PRIMARY`
  it returns 0 when `aspect` is neither `CELL_VIDEO_OUT_ASPECT_AUTO` (0) nor
  the configured aspect (modeled 16:9, 2); it returns 1 when `resolutionId`
  matches the configured resolution (modeled 720p, 2), and otherwise returns
  0 unless stereo is enabled for 720p and the ID is a 3D frame-packing mode.
  For `CELL_VIDEO_OUT_SECONDARY` it returns 0; any other `videoOut` returns
  `CELL_VIDEO_OUT_ERROR_UNSUPPORTED_VIDEO_OUT` `0x8002b225`. `option` is
  ignored. The modeled port has stereo disabled, so 3D/dualview IDs stay 0.
- `[IMP]` Handler `hle_cell_video_out_get_resolution_availability` in `ppc.rs`
  and dispatch arm for NID `0xa322db75`: low 32 bits of r3-r6 are
  `videoOut`, `resolutionId`, `aspect` and `option`; high 32 bits and r7 are
  ignored. For `videoOut` 0 it returns 1 only when `resolutionId == 2` and
  `aspect` is 0 (AUTO) or 2 (16:9); `videoOut` 1 returns 0; other `videoOut`
  returns `UNSUPPORTED_VIDEO_OUT` `0x8002b225`. `option` is ignored, no guest
  memory is accessed, and no video backend exists. `imports.rs` marks the NID
  implemented and adds next NID `0x4ae8d215` from `cellGcmSys` as
  `cellGcmSetFlipMode` (RPCS3 `cellGcmSys.cpp`
  `REG_FUNC(cellGcmSys, cellGcmSetFlipMode)`; ps3ida `fnids.idh` and
  psdevwiki export list agree; not implemented yet).
- `[TEST]` Three new tests:
  `hle_cell_video_out_get_resolution_availability_accepts_modeled_primary_mode`
  (real EBOOT call shape with garbage high r3-r7 bits, ignored option and
  AUTO aspect all return 1 via r3; exit code 1),
  `hle_cell_video_out_get_resolution_availability_rejects_unavailable_modes`
  (all 22 other RPCS3 resolution IDs, undefined IDs 0/3/0xffffffff, bad aspect
  1/3/0xffffffff, and secondary output all return 0 via r3; exit code 0), and
  `hle_cell_video_out_get_resolution_availability_rejects_unsupported_video_out`
  (videoOut 2 and 0xffffffff with unavailable and valid 720p 16:9 arguments
  return `UNSUPPORTED_VIDEO_OUT` `0x8002b225`, exit code `0x8002b225`; the
  test also asserts `imports::nid_name` maps NID `0xa322db75` to
  `cellVideoOutGetResolutionAvailability` and NID `0x4ae8d215` to
  `cellGcmSetFlipMode`). 228 unit tests and 4 integration tests pass.
- `[OBS]` Real EBOOT: `cellSysutil`
  `cellVideoOutGetResolutionAvailability(0, 2, 2, 0)` at 70,487,443
  instructions (stub `0xe7688c`, HLE PC `0x3f01018c`, LR `0xa16300`; r3=0
  videoOut primary, r4=2 resolutionId 720, r5=2 aspect 16:9, r6=0 option,
  r7=0) returns 1. Execution continues 92 instructions to 70,487,535 and stops
  loudly at `cellGcmSys` NID `0x4ae8d215` (`cellGcmSetFlipMode`, stub
  `0xe7658c`, HLE PC `0x3f01012c`, LR `0xa16464`; r3=2 mode VSYNC,
  r4=`0x500`, r5=`0x2d0`, r6=`0x19f4ebc`, r7=`0x19f4ec0`). This import is the
  next blocker. RPCS3 `cellGcmSys.cpp` declares `void
  cellGcmSetFlipMode(u32 mode)` and stores `requested_vsync = (mode ==
  CELL_GCM_DISPLAY_VSYNC)`; `gcm_enums.h` defines `CELL_GCM_DISPLAY_VSYNC = 2`.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DEVELOPMENT_LOG.md`, `docs/PS3_RESEARCH.md`
  (section 8o), `crates/tombox-ps3/src/boot.rs` preflight wording,
  `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-034).

## 8p. Minimal cellGcmSys cellGcmSetFlipMode (2026-12-20)

- `[DOC]` RPCS3 `cellGcmSys.cpp` registers `cellGcmSetFlipMode` with
  `REG_FUNC(cellGcmSys, cellGcmSetFlipMode)`; ps3ida `fnids.idh` and the
  psdevwiki VSH export list map NID `0x4ae8d215` to `cellGcmSetFlipMode`.
  Signature: `void cellGcmSetFlipMode(u32 mode)`. RPCS3 stores
  `requested_vsync = (mode == CELL_GCM_DISPLAY_VSYNC)` on the current RSX
  renderer; `gcm_enums.h` defines `CELL_GCM_DISPLAY_VSYNC = 2`. There is no
  GCM init check, error return or guest memory access.
- `[IMP]` Handler `hle_cell_gcm_set_flip_mode` in `ppc.rs` and dispatch arm
  for NID `0x4ae8d215`: only the low 32 bits of r3 are mode; the high 32 bits
  are ignored. The handler stores `requested_vsync = (mode == 2)` in a
  `Ppc64` boolean independent of GCM initialization; every other mode clears
  it. All 64 bits of r3 are unchanged, no guest memory is accessed, and no
  RSX backend consumes the boolean. `imports.rs` marks the NID implemented
  and adds next NID `0xa53d12ae` from `cellGcmSys` as
  `cellGcmSetDisplayBuffer` (RPCS3 `cellGcmSys.cpp`
  `REG_FUNC(cellGcmSys, cellGcmSetDisplayBuffer)`; ps3ida `fnids.idh`
  agrees; not implemented yet).
- `[TEST]` New test `hle_cell_gcm_set_flip_mode_tracks_requested_vsync`:
  asserts `imports::nid_name` maps NID `0x4ae8d215` to `cellGcmSetFlipMode`
  and NID `0xa53d12ae` to `cellGcmSetDisplayBuffer`; mode low 32 bits 2 with
  garbage high bits sets `requested_vsync` before GCM init, leaves all 64
  bits of r3 unchanged in guest memory, and creates no GCM or synthetic GCM
  memory state; modes 0/1/3/0xffffffff each clear a previous VSYNC request in
  the same run; and mode 2 after `cellGcmInit2_xB70B4AD3` leaves a
  `CellGcmState` equal to an init-only run. 229 unit tests and 4 integration
  tests pass.
- `[OBS]` Real EBOOT: `cellGcmSys` `cellGcmSetFlipMode(2)` at 70,487,535
  instructions (stub `0xe7658c`, HLE PC `0x3f01012c`, LR `0xa16464`; r3=2
  VSYNC, r4=`0x500`, r5=`0x2d0`, r6=`0x19f4ebc`, r7=`0x19f4ec0`) returns void
  and records `requested_vsync=true`. Execution continues 28,889 instructions
  to 70,516,424 and stops loudly at `cellGcmSys` NID `0xa53d12ae`
  (`cellGcmSetDisplayBuffer`, stub `0xe7660c`, HLE PC `0x3f01013c`, LR
  `0xa1667c`; r3=0 id, r4=`0x400000` offset, r5=`0x1400` pitch, r6=`0x500`
  width, r7=`0x2d0` height). This import is the next blocker. The register
  values match RPCS3 `cellGcmSetDisplayBuffer(u8 id, u32 offset, u32 pitch,
  u32 width, u32 height)`; the ps3ida `fnids.idh` mapping and RPCS3
  `REG_FUNC` registration agree. RPCS3 returns `CELL_GCM_ERROR_FAILURE` for
  `id > 7`, records offset/pitch/width/height in display buffer `id`, and
  returns 0.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DEVELOPMENT_LOG.md`, `docs/PS3_RESEARCH.md`
  (section 8p), `crates/tombox-ps3/src/boot.rs` preflight wording,
  `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-035).

## 8q. Minimal cellGcmSys cellGcmSetDisplayBuffer (2026-12-20)

- `[DOC]` RPCS3 `cellGcmSys.cpp` registers `cellGcmSetDisplayBuffer` with
  `REG_FUNC(cellGcmSys, cellGcmSetDisplayBuffer)`; ps3ida `fnids.idh` maps
  NID `0xa53d12ae` to `cellGcmSetDisplayBuffer`. Signature:
  `error_code cellGcmSetDisplayBuffer(u8 id, u32 offset, u32 pitch, u32 width,
  u32 height)`. RPCS3 checks `id > 7` first and returns
  `CELL_GCM_ERROR_FAILURE` `0x802100ff`; otherwise it stores
  offset/pitch/width/height in display buffer `id`, raises
  `display_buffers_count` to at least `id + 1`, and returns 0. There is no
  field validation; only the low 8 bits of r3 and low 32 bits of r4-r7 are
  used. RPCS3 writes an eight-entry `gcm_buffers` guest array allocated by
  GCM init.
- `[IMP]` `CellGcmDisplayInfo { offset, pitch, width, height }` and
  `CellGcmState.display_buffers` (eight zeroed slots) /
  `display_buffers_count` (0 at init) in `ppc.rs`; handler
  `hle_cell_gcm_set_display_buffer` and dispatch arm for NID `0xa53d12ae`.
  The handler checks `id > 7` first (returns `0x802100ff` in r3 even before
  init), reads the low 8/32 bits of r3-r7, then fails loudly with
  `Error::Execution` ("GCM is not initialized") for a valid call before init;
  after init it records the slot, raises the count and returns 0. No
  guest-visible display-info array or RSX consumer exists.
  `imports.rs` marks the NID implemented and adds next `cellSysutil` NID
  `0x0bae8772` as `cellVideoOutConfigure` (RPCS3 `cellVideoOut.cpp`
  implements `error_code cellVideoOutConfigure(u32 videoOut,
  vm::ptr<CellVideoOutConfiguration> config, vm::ptr<CellVideoOutOption>
  option, u32 waitForEvent)`; ps3ida `fnids.idh` agrees; not implemented yet).
- `[TEST]` Two new tests:
  `hle_cell_gcm_set_display_buffer_records_slots_and_count` (NID names for
  `cellGcmSetDisplayBuffer` and `cellVideoOutConfigure`; records ids 0, 3, 7,
  1 and overwrites 3 with garbage high r3-r7 bits; all return 0; count reaches
  8 and stays 8 after the later id 1 and overwritten id 3 calls; slots 2, 4,
  5 and 6 stay zero) and
  `hle_cell_gcm_set_display_buffer_validates_id_and_requires_init` (`id > 7`
  returns `0x802100ff` before init without creating GCM/memory; a valid call
  before init fails loudly with "GCM is not initialized"; after init ids 8
  and 0xff return `0x802100ff` without changing slots/count; a later invalid
  call leaves an earlier valid slot and count 1 intact). 231 unit tests and 4
  integration tests pass.
- `[OBS]` Real EBOOT: `cellGcmSys` `cellGcmSetDisplayBuffer(0, 0x400000,
  0x1400, 0x500, 0x2d0)` at 70,516,424 instructions (stub `0xe7660c`, HLE PC
  `0x3f01013c`, LR `0xa1667c`; r3=0 id, r4=`0x400000` offset, r5=`0x1400`
  pitch, r6=`0x500` width, r7=`0x2d0` height) records display buffer 0 and
  returns 0. Execution continues 87 instructions to 70,516,511 and stops
  loudly at `cellSysutil` NID `0x0bae8772` (`cellVideoOutConfigure`, stub
  `0xe7676c`, HLE PC `0x3f010168`, LR `0xa16718`; r3=0 videoOut, r4=`0x7ffefa28`
  configuration pointer, r5=0 option, r6=1 waitForEvent, r7=`0x2d0`). This
  import is the next blocker.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DEVELOPMENT_LOG.md`, `docs/PS3_RESEARCH.md`
  (section 8q), `crates/tombox-ps3/src/boot.rs` preflight wording,
  `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-036).

## 8r. Minimal cellSysutil cellVideoOutConfigure (2026-12-20)

- `[DOC]` RPCS3 `cellVideoOut.cpp` implements `error_code
  cellVideoOutConfigure(u32 videoOut, vm::ptr<CellVideoOutConfiguration>
  config, vm::ptr<CellVideoOutOption> option, u32 waitForEvent)`; ps3ida
  `fnids.idh` maps NID `0x0bae8772` to `cellVideoOutConfigure`. The 16-byte
  big-endian `CellVideoOutConfiguration` has `resolutionId` at byte 0,
  `format` at byte 1, `aspect` at byte 2 and `pitch` (u32) at bytes 12..16.
  RPCS3 uses the low 32 bits of r3-r6 (high bits ignored) and checks in this
  order: null config -> `CELL_VIDEO_OUT_ERROR_ILLEGAL_PARAMETER` `0x8002b222`;
  `pitch == 0` -> `PARAMETER_OUT_OF_RANGE` `0x8002b223`; resolutionId `0x92`
  or `0xa1` -> `ILLEGAL_CONFIGURATION` `0x8002b221`; unknown resolutionId or
  resolutionId >= `0x81` with stereo disabled -> `UNSUPPORTED_DISPLAY_MODE`
  `0x8002b226`. `videoOut`, `option`, `waitForEvent`, format and aspect are
  not validated and `option` is never dereferenced. On success RPCS3 records
  resolutionId, format, pitch and the resolved aspect (4:3 stays 4:3; AUTO
  (0) or unknown becomes the modeled 16:9 aspect (2)), sets
  `requested_vsync = true`, and returns 0.
- `[IMP]` `ppc.rs`: added `CellVideoOutConfig { resolution_id, format, aspect,
  pitch }`, `Ppc64.video_out_config` (`None` until a successful call), constants
  `CELL_VIDEO_OUT_CONFIGURATION_SIZE = 16`, `CELL_VIDEO_OUT_ASPECT_4_3 = 1`,
  `ILLEGAL_CONFIGURATION` and `UNSUPPORTED_DISPLAY_MODE`, and
  `hle_cell_video_out_configure` plus a dispatch arm for NID `0x0bae8772`.
  The handler checks in the RPCS3 order above, records the configuration and
  sets `requested_vsync = true` on success, and fails loudly with
  `Error::Execution` for a non-null 16-byte config range that is not mapped.
  `hle_cell_video_out_get_state` now reports the recorded resolutionId and
  resolved aspect for primary device 0, defaulting to 720p (2)/16:9 (2) before
  the first successful configure. No video backend exists.
  `imports.rs` marks NID `0x0bae8772` implemented and adds the next fail-loud
  blocker `cellGcmSys` NID `0x21ac3697` as `cellGcmAddressToOffset` (ps3ida
  `fnids.idh`, sp00nznet flow `imports.json` and RPCS3
  `REG_FUNC(cellGcmSys, cellGcmAddressToOffset)` agree; not implemented yet).
  RPCS3 implements `error_code cellGcmAddressToOffset(u32 address,
  vm::ptr<u32> offset)`: if `address - local_addr < local_size` it uses that
  local offset; otherwise it takes the 1 MiB EA page `address >> 20`, reads
  the recorded IO page from `offsetTable.ioAddress`, and, when the IO address
  is below `main_mem_size`, returns `(io_page << 20) | (address & 0xfffff)`;
  otherwise it returns `CELL_GCM_ERROR_FAILURE` `0x802100ff`. On success it
  writes the big-endian u32 result to `*offset` and returns 0. The model has
  `CellGcmConfig.local_address = 0xC0000000`, local size `0x0F200000` on the
  GTA IV EBOOT (SDK `0x210001`), the `0xC00`-page `ea_to_io` table and
  `CELL_GCM_MAIN_MEMORY_SIZE = 0x1000_0000`; the observed first argument
  `0xc0b08000` is inside local memory and would resolve to `0x00b08000`.
- `[TEST]` Four new `exec::tests` tests:
  `hle_cell_video_out_configure_records_config_and_updates_state`,
  `hle_cell_video_out_configure_accepts_normal_modes_and_resolves_aspects`,
  `hle_cell_video_out_configure_validates_config_order_and_state` and
  `hle_cell_video_out_configure_unmapped_config_fails_loudly`. They cover NID
  names for `cellVideoOutConfigure` and next blocker `cellGcmAddressToOffset`,
  high-bit masking, ignored videoOut/option/waitForEvent, config recording,
  aspect resolution, requested_vsync, updated `cellVideoOutGetState`, all
  error codes and check order, the RPCS3 normal resolution IDs/aspects, state
  unchanged on errors, and unmapped/cross-page config failing loudly without
  changing mapped bytes. 235 unit tests and 4 integration tests pass.
- `[OBS]` Real EBOOT: `cellSysutil` `cellVideoOutConfigure(0, 0x7ffefa28, 0,
  1)` at 70,516,511 instructions (stub `0xe7676c`, HLE PC `0x3f010168`, LR
  `0xa16718`; r3=0 videoOut, r4=`0x7ffefa28` configuration pointer, r5=0
  option, r6=1 waitForEvent, r7=`0x2d0`, the stop from the previous run) is
  accepted and no longer stops execution. Execution continues 59,471
  instructions to 70,575,982 and stops loudly at `cellGcmSys` NID `0x21ac3697`
  (`cellGcmAddressToOffset`, stub `0xe7652c`, HLE PC `0x3f010120`, LR
  `0xa0a358`; r3=`0xc0b08000` address, r4=`0x40087604` offset pointer,
  r5=`0x40087980`, r6=`0x40087980`, r7=`0x40087940`, r8=`0x40087940`,
  r9=`0x40087600`, r10=`0x40087980`, r11=`0x40087600`, r12=`0x3f000240`,
  r29=`0x400000`; exit 1). This import is the next blocker.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DEVELOPMENT_LOG.md`, `docs/PS3_RESEARCH.md`
  (section 8r), `crates/tombox-ps3/src/boot.rs` preflight wording,
  `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-037).

## 8s. Minimal cellGcmSys cellGcmAddressToOffset (2026-12-20)

- `[DOC]` RPCS3 `cellGcmSys.cpp` implements `error_code
  cellGcmAddressToOffset(u32 address, vm::ptr<u32> offset)`: if `address -
  local_addr < local_size` (32-bit wrapping) the offset is that local
  difference; otherwise the 1 MiB EA page `address >> 20` is looked up in
  `offsetTable.ioAddress`, and when the resulting IO page address is below
  `main_mem_size` the result is `(io_page << 20) | (address & 0xfffff)`;
  otherwise it returns `CELL_GCM_ERROR_FAILURE` `0x802100ff` before touching
  `*offset`. On success it writes the big-endian u32 result to `*offset` and
  returns 0. Before GCM init the offset table is null in RPCS3, so this model
  fails loudly with `Error::Execution` instead of dereferencing it.
- `[IMP]` `ppc.rs`: added `hle_cell_gcm_address_to_offset` and a dispatch arm
  for `cellGcmSys` NID `0x21ac3697`. Low 32 bits of r3/r4 are address and
  output pointer (high bits ignored); GCM must be initialized before output
  pointer handling; `address - local_address` uses 32-bit wrapping arithmetic
  and maps to the local offset when below `local_size`; otherwise the 1 MiB EA
  page `address >> 20` indexes the `0xC00`-entry `ea_to_io` table, an unmapped
  `0xffff` sentinel returns `CELL_GCM_ERROR_FAILURE`, an EA page index >=
  `0xC00` returns `CELL_GCM_ERROR_FAILURE`, and the IO page `(io_page << 20)`
  must be below `0x10000000` (256 MiB) or the call returns
  `CELL_GCM_ERROR_FAILURE`. Failures return `0x802100ff` in r3 before any
  output-pointer check and do not write `*offset`. Success writes the
  big-endian u32 offset via `write_u32` and returns 0; a null or unmapped
  4-byte output range on the success path fails loudly with
  `Error::Execution`. No RSX IO space or consumer exists. `imports.rs` marks
  NID `0x21ac3697` implemented and promotes the next blocker `cellSpurs` NID
  `0x68aaeba9` to `NID_CELL_SPURS_JOB_GUARD_INITIALIZE` as
  `cellSpursJobGuardInitialize` (fail-loud only, no handler).
- `[TEST]` Five new `exec::tests` tests:
  `hle_cell_gcm_address_to_offset_maps_local_and_main_memory`,
  `hle_cell_gcm_address_to_offset_rejects_unmapped_addresses_before_output_checks`,
  `hle_cell_gcm_address_to_offset_success_validates_output_pointer`,
  `hle_cell_gcm_address_to_offset_before_init_fails_loudly` and
  `hle_cell_gcm_address_to_offset_enforces_io_page_limit`; they cover NID
  names for `cellGcmAddressToOffset` and next blocker
  `cellSpursJobGuardInitialize`, high-bit masking, local-memory wrapping
  translation, EA-to-IO lookup of the recorded 208 MiB mapping, unmapped
  `0xffff` sentinel / out-of-table EA pages / IO pages >= 256 MiB returning
  `CELL_GCM_ERROR_FAILURE` before output-pointer checks with `*offset`
  untouched, loud failure before init, success-path null/unmapped output
  pointer failure, and the `io_page` `0xff`/`0x100` boundary. 240 unit tests
  and 4 integration tests pass.
- `[OBS]` Real EBOOT: `cellGcmSys` `cellGcmAddressToOffset(0xc0b08000,
  0x40087604)` at 70,575,982 instructions (stub `0xe7652c`, HLE PC `0x3f010120`,
  LR `0xa0a358`; r3=`0xc0b08000` address, r4=`0x40087604` offset pointer,
  r5=`0x40087980`, r6=`0x40087980`, r7=`0x40087940`, r8=`0x40087940`,
  r9=`0x40087600`, r10=`0x40087980`, r11=`0x40087600`, r12=`0x3f000240`,
  r29=`0x400000`) is accepted: local address `0xc0b08000` maps to offset
  `0x00b08000`, written big-endian to `0x40087604`, and r3 returns 0.
  Execution continues 63,534 instructions to 70,639,516 and stops loudly at
  `cellSpurs` NID `0x68aaeba9` (`cellSpursJobGuardInitialize`, stub
  `0xe76e8c`, HLE PC `0x3f01024c`, LR `0xa0a774`; r3=`0x40087a00` job chain
  pointer, r4=`0x4008c080` job guard pointer, r5=1, r6=0, r7=1, r8=4,
  r9=`0x7ffef950`, r10=5, r11=5, r12=`0x3f000498`, r29=0; exit 1). This import
  is the next blocker.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DEVELOPMENT_LOG.md`, `docs/PS3_RESEARCH.md`
  (section 8s), `crates/tombox-ps3/src/boot.rs` preflight wording,
  `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-038).

## 8t. Minimal cellSpurs cellSpursJobGuardInitialize (2026-12-20)

- `[DOC]` RPCS3 `cellSpurs.cpp` implements `error_code
  cellSpursJobGuardInitialize(vm::ptr<CellSpursJobChain> jobChain,
  vm::ptr<CellSpursJobGuard> jobGuard, u32 notifyCount, u8 requestSpuCount,
  u8 autoReset)`: if either pointer is null it returns
  `CELL_SPURS_JOB_ERROR_NULL_POINTER` `0x80410a11`; if either is not 128-byte
  aligned (both structs are `alignas(128)` in `cellSpurs.h`) it returns
  `CELL_SPURS_JOB_ERROR_ALIGN` `0x80410a10`; if `jobChain->workloadId >=
  CELL_SPURS_MAX_WORKLOAD2` (32) it returns `CELL_SPURS_JOB_ERROR_INVAL`
  `0x80410a02`; otherwise it zeroes the 0x80-byte job guard and writes
  `ncount0 = notifyCount`, `ncount1 = notifyCount`, `jobChain`,
  `requestSpuCount`, `autoReset` and `zero = 0`. The `cellSpurs.h` header
  comment says `jobChain // 0x0C`, but the actual field layout puts `jobChain`
  at +0x08 (after `ncount0`/`ncount1` at +0x00/+0x04), with `unk0` at +0x0C,
  `requestSpuCount` at +0x10, `autoReset` at +0x20 and `zero` at +0x30.
  ps3ida `fnids.idh` and RPCS3 map NID `0x68aaeba9` to `cellSpurs`
  `cellSpursJobGuardInitialize`.
- `[IMP]` `ppc.rs`: added `CELL_SPURS_JOB_GUARD_SIZE = 0x80`,
  `CELL_SPURS_MAX_WORKLOAD2 = 32`, a dispatch arm and
  `hle_cell_spurs_job_guard_initialize`. Low 32 bits of r3-r5 are jobChain,
  jobGuard and notifyCount, and the low 8 bits of r6/r7 are requestSpuCount and
  autoReset; high bits are ignored. Check order: null jobChain/jobGuard ->
  `CELL_SPURS_JOB_ERROR_NULL_POINTER`; either pointer not 128-byte aligned ->
  `CELL_SPURS_JOB_ERROR_ALIGN`; mapped 0x110-byte job chain required (else loud
  `Error::Execution`), read `workloadId` at +0x74, `>= 32` ->
  `CELL_SPURS_JOB_ERROR_INVAL`; mapped 0x80-byte job guard required (else loud
  `Error::Execution`); zero the guard and write `ncount0` +0x00 and `ncount1`
  +0x04 = notifyCount, `jobChain` +0x08, `requestSpuCount` +0x10 and `autoReset`
  +0x20 zero-extended to u32, `zero` +0x30 = 0, then return 0 in r3. Errors
  leave the guard untouched. No job chain or job guard is executed.
  `imports.rs` marks NID `0x68aaeba9` implemented and promotes the next blocker
  `cellSpurs` NID `0x00af2519` to
  `pub const NID_CELL_SPURS_JOB_GUARD_RESET: u32 = 0x00af_2519`, named
  `cellSpursJobGuardReset` in `nid_name` (no handler).
- `[TEST]` Three new `exec::tests` tests:
  `hle_cell_spurs_job_guard_initialize_records_guard_fields` (NID names for
  `cellSpursJobGuardInitialize` and next blocker `cellSpursJobGuardReset`,
  high-bit masking, u8 truncation, full guard zeroing, canary and workloadId
  0x1f accepted), `hle_cell_spurs_job_guard_initialize_validates_order_and_state`
  (null/alignment/invalid-workloadId order, null beats alignment, workloadId 32
  and 0xffffffff, unmapped guard with invalid workloadId still returns INVAL,
  guard untouched on errors) and
  `hle_cell_spurs_job_guard_initialize_unmapped_pointers_fail_loudly` (unmapped
  job chain, cross-page job chain and unmapped job guard with mapped chain and
  valid workloadId fail loudly and leave mapped state unchanged). 243 unit
  tests and 4 integration tests pass.
- `[OBS]` Real EBOOT: `cellSpurs` `cellSpursJobGuardInitialize(0x40087a00,
  0x4008c080, 1, 0, 1)` at 70,639,516 instructions (NID `0x68aaeba9`, stub
  `0xe76e8c`, HLE PC `0x3f01024c`, LR `0xa0a774`; r3=`0x40087a00` job chain
  pointer, r4=`0x4008c080` job guard pointer, r5=1 notifyCount, r6=0
  requestSpuCount, r7=1 autoReset, r8=4, r9=`0x7ffef950`, r10=5, r11=5,
  r12=`0x3f000498`, r29=0) succeeds: it returns 0 and clears/fills the
  0x80-byte job guard. Execution continues 17 instructions to 70,639,533 and
  stops loudly at `cellSpurs` NID `0x00af2519` (`cellSpursJobGuardReset`, stub
  `0xe76d2c`, HLE PC `0x3f010220`, LR `0xa0a72c`; r3=`0x4008c080` job guard
  pointer, r4=`0x4008c080`, r5=0, r6=0, r7=1, r8=4, r9=`0x7ffef950`, r10=5,
  r11=5, r12=`0x3f000440`, r29=0; exit 1). This import is the next blocker.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DEVELOPMENT_LOG.md`, `docs/PS3_RESEARCH.md`
  (section 8t), `crates/tombox-ps3/src/boot.rs` preflight wording,
  `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-039).

## 8u. Minimal cellSpurs cellSpursJobGuardReset (2026-12-20)

- `[DOC]` RPCS3 `cellSpurs.cpp` `error_code cellSpursJobGuardReset(vm::ptr<CellSpursJobGuard> jobGuard)`:
  `CellSpursJobGuard` is `alignas(128)` and 0x80 bytes (`ncount0` is
  `atomic_be_t<u32>` at +0x00, `ncount1` is `be_t<u32>` at +0x04). A null
  `jobGuard` returns `CELL_SPURS_JOB_ERROR_NULL_POINTER` (`0x80410a11`); a
  pointer not 128-byte aligned returns `CELL_SPURS_JOB_ERROR_ALIGN`
  (`0x80410a10`); otherwise it sets `ncount0 = ncount1` (RPCS3 `vm::light_op`)
  and returns `CELL_OK` (0). No other job-guard bytes are written.
- `[IMP]` `ppc.rs` dispatch arm `(CELL_SPURS, NID_CELL_SPURS_JOB_GUARD_RESET)` ->
  `hle_cell_spurs_job_guard_reset()`: the low 32 bits of r3 are `jobGuard`
  (high bits ignored); null is checked first, then 128-byte alignment, then
  the full mapped 0x80-byte range (`hle_range_mapped`), otherwise the call
  fails loudly with `Error::Execution` (`HLE cellSpursJobGuardReset: job guard
  at {job_guard:#x} is not mapped`); success copies the big-endian u32 at
  +0x04 to +0x00 and sets r3=0.
- `[IMP]` `imports.rs`: `NID_CELL_SPURS_RUN_JOB_CHAIN` (`0xf317_31bb`) is now a
  named constant used by the NID-name table (`cellSpursRunJobChain`, no
  handler/dispatch arm yet). It is the next blocker observed on the real
  EBOOT.
- `[TEST]` `exec.rs` adds `job_guard_reset_call_elf` and three tests:
  `hle_cell_spurs_job_guard_reset_copies_ncount1_to_ncount0` (NID/name checks
  for Reset and next blocker RunJobChain, high-bit masking, 64-bit r3 return,
  pattern-filled guard proving only `ncount0` changes, canary preserved,
  zero-copy case), `hle_cell_spurs_job_guard_reset_validates_order_and_state`
  (null before alignment, high-bit zero treated as null, misaligned +4/+0x40
  and unmapped misaligned pointer return ALIGN before mapping, errors leave
  guard bytes unchanged, success), and
  `hle_cell_spurs_job_guard_reset_unmapped_pointer_fails_loudly` (`0x3000_0000`
  and `0xffff_ff80` fail loudly with `Error::Execution`; mapped guard
  unchanged). 246 unit tests and 4 integration tests pass.
- `[OBS]` Real EBOOT: `cellSpurs` `cellSpursJobGuardReset(0x4008c080)` at
  70,639,533 instructions (NID `0x00af2519`, stub `0xe76d2c`, HLE PC
  `0x3f010220`, LR `0xa0a72c`; r3=`0x4008c080` job guard pointer,
  r4=`0x4008c080`, r5=0, r6=0, r7=1, r8=4, r9=`0x7ffef950`, r10=5, r11=5,
  r12=`0x3f000440`, r29=0) succeeds: `ncount0` is restored from `ncount1` and
  r3 returns 0. Execution continues 680 instructions to 70,640,213 and stops
  loudly at `cellSpurs` NID `0xf31731bb` (`cellSpursRunJobChain`, stub
  `0xe7710c`, HLE PC `0x3f01029c`, LR `0xa0a6b0`; r3=`0x40087a00` job chain
  pointer, r4=`0x4008c800`, r5=0, r6=0, r7=1, r8=4, r9=`0x10`, r10=5, r11=5,
  r12=`0x3f000538`, r29=`0x780`; exit 1). Error text: `execution stopped at PC
  0x3f01029c after 70640213 instruction(s): unsupported: PRX import cellSpurs
  NID 0xf31731bb (cellSpursRunJobChain) (stub 0xe7710c) is not implemented
  (HLE dispatch at PC 0x3f01029c)`. This import is the next blocker.
- `[DOC]` RPCS3 `cellSpursRunJobChain` research notes for the next task (not
  implemented yet): null -> NULL_POINTER; unaligned -> ALIGN; `workloadId` at
  +0x74 >= 32 -> INVAL; `jmVer` at +0x2d (u8) <= `CELL_SPURS_JOB_REVISION_1`
  (1) -> `CELL_SPURS_JOB_ERROR_PERM` `0x80410a09`; otherwise reads `spurs` at
  +0x78, sends a workload signal and wakes up.
- Docs updated: `README.md`, `CLAUDE.md`, `AI_README.md`,
  `docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md`,
  `docs/TECHNICAL_DEBT.md`, `docs/GTA_IV_ANALYSIS.md`,
  `docs/PS3_RESEARCH.md` (section 8u), `docs/DECISIONS.md` (PS3-ADR-040),
  `docs/DEVELOPMENT_LOG.md`, `crates/tombox-ps3/src/boot.rs` preflight wording
  and `installer/notice.rtf`.

## 8v. Minimal cellSpurs cellSpursRunJobChain and first non-import stop (2026-12-20)

- `[DOC]` RPCS3 `cellSpurs.cpp` `error_code
  cellSpursRunJobChain(vm::ptr<CellSpursJobChain> jobChain)`: a null pointer
  returns `CELL_SPURS_JOB_ERROR_NULL_POINTER` (`0x80410a11`); a pointer not
  128-byte aligned returns `CELL_SPURS_JOB_ERROR_ALIGN` (`0x80410a10`);
  `workloadId` (big-endian `u32` at +0x74) >= 32 returns
  `CELL_SPURS_JOB_ERROR_INVAL` (`0x80410a02`); `jmVer` (u8 at +0x2d)
  <= `CELL_SPURS_JOB_REVISION_1` (1) returns `CELL_SPURS_JOB_ERROR_PERM`
  (`0x80410a09`). It then reads the big-endian u64 `spurs` pointer at +0x78
  (low 32 bits used), calls `cellSpursSendWorkloadSignal(spurs,
  workloadId)` ignoring its return, calls `cellSpursWakeUp(spurs)`, maps
  WakeUp `POLICY STAT` to `CELL_SPURS_JOB_ERROR_STAT` (`0x80410a0f`) and
  returns any other WakeUp error unchanged.
- `[DOC]` RPCS3 `cellSpursSendWorkloadSignal` (`cellSpurs.cpp`): null or
  misaligned spurs returns `CELL_SPURS_POLICY_MODULE_ERROR_NULL_POINTER`
  (`0x80410811`) / `CELL_SPURS_POLICY_MODULE_ERROR_ALIGN` (`0x80410810`);
  `workloadId >= 16` without `SF1_32_WORKLOADS` (`flags1` +0x74 bit `0x40`),
  or `>= 32`, returns `CELL_SPURS_POLICY_MODULE_ERROR_INVAL` (`0x80410802`);
  a clear `wklEnabled` (+0xb0) bit `0x80000000 >> workloadId` returns
  `CELL_SPURS_POLICY_MODULE_ERROR_SRCH` (`0x80410805`); a nonzero exception
  word (+0xd6c) or workload state (`wklState1` +0x80 / `wklState2` +0xd0)
  other than `RUNNABLE` (2) returns `CELL_SPURS_POLICY_MODULE_ERROR_STAT`
  (`0x8041080f`); success sets `0x8000 >> (workloadId % 16)` in big-endian
  u16 `wklSignal1` (+0x70) or `wklSignal2` (+0x78). RPCS3
  `cellSpursWakeUp`: null/misaligned spurs returns the same policy errors;
  a nonzero exception returns policy `STAT`; otherwise it sets
  `handlerDirty` (+0xd64) to 1 (and would signal the handler thread if
  `handlerWaiting` were set).
- `[IMP]` `ppc.rs` dispatch arm `(CELL_SPURS, NID_CELL_SPURS_RUN_JOB_CHAIN)` ->
  `hle_cell_spurs_run_job_chain()`: low 32 bits of r3 are the job chain
  pointer (high bits ignored); validation order and error codes above; the
  mapped 0x110-byte job chain is required (else loud `Error::Execution`).
  The big-endian u64 spurs pointer at +0x78 keeps its low 32 bits: null or
  misaligned returns the WakeUp policy error unchanged without dereferencing;
  an aligned pointer requires the mapped prefix through the exception word
  end +0xd70 (else loud `Error::Execution`). The ignored
  `SendWorkloadSignal` result is modeled by setting the signal bit only when
  valid (32-workload flag, enabled bit, no exception, state `RUNNABLE`);
  `WakeUp` returns `CELL_SPURS_JOB_ERROR_STAT` on a nonzero exception,
  otherwise sets `handlerDirty=1` and returns 0. No handler thread, PPU
  mutex/cond or handler-thread wakeup exists, so `handlerWaiting` is left
  untouched.
- `[IMP]` `imports.rs`: `NID_CELL_SPURS_RUN_JOB_CHAIN` (`0xf317_31bb`) is
  documented as implemented (`cellSpursRunJobChain` in the NID-name table).
  No new NID was added: the next stop is not an import.
- `[TEST]` `exec.rs` adds `run_job_chain_call_elf`, `seed_run_job_chain` and
  three tests:
  `hle_cell_spurs_run_job_chain_signals_workload_and_marks_handler_dirty`
  (NID names, high-bit masking of r3 and the spurs pointer field, wid 0 and
  wid 19 in SPURS2 mode signal bits with other bits preserved,
  `handlerDirty=1`, `handlerWaiting` unchanged, job chain unchanged),
  `hle_cell_spurs_run_job_chain_validates_order_and_state` (null/alignment
  order, high-bit zero null, workloadId 32/0xffffffff, jmVer 0/1, high bits
  in r3 ignored, null/misaligned spurs policy errors unchanged, wid 19
  without `SF1_32_WORKLOADS` ignored as INVAL, disabled workload ignored as
  SRCH, non-runnable state ignored, wid 15/16 boundaries, nonzero exception
  returns JOB STAT without `handlerDirty` change, errors leave memory
  unchanged) and
  `hle_cell_spurs_run_job_chain_unmapped_pointers_fail_loudly` (unmapped or
  cross-page job chain, unmapped spurs, and a mapped spurs prefix ending
  before +0xd70 fail loudly with `Error::Execution` without partial writes).
  249 unit tests and 4 integration tests pass.
- `[OBS]` Real EBOOT: `cellSpursRunJobChain(0x40087a00)` is called at
  70,640,213 instructions (NID `0xf31731bb`, stub `0xe7710c`, HLE PC
  `0x3f01029c`, LR `0xa0a6b0`; r3=`0x40087a00` job chain pointer,
  r4=`0x4008c800`, r5=0, r6=0, r7=1, r8=4, r9=`0x10`, r10=5, r11=5,
  r12=`0x3f000538`, r29=`0x780`): job chain +0x2d=`2`, +0x74=`6`,
  +0x78=`0x1939b80`; the mapped SPURS at `0x1939b80` has `flags1=0`,
  `wklEnabled=0xffff`, `exception=0`, `handlerWaiting=0` and
  `wklState1[6]=0`. The handler sets `handlerDirty=1` and returns 0 at
  70,640,214 instructions (LR `0xa0a6b0`; no workload signal bit is set
  because the state model registers no workload state for the SPURS). A
  temporary probe confirmed `cellSpursInitializeWithAttribute` zeroes the
  state fields and `cellSpursCreateJobChainWithAttribute` does not register
  workload state.
- `[OBS]` Execution then continues 199,740 instructions and stops at
  70,839,954 instructions, PC `0x6fa398`, LR `0xa20174`, instruction word
  `0xf8e60000` (`std r7,0(r6)`), with `Error::Execution("unmapped memory
  write at 0xc0f08080")`, exit 1. A temporary probe traced `0xc0f08080` to
  `add r0,r0,r9` at PC `0x95f514` (`r0=0xc0000000`, `r9=0xf08080`). The
  address is local-memory offset `0xf08080`, inside the recorded local size
  `0x0F200000`, but `cellGcmInit2_xB70B4AD3` maps only
  `4096 + max(cmdSize, 32768)` bytes (`0x301000` on this disc) at
  `0xC0000000`; mapping the full local size would exceed the modeled
  `MAX_MEMORY_BYTES = 256 MiB` limit. This is a non-import RSX local-memory
  mapping blocker; no next NID is involved.
- Docs updated: `README.md`, `CLAUDE.md`, `AI_README.md`,
  `docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md`,
  `docs/TECHNICAL_DEBT.md`, `docs/GTA_IV_ANALYSIS.md`,
  `docs/PS3_RESEARCH.md` (section 8v), `docs/DECISIONS.md` (PS3-ADR-041),
  `docs/DEVELOPMENT_LOG.md`, `crates/tombox-ps3/src/boot.rs` preflight wording
  and `installer/notice.rtf`.
## 9. References

- psdevwiki: Certified File — https://www.psdevwiki.com/ps3/Certified_File
- psdevwiki: SELF - SPRX — https://www.psdevwiki.com/ps3/SELF_-_SPRX
- psdevwiki: PARAM.SFO — https://www.psdevwiki.com/ps3/PARAM.SFO
- psdevwiki: PS3_DISC.SFB — https://www.psdevwiki.com/ps3/PS3_DISC.SFB
- psdevwiki: CELL BE — https://www.psdevwiki.com/ps3/CELL_BE
- psdevwiki: Bluray disc — https://www.psdevwiki.com/ps3/Bluray_disc
- Redump: Grand Theft Auto IV (PS3, BLUS-30127) — http://redump.org/disc/16201
- RPCS3 ISO loader and IRD/`.dkey` handling — https://github.com/RPCS3/rpcs3/blob/master/rpcs3/Loader/ISO.h
- psdevwiki: RSX — https://www.psdevwiki.com/ps3/RSX
- psdevwiki: PRX — https://www.psdevwiki.com/ps3/PRX
- psdevwiki: NID — https://www.psdevwiki.com/ps3/NID
- psdevwiki: LV2 Functions and Syscalls — https://www.psdevwiki.com/ps3/LV2_Functions_and_Syscalls
- RPCS3 shader headers — https://github.com/RPCS3/rpcs3/tree/master/rpcs3/Emu/RSX (CgBinaryProgram.h, RSXVertexProgram.h, RSXFragmentProgram.h)
- RPCS3 syscall table — https://github.com/RPCS3/rpcs3/blob/master/rpcs3/Emu/Cell/lv2/syscalls.cpp
- RPCS3 `sys_fs` implementation — https://github.com/RPCS3/rpcs3/blob/master/rpcs3/Emu/Cell/lv2/sys_fs.cpp
- RPCS3 `sys_fs.h` and `ErrorCodes.h` — https://github.com/RPCS3/rpcs3/tree/master/rpcs3/Emu/Cell
- scetool `sce.h` — https://github.com/naehrwert/scetool/blob/master/sce.h
- scetool `keys.h` — https://github.com/naehrwert/scetool/blob/master/keys.h
- RPCS3 SELF/key handling — https://github.com/RPCS3/rpcs3/tree/master/rpcs3/Crypto
- RPCS3 `GCM.h` and `cellGcmSys.h` headers — https://github.com/RPCS3/rpcs3/blob/master/rpcs3/Emu/RSX/GCM.h and https://github.com/RPCS3/rpcs3/blob/master/rpcs3/Emu/Cell/Modules/cellGcmSys.h
- RPCS3 `cellGcmSys` implementation — https://github.com/RPCS3/rpcs3/blob/master/rpcs3/Emu/Cell/Modules/cellGcmSys.cpp
- RPCS3 `sys_rsx` implementation — https://github.com/RPCS3/rpcs3/blob/master/rpcs3/Emu/Cell/lv2/sys_rsx.cpp
- RPCS3 `sys_rsx.h` (`RsxDmaControl` and `RsxReports` layout) — https://github.com/RPCS3/rpcs3/blob/master/rpcs3/Emu/Cell/lv2/sys_rsx.h
- RPCS3 `cellSysutil` implementation — https://github.com/RPCS3/rpcs3/blob/master/rpcs3/Emu/Cell/Modules/cellSysutil.cpp
- RPCS3 `cellVideoOut` implementation — https://github.com/RPCS3/rpcs3/blob/master/rpcs3/Emu/Cell/Modules/cellVideoOut.cpp
- RPCS3 `cellVideoOut` header (`CellVideoOutState` layout and enums) — https://github.com/RPCS3/rpcs3/blob/master/rpcs3/Emu/Cell/Modules/cellVideoOut.h
- ps3ida `fnids.idh` (NID `0x887572d5` = `cellVideoOutGetState`) — https://github.com/kakaroto/ps3ida/blob/master/fnids.idh
- PSL1GHT `video.h` (`videoState` layout, `videoGetState` signature and constants) — https://github.com/ps3dev/PSL1GHT/blob/master/ppu/include/sysutil/video.h
- PSL1GHT `videoTest` sample (checks `state.state == 0` for enabled) — https://github.com/ps3dev/PSL1GHT/blob/master/samples/graphics/videoTest/source/rsxutil.c
- PSL1GHT `gcm_sys.h` (CellGcmControl layout and initial REF value) — https://github.com/ps3dev/PSL1GHT/blob/master/ppu/include/rsx/gcm_sys.h
- PowerPC ELF64 ABI — https://refspecs.linuxfoundation.org/ELF/ppc64/PPC-elf64abi-1.9.pdf
- GTAMods RPF archive — https://gtamods.com/wiki/RPF_archive
- Swage RAGE RPF notes — https://github.com/0x1F9F1/Swage/blob/master/src/games/rage/rpf.md
- ThirteenAG GTAIV.EFLC.FusionFix RPF loader — https://github.com/ThirteenAG/GTAIV.EFLC.FusionFix/blob/master/source/rpfloader.ixx
- `rage-rpf` crate archive parser — https://docs.rs/rage-rpf/latest/src/rage_rpf/archive.rs.html
- Power ISA 3.1B — https://wiki.raptorcs.com/w/images/d/d3/OPF_PowerISA_v3.1B.pdf
- IBM Documentation: PowerPC instruction set — https://www.ibm.com/docs/en/aix/7.2.0
