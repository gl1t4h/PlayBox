# First Test Disc — Grand Theft Auto IV (USA), PS3

All facts below are observed from the supplied image unless tagged otherwise.

## Image

| Field | Value |
|---|---|
| Path | `C:\Users\shyew\Downloads\PlayBox\GTAIV\Grand Theft Auto IV (USA) (En,Fr,De,Es,It).iso` |
| Size | 11,287,068,672 bytes |
| SHA-256 | `1e49b01a223cfcd22f310b0b7b8b1a1e77ad7c04ceb48beb898ec84a121467b4` |
| Filesystem | UDF 2.50 hybrid with ISO9660 |
| Volume ID | `GRAND THEFT AUTO IV` |
| Title | Grand Theft Auto IV |
| Title ID | BLUS30127 |
| Version | 01.01 (APP_VER 01.00) |
| Required system | 02.1700 |
| Bootable | 1 |

Note: the folder was named `SaintRowIII` at the start of the session and was
renamed to `GTAIV` by the user. The image is a PS3 GTA IV disc, not Saints Row.

## Disc filesystem (UDF 2.50)

- Anchor Volume Descriptor Pointer at sector 256 (tag id 2, version 3).
- Main volume descriptor sequence at sector 32: PVD, PD, LVD, terminator.
- Partition Descriptor: partition 0 starts at sector 416, length 5,510,847
  sectors.
- Logical Volume Descriptor: 2048-byte blocks; two partition maps:
  - map 0: physical partition;
  - map 1: metadata partition (`*UDF Metadata Partition`), metadata file
    location 0, mirror 5,510,816, no bitmap, allocation unit 32, alignment
    unit 32.
- Metadata file: File Entry at partition block 0, 524,288 bytes (256 blocks)
  starting at partition block 32.
- File Set Descriptor at metadata block 0; root directory File Entry at
  metadata block 2; root directory data (FIDs) at metadata block 3.
- File Entries in the metadata partition use short allocation descriptors.
  Blocks below 256 map through the metadata file; blocks at or above 256 map
  directly to the physical partition.

Resolved extents:

| File | Size (bytes) | UDF block | Sector |
|---|---:|---:|---:|
| `PS3_GAME/PARAM.SFO` | 1,040 | 0x121 | 705 |
| `PS3_GAME/USRDIR/audio.rpf` | 2,553,856 | 0x515570 | 5,330,704 |
| `PS3_GAME/USRDIR/common.rpf` | 17,192,960 | 0x515a4f | 5,331,951 |
| `PS3_GAME/USRDIR/EBOOT.BIN` | 18,468,872 | 0x517b1a | 5,340,346 |
| `PS3_GAME/USRDIR/ps3.rpf` | 63,035,392 | 0x519e55 | 5,349,365 |

## PARAM.SFO (12 entries)

| Key | Format | Value |
|---|---|---|
| APP_VER | string | `01.00` |
| ATTRIBUTE | u32 | 0 |
| BOOTABLE | u32 | 1 |
| CATEGORY | string | `DG` |
| LICENSE | string | Sony Computer Entertainment license text |
| PARENTAL_LEVEL | u32 | 9 |
| PS3_SYSTEM_VER | string | `02.1700` |
| RESOLUTION | u32 | 29 |
| SOUND_FORMAT | u32 | 263 |
| TITLE | string | `Grand Theft Auto IV` |
| TITLE_ID | string | `BLUS30127` |
| VERSION | string | `01.01` |

## File tree (summary)

The full tree has 33 directories and 178 files (`ps3-inspect --tree --depth 10`).

```
PS3_DISC.SFB                              1,536 bytes   (magic ".SFB", version 0x00010000)
PS3_GAME/
  ICON0.PNG                               9,415 bytes   (PNG magic)
  PARAM.SFO                               1,040 bytes
  PIC0.PNG                                5,767 bytes   (PNG magic)
  PIC1.PNG                            1,019,781 bytes
  PIC2.PNG                                3,437 bytes
  PS3LOGO.DAT                             5,120 bytes
  SND0.AT3                              948,392 bytes   (RIFF/WAVE magic)
  USRDIR/
    audio.rpf                           2,553,856 bytes
    common.rpf                         17,192,960 bytes
    EBOOT.BIN                          18,468,872 bytes
    ps3.rpf                            63,035,392 bytes
    common/data/cdimages/               4 .img files (carrec, navgen_script, script, script_network)
    ps3/anim/anim.img                  77,058,048 bytes
    ps3/anim/cuts.img                 582,084,608 bytes
    ps3/anim/cutsprops.img            109,903,872 bytes
    ps3/audio/sfx/                     35 .rpf files (ambient_streams .. vehicles, incl. radio_*, speech.rpf)
    ps3/data/cdimages/                  4 .img files (gtxd, navmeshes, paths, scripttxds)
    ps3/data/maps/                    109 .img files in 18 subdirectories (east, jersey, manhat, props, interiors, ...)
    ps3/models/cdimages/                5 .img files (componentpeds, pedprops, radar, vehicles, weapons)
    ps3/movies/CNT.bik              2,144,166,580 bytes (two extents)
    ps3/movies/burgershot_nosound.bik   1,649,320 bytes
    ps3/movies/static.bik               2,386,924 bytes
    ps3/movies/static_nosound.bik       2,247,960 bytes
    ps3/movies/weazel.bik           1,750,174,916 bytes (two extents)
PS3_UPDATE/
  PS3UPDAT.PUP                        268,435,456 bytes (header "SCEUF")
```

## Payload validation

### Disc sector encryption (root cause)

Sector 0 of the image holds the PS3 disc region table (psdevwiki "Bluray
disc"): a big-endian `u32` count of unencrypted regions at offset 0, two zero
`u32` words, then boundaries at offsets 12, 16, 20 ... Regions alternate
between unencrypted and encrypted. Observed on this image:

| Field | Observed value |
|---|---|
| Unencrypted region count | 2 |
| Boundaries (sectors) | `0x69f`, `0x521840`, `0x54185f` (last sector of the image) |
| Unencrypted sectors | `0x0..0x69f` (metadata: `PS3_DISC.SFB`, `PARAM.SFO`, icons, ...) and `0x521840..0x54185f` (`PS3_UPDATE/PS3UPDAT.PUP`, `SCEUF` magic at sector `0x521840`) |
| Encrypted sectors | `0x69f..0x521840` (all game data: `EBOOT.BIN` at sector `0x517cba`, all 38 `.rpf` packages, `.img` and `.bik` files) |

This is the documented retail PS3 disc layout: some sector ranges are
encrypted at the block-device layer. Each 2048-byte sector is AES-128-CBC
encrypted with the per-disc key and an IV of 12 zero bytes followed by the
big-endian 32-bit sector number; the key comes from the disc's hidden area
(IRD file / `.dkey`), is not in the image and is not recoverable from the
image. Files inside the encrypted range therefore look random. Nested
formats add their own layers: retail `EBOOT.BIN` is a SELF container whose
metadata and segments are encrypted (this disc: APP loader key revision
`0x0001`, public loader key built into `self_file.rs`), and PS3 GTA IV `.rpf`
archives have a RAGE-encrypted table of contents.

The image size (11,287,068,672 bytes), volume label, title ID, version and file
tree (178 files, 33 directories) match the Redump entry for Grand Theft Auto
IV, PS3, BLUS30127 v01.01 (Redump disc 16201; the IRD database lists 178 files
for BLUS30127 01.01). The ISO SHA-256 was recomputed on 2026-12-18 and matches
`1e49b01a223cfcd22f310b0b7b8b1a1e77ad7c04ceb48beb898ec84a121467b4`.

| File | First bytes | Entropy | Result |
|---|---|---|---|
| `EBOOT.BIN` | `5d 20 2f 86 06 42 0d dc b5 d1 ad 8c 33 5b e0 a6` | 7.9998 bits/byte (1 MiB) | in encrypted range; not a plaintext SELF (`SCE\0`) or ELF (`\x7fELF`) |
| `audio.rpf` | `19 34 22 9e` | 7.9974 bits/byte (64 KiB) | in encrypted range; no plaintext RPF header |
| `common.rpf` | `dd 14 c4 d5` | 7.9970 bits/byte (64 KiB) | in encrypted range; no plaintext RPF header |
| `ps3.rpf` | `b6 49 af c9` | 7.9973 bits/byte (64 KiB) | in encrypted range; no plaintext RPF header |

All 38 `.rpf` files (3 top-level plus 35 under `ps3/audio/sfx/`) start inside
the encrypted sector range and have no plaintext RPF header. The table lists
the three top-level packages. An earlier note called these payloads "filler";
that was wrong: they are the encrypted retail disc data.

Small metadata files outside the encrypted range are valid: `ICON0.PNG` and
`PIC0.PNG` start with the PNG signature; `SND0.AT3` starts with `RIFF`/`WAVE`;
`PS3UPDAT.PUP` starts with `SCEUF`.

### Decryption with the disc key

`CLAUDE.md` rule 4 allows decryption for local use but forbids publishing
decrypted game files on GitHub. The tools therefore decrypt only when the user
supplies the 16-byte per-disc key (`--dkey <32 hex digits | key file>`, or the
launcher's Disc key field). Tests on 2026-12-19 used the public Redump key for
BLUS30127 v01.01 (`80004375BD894862186281CA9305C377`, not stored in the
repository except as a documented example in docs). With that key the sector
cipher (AES-128-CBC, IV = 12 zero bytes || big-endian LBA) yields valid
headers; the first decrypted bytes and their contents are:

| File (sector) | First bytes after decryption | Parsed content |
|---|---|---|
| `EBOOT.BIN` (`0x517cba`) | `53 43 45 00 00 00 00 02 ...` (`SCE\0`) | SELF v2, key revision `0x0001`, header type 1, extended header v3, ELF at `0x90`, PHDR at `0xd0`, SHDR at `0x119c808`, segment info at `0x290`, metadata offset `0x410`, header 2432 bytes, data 18,466,440 bytes; app info self type 4 (APP), auth id `0x1010000001000003`, vendor `0x01000002`; ELF64 `ET_EXEC` big-endian PowerPC64 (EM_PPC64), entry `0x10e6e20` (PS3 ELFv1 OPD descriptor `{code 0x10230, TOC 0x113b270}`), 8 program headers, 32 section headers (structural parse; retail section names are not valid plaintext names); 8 segment-info entries: 5 with encryption=1 and compression=1, 3 plaintext uncompressed; metadata decrypted (7 sections, 52 keys); 5 encrypted segments decrypted with AES-128-CTR; ELF payload loaded (28,467,200 bytes mapped = `0x1b26000` including HLE descriptor/stub pages and the 1 MiB stack); OPD entry resolves to PC `0x10230`, r2/TOC `0x113b270`; PT_TLS (vaddr `0x1135648`, filesz 8, memsz `0x898`), PT_PROC_PARAM (`primary_prio` 0x800) and PT_PROC_PRX_PARAM (15 libraries, 194 imports) parsed and imports bound to HLE descriptors |
| `audio.rpf` (`0x515710`) | `52 50 46 32 00 08 00 00 0c 00 00 00 ...` (`RPF2`) | little-endian: TOC size 2048, 12 entries, header tag `0xffffffff` (TOC encrypted), file decryption tag 0; RAGE-decrypted TOC: names table starts `"/\0stream.ini\0..."`; 12 entries, 10 files (all binary, uncompressed) |
| `common.rpf` | `RPF2` little-endian | TOC 0x4800, 477 entries, tag `0xffffffff`; 477 entries, 461 files (binary and RAGE resources; 333 compressed) |
| `ps3.rpf` | `RPF2` little-endian | TOC 0x7000 (28672 bytes), 988 entries, tag `0xffffffff`; 988 entries, 864 files (179 binary, 685 resource, 174 compressed) |
| 35 `ps3/audio/sfx/*.rpf` | `52 50 46 33 00 08 00 00 ...` (`RPF3`) | little-endian (e.g. `ambient_streams.rpf`: TOC 0x800, 17 entries, tag `0xffffffff`, file tag 0); TOC decrypted; names are hashes (`0xXXXXXXXX`), entry/file counts parsed |

RAGE table-of-contents decryption: for a non-zero header tag, the `toc_size`
bytes at `0x800` are split into 16-byte blocks; each block is decrypted with
16 chained AES-256-ECB operations using the public GTA IV RAGE key
`1AB56FED...07565D`. The decrypted TOC parses for all 38 packages.

Compressed entries use raw DEFLATE (no zlib header; e.g. stored first bytes of
`common.rpf:data/animgrp.dat` are `d5 5a dd 6f e2 38 10 7f`), inflated with
`inflate.rs` and checked against the declared uncompressed size. Extraction
checks (output written only under `/tmp`, deleted afterwards):

- `ps3.rpf:data/gta4ps3.png` (9267 stored bytes) inflates to 9415 bytes and is
  byte-identical to the disc's plaintext `PS3_GAME/ICON0.PNG`.
- `ps3.rpf:data/effects/gtarainemitter.xml` inflates to valid XML
  (`<?xml version="1.0" ...`).
- `common.rpf:data/animgrp.dat` reads as text (`# filename: animgrp.dat`).
- `audio.rpf:config/driversettings.xml` reads as `<audConfig>...`.
- `ps3.rpf:data/effects/gta_core.cpfl` is a RAGE resource entry and fails
  loudly: `unsupported: entry 18 ("gta_core.cpfl"): RAGE resource entries are
  not extracted yet`.
- `ps3.rpf:data/gta_cache.dat` (uncompressed binary) reads 158,266 bytes.

`ps3-inspect --rpf PS3_GAME/USRDIR/ps3.rpf` with the key (exit 0) prints
`RPF2, 988 entries, 28672-byte TOC at 0x800; TOC decrypted (GTA IV RAGE
cipher, tag 0xffffffff)` and lists 864 files with real names (for example
`data/gta_cache.dat`, `data/effects/gta_core.cpfl resource`, packed
`data/gta4ps3.png compressed 9267 -> 9415`).

SELF payload decryption (`self_file.rs`): the 64-byte `metadata_info` block
at `0x430` (`0x20 + metadata_offset`) decrypts with AES-256-CBC using the
published APP loader ERK/RIV for self type 4, key revision `0x0001` (the
key/IV zero padding is all zero). The metadata headers (`0x470..0x980`) then
decrypt with AES-128-CTR (the metadata key and IV come from the decrypted
metadata info; the synthetic fixture uses fixed test constants). The
real metadata header has 7 sections and 52 keys: sections 0-4 are program
sections for phdrs 0-4 (`encrypted=3`, `compressed=1`), section 5 is type 3
(`program_idx=30`, plain, size `0x1bca`), section 6 is type 1
(`program_idx=3`, plain, size `0x800`, the section header table). All 5
encrypted segments decrypt with AES-128-CTR (the two non-empty `PT_LOAD`
segments have `0x1074c48` and `0x11a17c` bytes; three are zero-size); 0
segments are zlib-compressed. `Ppc64::load_self` maps the decrypted ELF
payload (28,467,200 bytes mapped, `0x1b26000` including the import HLE
pages and the 1 MiB stack). `e_entry` `0x10e6e20` lies in a non-executable
`PT_LOAD` segment and is a PS3 ELFv1 OPD function descriptor: `u32 code =
0x10230`, `u32 TOC = 0x113b270`. The loader sets PC to `0x10230` and r2 to
`0x113b270`, sets up PS3 process-entry registers and parses the program
headers: PT_TLS (vaddr `0x1135648`, filesz 8, memsz `0x898`), PT_PROC_PARAM
(`0x60000001`, magic `0x13bcc5f6`, primary_prio 0x800), PT_PROC_PRX_PARAM
(`0x60000002`, magic `0x1b434cec`, 15 libstub records, 194 imports).

### Real EBOOT trace: why 0x39800000 was fetched

The first 38 instructions were traced on the real EBOOT:

1. `0x10230` (entry code from the OPD) saves its TOC, builds a stack frame and
   calls `0x10350`.
2. `0x10350` moves the process-entry PT_TLS descriptor into the
   `sys_initialize_tls` argument registers and calls the import stub at
   `0xe7736c` (return `0x103a8`).
3. The stub trampoline at `0xe7736c` reads slot `0x1093c08` into r12. Before
   import binding that slot held `0xe7736c` (the stub's own address); the
   trampoline stores r2 at `0x28(r1)`, loads the two words at `0xe7736c` into
   r0 (`0x39800000`) and r2 (`0x658c0109`), executes `mtctr r0; bctr`, and
   fetches from `0x39800000`. `0x39800000` was the first word (`li r12,0`) of
   the stub code, not an address. The slot belongs to `sysPrxForUser` NID
   `0x744680a2` (`sys_initialize_tls`).

The full trace from the entry resolver (initial `r1=0x7ffefff0`,
`r2=0x113b270`; the trace was taken before process-entry `argv` setup moved the
initial stack down, and the same entry sequence runs after setup):

```
step  1: pc=0x00010230 word=38400000 -> pc=0x10234 r2=0x0
step  2: pc=0x00010234 word=6442010e -> pc=0x10238 r2=0x10e0000
step  3: pc=0x00010238 word=60426e20 -> pc=0x1023c r2=0x10e6e20
step  4: pc=0x0001023c word=80420004 -> pc=0x10240 r2=0x113b270
step  5: pc=0x00010240 word=f821ff91 -> pc=0x10244 r1=0x7ffeff80
step  6: pc=0x00010244 word=39c00000 -> pc=0x10248
step  7: pc=0x00010248 word=f9c10000 -> pc=0x1024c
step  8: pc=0x0001024c word=48000105 -> pc=0x10350 lr=0x10250
step  9: pc=0x00010350 word=f821ff61 -> pc=0x10354 r1=0x7ffefee0
step 10: pc=0x00010354 word=7c0802a6 -> pc=0x10358 r0=0x10250
step 11: pc=0x00010358 word=fb410070 -> pc=0x1035c
step 12: pc=0x0001035c word=fb610078 -> pc=0x10360
step 13: pc=0x00010360 word=fb810080 -> pc=0x10364
step 14: pc=0x00010364 word=fbe10098 -> pc=0x10368
step 15: pc=0x00010368 word=fba10088 -> pc=0x1036c
step 16: pc=0x0001036c word=fbc10090 -> pc=0x10370
step 17: pc=0x00010370 word=f80100b0 -> pc=0x10374
step 18: pc=0x00010374 word=7c7f1b78 -> pc=0x10378
step 19: pc=0x00010378 word=7c9c2378 -> pc=0x1037c
step 20: pc=0x0001037c word=7cba2b78 -> pc=0x10380
step 21: pc=0x00010380 word=7cdb3378 -> pc=0x10384
step 22: pc=0x00010384 word=7d9d6378 -> pc=0x10388
step 23: pc=0x00010388 word=81628004 -> pc=0x1038c r11=0x116a3c0
step 24: pc=0x0001038c word=79040020 -> pc=0x10390
step 25: pc=0x00010390 word=79460020 -> pc=0x10394
step 26: pc=0x00010394 word=7ce33b78 -> pc=0x10398
step 27: pc=0x00010398 word=79250020 -> pc=0x1039c
step 28: pc=0x0001039c word=7f9ee378 -> pc=0x103a0
step 29: pc=0x000103a0 word=93ab0000 -> pc=0x103a4
step 30: pc=0x000103a4 word=48e66fc9 -> pc=0xe7736c lr=0x103a8
step 31: pc=0x00e7736c word=39800000 -> pc=0xe77370
step 32: pc=0x00e77370 word=658c0109 -> pc=0xe77374 r12=0x1090000
step 33: pc=0x00e77374 word=818c3c08 -> pc=0xe77378 r12=0xe7736c
step 34: pc=0x00e77378 word=f8410028 -> pc=0xe7737c
step 35: pc=0x00e7737c word=800c0000 -> pc=0xe77380 r0=0x39800000
step 36: pc=0x00e77380 word=804c0004 -> pc=0xe77384 r2=0x658c0109
step 37: pc=0x00e77384 word=7c0903a6 -> pc=0xe77388 ctr=0x39800000
step 38: pc=0x00e77388 word=4e800420 -> pc=0x39800000
step 38: pc=0x39800000 fetch error: unmapped memory read at 0x39800000
```

The trace was taken before process-entry register setup was added; the loader
now sets r3-r10 (argc/argv/envp/envc, main thread id, PT_TLS descriptor) before
entering the same sequence.

The loader now parses `PT_PROC_PRX_PARAM`/libstub and replaces each stub slot
with a `{code, toc}` HLE descriptor (`0x3f000000`/`0x3f010000`), sets the
process-entry registers (argc/argv/envp/envc, thread id, PT_TLS descriptor,
r12) and dispatches HLE traps in `Ppc64::step`. With the first startup HLE
handlers, execution ran 3387 instructions and stopped at the first
unimplemented import (`cellSpurs` NID `0x95180230`).

That `cellSpurs` gap is now handled by a minimal HLE subset
(`_cellSpursAttributeInitialize`, `cellSpursAttributeSetNamePrefix`,
`cellSpursAttributeSetSpuThreadGroupType`,
`cellSpursInitializeWithAttribute`), which fills the guest attribute and
`CellSpurs` structures for the two real instances. After those calls the guest
reached `sys_memory_allocate(size=0xd000000 [208 MiB], flags=0x400, &out)` at
PC `0x10b34`; the old 64 MiB heap returned `CELL_ENOMEM`, left the output
address 0, and the guest later wrote through `r7=0x10` at PC `0x961084`
(`unmapped memory write at 0x14`). The LV2 heap now follows PS3/RPCS3 user
memory (256 MiB virtual pool at `0x40000000`, 213 MiB total, `0x400` = 1 MiB
and `0x200` = 64 KiB alignment, `CELL_EALIGN`/`CELL_EINVAL`/`CELL_ENOMEM`
checks), so the allocation succeeds at `0x40000000`. Word atomics
`lwarx`/`stwcx.` were also added for the interpreter (single-thread
reservation; `ldarx`/`stdcx.` still fail loudly).

The guest then reached single-precision arithmetic: `fmuls f12,f0,f0` (word
`0xed800032`, primary opcode 59) at PC `0xb79818`. Single-precision arithmetic
is now implemented (`fadds`, `fsubs`, `fmuls`, `fdivs`, `fsqrts`, `fmadds`,
`fmsubs`, `fnmadds`, `fnmsubs`, f32 rounding, round-to-nearest-even only;
`fres`/`frsqrte` fail loudly). The `cellSpurs` handler thread sentinels were
also corrected to `0x0000_0000_ffff_ffff` and `nSpus` is validated as 1..=8.

The guest then calls `cellSync` `cellSyncMutexInitialize` once (NID
`0xa9072dee`, stub `0xe7726c`, HLE PC `0x3f0102cc`, step 1,981,052,
`r3=0x19bcf1c`); the HLE handler clears the 4-byte `CellSyncMutex` counter and
returns 0. Execution now runs 1,983,320 instructions and stops loudly on the
next unsupported instruction:

```
$ ps3-run <temp EBOOT> --max-steps 100000000
loaded ...: entry 0x10230, 28467200 bytes mapped
execution stopped at PC 0xa92244 after 1983320 instruction(s): unsupported: unsupported instruction 0x7c0100ce at PC 0xa92244 (primary opcode 31, extended opcode 103)
```

The word `0x7c0100ce` is an AltiVec/VMX vector load (`lvx v0, r1, r0`, a
16-byte load from the stack). The interpreter now implements a VMX vector
subset (vector load/store, integer wrapping/saturating arithmetic with
VSCR[SAT], logical, pack/merge/splat, min/max, rotate/shift, multiply,
compares with CR6 dot record, `vperm`/`vsel`/`vsldoi`, vector FP arithmetic,
`mfvscr`/`mtvscr`), `mftb`, `fctid`/`fctidz`, `frin`/`frip`/`friz`/`frim` and
exact `fre`/`fres`/`frsqrte`/`frsqrtes` estimates. The real EBOOT then
continues through `sys_spu_initialize`, the `cellSpurs` job-chain, taskset,
event-flag and task set-up calls. `cellSpursCreateTask` starts the created
task on the SPU interpreter (`spu.rs`): the task sets event flag `0x195b400`
with `GETLLAR`/`PUTLLC`, blocks in the SPURS `WAIT_SIGNAL` syscall, and
`cellSpursEventFlagWait` passes. `sysPrxForUser` `sys_ppu_thread_create`
then creates a worker PPU thread from its OPD entry with its own stack and
TLS; the cooperative scheduler blocks it on semaphore `0x96000100`, resumes
it after the main thread posts, and both threads run. With the disc attached, `sys_fs` `cellFsStat`, `cellFsOpen`, `cellFsLseek` and
`cellFsRead` handle `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` from the disc
(`cellFsOpen` returns fd 3, `cellFsLseek` writes position 0, `cellFsRead`
reads 20 bytes from the descriptor offset and advances it).
`cellSysutilRegisterCallback(0, 0x112ba48, 0x40003b10)` then returns 0 and
stores slot 0. The next call, `cellGcmInit2_xB70B4AD3(0x19f4e30, 0x300000,
0, 0, 0)` at 70,486,573 instructions (stub `0xe7664c`, HLE PC `0x3f010144`,
LR `0xa15f78`), returns 0: it maps `0x301000` bytes at `0xC0000000` (4 KiB
reserved command-buffer header plus the 0x300000-byte command size), writes
`CellGcmContextData` (`begin=0xC0001000`, `end=0xC0007FFC`,
`current=begin`, `callback=0`) at synthetic `0x6E000000`, stores that address
at `*context` (`0x19f4e30`), records `CellGcmConfig` (local/io address
`0xC0000000`, local size `0x0F200000` from the `PT_PROC_PARAM` SDK version
`0x210001`, ioSize 0, 650/500 MHz), and returns 0. The next call,
`cellGcmMapEaIoAddress(0x40000000, 0, 0x0d000000)` at 70,486,597 instructions
(stub `0xe765ac`, HLE PC `0x3f010130`, LR `0xa15fb4`), returns 0: it checks
the nonzero size and 1 MiB alignment of `ea`/`io`/`size`, the 256 MiB main-memory IO limit and the
mapped 208 MiB EA range, then records 208 1 MiB page mappings (IO 0..0xcf ->
EA 0x400..0x4cf). The next call,
`cellGcmGetConfiguration(0x7ffefa48)` at 70,486,611 instructions (stub
`0xe766cc`, HLE PC `0x3f010154`, LR `0xa15fc8`; r3=`0x7ffefa48` output
config pointer, r4=0, r5=`0x0d000000`, r6=0, r7=0), returns void and writes
the 24-byte big-endian `CellGcmConfig` recorded by init to `0x7ffefa48`.
`cellGcmGetControlRegister()` (no arguments; stub `0xe7662c`, HLE PC
`0x3f010140`, LR `0xa15fd0`; the previous run stopped at this call after
70,486,622 instructions) then returns the modeled control-register address
`0x6E000040` in r3. Execution reaches 70,486,737 instructions at
`cellGcmGetLabelAddress(0x40)` (stub `0xe766ec`, HLE PC `0x3f010158`, LR
`0xa16080`; r3=0x40, r4=1, r5=1, r6=`0x19f9db0`, r7=1; the previous run
stopped at this call), which returns the mapped label slot `0x6E001400` in
r3. The next call, `cellSysutil` `cellVideoOutGetState(0, 0, 0x7ffefa18)` at
70,487,361 instructions (stub `0xe7680c`, HLE PC `0x3f01017c`, LR `0xa16278`;
r3=0 videoOut primary, r4=0 deviceIndex, r5=`0x7ffefa18` state pointer,
r6=`0x11d6040`, r7=0; the previous run stopped at this call), returns 0 and
writes the modeled 16-byte `CellVideoOutState` (default 720p 16:9 before
configure) to `0x7ffefa18`.
The next call, `cellSysutil` `cellVideoOutGetResolution(2, 0x7ffefa10)` at
70,487,374 instructions (stub `0xe768ec`, HLE PC `0x3f010198`, LR `0xa16288`;
r3=2 resolutionId 720, r4=`0x7ffefa10` resolution pointer, r5=`0x7ffefa18`,
r6=`0x11d6040`, r7=0; the previous run stopped at this call), returns 0 and
writes the 4-byte big-endian `CellVideoOutResolution` (1280x720) to
`0x7ffefa10`. The next call, `cellSysutil`
`cellVideoOutGetResolutionAvailability(0, 2, 2, 0)` at 70,487,443
instructions (stub `0xe7688c`, HLE PC `0x3f01018c`, LR `0xa16300`; r3=0
videoOut primary, r4=2 resolutionId 720, r5=2 aspect 16:9, r6=0 option,
r7=0; the previous run stopped at this call), returns 1 (the modeled primary
720p 16:9 mode is available). Execution reaches 70,487,535 instructions at
`cellGcmSetFlipMode(2)` (stub `0xe7658c`, HLE PC `0x3f01012c`, LR `0xa16464`;
r3=2 (VSYNC), r4=`0x500`, r5=`0x2d0`, r6=`0x19f4ebc`, r7=`0x19f4ec0`), which
returns void and records `requested_vsync=true`; r3 is unchanged. Execution
continues 28,889 instructions to 70,516,424 at `cellGcmSys`
`cellGcmSetDisplayBuffer(0, 0x400000, 0x1400, 0x500, 0x2d0)` (stub `0xe7660c`,
HLE PC `0x3f01013c`, LR `0xa1667c`; r3=0 id, r4=`0x400000` offset, r5=`0x1400`
pitch, r6=`0x500` width, r7=`0x2d0` height), which records display buffer 0
and returns 0. Execution continues 87 instructions to 70,516,511 at
`cellSysutil` `cellVideoOutConfigure(0, 0x7ffefa28, 0, 1)` (stub `0xe7676c`,
HLE PC `0x3f010168`, LR `0xa16718`; r3=0 videoOut primary, r4=`0x7ffefa28`
configuration pointer, r5=0 option, r6=1 waitForEvent, r7=`0x2d0`; the
previous run stopped at this call after 70,516,511 instructions), which is
accepted and no longer blocks. Execution continues 59,471 instructions to
70,575,982, where `cellGcmSys` `cellGcmAddressToOffset(0xc0b08000, 0x40087604)`
(NID `0x21ac3697`, stub `0xe7652c`, HLE PC `0x3f010120`, LR `0xa0a358`;
r3=`0xc0b08000` address, r4=`0x40087604` offset pointer, r5=`0x40087980`,
r6=`0x40087980`, r7=`0x40087940`, r8=`0x40087940`, r9=`0x40087600`,
r10=`0x40087980`, r11=`0x40087600`, r12=`0x3f000240`, r29=`0x400000`) succeeds:
the address is in local memory (`0xc0b08000 - 0xc0000000 = 0x00b08000`, below
local size `0x0f200000`), so the handler writes `0x00b08000` big-endian to
`0x40087604` and returns 0 in r3. Execution continues 63,534 instructions to
70,639,516, where `cellSpurs` `cellSpursJobGuardInitialize(0x40087a00,
0x4008c080, 1, 0, 1)` (NID `0x68aaeba9`, stub `0xe76e8c`, HLE PC `0x3f01024c`,
LR `0xa0a774`; r3=`0x40087a00` job chain pointer, r4=`0x4008c080` job guard
pointer, r5=1 notifyCount, r6=0 requestSpuCount, r7=1 autoReset, r8=4,
r9=`0x7ffef950`, r10=5, r11=5, r12=`0x3f000498`, r29=0) succeeds: the job
chain `workloadId` is valid, the 0x80-byte job guard at `0x4008c080` is
cleared and filled, and r3 returns 0. Execution continues 17 instructions to
70,639,533, where `cellSpurs` `cellSpursJobGuardReset(0x4008c080)` (NID
`0x00af2519`, stub `0xe76d2c`, HLE PC `0x3f010220`, LR `0xa0a72c`;
r3=`0x4008c080` job guard pointer, r4=`0x4008c080`, r5=0, r6=0, r7=1, r8=4,
r9=`0x7ffef950`, r10=5, r11=5, r12=`0x3f000440`, r29=0) succeeds: the
128-byte-aligned 0x80-byte job guard is mapped, `ncount0` at +0x00 is restored
from `ncount1` at +0x04, all other guard bytes are left untouched, and r3
returns 0. Execution continues 680 instructions from 70,639,533 to
70,640,213, where `cellSpursRunJobChain(0x40087a00)` (NID `0xf31731bb`, stub
`0xe7710c`, HLE PC `0x3f01029c`, LR `0xa0a6b0`; r3=`0x40087a00` job chain
pointer, r4=`0x4008c800`, r5=0, r6=0, r7=1, r8=4, r9=`0x10`, r10=5, r11=5,
r12=`0x3f000538`, r29=`0x780`) succeeds: `jmVer=2` at +0x2d and `workloadId=6`
at +0x74 are valid, the big-endian spurs pointer at +0x78 is `0x1939b80`, the
model's `CellSpurs` at `0x1939b80` has `flags1=0`, `wklEnabled=0xffff`,
`exception=0`, `handlerWaiting=0` and `wklState1[6]=0`, so
`cellSpursSendWorkloadSignal` sets no signal bit, `cellSpursWakeUp` sets
`handlerDirty=1` and returns 0 at 70,640,214 instructions. Execution continues
199,740 instructions to 70,839,954 and stops loudly at PC `0x6fa398` (`std
r7,0(r6)`, word `0xf8e60000`, LR `0xa20174`; r6=`0xc0f08080` store address,
r7=`0x81e9c00000000`, r3=`0xc0b08080`, r13=`0xe007000`, r30=`0x10e6950`,
r31=`0x7ffe75e0`) with:

```
execution stopped at PC 0x6fa398 after 70839954 instruction(s): execution error: unmapped memory write at 0xc0f08080
```

The address `0xc0f08080` = `0xc0000000 + 0x00f08080` is RSX local-memory
offset `0xf08080`, inside the recorded local size `0x0f200000` but beyond the
`0x301000` bytes that `cellGcmInit2_xB70B4AD3` mapped at `0xC0000000` (its
full local size would exceed the modeled 256 MiB memory limit). This is not a
missing import.

Still not handled: most `sys_fs`/filesystem imports, the remaining `cellGcmSys`
path, and `cellSysutilCheckCallback`/callback delivery (only `cellFsStat`,
`cellFsOpen`, `cellFsLseek`, `cellFsRead` with a minimal VFS and attached-disc
`/dev_bdvd` files, `cellSysutilRegisterCallback` with 4 stored callback slots,
`cellVideoOutGetState` with a modeled primary state (default 720p 16:9,
updated by configure), `cellVideoOutGetResolution` with the RPCS3 resolution
table, `cellVideoOutGetResolutionAvailability` with the RPCS3 boolean
availability rules, `cellVideoOutConfigure` with RPCS3-ordered config
validation and recorded resolution/format/aspect/pitch plus
`requested_vsync=true`, and minimal `cellGcmSys` `cellGcmInit2_xB70B4AD3`
local-memory init, `cellGcmMapEaIoAddress` page-map recording,
`cellGcmGetConfiguration` config copy, `cellGcmGetControlRegister`
control-register address return, `cellGcmGetLabelAddress` label-slot return,
`cellGcmSetFlipMode` requested-vsync boolean recording,
`cellGcmSetDisplayBuffer` display-buffer slot/count recording,
`cellGcmAddressToOffset` local/EA-to-IO offset translation and
`cellSpursJobGuardInitialize` /`cellSpursJobGuardReset` job-guard
validation/initialization/reset and `cellSpursRunJobChain` job-chain
run/wakeup (no workload state is registered, so no signal bit is set) are
implemented; next is RSX local-memory mapping beyond the mapped command
buffer (non-import)), LV2
event
queues, remaining
PPU thread syscalls (join/detach/yield) and mutex/cond/rwlock, the full SPURS
job runtime and multi-task scheduling, most remaining `cellSpurs`/PRX/NID
HLE libraries, remaining VMX/PPE instructions and doubleword atomics,
`ET_DYN`/PRX loading and relocations, RAGE resource entries /
`FileDecryptionTag` archives, SELF key sets other than APP key revision
`0x0001` (fail loudly), SELF signature/SHA-1/HMAC verification (not
implemented), and the RSX GPU backend.

The 2026-12-20 changes add the 96-mnemonic integer SPU interpreter subset
with local store, MFC channels and SPURS syscalls, cooperative PPU threads
with per-thread stack/TLS and blocking semaphore/lwmutex waits, and a minimal
`sys_fs` `cellFsStat`/`cellFsOpen`/`cellFsLseek`/`cellFsRead` VFS (root and
mounted device roots, 52-byte `CellFsStat`, read-only `/dev_bdvd` file
stat/open/read from an attached disc image with descriptors from 3 and
per-descriptor path/size/offset, `cellFsLseek` with
`SEEK_SET`/`SEEK_CUR`/`SEEK_END`, and `cellFsRead` reading at the descriptor
offset and advancing it), plus `cellSysutilRegisterCallback` (4 callback
slots, slot >= 4 returns `CELL_SYSUTIL_ERROR_VALUE` `0x8002b102`, callbacks
are stored, not invoked), minimal `cellGcmSys` `cellGcmInit2_xB70B4AD3`
(RSX local-memory path: maps `4096 + max(cmdSize, 32768)` bytes at
`0xC0000000`, writes `CellGcmContextData` at synthetic `0x6E000000` and
big-endian `CellGcmControl` (`put`/`get`/`ref` =
`0x1000`/`0x1000`/`0xffffffff`) at `0x6E000040`, stores the context pointer
at `*context`, records `CellGcmConfig`, returns 0; `is_main_memory`
nonzero fails loudly, null/misaligned context pointers return
`INVALID_VALUE`/`INVALID_ALIGNMENT`, unmapped pointers fail loudly, and
already-mapped target pages or mappings beyond the 256 MiB memory limit fail
loudly before mapping) and `cellGcmMapEaIoAddress` (RPCS3 page-map subset:
nonzero `size` and 1 MiB-aligned `ea`/`io`/`size`, and initialized GCM else `FAILURE`
`0x802100ff`; `size <= 512 MiB`, `io + size <= 256 MiB`, EA range inside the
`0xC00`-page table and mapped guest memory else `CELL_EINVAL` `0x80010002`;
records 1 MiB EA/IO page entries in 0xC00/0x200 u16 tables and returns 0;
overlapping/duplicate remap fails loudly before state changes; no
guest-visible offset table, address translation or unmap yet) and
`cellGcmGetConfiguration` (RPCS3 void getter: after init writes the 24-byte
big-endian `CellGcmConfig` to the guest pointer and leaves r3 unchanged;
before init it is a no-op; after init null, non-4-byte-aligned or unmapped
output ranges fail loudly with `Execution`), `cellGcmGetControlRegister`
(RPCS3 getter: no arguments; returns 0 before init; after init returns the
modeled control-register address `0x6E000040` in r3 zero-extended, where
big-endian `CellGcmControl` put/get/ref are initialized to
`0x1000`/`0x1000`/`0xffffffff`; no RSX FIFO consumer exists) and
`cellGcmGetLabelAddress` (RPCS3 getter: u8 index from the low 8 bits of r3;
after init returns the synthetic label slot `0x6E001000 + 0x10*index` in r3
zero-extended, 256 mapped 16-byte slots of plain writable guest memory; init
maps the zeroed label page and accounts for it in the memory limit and
overlap checks; fails loudly before init; no RSX consumer reads or writes
labels) and `cellGcmSys` `cellGcmSetFlipMode` (RPCS3 void setter: low 32
bits of r3 are mode; stores `requested_vsync = (mode == 2)` in a renderer
boolean independent of GCM init and clears it for other modes; high 32 bits
ignored; leaves all 64 bits of r3 unchanged; no GCM init check, error return
or guest memory access; no RSX backend consumes it) and `cellGcmSys`
`cellGcmSetDisplayBuffer` (RPCS3 error_code setter: u8 id in low 8 bits of r3,
u32 offset/pitch/width/height in low 32 bits of r4-r7; high bits ignored;
id > 7 returns `CELL_GCM_ERROR_FAILURE` `0x802100ff`; after init records the
fields in one of eight internal `CellGcmDisplayInfo` slots, raises the
display-buffer count to at least `id + 1` and returns 0; a valid call before
init fails loudly; no guest-visible display-info array or RSX consumer
exists) and `cellSysutil` `cellVideoOutGetState` (RPCS3/PSL1GHT getter:
u32 videoOut, u32 deviceIndex, 16-byte `CellVideoOutState *state`; null state
returns `ILLEGAL_PARAMETER` `0x8002b222` first; primary `videoOut=0` has one
device, secondary has zero; out-of-range deviceIndex or secondary returns
`DEVICE_NOT_FOUND` `0x8002b224`; other videoOut returns
`UNSUPPORTED_VIDEO_OUT` `0x8002b225`; primary device 0 writes a modeled
big-endian state (enabled 0, RGB 1, zero reserved, default 720p resolutionId 2,
progressive scanMode 1, conversion 0, default 16:9 aspect 2, zero reserved,
59.94 Hz refreshRates 1) and returns 0 after reporting the recorded
resolutionId and resolved aspect (default 720p 16:9 before a successful
`cellVideoOutConfigure`); unmapped 16-byte output fails loudly; high 32
bits ignored; no video backend) and `cellSysutil` `cellVideoOutGetResolution`
(RPCS3 `_IntGetResolutionInfo` lookup: u32 resolutionId and 4-byte
`CellVideoOutResolution *resolution` in the low 32 bits of r3/r4; null
pointer returns `ILLEGAL_PARAMETER` `0x8002b222` first; known IDs write
big-endian `u16 width`/`u16 height` and return 0 (720=2 -> 1280x720,
1080=1 -> 1920x1080, 480=4 -> 720x480, 576=5 -> 720x576, 0x0a-0x0d, raw
0x64/0x82/0x83/0x92/0xa1, 3D/dualview 0x81/0x88-0x8b/0x91/0x98-0x9b);
unknown IDs return `ILLEGAL_PARAMETER` `0x8002b222` without writing;
unmapped 4-byte output for a known ID fails loudly; high 32 bits ignored; no
video backend) and `cellSysutil` `cellVideoOutGetResolutionAvailability`
(RPCS3 boolean availability: low 32 bits of r3-r6 are videoOut, resolutionId,
aspect and option; high 32 bits and r7 ignored; valid videoOut returns 0/1 in
r3, 1 only for primary output=0 with resolutionId 720 (2) and aspect AUTO (0)
or modeled 16:9 (2); all other resolution IDs/aspects and secondary output=1
return 0; other videoOut returns `UNSUPPORTED_VIDEO_OUT` `0x8002b225`;
option ignored; stereo disabled so 3D/dualview modes stay 0; no guest memory
access; no video backend) and `cellSysutil` `cellVideoOutConfigure`
(RPCS3 error_code config setter: low 32 bits of r3-r6 are videoOut, 16-byte
big-endian CellVideoOutConfiguration pointer, option and waitForEvent; high
bits ignored; null config returns `ILLEGAL_PARAMETER` `0x8002b222` first;
zero pitch `PARAMETER_OUT_OF_RANGE` `0x8002b223`; resolutionId 0x92/0xa1
`ILLEGAL_CONFIGURATION` `0x8002b221`; unknown ID or ID >= 0x81 with stereo
disabled `UNSUPPORTED_DISPLAY_MODE` `0x8002b226`; success records
resolutionId/format/pitch and resolves aspect (4:3 stays 4:3, AUTO/unknown
becomes modeled 16:9), sets `requested_vsync=true`, returns 0 and updates the
resolutionId/aspect `cellVideoOutGetState` reports for primary device 0;
videoOut/option/waitForEvent/format/aspect are not validated and option is
never dereferenced; unmapped 16-byte config fails loudly; no video backend);
see `docs/TECHNICAL_DEBT.md` for the remaining limits.

## Boot preflight output

The preflight and launcher transcripts below are from the earlier
2026-12-18 build. The current build reports the updated execution-backend
wording (SPU interpreter subset and SPURS task execution, cooperative PPU
threads, VMX subset, FP estimates, LV2 semaphores/`sys_spu_initialize`,
`cellSpurs` job-chain/taskset/event-flag/task subset, hidden ANY2ANY NIDs
implemented, `sys_fs` `cellFsStat`/`cellFsOpen`/`cellFsLseek`/`cellFsRead`
minimal VFS with attached-disc `/dev_bdvd` read and descriptor offsets,
`cellSysutilRegisterCallback` with 4 stored callback slots,
`cellVideoOutGetState` with a modeled primary state (default 720p 16:9 before configure),
`cellVideoOutGetResolution` with the RPCS3 resolution table,
`cellVideoOutGetResolutionAvailability` with the RPCS3 boolean availability
rules, minimal `cellGcmSys` `cellGcmInit2_xB70B4AD3` local-memory init,
`cellGcmMapEaIoAddress` page-map recording, `cellGcmGetConfiguration` config
copy, `cellGcmGetControlRegister` control-register address return,
`cellGcmGetLabelAddress` label-slot return, `cellGcmSetFlipMode`
requested-vsync boolean recording, `cellGcmSetDisplayBuffer` display-buffer
slot/count recording, `cellGcmAddressToOffset` local/EA-to-IO offset
translation, `cellSpursJobGuardInitialize` job-guard
validation/initialization, `cellSpursJobGuardReset` job-guard reset,
`cellSpursRunJobChain` job-chain validation/wakeup and
`cellVideoOutConfigure` config validation/recording),
and in the current run `cellSysutil` `cellVideoOutGetResolutionAvailability`
returns 1 at 70,487,443 instructions, `cellGcmSys` `cellGcmSetFlipMode(2)`
records `requested_vsync=true` at 70,487,535 instructions, `cellGcmSys`
`cellGcmSetDisplayBuffer` records display buffer 0 at 70,516,424 instructions,
`cellVideoOutConfigure` is accepted at 70,516,511 instructions,
`cellGcmAddressToOffset` succeeds at 70,575,982 instructions,
`cellSpursJobGuardInitialize` succeeds at 70,639,516 instructions,
`cellSpursJobGuardReset` succeeds at 70,639,533 instructions (restores
`ncount0` from `ncount1` and returns 0), `cellSpursRunJobChain(0x40087a00)`
succeeds at 70,640,213 instructions (validates the job chain and SPURS
pointer, sets `handlerDirty=1` and returns 0 at 70,640,214; no workload
signal bit), and execution stops at PC `0x6fa398` after 70,839,954
instructions with `unmapped memory write at 0xc0f08080` as described above.

Without a disc key (exit 1):

```
PS3 boot preflight: ...\Grand Theft Auto IV (USA) (En,Fr,De,Es,It).iso
  [ok  ] disc image: UDF filesystem, volume "GRAND THEFT AUTO IV", 11287068672 bytes
  [ok  ] PS3_DISC.SFB: magic .SFB, version 0x00010000
  [ok  ] PARAM.SFO: TITLE "Grand Theft Auto IV", TITLE_ID BLUS30127, VERSION 01.01, APP_VER 01.00, PS3_SYSTEM_VER 02.1700, BOOTABLE 1
  [ok  ] disc encryption: sector 0 region table: encrypted sectors [0x69f..0x521840], unencrypted sectors [0x0..0x69f, 0x521840..0x541860]; no disc key supplied (pass --dkey <32 hex digits or key file>): encrypted sectors are read as stored
  [FAIL] RAGE packages: 38 package(s) under PS3_GAME/USRDIR; 0 with a valid RPF table; 38 without: audio.rpf: no RPF2/RPF3 header: 2553856 bytes, first bytes [19 34 22 9e], entropy 7.9974 bits/byte over 65536 bytes; ...; all 38 package(s) start in the encrypted sector range(s) [0x69f..0x521840] listed in sector 0: their contents are encrypted retail disc data, so no plaintext RPF header can exist without the disc key; no disc key supplied (pass --dkey <32 hex digits or key file>): encrypted sectors are read as stored
  [FAIL] EBOOT.BIN: not a PS3 SELF or ELF executable: 18468872 bytes, first bytes [5d 20 2f 86 06 42 0d dc b5 d1 ad 8c 33 5b e0 a6], entropy 7.9998 bits/byte; the file starts at sector 0x517cba, inside the encrypted sector range(s) [0x69f..0x521840] listed in sector 0: this is encrypted retail disc data, not a plaintext header; no disc key supplied (pass --dkey <32 hex digits or key file>): encrypted sectors are read as stored
  [skip] execution backend: not reached: no readable PS3 executable was loaded
RESULT: cannot boot (2 blocker(s))
```

With the disc key `--dkey 80004375BD894862186281CA9305C377` (exit 0):

```
PS3 boot preflight: ...\Grand Theft Auto IV (USA) (En,Fr,De,Es,It).iso
  [ok  ] disc image: UDF filesystem, volume "GRAND THEFT AUTO IV", 11287068672 bytes
  [ok  ] PS3_DISC.SFB: magic .SFB, version 0x00010000
  [ok  ] PARAM.SFO: TITLE "Grand Theft Auto IV", TITLE_ID BLUS30127, VERSION 01.01, APP_VER 01.00, PS3_SYSTEM_VER 02.1700, BOOTABLE 1
  [ok  ] disc encryption: sector 0 region table: encrypted sectors [0x69f..0x521840], unencrypted sectors [0x0..0x69f, 0x521840..0x541860]; disc key supplied: encrypted sectors are decrypted (AES-128-CBC per sector)
  [ok  ] RAGE packages: 38 package(s), all with a valid RPF2/RPF3 table: ...; ps3.rpf: RPF2, 988 entries, 28672-byte TOC at 0x800; TOC decrypted (GTA IV RAGE cipher, tag 0xffffffff); 864 file(s) (179 binary, 685 resource, 174 compressed); ...
  [ok  ] EBOOT.BIN: SELF v2, key revision 0x0001, type APP (4), ELF64 ET_EXEC big-endian PowerPC64 (entry 0x10e6e20, 8 program headers, 32 sections), 8 segments (5 encrypted, 0 zlib-compressed); SELF metadata decrypted (7 section(s), 52 key(s)); 5 encrypted segment(s) decrypted with the built-in APP key revision 0x0001; 0 zlib-compressed segment(s) inflated; ELF payload loaded (0x1b26000 bytes mapped)
  [ok  ] execution backend: ET_EXEC executable: the Cell PPE interpreter (ppc.rs), LV2 syscall subset (lv2.rs) and ELF/SELF loader (exec.rs: plain ELF, plaintext SELF and encrypted SELF segments with the built-in APP key revision 0x0001) are implemented; PS3 ET_EXEC import tables (PT_PROC_PRX_PARAM/libstub), process-entry registers, TLS via sys_initialize_tls and a small PRX import HLE subset (including minimal cellSpurs attribute/initialize calls and all 38 public cellSync exports: Mutex, Barrier, Rwm, Queue and LFQueue, with four hidden _cellSyncLFQueue...2 NIDs named and failing loudly, and blocking waits/waiter callbacks/ANY2ANY low-level push-pop failing loudly) are implemented. Not implemented: the SPURS/SPU runtime and most cellSpurs and other PRX/NID libraries, Altivec/VMX vector instructions (the next unsupported instruction reached is lvx at PC 0xa92244), single-precision FP estimates (fres/frsqrte), SPU emulation and RSX GPU rendering; shaders can be translated to GLSL offline (shaders.rs) but nothing draws them yet
RESULT: preflight passed
```

The RAGE lines are abbreviated here: the tool lists all 38 packages. Without
a key each package fails before any table parse with its size, first bytes and
entropy (7.9966 to 7.9977 bits/byte over 65,536 bytes each);
`ps3-inspect --rpf PS3_GAME/USRDIR/ps3.rpf` without a key fails loudly with
`no RPF2/RPF3 header: 63035392 bytes, first bytes [b6 49 af c9], entropy
7.9973 bits/byte over 65536 bytes` (exit 1).

Range notation: the preflight prints sector ranges as `[start, end)` (end
exclusive), while the sector 0 table's final boundary is the last sector index
(`0x54185f`), so the last unencrypted region is printed as `0x521840..0x541860`.
A sector 0 with a zero region count (plain, decrypted or synthetic image) gives
`[skip] disc encryption`; a non-zero malformed table gives `[FAIL] disc
encryption` with the parse error and counts as a blocker.

## Launcher output with the current build

```
$ playbox-launcher --compile-shaders "<iso>"
Shader compilation failed: unsupported: no RSX shader programs found on this disc: scanned 1 input(s) for CgBinaryProgram profiles 7003/7004 (PS3_GAME/USRDIR/EBOOT.BIN (18468872 bytes, scanned 18468872 bytes): 0 shader(s)); .rpf packages are not scanned (shader precompilation does not read RPF package contents yet)
exit 1

$ playbox-launcher --launch "<iso>"
(preflight: 3 ok, 2 blockers) -> Launch outcome: PreflightBlocked(2)
exit 1

$ playbox-launcher --launch "<iso>" --dkey 80004375BD894862186281CA9305C377
Disc key loaded: encrypted disc sectors will be read decrypted.
Running PS3 boot preflight: <iso>
  [ok  ] disc image: UDF filesystem, volume "GRAND THEFT AUTO IV", 11287068672 bytes
  [ok  ] PS3_DISC.SFB: magic .SFB, version 0x00010000
  [ok  ] PARAM.SFO: TITLE "Grand Theft Auto IV", TITLE_ID BLUS30127, VERSION 01.01, APP_VER 01.00, PS3_SYSTEM_VER 02.1700, BOOTABLE 1
  [ok  ] disc encryption: ...; disc key supplied: encrypted sectors are decrypted (AES-128-CBC per sector)
  [ok  ] RAGE packages: 38 package(s), all with a valid RPF2/RPF3 table: ...; ps3.rpf: RPF2, 988 entries, 28672-byte TOC at 0x800; TOC decrypted (GTA IV RAGE cipher, tag 0xffffffff); 864 file(s) (179 binary, 685 resource, 174 compressed)
  [ok  ] EBOOT.BIN: SELF v2, key revision 0x0001, type APP (4), ELF64 ET_EXEC big-endian PowerPC64 (entry 0x10e6e20, 8 program headers, 32 sections), 8 segments (5 encrypted, 0 zlib-compressed); SELF metadata decrypted (7 section(s), 52 key(s)); 5 encrypted segment(s) decrypted with the built-in APP key revision 0x0001; 0 zlib-compressed segment(s) inflated; ELF payload loaded (0x1b26000 bytes mapped)
  [ok  ] execution backend: ET_EXEC executable: the Cell PPE interpreter (ppc.rs, with integer/FP, word atomics, an AltiVec/VMX vector subset, time base, FP estimates and FP convert/round instructions), cooperative round-robin PPU threads (sysPrxForUser sys_ppu_thread_create/exit, per-thread stack/TLS, blocking semaphore waits and lwmutex waits), the SPU interpreter subset (spu.rs, 96 integer SPU mnemonics, 256 KiB local store, MFC channels and SPURS syscalls; one SPURS task runs at a time), LV2 syscall subset (lv2.rs, including semaphores, sys_spu_initialize, time base and system time) and ELF/SELF loader (exec.rs: plain ELF, plaintext SELF and encrypted SELF segments with the built-in APP key revision 0x0001) are implemented; PS3 ET_EXEC import tables (PT_PROC_PRX_PARAM/libstub), process-entry registers, TLS via sys_initialize_tls and a PRX import HLE subset are implemented (sysPrxForUser lwmutex/time/thread-id/thread-create/thread-exit/atexit handlers, sys_fs cellFsStat, cellFsOpen, cellFsLseek and cellFsRead (minimal VFS: root and mounted device roots, 52-byte CellFsStat; paths below device roots return CELL_ENOENT when no backing file exists; an attached disc image backs /dev_bdvd file stat/open/read and cellFsOpen returns read-only descriptors from 3 with per-descriptor path, size and offset; flags other than CELL_FS_O_RDONLY or non-null arg/size fail loudly; cellFsLseek supports SEEK_SET/SEEK_CUR/SEEK_END and writes the new u64 position, with EFAULT/EBADF/EINVAL errors; cellFsRead reads at the descriptor offset from the attached disc, advances the offset by the bytes read, stops at EOF, validates nread/buf/fd with EFAULT/EBADF errors (invalid nread is left untouched; null buf, bad fd and bad buffer range zero nread) and leaves the offset unchanged), sys_net_initialize_network_ex, cellNetCtlInit/Term/GetState, cellSysmodule load/unload/is-loaded, cellSysutilRegisterCallback (4 callback slots; slot >= 4 returns CELL_SYSUTIL_ERROR_VALUE 0x8002b102; callbacks are stored, not invoked), cellVideoOutSetGamma, cellSpurs attribute/initialize, job-chain attribute/create, taskset create, event-flag initialize/attach/set/wait/try-wait, task LS-pattern, context-size and create-task execution on the SPU interpreter, and all 38 public cellSync exports plus the four hidden _cellSyncLFQueue...2 NIDs with single-thread LFQueue ANY2ANY low-level push/pop; blocking waits and waiter callbacks fail loudly). Not implemented: most sys_fs/filesystem imports and most cellSysutil/other PRX/NID libraries (next cellGcmSys cellGcmInit2_xB70B4AD3 NID 0xb70b4ad3), remaining PPU thread syscalls (join/detach), remaining SPU instructions (FP/vector/decimal), the full SPURS job/scheduling runtime and LV2 event queues, LV2 mutexes, most other cellSpurs and PRX/NID libraries, remaining VMX/PPE instructions, doubleword atomics, RSX GPU rendering, input/audio/storage. With ps3-run --max-steps 100000000, the real EBOOT runs the created SPU task, passes cellSpursEventFlagWait, creates a worker PPU thread, stats, opens, seeks and reads /dev_bdvd/PS3_GAME/USRDIR/common.rpf from the attached disc via sys_fs cellFsStat/cellFsOpen/cellFsLseek/cellFsRead (fd 3), cellSysutilRegisterCallback succeeds, and execution currently stops after 70,486,597 instructions at cellGcmSys cellGcmInit2_xB70B4AD3 (NID 0xb70b4ad3, stub 0xe7664c, HLE PC 0x3f010144). Shaders can be translated to GLSL offline (shaders.rs) but nothing draws them yet
Boot preflight passed; starting game execution.
Executable: SELF-wrapped ELF64 PPC64 ET_EXEC (5 encrypted segment(s) decrypted, 0 zlib-compressed segment(s) inflated)
Execution stopped at the 50000000 instruction limit (PC 0x988c04) without an exit syscall.
Launch outcome: RunLimitReached { steps: 50000000 }
exit 1

$ playbox-launcher --launch "<iso>" --dkey ZZZZ
Cannot launch: disc key is invalid: cannot read disc key file ZZZZ: ...
Launch outcome: InvalidDiscKey("cannot read disc key file ZZZZ: ...")
exit 1

$ playbox-launcher --launch "<iso>" --compile-shaders-on-launch
(shader error) -> Launch stopped: shader compilation did not succeed.
Launch outcome: ShaderCompileFailed
exit 1
```

The launcher uses the 50,000,000-instruction default limit and stops at
`RunLimitReached { steps: 50000000 }` (PC `0x988c04`, exit 1). The
70,839,954-instruction stop (PC `0x6fa398`, `unmapped memory write at
0xc0f08080`) is observed with `ps3-run --max-steps 100000000` (transcript
above).

## Conclusion

1. The disc metadata is readable and valid (GTA IV, BLUS30127, bootable) and
   the image is a retail PS3 disc dump.
2. Its executable and package payloads (`EBOOT.BIN`, all 38 `.rpf` packages,
   `.img`/`.bik` files) lie in the disc's encrypted sector range, and the SELF
   and RAGE layers are encrypted too. The per-disc key is not in the image.
   Rule 4 allows decryption for local use; with the public BLUS30127 disc key
   supplied via `--dkey`, disc sectors decrypt and all 38 `.rpf` packages open
   (RAGE TOC decrypted, compressed files inflate; extracted compressed
   `gta4ps3.png` equals plaintext `ICON0.PNG`), and the `EBOOT.BIN` SELF
   metadata (7 sections, 52 keys) and 5 encrypted segments decrypt with the
   built-in public APP loader key revision `0x0001`. The ELF payload loads at
   entry `0x10e6e20` (28,467,200 bytes mapped = `0x1b26000`), the OPD
   descriptor resolves to PC `0x10230` / TOC `0x113b270`, PS3 process entry and
   PT_TLS are set up, and the 15-library/194-import table is bound to HLE
   descriptors. `ps3-boot --dkey` passes preflight (exit 0). With the
   `cellSpurs` set-up HLE, the `cellSync` family, the PS3-sized LV2 user heap,
   VMX/AltiVec code, FP estimates and `sys_spu_initialize`,
   `ps3-run --max-steps 100000000` then reaches 70,839,954 real instructions
   (including `cellSyncMutexInitialize`,
   job-chain and taskset creation, `cellSpursCreateTask` and the first worker
   PPU thread). The SPU task runs on the SPU interpreter, sets event flag
   `0x195b400` and blocks in `WAIT_SIGNAL`, so `cellSpursEventFlagWait`
   passes; `sys_ppu_thread_create` then starts a worker PPU thread that blocks
   and wakes on semaphores, `sys_fs` `cellFsStat`, `cellFsOpen`, `cellFsLseek`
   and `cellFsRead` handle `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` from the
   attached disc (`cellFsOpen` returns fd 3, `cellFsLseek` writes position 0,
   `cellFsRead` reads 20 bytes from the descriptor offset and advances it),
   `cellSysutilRegisterCallback` stores its callback slots,
   `cellGcmInit2_xB70B4AD3` completes the minimal local-memory GCM
   initialization (maps `0x301000` bytes at `0xC0000000`, writes
   `CellGcmContextData` at `0x6E000000`, initializes `CellGcmControl` at
   `0x6E000040`, maps the label page at `0x6E001000` and stores the context
   pointer at `*context`, records `CellGcmConfig`), `cellGcmMapEaIoAddress`
   records the 208 MiB EA/IO page mapping and returns 0,
   `cellGcmGetConfiguration` writes the recorded 24-byte config to the guest
   pointer, `cellGcmGetControlRegister` returns `0x6E000040`,
   `cellGcmGetLabelAddress(0x40)` returns `0x6E001400`, `cellVideoOutGetState`
   writes the modeled 16-byte primary state (default 720p 16:9 before
   configure) and returns 0,
   `cellVideoOutGetResolution` returns 0 after writing the modeled 4-byte
   1280x720 resolution, `cellVideoOutGetResolutionAvailability` returns 1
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
   signal state is registered, so no signal bit is set), and execution stops
   loudly after 70,839,954 instructions at PC `0x6fa398` (`std r7,0(r6)`) with
   `unmapped memory write at 0xc0f08080`: RSX local memory beyond the mapped
   `0x301000`-byte command buffer at `0xC0000000` is not mapped (not a missing
   import), so the rest of the game has not run. The launcher's default
   50,000,000-instruction limit stops with
   `RunLimitReached { steps: 50000000 }` at PC `0x988c04` before that blocker;
   the 70,839,954-instruction stop is observed with `ps3-run --max-steps
   100000000`. No shader blob inside
   the packages is extracted or scanned yet either.
3. Even with a decrypted image, the PS3 port has only an SPU interpreter subset
   (one SPURS task at a time; FP/decimal/remaining vector instructions, SPURS
   wakeup and LV2 event queues are not implemented) and a small PRX/NID HLE
   subset (including the `cellSpurs` set-up/task functions and all 38 public
   `cellSync` exports plus the four hidden `...2` ANY2ANY NIDs; most other
   libraries and the full SPURS runtime are not implemented), no RSX GPU
   backend and no input, audio or storage. A plain ELF or SELF `ET_EXEC`
   `EBOOT.BIN` (including decrypted retail SELF segments) can be loaded and
   simple programs run on the PPE interpreter with the LV2 syscall subset and
   HLE import dispatch, and CgBinaryProgram shaders can be translated to
   GLSL 330 text, but nothing is drawn. Running GTA IV needs those major
   subsystems (full SPU/SPURS runtime, remaining filesystem, the remaining `cellGcmSys` path,
   `cellSysutil` imports/callback delivery, LV2 event queues and remaining thread syscalls, the remaining
   `cellSpurs`/other PRX/NID
   libraries, remaining PPE/VMX instructions and doubleword atomics, RSX);
   it cannot be reached by fixing a bug in this repository.
4. The RPF2/RPF3 parser (`rpf.rs`) now decrypts GTA IV RAGE tables of
   contents, reads uncompressed binary entries and inflates DEFLATE-compressed
   binary entries; on this disc with the disc key it opens all 38 packages and
   extracts files. Still missing: RAGE resource extraction, RPF3 hash-to-name
   lookup, `FileDecryptionTag` archives and scanning package contents for
   shaders. Decrypted files must stay local (rule 4: do not publish them on
   GitHub).
