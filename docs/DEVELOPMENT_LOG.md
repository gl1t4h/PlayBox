# Development Log

All times UTC. This log is append-only and records what was actually done, run,
and observed.

---

## 2026-12-18 — Reset Xbox progress; PS3 port foundation; GTA IV disc test

### Reset

- Archived the Xbox progress record and documents under `docs/xbox/`:
  `README.md`, `CLAUDE.md`, `ARCHITECTURE.md`, `COMPATIBILITY.md`,
  `DECISIONS.md`, `DEVELOPMENT_LOG.md`, `FORTNITE_ANALYSIS.md`,
  `TECHNICAL_DEBT.md`, `XBOX_RESEARCH.md`, `ANYPS5_STUDY.md`, `docs/img/`
  (progress map and badges) and `tools/progress/` (generator and data).
- Wrote fresh PS3 documents: `README.md`, `CLAUDE.md`, `docs/ARCHITECTURE.md`,
  `docs/PS3_RESEARCH.md`, `docs/COMPATIBILITY.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/DECISIONS.md`, `docs/DEVELOPMENT_LOG.md`, `docs/GTA_IV_ANALYSIS.md`.
- Xbox-era crates, `analysis/`, `tools/` and `ue/` remain in the tree as legacy
  reference.

### Added `crates/tombox-ps3` (zero dependencies)

- `disc.rs`: UDF 2.50 reader (anchor, volume descriptor sequence, partition
  descriptor, logical volume descriptor, physical and metadata partition maps,
  metadata file File Entry, File Set Descriptor, FIDs, File Entries 261/266,
  short/long allocation descriptors, OSTA names) and ISO9660 fallback
  (primary volume descriptor, directory records, multi-extent merging).
  Bounds-checked reads against the image size.
- `sfo.rs`: `PARAM.SFO` parser (UTF-8 strings, u32 values, raw bytes).
- `elf.rs`: ELF64 big-endian `EM_PPC64` parser (header, program headers,
  section headers, section names).
- `self_file.rs`: PS3 SELF plaintext wrapper parser (SCE header, extended
  header, ELF header, program headers, segment-info table, section headers when
  in range). No decryption or decompression.
- `boot.rs`: fail-loud boot preflight.
- Binaries: `ps3-inspect` and `ps3-boot`.
- Tests: 12 unit tests, including a synthetic ISO9660 image and a synthetic UDF
  image with a metadata partition. All pass.

### Test disc

- Path: `C:\Users\shyew\Downloads\PlayBox\GTAIV\Grand Theft Auto IV (USA) (En,Fr,De,Es,It).iso`
  (the folder was named `SaintRowIII` earlier in the session; the disc is
  GTA IV).
- Size: 11,287,068,672 bytes.
- Filesystem: UDF 2.50 hybrid with ISO9660; volume "GRAND THEFT AUTO IV".
- `PS3_DISC.SFB`: magic `.SFB`, version `0x00010000`.
- `PARAM.SFO`: 12 entries; TITLE "Grand Theft Auto IV", TITLE_ID BLUS30127,
  VERSION 01.01, APP_VER 01.00, PS3_SYSTEM_VER 02.1700, BOOTABLE 1,
  CATEGORY "DG".
- Tree: 33 directories and 178 files (`ps3-inspect --tree --depth 10`).
  `PS3_GAME/USRDIR` holds `EBOOT.BIN` (18,468,872 bytes), `audio.rpf`
  (2,553,856), `common.rpf` (17,192,960), `ps3.rpf` (63,035,392), plus:
  `common/data/cdimages/` (4 `.img`), `ps3/anim/` (3 `.img`), `ps3/audio/sfx/`
  (35 `.rpf`), `ps3/data/cdimages/` (4 `.img`), `ps3/data/maps/` (109 `.img` in
  18 subdirectories), `ps3/models/cdimages/` (5 `.img`), `ps3/movies/` (5
  `.bik`); `PS3_UPDATE/PS3UPDAT.PUP` (268,435,456 bytes, header "SCEUF").
- `EBOOT.BIN`: first bytes `5d 20 2f 86 06 42 0d dc b5 d1 ad 8c 33 5b e0 a6`;
  entropy 7.9998 bits/byte over 1 MiB; no `SCE\0` or `\x7fELF` magic. Not a
  readable PS3 executable.
- All 38 `.rpf` packages (3 top-level: `audio.rpf`, `common.rpf`, `ps3.rpf`;
  35 under `ps3/audio/sfx/`): no RPF magic. Top-level first bytes
  `19 34 22 9e`, `dd 14 c4 d5`, `b6 49 af c9`; entropy about 7.997 bits/byte
  over 64 KiB. High-entropy filler.
- Small files are valid: `ICON0.PNG` and `PIC0.PNG` start with PNG magic;
  `SND0.AT3` starts with `RIFF`/`WAVE`; `PS3UPDAT.PUP` starts with `SCEUF`.

### Commands and results

- `cargo test --release -p tombox-ps3` → 12 passed, 0 failed.
- `cargo build --release -p tombox-ps3` → ok.
- `ps3-inspect <iso> --tree --depth 10` → 33 directories and 178 files
  listed; sizes match the directory records (multi-extent movies merged). An
  earlier `--depth 4` run listed only the top levels.
- `ps3-inspect <iso> --sfo --eboot` → 12 SFO entries printed; EBOOT.BIN
  reported as not a SELF or ELF (entropy 7.9998).
- `ps3-boot <iso>` → exit 1:
  - `[ok]` disc image: UDF, volume "GRAND THEFT AUTO IV", 11,287,068,672 bytes
  - `[ok]` PS3_DISC.SFB: magic .SFB, version 0x00010000
  - `[ok]` PARAM.SFO: TITLE "Grand Theft Auto IV", TITLE_ID BLUS30127, ...
  - `[FAIL]` RAGE packages: 38 packages under PS3_GAME/USRDIR, 0 with a valid
    RPF header, 38 without (all high-entropy filler, 7.9966 to 7.9977
    bits/byte over 65,536 bytes each)
  - `[FAIL]` EBOOT.BIN: not a PS3 SELF or ELF executable (high-entropy filler)
  - `[skip]` execution backend: not reached

### Audit corrections

- The first preflight scanned only the top level of `PS3_GAME/USRDIR` and
  reported 3 `.rpf` packages. The audit found 35 more under `ps3/audio/sfx/`.
  `boot.rs` now walks `PS3_GAME/USRDIR` recursively and reports all 38; all 38
  lack an RPF header. Docs were corrected to match.
- Removed unused parsed fields from the UDF partition-map structs.
- Re-ran `cargo test --release -p tombox-ps3` (12 passed) and `ps3-boot`
  (exit 1, 2 blockers: RAGE packages, EBOOT.BIN).

### Result

- The PS3 port has a working disc/executable inspection foundation and a
  fail-loud boot preflight.
- The provided GTA IV disc cannot boot: its large payload files are
  high-entropy filler, not valid SELF/RPF data.
- Even with a valid disc, the port has no complete execution environment yet
  (see the next entry).

---

## 2026-12-18 — Cell PPE interpreter and first test ELF

### Added

- `crates/tombox-ps3/src/ppc.rs`: Cell PPE interpreter for 64-bit big-endian
  PowerPC. Sparse page-based big-endian memory (4 KiB pages, 256 MiB limit),
  32 GPRs, 32 FPRs, PC, LR, CTR, CR, XER, FPSCR. Integer arithmetic with
  carry/overflow, compares, logical, rotate/shift, branches, CR logical ops,
  big-endian loads/stores, basic floating-point, `mfspr`/`mtspr` for LR/CTR/XER.
- `Ppc64::load_elf`: loads plain ELF64 PPC64 `ET_EXEC` `PT_LOAD` segments,
  maps a 1 MiB stack below `STACK_TOP` (r1 = `STACK_TOP - 16`), sets PC to the
  entry point. Rejects `ET_DYN`/PRX, truncated files, bad segment ranges and
  loads above the memory limit.
- `crates/tombox-ps3/src/bin/ps3-run.rs`: loads a plain ELF and runs it on the
  interpreter, prints the register state, exits non-zero on a fault.
- `crates/tombox-ps3/tests/fixtures/ppc64-sum.elf`: hand-built 324-byte ELF64
  big-endian PPC64 `ET_EXEC` with 17 instructions. It computes 1 + 2 + ... + 10
  (55), stores the sum at `0x10100`, calls a function that returns 7, stores it
  at `0x10108`, then loops at `0x10034`.
- `crates/tombox-ps3/tests/ppc64_elf.rs`: integration tests for the fixture,
  `ET_DYN` rejection and truncated ELF rejection.
- `Error::Execution` for runtime faults (unmapped memory, traps, division by
  zero, invalid forms).

### Fail-loud behavior

- `sc` → unsupported: no LV2 system layer (reports PC, r11, r3).
- Privileged instructions (`mfmsr`, `mtmsr`, `rfi`, TLB ops) → unsupported.
- Atomic reservations (`lwarx`, `stwcx.`, `ldarx`, `stdcx.`), `mftb`, other
  SPRs, `dcbz`, `fres`/`frsqrte`, FP `Rc=1` → unsupported.
- Unsupported opcodes → unsupported with PC, word and opcode.
- Taken traps, division by zero, unmapped reads/writes, invalid update forms →
  execution error with PC.

### Commands and results

- `cargo test --release -p tombox-ps3` → 35 unit tests and 4 integration tests
  pass.
- `ps3-run crates/tombox-ps3/tests/fixtures/ppc64-sum.elf --max-steps 200` →
  exit 0; stopped after 200 instructions at PC `0x10034`; `r3 = 0x37` (55),
  `r4 = 0xb` (11), `r5 = 0xb`, `r6 = 0x10100`, `r7 = 7`, LR `0x10030`.
- `ps3-boot` on the GTA IV ISO still exits 1 with 2 blockers (RAGE packages,
  EBOOT.BIN); the execution-backend message now names the PPE interpreter and
  the missing SPU/LV2/PRX/RSX layers.

### Result

- The PS3 port executes its first PPC64 instructions: the test ELF runs to
  completion on the Cell PPE interpreter.
- No PS3 game code has run. The GTA IV disc still cannot boot, and SPU, LV2,
  PRX/NID and RSX layers are still missing.

---

## 2026-12-18 — PPE interpreter review, fixes and audit

Reviewed `crates/tombox-ps3/src/ppc.rs` against PowerPC ISA 2.02/3.x, LLVM
encodings, QEMU and RPCS3, then ran an independent audit pass.

### Fixed

- Opcode 30 (doubleword rotates): `rldcl`/`rldcr` were unreachable because the
  decoder masked the extended opcode to 3 bits; MD/MDS-form MB/ME fields are
  bit-shuffled (high bit in bit 26); `MASK` returned 0 instead of wrapping when
  MB > ME.
- Word rotates (`rlwinm`, `rlwnm`, `rlwimi`): now use the 64-bit ROTL32
  duplicate-word and `MASK(MB+32, ME+32)` rules, so wrapping masks and
  `rlwimi` high-word handling match the ISA.
- `mullw` now writes the full 64-bit product of the low-order 32 bits.
- Store-with-update forms (`stwu`, `stdu`, ...) allow RA=RS, and FP
  load-with-update forms (`lfsu`, `lfdu`) allow RA=FRT: both are invalid only
  when RA=0. Integer load-with-update forms reject RA=0 or RA=RT.
- `lmw`/`stmw` no longer panic; they fail loudly as unsupported.
- `tw`/`twi` compare the low 32 bits; `td`/`tdi` compare 64 bits.
- `fctiw`/`fctiwz` honor the ISA conversion (`fctiw` uses FPSCR[RN], `fctiwz`
  truncates), saturate to `0x7fff_ffff`/`0x8000_0000`, and map NaN to
  `0x8000_0000`.
- `divd`/`divdu`/`divw`/`divwu` clear OV on valid results with OE=1 and set
  OV/SO on division by zero or signed overflow; `mulh*` reject OE=1.
- `frsp`, `fctiw` and `fcfid` honor FPSCR[RN]. `stfs`/`stfsu` now use the
  Power ISA `SINGLE` storage conversion instead of rounding: truncation
  regardless of FPSCR[RN], denormalization for exponents 874..=896, the
  ISA-defined bit copy for larger magnitudes, and ±0 below the denormal
  range. Arithmetic fails loudly when RN != 0.
- `Memory::write_bytes` checks all pages before writing, so a cross-page
  store that hits an unmapped page cannot leave a partial write behind.
- Added tests for the fixes (51 unit tests, 4 integration tests).

### Commands and results

- `cargo test --release -p tombox-ps3` → 51 unit tests and 4 integration tests
  pass.
- `cargo test --release --workspace --locked` → passes (exit 0).
- `ps3-run crates/tombox-ps3/tests/fixtures/ppc64-sum.elf --max-steps 200` →
  exit 0; PC `0x10034`, `r3 = 0x37` (55), `r7 = 7`, LR `0x10030`.
- `ps3-boot` on the GTA IV ISO → exit 1 with the same 2 blockers (38 invalid
  RPF packages, invalid `EBOOT.BIN`); metadata still valid.

### Remaining gaps

- No real PS3 executable has run (disc `EBOOT.BIN` is filler); the interpreter
  is tested only with hand-built fixtures.
- No SPU emulation, LV2 syscalls, PRX/NID/ET_DYN loading or RSX backend; GTA IV
  still cannot boot.
- FPSCR exception flags/traps, alignment exceptions (unaligned multi-byte
  accesses succeed) and indexed FP loads/stores are not implemented.

---

## 2026-12-18 — PPE interpreter load/store cleanup

Simplified the duplicated load/store handling in `crates/tombox-ps3/src/ppc.rs`
with shared helpers; no behavior change.

### Changed

- Added `ea` (shared RA=0 base rule), `read_gpr`/`write_gpr` (big-endian
  1/2/4/8-byte access with optional sign extension),
  `read_gpr_le`/`write_gpr_le` (byte-reversed access), and update-aware
  `gpr_load`/`gpr_store`/`fp_load`/`fp_store` helpers.
- Indexed X-form loads and stores, D-form loads/stores, and DS-form
  `ld`/`ldu`/`lwa`/`std`/`stdu` now decode to one shared path each. Error
  messages and update-form rules are unchanged.

### Commands and results

- `cargo test --release -p tombox-ps3` → 51 unit tests and 4 integration tests
  pass; `ppc.rs` is 2838 lines, down from 2921.

### Remaining gaps

- Same as before: no real PS3 executable, alignment exceptions not modelled,
  and `ppc.rs` is still one large module.

---

## 2026-12-18 — PlayBox Launcher, shader step hook, MSI release

Added the Windows launcher, the shader precompilation entry point and the MSI
installer, then published release `v0.1.0` on
<https://github.com/gl1t4h/PlayBox/releases/tag/v0.1.0>.

### Added

- `crates/tombox-ps3/src/shaders.rs`: `precompile(iso, cache_dir)` opens the
  disc and fails loudly: RSX shader translation is not implemented (no
  parser, translator or cache writer). 2 unit tests.
- `crates/tombox-launcher`: `playbox-launcher` GUI (eframe 0.38 with glow,
  rfd 0.18 folder dialog) and core library:
  - saves the game folder, selected ISO and "compile shaders on launch" flag
    in `%APPDATA%\PlayBox\launcher.conf`;
  - scans the folder for direct-child `.iso` files;
  - "Compile Shaders Now" (before launch) and "Compile shaders on launch"
    (runs the shader step right before the launch attempt);
  - "Launch Game" runs `tombox_ps3::boot::preflight` and shows the real steps
    and blockers; no false "game started" state;
  - headless flags `--scan`, `--compile-shaders`, `--launch
    [--compile-shaders-on-launch]`, `--version`, `--help`;
  - 7 unit tests.
- `installer/PlayBoxLauncher.wxs` + `installer/notice.rtf`: per-user x64 MSI
  (WiX v6 + `WixToolset.UI.wixext` 6.0.2) using `WixUI_InstallDir`, so the
  installer has a Destination Folder page and a Start menu shortcut.
- `tools/build-launcher-msi.sh`: builds the release exe and the MSI into
  `target/msi/`.
- Workspace `Cargo.toml`: added `crates/tombox-launcher`; stripped debug info
  for the launcher release binary (`debug = false`, `strip = "symbols"`).

### Commands and results

- `cargo check -p tombox-launcher` → passes, no warnings.
- `cargo test -p tombox-launcher -p tombox-ps3` → tombox-launcher 7 passed;
  tombox-ps3 53 unit + 4 integration passed.
- Headless launcher on the GTA IV ISO:
  - `--scan GTAIV` → lists the ISO, exit 0.
  - `--compile-shaders <iso>` → `Shader compilation failed: unsupported: RSX
    shader translation is not implemented...`, exit 1.
  - `--launch <iso>` → prints the preflight (`[ok]` disc/SFB/SFO, `[FAIL]`
    38 RAGE packages, `[FAIL]` EBOOT.BIN, `[skip]` execution backend), outcome
    `PreflightBlocked(2)`, exit 1.
  - `--launch <iso> --compile-shaders-on-launch` → shader error, `Launch
    stopped`, outcome `ShaderCompileFailed`, exit 1.
  - `--launch <missing>` → `InvalidIso`, exit 1.
- `./tools/build-launcher-msi.sh` →
  `target/msi/PlayBoxLauncher-0.1.0-x64.msi` (4,509,696 bytes; exe
  13,094,912 bytes; SHA-256
  `b50d50ff385be779236fa0f118178cb7d099c3880b909460a389ccad0d4fa2cd`).
- MSI silent install to a chosen directory
  (`INSTALLFOLDER=C:\Users\shyew\AppData\Local\Temp\pb\PlayBoxInstallTest`)
  → exit 0; `playbox-launcher.exe` installed there; Start menu shortcut
  `PlayBox\PlayBox Launcher.lnk` and `HKCU\Software\PlayBox\Launcher` created;
  ARP entry `PlayBox Launcher 0.1.0` registered.
- MSI decompile confirms `InstallDirDlg`/`BrowseDlg` dialogs and
  `WIXUI_INSTALLDIR=INSTALLFOLDER`.
- MSI silent uninstall → exit 0; install folder, shortcut, registry key and
  ARP entry removed.
- Release GUI startup smoke test → window `PlayBox Launcher` created (winit
  window class `Window Class`), process stopped cleanly. The release window
  was then viewed: it shows the folder field with Browse/Use Folder, the ISO
  combo, Compile Shaders Now, the compile-on-launch checkbox, Launch Game,
  Clear Log, status and the startup notice.

### Audit follow-up

- Launcher `--launch` always exits 1 because no outcome starts a game yet
  (removed the unused success branch for `ExecutionUnavailable`). `--scan`
  on an empty folder now exits 1 instead of 0.
- Folder/ISO selection moved to `apply_folder_to_config` with 2 new unit
  tests (7 total).
- GUI folder/ISO changes now log save errors through one helper, and the
  window shows "Not applied yet: press Use Folder to scan this path." when the
  typed folder differs from the scanned folder.
- Rebuilt the MSI and replaced the release asset (new SHA-256
  `b50d50ff385be779236fa0f118178cb7d099c3880b909460a389ccad0d4fa2cd`);
  silent install to a chosen directory and uninstall passed again.

### Remaining gaps

- Game execution is not implemented: Launch runs the preflight and reports
  blockers. Shader precompilation fails loudly until the RSX shader
  translator exists. The GUI window was viewed (layout checked); no automated
  test clicks its controls, and the installer wizard pages were not clicked.
- The MSI is unsigned.
