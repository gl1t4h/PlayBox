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
  over 64 KiB. High-entropy data (later identified as the disc's sector
  encryption; see "Getting GTA IV running" below).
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
    RPF header, 38 without (all high entropy, 7.9966 to 7.9977 bits/byte over
    65,536 bytes each; later identified as the disc's sector encryption, see
    "Getting GTA IV running" below)
  - `[FAIL]` EBOOT.BIN: not a PS3 SELF or ELF executable (high entropy;
    encrypted, see "Getting GTA IV running" below)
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
  high-entropy data inside the disc's encrypted sector range, not plaintext
  SELF/RPF data (corrected 2026-12-18; see "Getting GTA IV running" below).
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

- No real PS3 executable has run (disc `EBOOT.BIN` is inside the encrypted
  disc sector range); the interpreter is tested only with hand-built fixtures.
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

---

## 2026-12-18 — Game execution, LV2 syscall subset, RSX shader translation, signed MSI

Implemented game execution, an LV2 syscall subset and RSX shader translation,
and signed the launcher exe and MSI.

### Added

- `crates/tombox-ps3/src/lv2.rs`: LV2 syscall subset with the syscall number
  in r11, arguments in r3-r10, result in r3 and 32-bit `CELL_E*` error codes:
  1 pid, 3/22/26 process exit, 41 `sys_ppu_thread_exit`, 141/142 sleep,
  144 timezone, 145 current time, 147 timebase frequency (79,800,000), 149
  system time, 348/349 `sys_memory_allocate`/`sys_memory_free` (64 KiB-aligned
  64 MiB heap at `0x2000_0000`), 402 `sys_tty_read`, 403 `sys_tty_write`
  (4 MiB cap). Any other syscall fails loudly with its number and arguments.
- `crates/tombox-ps3/src/exec.rs`: `load_executable`, `run_bytes` and
  `run_disc` load `PS3_GAME/USRDIR/EBOOT.BIN` (plain ELF64 or plaintext SELF,
  `ET_EXEC`, loader limit 64 MiB) and run it on the PPE interpreter with the
  LV2 subset; default limit 50,000,000 instructions; returns `RunReport`
  (executable, steps, pc, stop, tty_output) and `RunStop::Exited(code)` or
  `RunStop::StepLimit`. 8 unit tests.
- `crates/tombox-ps3/src/rsx.rs`: CgBinaryProgram parser (profiles 7003
  vertex and 7004 fragment) and GLSL 330 translator for the documented opcode
  subset; unsupported opcodes and features fail loudly with the opcode name
  and instruction index. Unit tests in the module.
- `crates/tombox-ps3/src/sha256.rs`: zero-dependency FIPS SHA-256 (4 vector
  tests) for the shader cache file names.
- `crates/tombox-ps3/src/test_support.rs`: test-only builders (PPC
  instructions, ELF/SELF, ISO9660 image, SFO/SFB, CgBinaryProgram blobs).
- `crates/tombox-ps3/src/shaders.rs` rewritten: scans `EBOOT.BIN` (≤64 MiB)
  and loose `.vpo .fpo .cgb .sprx .self .elf .bin` files (≤16 MiB each) for
  the big-endian profile magic, translates every shader before writing, then
  writes `<vp|fp>-<sha256>.glsl` (deduped by kind + microcode) and
  `manifest.txt`; no shaders found or any untranslatable shader fails loudly
  and writes nothing; `.rpf` packages are not scanned. 5 unit tests.
- `ppc.rs`: `sc` dispatches to `lv2.rs`; `load_self` and shared `load_parsed`
  use the existing ELF loader; `run()` stops when the guest exits.
  `boot.rs`: execution-backend step is Ok for `ET_EXEC`, Failed for
  `ET_DYN`/PRX or an unreadable EBOOT.BIN.
- Launcher: `LaunchOutcome` adds `ExecutionFailed(String)`, `GameExited { code,
  steps }` and `RunLimitReached { steps }` (and keeps `ShaderCompileFailed`,
  `PreflightBlocked`); `launch_game` runs `run_disc` after a passing preflight
  and logs `[tty]` lines; `--launch` exits with the game exit code (low 8
  bits) on `GameExited`, else 1; the shader step logs counts, notes and the
  manifest path. 10 unit tests (3 new).
- Signing: `installer/playbox-codesign.cer` (public certificate),
  `tools/CertStoreTool.cs`, `tools/create-self-signed-cert.sh`,
  `tools/sign-artifact.sh`, updated `tools/build-launcher-msi.sh` (signs the
  exe before WiX packages it and the MSI after). `installer/notice.rtf`
  updated.

### Commands and results

- `cargo test --release --workspace --locked` → passes; tombox-ps3 83 unit +
  4 integration, tombox-launcher 10 unit.
- `./tools/create-self-signed-cert.sh` → self-signed `CN=PlayBox` RSA-3072
  SHA-256 code-signing certificate (3 years, SHA-1 thumbprint
  `DEC177E31D2FA2CA963E809B420E9711B8EE5317`), public certificate at
  `installer/playbox-codesign.cer` (SHA-256
  `5adb88f10e7e72f37214f03c1fe69832970a98f330d595c2591a0911619d9835`);
  installed with private key in `CurrentUser\My` and trusted in
  `CurrentUser\Root` and `CurrentUser\TrustedPublisher` (the Windows security
  confirmation dialog for the Root add was approved); `status` exits 0.
  PowerShell hangs on this PC, so this bash script plus the C# store helper
  replaced the earlier PowerShell script.
- `./tools/build-launcher-msi.sh` → exit 0;
  `target/release/playbox-launcher.exe` 13,248,152 bytes (SHA-256
  `438ed1ff186a53d59f782a6d368ad8aa3acb6613b7f18a1d37deba7715da202c`) and
  `target/msi/PlayBoxLauncher-0.1.0-x64.msi` 4,571,136 bytes (SHA-256
  `e910638712841c4c2dddad70929f8e09344e336b082258b1f2949f1bad9728d2`); both
  signed with SHA-256 and an RFC 3161 DigiCert timestamp;
  `signtool verify /pa /v` reports 0 errors and 0 warnings for both.
- Silent install of the signed MSI (`INSTALLFOLDER=...\Temp\PlayBoxInstallTest`)
  → exit 0; installed `playbox-launcher.exe --version` = `PlayBox Launcher
  0.1.0`, `signtool verify /pa` passes, Start menu shortcut created. Silent
  uninstall → exit 0; install folder, exe and product registration removed.
  On this PC the Start menu shortcut and `HKCU\Software\PlayBox\Launcher`
  stayed behind because the earlier test install of the old MSI left a stale
  product registration (`HKCU\Software\Microsoft\Installer\Products\2325B32C...`,
  source `C:\Users\shyew\Downloads\`); the uninstall log says "Disallowing
  uninstallation of component: {16FB2749-...} since another client exists".
  The stale key could not be deleted (access denied); the leftover shortcut
  and HKCU key were removed manually.
- Launcher CLI on the GTA IV ISO (new signed build):
  - `--version` → `PlayBox Launcher 0.1.0`, exit 0.
  - `--compile-shaders <iso>` → `Shader compilation failed: unsupported: no
    RSX shader programs found on this disc: scanned 1 input(s) for
    CgBinaryProgram profiles 7003/7004 (PS3_GAME/USRDIR/EBOOT.BIN (18468872
    bytes, scanned 18468872 bytes): 0 shader(s)); .rpf packages are not
    scanned because RPF package parsing is not implemented`, exit 1.
  - `--launch <iso>` → preflight reports 2 blockers (38 RAGE packages,
    EBOOT.BIN encrypted), `Launch outcome: PreflightBlocked(2)`, exit 1.
  - `--launch <iso> --compile-shaders-on-launch` → shader error, `Launch
    stopped: shader compilation did not succeed.`, `Launch outcome:
    ShaderCompileFailed`, exit 1.
- Replaced the `v0.1.0` release asset with the signed MSI and updated the
  release notes (SHA-256
  `e910638712841c4c2dddad70929f8e09344e336b082258b1f2949f1bad9728d2`).

### Follow-up audit fixes (2026-12-18)

- `rsx.rs`: reject non-zero `depth_replace` and `pixel_kill` header flags;
  reject `cond_update` on every vertex instruction; destination precision
  clamp exemptions aligned with RPCS3 (MIN, MAX, FRC, LG2, COS, SIN; FLR is
  clamped); HALF destination clamp uses `_pb_f16_32_clamp` and source
  precision modifiers use `_pb_f16_quantize` / `_pb_precision_clamp`
  (RPCS3-compatible GLSL helpers emitted on demand); all 22 vertex outputs
  `o[0..21]` initialized to `(0, 0, 0, 1)`; removed dead checks (4-bit
  `input_src` range, unreachable dest precision value 5); docs corrected from
  `o[0..22]` to `o[0..21]`. New tests: vertex `cond_update` rejection,
  fragment depth_replace/pixel_kill rejection, precision helper cases,
  vertex output initialization.
- `lv2.rs`: syscall 145 (`sys_time_get_current_time`) returns `CELL_EFAULT`
  for null or unmapped pointers (including a pointer that crosses into an
  unmapped page) instead of a host execution error; 2 new unit tests.
- `tools/create-self-signed-cert.sh`: `install` keeps an already installed and
  trusted `installer/playbox-codesign.cer` (run `remove` first to replace).
  `tools/CertStoreTool.cs`: installing or trusting a certificate removes other
  `CN=PlayBox` certificates with a different thumbprint from
  `CurrentUser\My`, `Root` and `TrustedPublisher`.
- Skipped as not worth the risk now: splitting `rsx.rs`, deduplicating
  launcher test builders, unifying `EBOOT_PATH`/boot classification.
- Commands and results: `cargo test --release --workspace --locked` → passes
  (tombox-ps3 88 unit + 4 integration; tombox-launcher 10 unit);
  `./tools/create-self-signed-cert.sh status` → exit 0;
  `./tools/create-self-signed-cert.sh install` with the existing trusted
  certificate → exit 0, kept the certificate without a Root confirmation
  dialog; `./tools/build-launcher-msi.sh` → exit 0, exe 13,250,200 bytes
  (SHA-256 `e0db8e628534e99979df5449bf09927712dd75a01a6e90d0aeb6c3018456100d`),
  MSI 4,575,232 bytes (SHA-256
  `de4c70d5dd9abaa0fd9ca26b1996e9c2a7a75f0d9db827dae15d890a8462309d`), both
  signed with SHA-256 and an RFC 3161 DigiCert timestamp, `signtool verify
  /pa /v` 0 errors and 0 warnings for both. Replaced the `v0.1.0` release
  asset with the rebuilt signed MSI and updated the release notes.

### Remaining gaps

- No PS3 game has run yet: the test disc's `EBOOT.BIN` and `.rpf` files lie in
  the disc's encrypted sector range (decryption out of scope), so game
  execution and shader translation have synthetic-fixture coverage only. SPUs,
  PRX/NID HLE, RPF parsing, threads/filesystem syscalls and an RSX GPU renderer
  are not implemented; unsupported features fail loudly.
- The self-signed certificate is trusted only on this PC; other PCs show an
  unknown publisher until they trust `installer/playbox-codesign.cer`.
- The GUI window with the new run path was not viewed; headless flows and
  unit tests cover it. Installer wizard pages were not clicked.

---

## Getting GTA IV running — investigation and root cause (2026-12-18)

### What was checked

- Re-ran `playbox-launcher --launch <GTA IV ISO>`: preflight blocks at
  `EBOOT.BIN` and the 38 `.rpf` packages (`PreflightBlocked(2)`, exit 1).
- Recomputed the ISO SHA-256 (53 s):
  `1e49b01a223cfcd22f310b0b7b8b1a1e77ad7c04ceb48beb898ec84a121467b4`,
  identical to the first analysis. Size 11,287,068,672 bytes, 178 files, 33
  directories; title and version match the Redump entry for GTA IV PS3
  BLUS30127 v01.01 (disc 16201) and the IRD database entry (178 files, same
  size). The image is a real retail disc dump, not a synthetic image.
- Read sector 0 of the ISO: bytes `00 00 00 02 00 00 00 00 00 00 00 00 00 00 06
  9f 00 52 18 40 00 54 18 5f`; that is a PS3 disc region table (big-endian)
  with 2 unencrypted regions and boundaries `0x69f`, `0x521840`, `0x54185f`
  (last sector, 5,511,263 of 5,511,264 sectors).
  - `0x0..0x69f` is unencrypted: `PARAM.SFO` (sector 0x2c1), `PS3_DISC.SFB`,
    icons and other metadata are plaintext.
  - `0x69f..0x521840` is encrypted. `EBOOT.BIN` starts at sector `0x517cba`
    (UDF block `0x517b1a`), `audio.rpf` at `0x515710`, `common.rpf` at
    `0x515bef`, `ps3.rpf` at `0x519ff5`; the `.img`/`.bik` files are in the
    same range.
  - `0x521840..0x54185f` is unencrypted: `PS3_UPDATE/PS3UPDAT.PUP` starts at
    sector `0x521840` with plaintext `SCEUF`.
- Sampling the first bytes of files confirms this: metadata files are valid
  (PNG, SFO, SFB, SCEUF) while `EBOOT.BIN`, the `.rpf` files and `.img`/`.bik`
  files are high entropy.
- Public documentation (psdevwiki "Bluray disc", RPCS3 ISO/dkey handling,
  Redump) confirms retail PS3 discs encrypt selected sector ranges with
  AES-128-CBC per sector and a per-disc key that is not stored in the image.
  Retail `EBOOT.BIN` is a SELF container with encrypted segments (needs
  console SELF keys), and PS3 GTA IV `.rpf` archives are RAGE-encrypted (key
  inside the decrypted executable).

### Root cause

The earlier "high-entropy filler" diagnosis was wrong. The data is encrypted
retail disc content; no parser bug causes the boot failure. Writing the game
data needs the per-disc key (not in the image), and then SELF and RAGE
decryption, which the project forbids (CLAUDE.md rule 4: no console-security
circumvention, key extraction or package decryption). In addition, the port
still lacks SPU emulation, PRX/NID system libraries, an RSX GPU backend and
host services; GTA IV cannot run in this emulator yet even with a readable
image.

### Changes

- `disc.rs`: `DiscRegions` parses the sector 0 region table (big-endian count,
  boundaries, encrypted/unencrypted ranges via one `regions()` helper,
  `is_encrypted`, `describe`); `parse_opt` returns `None` for a zero count and
  an error for a non-zero malformed table; `DiscImage::read_raw_sector` reads
  raw sectors; 5 new tests (observed GTA IV table, three-region example,
  count 1 all-unencrypted region, `parse_opt` absent vs invalid, malformed
  tables). The sector 0 fixture is shared through `test_support`.
- `boot.rs`: the preflight now has a `disc encryption` step: `Ok` with the
  encrypted and unencrypted sector ranges (printed `[start, end)`), `Skipped`
  when sector 0 has a zero region count, `Failed` with the parse error when a
  non-zero table is malformed. The `RAGE packages` and `EBOOT.BIN` failures
  say when the files start inside the encrypted range and that decryption is
  out of scope; the "filler" wording is gone. 3 new tests, including
  synthetic-ISO preflights for a valid encrypted table and a malformed table.
- Docs: README, CLAUDE, `docs/GTA_IV_ANALYSIS.md`, `PS3_RESEARCH.md`,
  `COMPATIBILITY.md`, `TECHNICAL_DEBT.md`, `ARCHITECTURE.md`, `DECISIONS.md`
  (PS3-ADR-010) and this log now state the observed root cause instead of
  "filler".

### Commands and results

- `cargo test --release --workspace --locked` → passes (tombox-ps3 96 unit + 4
  integration; tombox-launcher 10 unit).
- `ps3-boot <GTA IV ISO>` → exit 1, 2 blockers; new steps:
  - `[ok  ] disc encryption: sector 0 region table: encrypted sectors [0x69f..0x521840], unencrypted sectors [0x0..0x69f, 0x521840..0x541860]; the per-disc key is not in the image and decryption is out of scope (CLAUDE.md rule 4)`
  - `[FAIL] RAGE packages: 38 package(s) ...; all 38 package(s) start in the encrypted sector range(s) [0x69f..0x521840] listed in sector 0: their contents are encrypted retail disc data, so no plaintext RPF header can exist without decryption; the per-disc key is not in the image and decryption is out of scope (CLAUDE.md rule 4)`
  - `[FAIL] EBOOT.BIN: ... entropy 7.9998 bits/byte; the file starts at sector 0x517cba, inside the encrypted sector range(s) [0x69f..0x521840] listed in sector 0: this is encrypted retail disc data, not a plaintext header; the per-disc key is not in the image and decryption is out of scope (CLAUDE.md rule 4)`
- `playbox-launcher --launch <GTA IV ISO>` → new signed build reports the same
  steps, `Game cannot start: 2 blocker(s).`, `PreflightBlocked(2)`, exit 1.
- `./tools/build-launcher-msi.sh` → exit 0; exe 13,261,976 bytes (SHA-256
  `b26a15be08459747bb08b4fabf821e9c48e85f7f7821b8980b3350a2a40086be`), MSI
  4,579,328 bytes (SHA-256
  `91ec63d964005052583d7c8b7e8e540bba29d4bb7145e168a4ac002780e00101`); both
  verified by `signtool verify /pa /v` with 0 errors and 0 warnings. Replaced
  the `v0.1.0` release asset with the new signed MSI and updated the release
  notes; copied the new signed exe to
  `C:/Users/shyew/Downloads/PlayBox/launcher/playbox-launcher.exe`.

### Remaining hard blockers

- Encrypted retail disc image (disc key not in the image; decryption out of
  scope per rule 4).
- SELF and RAGE encryption layers on top of the disc encryption.
- No SPU emulation, PRX/NID HLE, RSX command stream/GPU backend, threads,
  filesystem, input, audio or storage. GTA IV cannot run until those exist and
  a readable (plaintext) game image is supplied.

---

## 2026-12-19 — RAGE RPF2/RPF3 parser; ISO decryption declined

### Request

- User: "decrypt the iso then build the rpf parser".

### Decryption declined

- No decryption or key handling was added. The ISO is the retail GTA IV PS3
  disc dump analysed above: the game data lies in the encrypted sector range
  `0x69f..0x521840`, the per-disc key is not in the image, retail `EBOOT.BIN`
  is a SELF with encrypted segments and PS3 `.rpf` archives are RAGE-encrypted.
  `CLAUDE.md` rule 4 forbids console-security circumvention, key extraction and
  package decryption. `ps3-boot` still reports 2 blockers on the ISO.

### Changes

- `crates/tombox-ps3/src/rpf.rs` (new): RPF2 (GTA IV) / RPF3 (GTA IV audio)
  parser. Reads the plaintext header (magic, TOC size, entry count, header and
  file decryption tags), table of contents at `0x800`, RPF2 name table or RPF3
  name hashes, directory tree (single tree from root entry 0; cycle, shared
  child, orphan and out-of-range checks), data extent validation against the
  archive size and uncompressed unencrypted binary files. Big-endian (PS3) is
  tried first, little-endian (PC) accepted when big-endian is implausible,
  with a retry in the other order when both header readings are plausible.
  Encrypted TOC, `FileDecryptionTag` non-zero, compressed entries, RAGE
  resource entries, RPF0/1/4+ and malformed data fail loudly. Nothing is
  decrypted or decompressed. Directory nesting is capped at 64 levels; `find`
  walks the tree directly; one range-check helper serves `validate_extents`
  and `read`. `RpfArchive::from_disc` is the single disc loader: 64 KiB
  prefix, re-read up to the TOC end (64 MiB cap), file-encryption-tag refusal,
  truncation checks, parse, extent check against the file size. 17 unit tests.
- `test_support.rs`: synthetic plaintext RPF2 (big-endian and little-endian)
  and RPF3 archive builder.
- `boot.rs`: the `RAGE packages` step now parses each `.rpf` with
  `RpfArchive::from_disc` and reports version, entry count and file counts;
  encrypted or malformed packages show the parse reason. 5 new tests
  (plaintext RPF2 OK, encrypted TOC and `FileDecryptionTag` failures,
  malformed header, 5000-entry TOC re-read, truncated and oversized tables).
- `bin/ps3-inspect.rs`: `--rpf <disc-path>` parses and lists an RPF2/RPF3
  package on a disc image through the same loader; the default-mode check now
  includes `rpf_path.is_none()`, so `--rpf` alone prints no SFO/USRDIR dump.
- `lib.rs`: `rpf` module and re-exports. `shaders.rs`: error text now says
  `.rpf` packages are not scanned yet because shader precompilation does not
  read package contents (not because RPF parsing is missing).
- Docs: README, CLAUDE, `docs/COMPATIBILITY.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/ARCHITECTURE.md`, `docs/PS3_RESEARCH.md`, `docs/GTA_IV_ANALYSIS.md`,
  `docs/DECISIONS.md` (PS3-ADR-011, ADR-007 count, ADR-009 hashes) and this
  log.

### Commands and results

- `cargo test --release --workspace --locked` → passes (tombox-ps3 118 unit + 4
  integration; tombox-launcher 10 unit).
- `ps3-boot <GTA IV ISO>` → exit 1, 2 blockers. RAGE step:
  `[FAIL] RAGE packages: 38 package(s) under PS3_GAME/USRDIR; 0 with a valid
  RPF table; 38 without: audio.rpf: no RPF2/RPF3 header: 2553856 bytes, first
  bytes [19 34 22 9e], entropy 7.9974 bits/byte over 65536 bytes; ...` plus the
  existing encrypted-sector-range note ending `... decryption is out of scope
  (CLAUDE.md rule 4)`.
- `ps3-inspect <GTA IV ISO> --rpf PS3_GAME/USRDIR/ps3.rpf` → exit 1:
  `PS3_GAME/USRDIR/ps3.rpf: no RPF2/RPF3 header: 63035392 bytes, first bytes
  [b6 49 af c9], entropy 7.9973 bits/byte over 65536 bytes`.
- `playbox-launcher --compile-shaders <GTA IV ISO>` → exit 1, message ends
  `.rpf packages are not scanned (shader precompilation does not read RPF
  package contents yet)`.
- `playbox-launcher --launch <GTA IV ISO>` → `Game cannot start: 2 blocker(s).`,
  `Launch outcome: PreflightBlocked(2)`, exit 1.
- `./tools/build-launcher-msi.sh` → exit 0; exe 13,285,528 bytes (SHA-256
  `00271fc3228254277c331c5d4708507723669fbaf3dca4f154df82444ee9f4c8`), MSI
  4,587,520 bytes (SHA-256
  `0dd3f50793ee58af0689882c13446a1259a37101ece7cee0be849b72b59c2564`); both
  verified by `signtool verify /pa /v` with 0 errors and 0 warnings. Replaced
  the `v0.1.0` release asset with the new signed MSI and updated the release
  notes; copied the new signed exe to
  `C:/Users/shyew/Downloads/PlayBox/launcher/playbox-launcher.exe`.

### Audit fixes (review of the first parser commit a0868fa)

- `ps3-inspect.rs`: the default-mode check now includes `rpf_path.is_none()`;
  `--rpf` uses `RpfArchive::from_disc` instead of a duplicated read/parse
  pipeline.
- `rpf.rs`: byte-order detection retries the other order when both header
  readings are plausible and the first table parse fails (test:
  65,536-entry little-endian archive); directory nesting is capped at 64
  levels (test: 63 levels OK, 65 levels rejected); `find` walks the tree
  directly; `checked_data_range` owns the range checks shared by
  `validate_extents` and `read`; `from_disc` is the shared disc loader.
- `boot.rs`: `inspect_rpf` calls `RpfArchive::from_disc`; two new tests cover a
  5000-entry TOC re-read (82,064 bytes > 64 KiB) and truncated (128 KiB) and
  oversized (80 MiB) TOC failures.
- Docs record the unresolved directory `entries_count` mask conflict (30 bits
  in Swage/`rage-rpf`, 28 bits in FusionFix) and that `from_disc` keeps only
  the prefix/TOC buffer for `read`.
- Re-ran after the fixes: `cargo test --release --workspace --locked` passes
  (tombox-ps3 118 unit + 4 integration; tombox-launcher 10); `ps3-boot` exit 1
  with 2 blockers; `ps3-inspect --rpf` exit 1; `playbox-launcher --launch`
  `PreflightBlocked(2)` exit 1; `--compile-shaders` exit 1 with the same
  message; MSI rebuilt, signed and uploaded as listed above.

### Remaining gaps

- The RPF parser is validated with synthetic archives only: the test disc's 38
  packages are inside the encrypted disc sector range and have no plaintext
  RPF header. Decompression, RAGE resource extraction, RPF3 hash-to-name
  lookup and RPF0/RPF1/RPF4+ are not implemented.
- The retail ISO cannot be decrypted under rule 4 (per-disc key not in the
  image; SELF and RAGE encryption on top).
- No PS3 game has run yet: SPU emulation, PRX/NID HLE, RSX command stream/GPU
  backend, threads, filesystem, input, audio and storage are still missing.

### Rule 4 correction: disc and RAGE decryption (2026-12-19)

- The user pointed out that `CLAUDE.md` rule 4 (commit `cce6254`) allows
  decryption: "You are absolutley allowed to decrypt files if needed. Only
  thing is do not give decrypted files to github users (you can give decrypted
  items from the launcher)". The earlier no-decryption reading (PS3-ADR-004,
  -010, -011) was wrong; those ADRs are marked superseded.
- New `crypto.rs` (AES-128/AES-256, CBC, GTA IV RAGE block cipher; FIPS-197 and
  NIST SP 800-38A vectors) and `inflate.rs` (raw DEFLATE + zlib, Adler-32,
  bounded output); `disc.rs` disc-sector decryption on read with a supplied
  16-byte disc key (`DiscKey`, `open_with_key`; AES-128-CBC per 2048-byte
  sector, IV = 12 zero bytes || big-endian LBA, encrypted sectors from the
  sector 0 region table); `rpf.rs` RAGE TOC decryption (16 x AES-256-ECB per
  16-byte block, public GTA IV key, tag `0xffffffff`), root name `/`,
  compressed binary entries inflated (`read`/`read_path` return
  `Result<Vec<u8>>`); `boot.rs` `preflight_with_key` and key-aware messages;
  `ps3-boot --dkey`, `ps3-inspect --dkey/--extract/--rpf-extract`; launcher
  Disc key field, `--launch --dkey`, `InvalidDiscKey`, 11 tests.
- Verified on the real GTA IV disc with the public BLUS30127 disc key
  `80004375BD894862186281CA9305C377`: `ps3-boot --dkey ...` exit 1 with 1
  blocker (RAGE packages Ok: 38/38; `EBOOT.BIN` SELF v2 wrapper parsed,
  ELF64 ET_EXEC entry `0x10e6e20`, 8 segments, 5 encrypted -> "SELF segment
  decryption is not implemented"); without a key exit 1 with 2 blockers.
  `ps3-inspect --rpf ps3.rpf` lists 864 files (988 entries, TOC decrypted);
  extracted compressed `data/gta4ps3.png` (9267 -> 9415 bytes) equals plaintext
  `PS3_GAME/ICON0.PNG` byte for byte (checked with `cmp`; outputs only in
  `/tmp`, removed). `common.rpf` 461 files/333 compressed, `audio.rpf` 10
  files, 35 `ps3/audio/sfx/*.rpf` RPF3 packages; resource entries fail loudly.
- SELF segment decryption is not implemented (needs loader keys), so the game
  still cannot boot. Decrypted files are never written into the repository.
- Checks: `cargo test --release -p tombox-ps3 --locked` (133 unit + 4
  integration) and `-p tombox-launcher` (11) pass; docs updated
  (README, CLAUDE.md, COMPATIBILITY, ARCHITECTURE, TECHNICAL_DEBT, DECISIONS
  ADR-012, GTA_IV_ANALYSIS, PS3_RESEARCH).
- Workspace `cargo test --release --workspace --locked` exit 0; launcher
  headless: `--launch <iso> --dkey <key>` → `PreflightBlocked(1)` exit 1,
  without key → `PreflightBlocked(2)` exit 1, `--dkey ZZZZ` →
  `InvalidDiscKey(...)` exit 1. MSI rebuilt and signed (`signtool verify /pa
  /v`: 0 errors, 0 warnings): exe 13,327,000 bytes SHA-256
  `4b4c0a4569aa8dd7a80e50286c5805cce247447ae5b6e31092419d3bdccca112`, MSI
  4,603,904 bytes SHA-256
  `23837c111e444b834866b01045db70b4b850ba9f7fbd8fd8487f32e3e456f1a5`;
  uploaded to the `v0.1.0` release with updated notes; copied the exe to the
  local launcher folder.

### Review fixes after the decryption pass

- `.gitignore`: ignore `*.dkey`, `*.iso`, `*.rpf`, `*.img`, `*.bik`, `*.pup`,
  `*.pkg`, `decrypted/`, `extracted/` so decrypted game data or key files
  cannot be staged by accident.
- `disc.rs`: `DiscCrypto` keeps the expanded `Aes128` key (no per-sector key
  schedule). `crypto.rs`: `Aes`/`Aes128` derive `Clone`.
- `rpf.rs`: new `RpfArchive::parse_full` (whole archive + extent validation)
  used by `ps3-inspect --rpf-extract`; 256 MiB inflate cap per compressed
  entry; module docs now say retail GTA IV PS3 archives are little-endian
  (observed) and both byte orders are detected.
- `ps3-inspect.rs`: banner says "encrypted sectors are read decrypted"; RPF
  failures with a supplied key add "(a disc key was supplied; it may not match
  this disc)".
- Launcher: Disc key field is masked (`password(true)`) and saved on every
  change; headless `--launch` uses `--dkey`, otherwise the key saved in
  `launcher.conf`.
- Docs corrected from the review: `audio.rpf` sector `0x515710` (not
  `0x515570`), RPF3 packages are little-endian, EBOOT SELF has 0
  zlib-compressed segments (5 encrypted, 3 plain), `preflight_with_key`
  wording, PS3_RESEARCH observed LE/RPF and SELF facts.
- Re-ran `cargo test --release --workspace --locked` (exit 0; tombox-ps3 133
  unit + 4 integration, tombox-launcher 11); `ps3-inspect --rpf` good key exit
  0, wrong key exit 1 with hint, `--rpf-extract` with key wrote 9415 bytes,
  without key exit 1; launcher `--launch --dkey` `PreflightBlocked(1)`,
  without key `PreflightBlocked(2)`; MSI rebuilt/signed and release updated
  again with the hashes above.
