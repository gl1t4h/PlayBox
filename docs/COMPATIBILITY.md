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
| Boot preflight | implemented, run on GTA IV disc | observed | fails loudly; exit code 1 on test disc |
| RAGE RPF2/RPF3 packages | not started | documented | test disc payloads are filler, cannot validate |
| PRX module info / NID tables | not started | documented | |
| ELF64 `ET_EXEC` loader | implemented, unit-tested | documented | maps `PT_LOAD` segments and a 1 MiB stack; `ET_DYN`/PRX rejected |
| Cell PPE interpreter (PPC64 big-endian, integer/FP subset) | implemented, unit-tested, runs small test ELF | documented | unsupported instructions/forms, SPRs, traps, non-default FP rounding for arithmetic and `sc` fail loudly; `stfs` truncates like the ISA; FPSCR exception flags and alignment exceptions not modelled |
| Cell SPU | not started | documented | |
| LV2 syscalls | not started | documented | |
| cellOS PRX HLE libraries | not started | documented | |
| RSX GPU backend | not started | documented | |
| RSX shader translation | not started | documented | |
| RSX shader precompilation (`tombox_ps3::shaders`) | fails loudly | — | no shader parser, translator or cache writer; validates the disc, then reports the missing feature |
| Windows launcher (`tombox-launcher`) | implemented, unit-tested; headless flows run on the GTA IV ISO; GUI window viewed (layout checked), controls not clicked | observed | saved game folder, `.iso` list, compile-now and compile-on-launch steps; launch runs the boot preflight |
| MSI installer (WiX v6, per-user x64) | built; silent install to a chosen directory and uninstall tested | observed | `WixUI_InstallDir` page lets the user choose the install folder; Start menu shortcut; unsigned |
| Audio | not started | | |
| Input | not started | | |
| Save data / storage | not started | | |

## First test title: Grand Theft Auto IV (USA), BLUS30127

| Check | Result |
|---|---|
| Disc image opens | yes — UDF, volume "GRAND THEFT AUTO IV", 11,287,068,672 bytes |
| `PS3_DISC.SFB` | valid — magic `.SFB`, version `0x00010000` |
| `PARAM.SFO` | valid — TITLE "Grand Theft Auto IV", TITLE_ID BLUS30127, VERSION 01.01, APP_VER 01.00, PS3_SYSTEM_VER 02.1700, BOOTABLE 1 |
| `PS3_GAME/USRDIR/EBOOT.BIN` | **not a SELF or ELF** — high-entropy filler (7.9998 bits/byte) |
| 38 `.rpf` packages (3 top-level, 35 under `ps3/audio/sfx/`) | **no RPF header** — high-entropy filler (~7.997 bits/byte) |
| Boot preflight | **cannot boot** — 2 blockers (EBOOT.BIN, RAGE packages); execution backend not reached |
| Launcher `--scan` on the ISO folder | lists the GTA IV ISO, exit 0 |
| Launcher `--compile-shaders` | fails loudly: RSX shader translation is not implemented, exit 1 |
| Launcher `--launch` | runs preflight, reports 2 blockers, exit 1 (game not started) |
| Launcher `--launch --compile-shaders-on-launch` | stops after the shader error, preflight not reached, exit 1 |

No PS3 game code has been executed (the disc's `EBOOT.BIN` is filler). The PPE interpreter has executed only the small test ELF. No frame has been rendered.
