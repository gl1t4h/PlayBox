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

| File | First bytes | Entropy | Result |
|---|---|---|---|
| `EBOOT.BIN` | `5d 20 2f 86 06 42 0d dc b5 d1 ad 8c 33 5b e0 a6` | 7.9998 bits/byte (1 MiB) | not a SELF (`SCE\0`) or ELF (`\x7fELF`); high-entropy filler |
| `audio.rpf` | `19 34 22 9e` | 7.9974 bits/byte (64 KiB) | no RPF header; high-entropy filler |
| `common.rpf` | `dd 14 c4 d5` | 7.9970 bits/byte (64 KiB) | no RPF header; high-entropy filler |
| `ps3.rpf` | `b6 49 af c9` | 7.9973 bits/byte (64 KiB) | no RPF header; high-entropy filler |

All 38 `.rpf` files (3 top-level plus 35 under `ps3/audio/sfx/`) were checked
and none has an RPF header. The table lists the three top-level packages.

Small metadata files are valid: `ICON0.PNG` and `PIC0.PNG` start with the PNG
signature; `SND0.AT3` starts with `RIFF`/`WAVE`; `PS3UPDAT.PUP` starts with
`SCEUF`.

## Boot preflight output

```
PS3 boot preflight: ...\Grand Theft Auto IV (USA) (En,Fr,De,Es,It).iso
  [ok  ] disc image: UDF filesystem, volume "GRAND THEFT AUTO IV", 11287068672 bytes
  [ok  ] PS3_DISC.SFB: magic .SFB, version 0x00010000
  [ok  ] PARAM.SFO: TITLE "Grand Theft Auto IV", TITLE_ID BLUS30127, VERSION 01.01, APP_VER 01.00, PS3_SYSTEM_VER 02.1700, BOOTABLE 1
  [FAIL] RAGE packages: 38 package(s) under PS3_GAME/USRDIR; 0 with a valid RPF header; 38 without: audio.rpf (...); common.rpf (...); ps3/audio/sfx/ambient_streams.rpf (...); ...; ps3/audio/sfx/vehicles.rpf (...); ps3.rpf (...)
  [FAIL] EBOOT.BIN: not a PS3 SELF or ELF executable: 18468872 bytes, first bytes [5d 20 2f 86 06 42 0d dc b5 d1 ad 8c 33 5b e0 a6], entropy 7.9998 bits/byte (high-entropy filler or encrypted data)
  [skip] execution backend: not reached: no readable PS3 executable was loaded
RESULT: cannot boot (2 blocker(s))
```

The RAGE line is abbreviated here: the tool lists all 38 packages with size,
first bytes and entropy (7.9966 to 7.9977 bits/byte over 65,536 bytes each).

## Launcher output with the current build

```
$ playbox-launcher --compile-shaders "<iso>"
Shader compilation failed: unsupported: no RSX shader programs found on this disc: scanned 1 input(s) for CgBinaryProgram profiles 7003/7004 (PS3_GAME/USRDIR/EBOOT.BIN (18468872 bytes, scanned 18468872 bytes): 0 shader(s)); .rpf packages are not scanned because RPF package parsing is not implemented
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

1. The disc metadata is readable and valid (GTA IV, BLUS30127, bootable).
2. The executable and package payloads are high-entropy filler, not valid SELF
   or RPF data (EBOOT.BIN and all 38 `.rpf` packages). The game cannot be
   loaded or executed from this image, and it has no shader blob to translate.
3. Even with a valid disc, the PS3 port has no Cell SPU emulation, no PRX/NID
   system-library layer and no RSX GPU backend. A plain ELF or plaintext SELF
   `ET_EXEC` `EBOOT.BIN` can run on the PPE interpreter with the LV2 syscall
   subset, and CgBinaryProgram shaders can be translated to GLSL 330 text, but
   nothing is drawn. Those are the next major subsystems.
