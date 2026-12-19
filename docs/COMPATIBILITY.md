# Compatibility Matrix — PlayStation 3 port

Status of each subsystem. Evidence levels: observed, documented, implemented,
compiles, unit-tested, integration-tested, verified against the target.

## Subsystems

| Subsystem | State | Evidence | Notes |
|---|---|---|---|
| Disc image (UDF 2.50 + metadata partition) | implemented, unit-tested, run on GTA IV disc | observed on test disc | physical + metadata partition maps; ISO9660 fallback |
| PARAM.SFO | implemented, unit-tested, run on GTA IV disc | observed + documented | 12 entries parsed on test disc |
| ELF64 big-endian PPC64 | implemented, unit-tested | documented | header, program headers, section headers; synthetic fixture only |
| SELF wrapper (plaintext headers) | implemented, unit-tested | documented | no decryption or decompression; synthetic fixture only |
| Boot preflight | implemented, run on GTA IV disc | observed | fails loudly; exit code 1 on test disc (2 blockers); parses the sector 0 disc encryption region table and reports a `disc encryption` step (Ok when present, Skipped when absent, Failed with the parse error when malformed); parses each `.rpf` package with the RPF2/RPF3 parser (header, TOC, tree, extents), failing loudly on encrypted or malformed packages; execution backend step is Ok for ET_EXEC, Failed for ET_DYN/PRX or unreadable EBOOT.BIN |
| RAGE RPF2/RPF3 packages (`rpf.rs`) | implemented, unit-tested | documented + community references; synthetic fixtures only | plaintext header (magic, TOC size, entry count, encryption tags), TOC entries, RPF2 name table / RPF3 hashed names, directory tree (one tree from root 0, cycle/overlap checks, depth limit 64), data extent checks against the archive size, read of uncompressed unencrypted binary files; big-endian (PS3) and little-endian (PC) header fields with a retry in the other order when both look plausible; shared `RpfArchive::from_disc` disc loader (64 KiB prefix, re-read up to TOC end, 64 MiB cap, extent check) used by the preflight and `ps3-inspect --rpf`; fails loudly on encrypted TOC or `FileDecryptionTag`, compressed entries, RAGE resource entries, RPF0/1/4+, malformed names/trees/ranges. Test disc `.rpf` files start in the encrypted disc sector range (decryption out of scope), so the parser cannot be validated against it |
| PRX module info / NID tables | not started | documented | |
| ELF64 `ET_EXEC` loader | implemented, unit-tested | documented | maps `PT_LOAD` segments and a 1 MiB stack; `ET_DYN`/PRX rejected |
| Cell PPE interpreter (PPC64 big-endian, integer/FP subset) | implemented, unit-tested, runs small test ELF | documented | unsupported instructions/forms, SPRs, traps, non-default FP rounding for arithmetic and `sc` outside the LV2 subset fail loudly; `sc` dispatches to `lv2.rs`; `stfs` truncates like the ISA; FPSCR exception flags and alignment exceptions not modelled |
| Game execution (`exec.rs`) | implemented, unit-tested on synthetic ISO, ELF and SELF | documented | loads `PS3_GAME/USRDIR/EBOOT.BIN` (plain ELF64 or plaintext SELF, `ET_EXEC`), runs on the PPE interpreter with the LV2 subset; 64 MiB loader limit; 50,000,000-step default limit; stops on exit syscall or step limit; encrypted/compressed SELF, PRX/`ET_DYN`, unknown syscalls fail loudly; one thread |
| Cell SPU | not started | documented | |
| LV2 syscalls | subset implemented, unit-tested | documented + RPCS3 syscall table | syscalls 1, 3, 22, 26, 41, 141, 142, 144, 145, 147, 149, 348, 349, 402, 403 (pid, exit, sleep/time, 64 KiB-aligned 64 MiB heap, TTY); errors as 32-bit `CELL_E*` codes; other syscalls fail loudly; no threads, filesystem, sync, SPU or PRX syscalls |
| cellOS PRX HLE libraries | not started | documented | |
| RSX GPU backend (command stream, drawing) | not started | documented | |
| RSX shader translation (`rsx.rs`) | implemented subset, unit-tested | documented (RPCS3 headers) | CgBinaryProgram 7003 vertex / 7004 fragment to GLSL 330 text; vertex and fragment arithmetic/dot/compare/min/max/logic/SIN/COS/EXP/LOG subset with swizzles, negate, abs, masks, saturate, constants; TEX/TXP/TXD/TXB/TXL, KIL, packs/unpacks, derivatives, flow control, fp16, condition codes, indexed constants fail loudly; output is GLSL text, not compiled or drawn |
| RSX shader precompilation (`shaders.rs`) | implemented, unit-tested | — | scans EBOOT.BIN (≤64 MiB) and loose `.vpo .fpo .cgb .sprx .self .elf .bin` (≤16 MiB each) for profile magic; translates all before writing; writes `vp-<sha256>.glsl` / `fp-<sha256>.glsl` + `manifest.txt`; no shaders or any untranslatable shader → loud error, nothing written; `.rpf` packages not scanned yet (the RPF parser exists in `rpf.rs`, but shader precompilation does not read package contents yet) |
| Windows launcher (`tombox-launcher`) | implemented, unit-tested; headless flows run on the GTA IV ISO; GUI window viewed (layout checked), controls not clicked | observed | saved game folder, `.iso` list, compile-now and compile-on-launch steps; shader step writes GLSL cache; launch runs boot preflight, then runs EBOOT.BIN and reports TTY output, exit code or step limit; 10 unit tests |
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
| Sector 0 disc encryption region table | readable — 2 unencrypted regions (`0x0..0x69f`, `0x521840..0x54185f` inclusive of the last sector; the preflight prints ranges end-exclusive, i.e. `0x521840..0x541860`); game-data range `0x69f..0x521840` is encrypted; per-disc key not in the image |
| `PS3_GAME/USRDIR/EBOOT.BIN` | **not a plaintext SELF or ELF** — starts in the encrypted disc sector range (sector `0x517cba`, entropy 7.9998 bits/byte) |
| 38 `.rpf` packages (3 top-level, 35 under `ps3/audio/sfx/`) | **no plaintext RPF header** — start in the encrypted disc sector range (~7.997 bits/byte) |
| `ps3-inspect --rpf PS3_GAME/USRDIR/ps3.rpf` | fails loudly: `PS3_GAME/USRDIR/ps3.rpf: no RPF2/RPF3 header: 63035392 bytes, first bytes [b6 49 af c9], entropy 7.9973 bits/byte over 65536 bytes`, exit 1 |
| Boot preflight | **cannot boot** — 2 blockers (EBOOT.BIN, RAGE packages); execution backend not reached |
| Launcher `--scan` on the ISO folder | lists the GTA IV ISO, exit 0 |
| Launcher `--compile-shaders` | fails loudly: no RSX shader programs found (scanned `EBOOT.BIN`, 0 shaders; RPF packages not scanned yet), exit 1 |
| Launcher `--launch` | runs preflight, reports 2 blockers, exit 1 (game not started) |
| Launcher `--launch --compile-shaders-on-launch` | stops after the shader error (`ShaderCompileFailed`), preflight not reached, exit 1 |

No PS3 game code has been executed: the disc's `EBOOT.BIN` is inside the retail
disc's encrypted sector range (decryption is out of scope; see
`docs/GTA_IV_ANALYSIS.md`). Game
code execution is covered by synthetic ISO/ELF/SELF tests only (hello program
with TTY output and exit code, plaintext SELF wrapper, memory alloc/free,
unknown syscall, step limit). The GTA IV disc has no real shader blob, so
shader translation is covered by synthetic CgBinaryProgram blobs only. No
frame has been rendered.
