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
encrypted with the per-disc key and a sector-number IV; the key comes from
the disc's hidden area (IRD file / `.dkey`), is not in the image and is not
recoverable from the image. Files inside the encrypted range therefore look
random. Nested formats add their own layers: retail `EBOOT.BIN` is a SELF
container whose segments are encrypted with console SELF keys, and PS3 GTA IV
`.rpf` archives are RAGE-encrypted (the key is in the game executable).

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

## Boot preflight output

```
PS3 boot preflight: ...\Grand Theft Auto IV (USA) (En,Fr,De,Es,It).iso
  [ok  ] disc image: UDF filesystem, volume "GRAND THEFT AUTO IV", 11287068672 bytes
  [ok  ] PS3_DISC.SFB: magic .SFB, version 0x00010000
  [ok  ] PARAM.SFO: TITLE "Grand Theft Auto IV", TITLE_ID BLUS30127, VERSION 01.01, APP_VER 01.00, PS3_SYSTEM_VER 02.1700, BOOTABLE 1
  [ok  ] disc encryption: sector 0 region table: encrypted sectors [0x69f..0x521840], unencrypted sectors [0x0..0x69f, 0x521840..0x541860]; the per-disc key is not in the image and decryption is out of scope (CLAUDE.md rule 4)
  [FAIL] RAGE packages: 38 package(s) under PS3_GAME/USRDIR; 0 with a valid RPF table; 38 without: audio.rpf: no RPF2/RPF3 header: 2553856 bytes, first bytes [19 34 22 9e], entropy 7.9974 bits/byte over 65536 bytes; ...; all 38 package(s) start in the encrypted sector range(s) [0x69f..0x521840] listed in sector 0: their contents are encrypted retail disc data, so no plaintext RPF header can exist without decryption; the per-disc key is not in the image and decryption is out of scope (CLAUDE.md rule 4)
  [FAIL] EBOOT.BIN: not a PS3 SELF or ELF executable: 18468872 bytes, first bytes [5d 20 2f 86 06 42 0d dc b5 d1 ad 8c 33 5b e0 a6], entropy 7.9998 bits/byte; the file starts at sector 0x517cba, inside the encrypted sector range(s) [0x69f..0x521840] listed in sector 0: this is encrypted retail disc data, not a plaintext header; the per-disc key is not in the image and decryption is out of scope (CLAUDE.md rule 4)
  [skip] execution backend: not reached: no readable PS3 executable was loaded
RESULT: cannot boot (2 blocker(s))
```

The RAGE line is abbreviated here: the tool lists all 38 packages with size,
first bytes and entropy (7.9966 to 7.9977 bits/byte over 65,536 bytes each).
The step now uses the RPF2/RPF3 parser (`rpf.rs`); none of the 38 packages has
an RPF header in the clear, so each fails before any table parse.
`ps3-inspect --rpf PS3_GAME/USRDIR/ps3.rpf` fails loudly with
`no RPF2/RPF3 header: 63035392 bytes, first bytes [b6 49 af c9], entropy
7.9973 bits/byte over 65536 bytes` (exit 1). The parser is validated with
synthetic RPF2/RPF3 archives only, not with this disc.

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

$ playbox-launcher --launch "<iso>" --compile-shaders-on-launch
(shader error) -> Launch stopped: shader compilation did not succeed.
Launch outcome: ShaderCompileFailed
exit 1
```

## Conclusion

1. The disc metadata is readable and valid (GTA IV, BLUS30127, bootable) and
   the image is a retail PS3 disc dump.
2. Its executable and package payloads (`EBOOT.BIN`, all 38 `.rpf` packages,
   `.img`/`.bik` files) lie in the disc's encrypted sector range, and the SELF
   and RAGE layers are encrypted too. The per-disc key is not in the image;
   decryption is out of scope for this project (no console-security
   circumvention or package decryption, `CLAUDE.md` rule 4). The game cannot
   be loaded or executed from this image, and it has no readable shader blob.
3. Even with a decrypted image, the PS3 port has no Cell SPU emulation, no
   PRX/NID system-library layer, no RSX GPU backend and no input, audio or
   storage. A plain ELF or plaintext SELF `ET_EXEC` `EBOOT.BIN` can run on the
   PPE interpreter with the LV2 syscall subset, and CgBinaryProgram shaders can
   be translated to GLSL 330 text, but nothing is drawn. Running GTA IV needs
   those major subsystems plus a readable (plaintext) disc image; it cannot be
   reached by fixing a bug in this repository.
4. The RPF2/RPF3 parser (`rpf.rs`) reads plaintext archives only and does not
   decrypt. On this disc it can only report that the 38 packages have no
   readable RPF header; it cannot open them.
