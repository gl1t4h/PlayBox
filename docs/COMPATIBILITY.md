# Compatibility Matrix — PlayStation 3 port

Status of each subsystem. Evidence levels: observed, documented, implemented,
compiles, unit-tested, integration-tested, verified against the target.

## Subsystems

| Subsystem | State | Evidence | Notes |
|---|---|---|---|
| Disc image (UDF 2.50 + metadata partition) | implemented, unit-tested, run on GTA IV disc | observed on test disc | physical + metadata partition maps; ISO9660 fallback |
| Crypto primitives (`crypto.rs`) | implemented, unit-tested | FIPS-197 + NIST SP 800-38A vectors | AES-128 and AES-256 block ciphers, CBC encrypt/decrypt, GTA IV RAGE block cipher (16 chained AES-256-ECB per 16-byte block); zero dependencies |
| Disc-sector decryption (`disc.rs`) | implemented, unit-tested, verified on GTA IV disc | documented (psdevwiki "Bluray disc", RPCS3) + observed | AES-128-CBC per 2048-byte sector, IV = 12 zero bytes || big-endian sector number, per-disc key from `--dkey` (32 hex digits) or a 16-byte/32-hex key file; region table from sector 0 decides which sectors are decrypted; without a key reads are as stored; malformed region table + key fails at open |
| PARAM.SFO | implemented, unit-tested, run on GTA IV disc | observed + documented | 12 entries parsed on test disc |
| ELF64 big-endian PPC64 | implemented, unit-tested | documented | header, program headers, section headers; synthetic fixture only |
| SELF wrapper (`self_file.rs`) | implemented, unit-tested; GTA IV `EBOOT.BIN` wrapper parsed after disc decryption | documented + observed | SCE header, extended header, ELF header, program headers, segment-info table only; encrypted SELF segments and zlib decompression not implemented (fail loudly); tested with synthetic fixture and the real GTA IV wrapper |
| Boot preflight | implemented, run on GTA IV disc with and without a disc key | observed | fails loudly, exit 1; on test disc 2 blockers without a key, 1 blocker with the disc key (`EBOOT.BIN` SELF payload encrypted); `disc encryption` step reports the sector 0 region table and whether a disc key was applied (Ok, Skipped when absent, Failed when malformed); `RAGE packages` step parses every `.rpf` with `RpfArchive::from_disc` (header, TOC + RAGE decryption, tree, extents): 38/38 valid with the key; execution backend step is Ok for ET_EXEC, Failed for ET_DYN/PRX or unreadable EBOOT.BIN |
| RAGE RPF2/RPF3 packages (`rpf.rs`) | implemented, unit-tested, verified on all 38 GTA IV `.rpf` packages | documented + community references; synthetic fixtures + real GTA IV disc | header (magic, TOC size, entry count, encryption tags), TOC entries, RPF2 name table / RPF3 hashed names, directory tree (one tree from root 0, cycle/overlap checks, depth limit 64; root may be named `/`), data extent checks against the archive size; GTA IV RAGE TOC decryption (tag non-zero, public 32-byte GTA IV key, 16 x AES-256-ECB per block); big/little-endian header fields with retry in the other order when both look plausible; compressed binary entries inflated (raw DEFLATE or zlib, exact uncompressed size required); uncompressed binary entries; `ps3-inspect --rpf` lists and `--rpf-extract` writes files; `RpfArchive::from_disc` shared loader (64 KiB prefix, re-read up to TOC end, 64 MiB cap); fails loudly on `FileDecryptionTag` archives, RAGE resource entries, RPF0/1/4+, malformed names/trees/ranges/deflate data. On the GTA IV disc: all 38 packages parse (35 RPF3 audio packages + 3 RPF2: audio.rpf 10 files, common.rpf 461 files, ps3.rpf 864 files); extracted compressed `ps3.rpf:data/gta4ps3.png` equals the disc's plaintext `ICON0.PNG` byte for byte (9415 bytes) |
| PRX module info / NID tables | not started | documented | |
| ELF64 `ET_EXEC` loader | implemented, unit-tested | documented | maps `PT_LOAD` segments and a 1 MiB stack; `ET_DYN`/PRX rejected |
| Cell PPE interpreter (PPC64 big-endian, integer/FP subset) | implemented, unit-tested, runs small test ELF | documented | unsupported instructions/forms, SPRs, traps, non-default FP rounding for arithmetic and `sc` outside the LV2 subset fail loudly; `sc` dispatches to `lv2.rs`; `stfs` truncates like the ISA; FPSCR exception flags and alignment exceptions not modelled |
| Game execution (`exec.rs`) | implemented, unit-tested on synthetic ISO, ELF and SELF | documented | loads `PS3_GAME/USRDIR/EBOOT.BIN` (plain ELF64 or plaintext SELF, `ET_EXEC`), runs on the PPE interpreter with the LV2 subset; 64 MiB loader limit; 50,000,000-step default limit; stops on exit syscall or step limit; encrypted/compressed SELF, PRX/`ET_DYN`, unknown syscalls fail loudly; one thread |
| Cell SPU | not started | documented | |
| LV2 syscalls | subset implemented, unit-tested | documented + RPCS3 syscall table | syscalls 1, 3, 22, 26, 41, 141, 142, 144, 145, 147, 149, 348, 349, 402, 403 (pid, exit, sleep/time, 64 KiB-aligned 64 MiB heap, TTY); errors as 32-bit `CELL_E*` codes; other syscalls fail loudly; no threads, filesystem, sync, SPU or PRX syscalls |
| cellOS PRX HLE libraries | not started | documented | |
| RSX GPU backend (command stream, drawing) | not started | documented | |
| RSX shader translation (`rsx.rs`) | implemented subset, unit-tested | documented (RPCS3 headers) | CgBinaryProgram 7003 vertex / 7004 fragment to GLSL 330 text; vertex and fragment arithmetic/dot/compare/min/max/logic/SIN/COS/EXP/LOG subset with swizzles, negate, abs, masks, saturate, constants; TEX/TXP/TXD/TXB/TXL, KIL, packs/unpacks, derivatives, flow control, fp16, condition codes, indexed constants fail loudly; output is GLSL text, not compiled or drawn |
| RSX shader precompilation (`shaders.rs`) | implemented, unit-tested | — | scans EBOOT.BIN (≤64 MiB) and loose `.vpo .fpo .cgb .sprx .self .elf .bin` (≤16 MiB each) for profile magic; translates all before writing; writes `vp-<sha256>.glsl` / `fp-<sha256>.glsl` + `manifest.txt`; no shaders or any untranslatable shader → loud error, nothing written; `.rpf` packages not scanned yet (the RPF parser now reads files, but shader precompilation does not read package contents yet) |
| Windows launcher (`tombox-launcher`) | implemented, unit-tested; headless flows run on the GTA IV ISO; GUI window viewed (layout checked), controls not clicked; Disc key field added (not clicked) | observed | saved game folder, `.iso` list, optional Disc key field (32 hex digits or key file, saved in local `launcher.conf`), `--dkey` flag for `--launch`, compile-now and compile-on-launch steps; shader step writes GLSL cache; launch runs boot preflight with the key, then runs EBOOT.BIN and reports TTY output, exit code or step limit; invalid key → `InvalidDiscKey`; 11 unit tests |
| MSI installer (WiX v6, per-user x64) | built and signed; silent install to a chosen directory and uninstall tested | observed | `WixUI_InstallDir` page lets the user choose the install folder; Start menu shortcut; exe and MSI signed with self-signed `CN=PlayBox` cert (SHA-256 + RFC 3161 timestamp), `signtool verify /pa` passes on this PC where the cert is trusted; other PCs show an unknown publisher until they trust `installer/playbox-codesign.cer` |
| Audio | not started | | |
| Input | not started | | |
| Save data / storage | not started | | |

## First test title: Grand Theft Auto IV (USA), BLUS30127

| Check | Result |
|---|---|
| Disc image opens | yes — UDF, volume "GRAND THEFT AUTO IV", 11,287,068,672 bytes |
| `PS3_DISC.SFB` | valid — magic `.SFB`, version `0x00010000` |
| `PARAM.SFO` | valid — TITLE "Grand Theft Auto IV", TITLE_ID BLUS30127, VERSION 01.01, APP_VER 01.00, PS3_SYSTEM_VER 02.1700, BOOTABLE 1 |
| Sector 0 disc encryption region table | readable — 2 unencrypted regions (`0x0..0x69f`, `0x521840..0x54185f` inclusive of the last sector; the preflight prints ranges end-exclusive, i.e. `0x521840..0x541860`); game-data range `0x69f..0x521840` is encrypted; per-disc key not in the image (public BLUS30127 disc key `80004375BD894862186281CA9305C377` supplied via `--dkey`) |
| Decrypted headers (with the disc key) | `audio.rpf`, `common.rpf`, `ps3.rpf` start with `RPF2`, little-endian fields, TOC encryption tag `0xffffffff`; `EBOOT.BIN` starts with `SCE\0` (SELF v2, key revision 0x0001) |
| `PS3_GAME/USRDIR/EBOOT.BIN` without key | **not a plaintext SELF or ELF** — starts in the encrypted disc sector range (sector `0x517cba`, entropy 7.9998 bits/byte) |
| `PS3_GAME/USRDIR/EBOOT.BIN` with key | **SELF wrapper parsed**: SELF v2, ELF64 `ET_EXEC` big-endian PowerPC64, entry `0x10e6e20`, 8 program headers, 8 segments (5 encrypted, 0 zlib-compressed); payload encrypted (SELF segment decryption not implemented) |
| 38 `.rpf` packages (3 top-level, 35 under `ps3/audio/sfx/`) without key | **no plaintext RPF header** — start in the encrypted disc sector range (~7.997 bits/byte) |
| 38 `.rpf` packages with key | **all 38 parse**: 3 RPF2 (`audio.rpf` 12 entries/10 files, `common.rpf` 477/461 with 333 compressed, `ps3.rpf` 988/864) and 35 RPF3 audio packages (hashed names); TOCs decrypted with the GTA IV RAGE cipher |
| Extracted RPF files with key | compressed `ps3.rpf:data/gta4ps3.png` (9267 bytes on disk → 9415 bytes) equals plaintext `PS3_GAME/ICON0.PNG` byte for byte; compressed `data/effects/gtarainemitter.xml` is valid XML; `common.rpf:data/animgrp.dat` text; `audio.rpf:config/driversettings.xml` valid XML; `ps3.rpf:data/effects/gta_core.cpfl` (resource) fails loudly as not extracted yet |
| `ps3-inspect --rpf PS3_GAME/USRDIR/ps3.rpf` without key | fails loudly: `PS3_GAME/USRDIR/ps3.rpf: no RPF2/RPF3 header: 63035392 bytes, first bytes [b6 49 af c9], entropy 7.9973 bits/byte over 65536 bytes`, exit 1 |
| `ps3-inspect --dkey ... --rpf PS3_GAME/USRDIR/ps3.rpf` | exit 0: `RPF2, 988 entries, 28672-byte TOC at 0x800; TOC decrypted (GTA IV RAGE cipher, tag 0xffffffff)`, 864 files listed |
| Boot preflight without key | **cannot boot** — 2 blockers (EBOOT.BIN, RAGE packages); execution backend not reached |
| Boot preflight with the disc key | **cannot boot** — 1 blocker: `EBOOT.BIN` SELF payload encrypted (SELF segment decryption not implemented); RAGE packages step Ok (38/38) |
| Launcher `--scan` on the ISO folder | lists the GTA IV ISO, exit 0 |
| Launcher `--compile-shaders` | fails loudly: no RSX shader programs found (scanned `EBOOT.BIN`, 0 shaders; RPF packages not scanned yet), exit 1 |
| Launcher `--launch` without key | runs preflight, reports 2 blockers (`PreflightBlocked(2)`), exit 1 (game not started) |
| Launcher `--launch --compile-shaders-on-launch` | stops after the shader error (`ShaderCompileFailed`), preflight not reached, exit 1 |

No PS3 game code has been executed: with the disc key the `EBOOT.BIN` SELF
wrapper is readable, but its segment payloads are still encrypted (SELF
segment decryption is not implemented), so the ELF payload cannot be loaded;
see `docs/GTA_IV_ANALYSIS.md`. Game code execution is covered by synthetic
ISO/ELF/SELF tests only (hello program with TTY output and exit code, plaintext
SELF wrapper, memory alloc/free, unknown syscall, step limit). No real shader
blob has been extracted yet, so shader translation is covered by synthetic
CgBinaryProgram blobs only. No frame has been rendered.
