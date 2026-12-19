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
  8 segment-info entries 5 have encryption field 1 (segment payloads still
  encrypted; segment decryption not implemented) and all 8 have compression
  field 1 (plain), 3 have encryption field 0.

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
  process exit; 41 `sys_ppu_thread_exit`; 141 `sys_timer_usleep`; 142
  `sys_timer_sleep`; 144 `sys_time_get_timezone`; 145
  `sys_time_get_current_time`; 147 `sys_time_get_timebase_frequency`; 149
  `sys_time_get_system_time`; 348 `sys_memory_allocate`; 349
  `sys_memory_free`; 402 `sys_tty_read`; 403 `sys_tty_write`. PS3 timebase
  frequency is 79.8 MHz. (psdevwiki "LV2 Functions and Syscalls"; RPCS3)

## 8. References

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
- scetool `sce.h` — https://github.com/naehrwert/scetool/blob/master/sce.h
- PowerPC ELF64 ABI — https://refspecs.linuxfoundation.org/ELF/ppc64/PPC-elf64abi-1.9.pdf
- GTAMods RPF archive — https://gtamods.com/wiki/RPF_archive
- Swage RAGE RPF notes — https://github.com/0x1F9F1/Swage/blob/master/src/games/rage/rpf.md
- ThirteenAG GTAIV.EFLC.FusionFix RPF loader — https://github.com/ThirteenAG/GTAIV.EFLC.FusionFix/blob/master/source/rpfloader.ixx
- `rage-rpf` crate archive parser — https://docs.rs/rage-rpf/latest/src/rage_rpf/archive.rs.html
- Power ISA 3.1B — https://wiki.raptorcs.com/w/images/d/d3/OPF_PowerISA_v3.1B.pdf
- IBM Documentation: PowerPC instruction set — https://www.ibm.com/docs/en/aix/7.2.0
