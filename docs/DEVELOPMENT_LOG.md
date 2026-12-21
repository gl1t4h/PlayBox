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


### SELF segment decryption and ELF payload loading (2026-12-19)

- `crypto.rs`: added `Aes128::ctr_apply` (AES-128-CTR, 128-bit big-endian
  counter increment after each block, trailing partial block) and
  `Aes256::encrypt_cbc`/`decrypt_cbc`; CBC code shared through helper
  functions. NIST SP 800-38A tests: F.5.1 CTR-AES128 (4 blocks + partial tail
  + round trip) and F.2.5 CBC-AES256 (2 blocks).
- `self_file.rs`: now parses application info (`auth_id`, `vendor_id`,
  `self_type`, `version`, `padding`), fixes section-header parsing to resolve
  SHDR string-table offsets against `header_len` (SELF offset = `header_len +
  ELF offset`; retail EBOOT names are not valid plaintext names and decode
  lossily), and implements SELF decryption:
  - loader key selection: public APP loader ERK/RIV for self type 4 (APP),
    key revision `0x0001` (published constants from RPCS3/scetool/psdevwiki);
    any other self type or key revision fails with an unsupported error;
  - metadata info (`0x20 + metadata_offset`, 64 bytes) decrypted with
    AES-256-CBC; key/IV zero padding checked (non-zero fails loudly);
  - metadata headers (`0x20 + metadata_offset + 0x40`..`header_len`)
    decrypted with AES-128-CTR; parses `MetadataHeader`, `MetadataSection`
    entries and the key/IV table with bounds checks and key/IV index checks;
  - program sections (`section_type == 2`) mapped by `program_idx`; duplicate
    or out-of-range indices fail; `encrypted == 3` AES-128-CTR decrypt,
    `encrypted == 1` plain, other flags fail; `compressed == 2` zlib to
    exactly `p_filesz` (256 MiB cap), `compressed == 1` plain; every
    `PT_LOAD` with `p_filesz > 0` must have a program section;
  - debug SELF (`0x8000`) copies stored segments from the segment-info table
    and inflates zlib when needed;
  - returns `SelfPayload` with metadata, segment bytes, and decrypted/inflated
    counts. No signature/SHA-1/HMAC verification (documented).
- `ppc.rs`: `Ppc64::load_self` parses SELF, decrypts payload and loads via
  new `pub(crate) load_self_payload` (reuses decrypted payload); ET_DYN error
  wording covers non-plain executables.
- `exec.rs`: `load_executable` handles SELF through `SelfFile` +
  `load_self_payload`, reports encrypted/inflated segment counts; new
  `run_disc_with_key(iso, key, max_steps)` (decrypts disc sectors via
  `DiscImage::open_with_key`); `run_disc` calls it with `None`; exported from
  `lib.rs`. Tests: encrypted SELF, encrypted+zlib SELF, and encrypted synthetic
  ISO with encrypted zlib SELF EBOOT read with key (and failure without key).
- `test_support.rs`: `wrap_encrypted_self(elf, compress)` builds a retail-like
  SELF v2 with APP rev 1 app info, encrypted metadata info, AES-128-CTR
  metadata headers/section/keys, and an AES-128-CTR encrypted program section
  (optionally one stored DEFLATE block in a zlib stream).
- `boot.rs`: EBOOT step reads the full file (64 MiB loader limit), parses
  SELF, decrypts/inflates segments, loads the ELF payload via
  `Ppc64::load_self_payload`, reports type/section counts, metadata
  sections/keys, decrypted/inflated segment counts and mapped bytes, fails
  loudly with the real decrypt/load error; ET_DYN payloads decrypt but are not
  loaded; execution backend wording updated. Tests: encrypted+zlib SELF EBOOT
  preflight Ok + loaded; unsupported key revision fails and skips execution
  backend.
- `ps3-inspect --eboot`: reads full EBOOT (64 MiB limit), prints app info,
  section headers, decrypted metadata sections/keys and payload status, exits
  failure on decrypt error. `ps3-run`: accepts SELF files as well as ELF
  (`Ppc64::load_self`).
- Launcher: passes the parsed disc key to `run_disc_with_key`; UI startup
  notice and Disc key label updated. `installer/notice.rtf` and
  `crates/tombox-ps3/Cargo.toml` description updated. Docs updated: README,
  CLAUDE.md, COMPATIBILITY, ARCHITECTURE, TECHNICAL_DEBT, PS3_RESEARCH,
  GTA_IV_ANALYSIS, DECISIONS (PS3-ADR-013, ADR-012 update) and this log.
- Real GTA IV EBOOT observations (extracted locally to temp only, never
  committed): SELF v2, key revision 0x0001, APP (4); 32 section headers parse
  structurally (SHDR names are not valid plaintext names in the retail file
  and decode lossily); metadata decrypted to 7 sections / 52 keys; sections
  0-4 program sections (`encrypted=3`, `compressed=1`; sizes `0x1074c48`,
  `0x11a17c`, 0, 0, 0); section 5 type 3 plain (`program_idx=30`, size
  `0x1bca`); section 6 type 1 plain (0x800-byte section header table); 5
  encrypted segments decrypted, 0 zlib-compressed; ELF payload loaded at
  entry `0x10e6e20` (28,459,008 bytes mapped = `0x1b24000` including the
  1 MiB stack). Entry `0x10e6e20` is a PS3 ELFv1 OPD descriptor in a
  non-executable `PT_LOAD` segment: `{u32 code = 0x10230, u32 TOC =
  0x113b270}`; the loader resolves it to PC `0x10230` and r2 `0x113b270`.
- OPD entry fix and follow-up tests: `Ppc64::load_parsed` resolves a PS3
  ELFv1 OPD entry descriptor (`u32` code, `u32` TOC) when `e_entry` lies in a
  non-executable `PT_LOAD` segment and sets PC/r2; direct entries in
  executable segments keep the old behavior. Fixed unchecked `elf_off + 64`
  in `SelfFile::parse` (now `checked_add`). Added synthetic tests for OPD
  entry resolution (plain ELF and encrypted+zlib SELF), malformed SELF ELF
  offset overflow, invalid metadata section fields (key index, program index,
  encryption/compression flags, missing program section, section-count
  overflow), zlib `p_filesz` mismatch, debug plaintext/compressed payloads
  and SHDR `header_len` base. `test_support.rs` added
  `wrap_compressed_plain_self`.
- Documentation corrected: retail EBOOT SHDR names are stripped/not valid
  plaintext (section header parsing is best-effort; names are decoded
  lossily); the earlier claim that the first instruction was unsupported was
  an entry/OPD bug, not an interpreter gap; docs now state the observed
  38-instruction run and unmapped read at `0x39800000`.

### Commands and results (SELF decryption)

- `cargo test --release --workspace --locked` -> exit 0 (tombox-ps3 148 unit
  + 4 integration; tombox-launcher 11).
- `ps3-boot <GTA IV ISO> --dkey 80004375BD894862186281CA9305C377` -> exit 0,
  `RESULT: preflight passed`; EBOOT step: `SELF metadata decrypted (7
  section(s), 52 key(s)); 5 encrypted segment(s) decrypted with the built-in
  APP key revision 0x0001; 0 zlib-compressed segment(s) inflated; ELF payload
  loaded (0x1b24000 bytes mapped)`; execution backend step Ok. Without the
  key: exit 1, 2 blockers (RAGE packages, EBOOT.BIN), same as before.
- `ps3-inspect <GTA IV ISO> --eboot --dkey ...` -> exit 0; prints 32 section
  headers, `metadata: decrypted, 7 section(s), 52 key(s)`, all 7 sections and
  `payload: decrypted (5 encrypted segment(s) decrypted, 0 zlib-compressed
  segment(s) inflated)`.
- `ps3-run <temp EBOOT> --max-steps 0` -> exit 0, `loaded ...: entry
  0x10230, 28459008 bytes mapped`, 0 instructions, PC `0x10230`, r2
  `0x113b270`.
- `ps3-run <temp EBOOT>` -> exit 1, `execution stopped at PC 0x39800000 after
  38 instruction(s): execution error: unmapped memory read at 0x39800000`.
- `playbox-launcher --launch <GTA IV ISO> --dkey ...` -> preflight passed;
  `Game execution failed: execution error: unmapped memory read at
  0x39800000`; `Launch outcome: ExecutionFailed("execution error: unmapped
  memory read at 0x39800000")`; exit 1. Only 38 real instructions execute;
  MSI/release assets were not rebuilt in this change.

---

## 2026-12-19 — Trace 0x39800000; ET_EXEC PRX imports and minimal startup HLE

### Diagnosis

- Traced the first 38 instructions of the real decrypted GTA IV `EBOOT.BIN`:
  entry OPD `0x10e6e20` -> PC `0x10230` / TOC `0x113b270`; `0x10230` calls
  `0x10350`;   `0x10350` calls import stub `0xe7736c` (return `0x103a8`) with
  the PT_TLS descriptor. The trampoline at `0xe7736c` loads unresolved slot
  `0x1093c08` into r12 (the slot held the stub's own address `0xe7736c`),
  stores r2 at `0x28(r1)`, loads the two words at `0xe7736c` into r0
  (`0x39800000`) and r2 (`0x658c0109`), executes `mtctr r0; bctr`, and fetches
  from unmapped `0x39800000`. The full 38-step trace is recorded in
  `docs/GTA_IV_ANALYSIS.md`. `0x39800000` was the first word (`li r12,0`) of the stub
  code. The slot belongs to `sysPrxForUser` NID `0x744680a2`
  (`sys_initialize_tls`).
- The loader never processed PRX imports. Observed ELF program headers:
  PT_TLS (vaddr `0x1135648`, filesz 8, memsz `0x898`), PT_PROC_PARAM
  (`0x60000001`, magic `0x13bcc5f6`, primary_prio 0x800), PT_PROC_PRX_PARAM
  (`0x60000002`, magic `0x1b434cec`, 15 libstub records, 194 imports).

### Changes

- New `crates/tombox-ps3/src/imports.rs`: `PT_PROC_PRX_PARAM` /
  `sys_proc_prx_param` parser (magic `0x1b434cec`, libstub records, NID and
  stub tables, full bounds/magic/record/pointer validation, stub slot
  mapping), `PrxImport`/`HleImport`, HLE descriptor constants
  (`HLE_DESCRIPTOR_BASE=0x3f000000`, `HLE_CODE_BASE=0x3f010000`, 512-import
  cap), and NID name maps for diagnostics.
- `ppc.rs`: PS3 process-entry setup (stack frame 0x80, `argv[0]`, r3=1,
  r4=argv, r5=envp, r6=0, r7=1, r8-r10 PT_TLS descriptors, r12=0x100000) for
  OS/ABI 102 or SCE/TLS headers; `PT_PROC_PARAM` primary_prio -> LV2 thread
  priority; import binding replaces each stub slot with `{code, toc}` and
  maps HLE pages; `Ppc64::step` intercepts HLE PCs and dispatches handlers;
  unknown import fails loudly with library, NID, name, stub and HLE PC.
  HLE handlers added: `sys_initialize_tls` (TLS at `0x0e000000`, copy PT_TLS
  template, zero BSS tail, r13=`0x0e007000`), `sys_lwmutex_create/lock/
  trylock/unlock/destroy`, `sys_time_get_system_time`,
  `sys_ppu_thread_get_id`, `cellSysmoduleLoadModule/UnloadModule/IsLoaded`,
  `cellVideoOutSetGamma` (validates output and gamma 0.8..1.2).
- `lv2.rs`: syscall 48 `sys_ppu_thread_get_priority` (main thread returns
  `main_thread_priority`, default 1000; other threads `CELL_ESRCH`; null or
  unmapped pointer `CELL_EFAULT`); syscall 352 `sys_memory_get_user_memory_size`
  (total 213 MiB, available minus heap use); `system_time_us` field.
- `elf.rs`: `PT_TLS`, `PT_PROC_PARAM`, `PT_PROC_PRX_PARAM` constants and type
  names. `lib.rs`: `pub mod imports` and module docs.
- `test_support.rs`: `bl_to`, PRX fixture constants and `prx_process_elf`
  (valid PS3 process ELF with PT_TLS, PT_PROC_PARAM, PT_PROC_PRX_PARAM
  libstub, NID/slot tables and real 0x20-byte import trampolines).
- Modules/docs text updated in `ppc.rs`, `exec.rs`, `boot.rs`, launcher UI,
  `installer/notice.rtf`, README, CLAUDE.md, COMPATIBILITY, ARCHITECTURE,
  TECHNICAL_DEBT, PS3_RESEARCH, GTA_IV_ANALYSIS, DECISIONS (PS3-ADR-014) and
  this log. Docs now state mapped bytes 28,467,200 (`0x1b26000`), 3387
  instructions, and the `cellSpurs` failure instead of the 38-instruction
  `0x39800000` fault.

### Commands and results (import binding + HLE)

- `cargo test --release --locked -p tombox-ps3 --lib` -> exit 0, 157 passed
  (was 148; new exec/lv2 tests).
- `ps3-boot <GTA IV ISO> --dkey 80004375BD894862186281CA9305C377` -> exit 0,
  `RESULT: preflight passed`; EBOOT step `ELF payload loaded (0x1b26000 bytes
  mapped)`; execution backend step Ok with updated process/import/HLE wording.
- `ps3-run <temp EBOOT>` -> exit 1, `loaded ...: entry 0x10230, 28467200 bytes
  mapped`; `execution stopped at PC 0x3f01026c after 3387 instruction(s):
  unsupported: PRX import cellSpurs NID 0x95180230 (stub 0xe76f8c) is not
  implemented (HLE dispatch at PC 0x3f01026c)`.
- `playbox-launcher --launch <GTA IV ISO> --dkey ...` -> preflight passed;
  `Game execution failed: unsupported: PRX import cellSpurs NID 0x95180230
  (stub 0xe76f8c) is not implemented (HLE dispatch at PC 0x3f01026c)`;
  `Launch outcome: ExecutionFailed(...)`; exit 1. No unmapped read at
  `0x39800000` any more.
- Real EBOOT temp files and diagnostic examples deleted before finish;
  MSI/release assets were not rebuilt.

### Correctness follow-up (2026-12-19)

- `sys_lwmutex_*` HLE now follows the PS3/RPCS3 single-thread behaviour:
  `create` validates protocol (1/2/4) and recursive (0x10/0x20) attributes and
  sets owner to `0xffffffff` (free); `lock`/`trylock` acquire a free lock,
  recursively increment `recursive_count` only when the recursive attribute
  is set, and return `CELL_EDEADLK` for a non-recursive relock or
  `CELL_EKRESOURCE` at the count limit; `unlock` returns `CELL_EPERM` when the
  caller is not the owner. New PS3 error constants added in `lv2.rs`.
- Validation tightened: `PT_TLS` with `p_filesz > p_memsz` is rejected even
  when `p_memsz == 0`; non-empty `PT_PROC_PARAM` shorter than 0x20 fails;
  PRX NID/stub table pointers must be 4-byte aligned; the full 0x20-byte stub
  range must be mapped; `cellSysmodule*` rejects values above `u16::MAX` instead
  of truncating.
- Docs: top `docs/TECHNICAL_DEBT.md` PRX status updated from "not started";
  slot/trampoline wording corrected (slot holds the stub address; the
  trampoline loads that address and reads code/TOC words at it); full first-38
  trace recorded in `docs/GTA_IV_ANALYSIS.md`; `CLAUDE.md` test count and
  typo fixed.
- Tests: new `hle_lwmutex_trylock_and_attribute_checks`,
  `hle_cell_sysmodule_rejects_non_u16_ids` and malformed-table cases (misaligned
  NID table, PT_TLS memsz 0 with filesz 8, short PT_PROC_PARAM).
  `cargo test --release --locked --workspace` -> exit 0 (tombox-ps3 157 unit +
  4 integration; tombox-launcher 11). Real EBOOT rerun with current code:
  `ps3-run` exit 1, 28,467,200 bytes mapped, 3387 instructions, same
  `cellSpurs` error at PC `0x3f01026c`.

---

## 2026-12-19 — cellSpurs HLE, PS3 user heap and lwarx/stwcx.; real EBOOT to 1,979,835 instructions

### Diagnosis and changes

- Implemented the minimal `cellSpurs` HLE needed after the 3387-instruction
  stop: `_cellSpursAttributeInitialize` (0x9518_0230),
  `cellSpursAttributeSetNamePrefix` (0x0752_9113),
  `cellSpursAttributeSetSpuThreadGroupType` (0xa839_a4d9) and
  `cellSpursInitializeWithAttribute` (0xaa62_69a8). The handlers validate
  pointers/alignment/revision/prefix/group type and fill the guest
  attribute and `CellSpurs` structures (0x200-byte attribute; 0x1000-byte
  `CellSpurs`, 0x2000 for SPURS2 when flag bit 4 is set); they do not create
  SPU threads, LV2 semaphores or event queues. Unmapped pointers fail loudly
  with `Error::Execution`, other bad arguments return `CELL_SPURS_CORE_ERROR_*`.
  `imports.rs` maps all 34 EBOOT `cellSpurs` NIDs to names and exposes the four
  implemented NID constants.
- Real EBOOT then reached `sys_memory_allocate(size=0xd000000 [208 MiB],
  flags=0x400, &out)` at PC `0x10b34`. The old 64 MiB heap returned
  `CELL_ENOMEM`, left the output address 0, and the guest later wrote through
  `r7=0x10` at PC `0x961084` (`unmapped memory write at 0x14`). `lv2.rs` now
  uses PS3/RPCS3 user memory: `HEAP_BASE=0x4000_0000`, 256 MiB virtual 1M-page
  pool, 213 MiB user total; flags 0 or `0x400` = 1 MiB alignment, `0x200` =
  64 KiB alignment, other flags `CELL_EINVAL`; size 0 or misaligned size
  `CELL_EALIGN` (0x8001_0010); over the user limit or pool end `CELL_ENOMEM`;
  bump allocation only, `sys_memory_free` removes the record only. The 208 MiB
  allocation now succeeds at `0x40000000`.
- `ppc.rs` added word atomic reservations `lwarx` and `stwcx.` with a
  single-thread `reservation: Option<u64>`; `stwcx.` stores when the reservation
  matches, sets CR0[EQ] to the result (+SO), and clears the reservation;
  `lwarx` with EH bit fails loudly; `ldarx`/`stdcx.` still fail loudly.
- New tests: `ppc::tests::lwarx_and_stwcx_reserve_and_conditionally_store`,
  `lv2::tests::memory_allocate_honors_flags_alignment_and_user_memory_limit`,
  `exec::tests::hle_cell_spurs_attribute_and_initialize_with_attribute`,
  `exec::tests::hle_cell_spurs_initialize_reports_errors_and_unmapped_pointers`.
  `allocates_and_frees_user_memory` now uses flags `0x200`;
  `unknown_prx_import_fails_loudly` uses NID `0xdead_beef`; unused
  `PRX_OUT_ADDR` now used.
- Docs updated: `CLAUDE.md`, `README.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/PS3_RESEARCH.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/DECISIONS.md` (PS3-ADR-015), this log,
  `boot.rs` preflight text and `installer/notice.rtf`.

### Commands and results

- `cargo build --release --locked --workspace` -> exit 0 (only pre-existing
  legacy-crate warnings; no tombox-ps3 or tombox-launcher warnings).
- `cargo test --release --locked --workspace` -> exit 0: tombox-ps3 161 unit
  tests (was 157) + 4 integration tests; tombox-launcher 11 unit tests.
- Real EBOOT (decrypted local temp file, deleted afterwards):
  - `ps3-run <temp EBOOT> --max-steps 100000000` -> exit 1; `loaded ...:
    entry 0x10230, 28467200 bytes mapped`; `execution stopped at PC 0xb79818
    after 1979835 instruction(s): unsupported: unsupported instruction
    0xed800032 at PC 0xb79818 (primary opcode 59)` (`fmuls f12,f0,f0`).
    (Without `--max-steps` the default 1,000,000-step limit stops earlier.)
  - The trace shows 7 `cellSpurs` HLE calls: instance 1 (attr `0x1918890`,
    `CellSpurs` `0x1939b80`, revision 2, SDK `0x210001`, 5 SPUs, SPU
    priority 200, PPU priority 2016, prefix `0xf11200` size 7, group type
    `0x18`) calls attribute init, set group type, set name prefix and
    initialize; instance 2 (attr `0x1918690`, `CellSpurs` `0x1938b80`, 1 SPU,
    SPU priority 201, PPU priority 2016, prefix `0xf111f0` size 9) calls
    attribute init, set name prefix and initialize. No unimplemented PRX
    import is reached after `cellSpurs`; the stop is the single-precision FP
    interpreter gap.
  - `ps3-boot <GTA IV ISO> --dkey ...` -> exit 0, `RESULT: preflight passed`,
    EBOOT loaded (0x1b26000 bytes mapped), updated execution-backend wording.
  - `playbox-launcher --launch <GTA IV ISO> --dkey ...` -> preflight passed;
    `Game execution failed: unsupported: unsupported instruction 0xed800032 at
    PC 0xb79818 (primary opcode 59)`; `Launch outcome: ExecutionFailed(...)`;
    exit 1.
- Temp debug example and decrypted temp EBOOT removed; MSI/release assets
  were not rebuilt.

### Follow-up (2026-12-19): single-precision FP opcode 59, cellSpurs fixes, next import

- Diagnosed the next stop after the cellSpurs/heap work: `fmuls f12,f0,f0`
  (word `0xed800032`, primary opcode 59) at PC `0xb79818` after 1,979,835
  instructions. Added `Ppc64::op_fps` for opcode-59 single-precision arithmetic
  (`fadds`, `fsubs`, `fmuls`, `fdivs`, `fsqrts`, `fmadds`, `fmsubs`,
  `fnmadds`, `fnmsubs`) with f32 rounding; it requires FPSCR round-to-nearest-
  even like double arithmetic, and `fres`/`frsqrte` plus FP `Rc=1` still fail
  loudly. New `ppc::tests::single_precision_arithmetic_uses_f32_rounding`
  covers the arithmetic, f32-vs-f64 rounding, the observed `fmuls` word,
  non-default round mode failure and `fres` failure.
- Review fixes in the cellSpurs subset: `ppu0`/`ppu1` sentinels are now the
  64-bit value `0x0000_0000_ffff_ffff` (RPCS3 writes `0xffffffffull`), `nSpus`
  is validated as 1..=8 (`CELL_SPURS_CORE_ERROR_INVAL` instead of silent
  truncation), and one attribute validator is shared by all four handlers.
  Tests updated for the sentinel and `nSpus=9`; the unmapped-spurs error test
  sets `nSpus=1`; lwarx test adds EH=1 rejection and reservation clearing on
  failed `stwcx.`.
- `imports.rs`: added `CELL_SYNC` and NID `0xa907_2dee` ->
  `cellSyncMutexInitialize` for diagnostics. Source module docs in `ppc.rs`,
  `exec.rs` and `lv2.rs` updated; `boot.rs` preflight text and
  `docs/DECISIONS.md` PS3-ADR-016 added.

### Commands and results (follow-up)

- `cargo build --release --locked --workspace` -> exit 0 (only pre-existing
  legacy-crate warnings).
- `cargo test --release --locked --workspace` -> exit 0: tombox-ps3 162 unit
  tests + 4 integration tests; tombox-launcher 11 unit tests.
- Real EBOOT: `ps3-run <temp EBOOT> --max-steps 100000000` -> exit 1, 28,467,200
  bytes mapped, `execution stopped at PC 0x3f0102cc after 1981052
  instruction(s): unsupported: PRX import cellSync NID 0xa9072dee
  (cellSyncMutexInitialize) (stub 0xe7726c) is not implemented (HLE dispatch
  at PC 0x3f0102cc)`.
- `ps3-boot <GTA IV ISO> --dkey ...` -> exit 0, `RESULT: preflight passed`,
  updated execution-backend wording. `playbox-launcher --launch <GTA IV ISO>
  --dkey ...` -> preflight passed, `Game execution failed: unsupported: PRX
  import cellSync NID 0xa9072dee (cellSyncMutexInitialize) (stub 0xe7726c) is
  not implemented (HLE dispatch at PC 0x3f0102cc)`, `Launch outcome:
  ExecutionFailed(...)`, exit 1.
- Temp debug example and decrypted temp EBOOT removed; MSI/release assets
  were not rebuilt.

## 2026-12-19 — cellSyncMutexInitialize HLE; real EBOOT to 1,983,320 instructions (VMX lvx stop)

- Implemented the `cellSync` `cellSyncMutexInitialize` PRX import
  (NID `0xa907_2dee`, stub `0xe7726c`, HLE PC `0x3f0102cc`). RPCS3
  `cellSync.h`/`cellSync.cpp` and the ps3ida/psdevwiki NID lists confirm the
  name, the 4-byte 4-byte-aligned `CellSyncMutex` `{rel, acq}` control counter
  and the error codes. The new `ppc.rs` handler returns
  `CELL_SYNC_ERROR_NULL_POINTER` (`0x8041_0111`) for a null pointer,
  `CELL_SYNC_ERROR_ALIGN` (`0x8041_0110`) for a misaligned pointer, fails
  loudly on an unmapped 4-byte range, clears the control word to 0 and returns
  `CELL_OK`. `step_hle_import` dispatches the `cellSync` NID. `imports.rs`
  now maps all 38 `cellSync` export NIDs from the ps3ida `ps3.xml` list to
  names for diagnostics (the EBOOT imports three: `cellSyncMutexInitialize`
  `0xa9072dee`, `cellSyncMutexLock` `0x1bb675c2`, `cellSyncMutexUnlock`
  `0x91f2b7b0`).
- Added `exec::tests::hle_cell_sync_mutex_initialize_clears_counter_and_reports_errors`
  (null, misaligned, aligned clear, unmapped loud error). Module docs in
  `ppc.rs`, `exec.rs` and `imports.rs` updated; `boot.rs` preflight wording,
  `CLAUDE.md`, `README.md`, `docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md`,
  `docs/TECHNICAL_DEBT.md`, `docs/PS3_RESEARCH.md`, `docs/GTA_IV_ANALYSIS.md`,
  `docs/DECISIONS.md` (PS3-ADR-017) and `installer/notice.rtf` updated.
- Real EBOOT trace (temporary helper, deleted afterwards): one
  `cellSyncMutexInitialize` call at step 1,981,052 with `r3=0x19bcf1c`
  (stub `0xe7726c`, HLE PC `0x3f0102cc`; the control word was already 0;
  returned 0). The run then reaches PC `0xa92244` (1,983,320 instructions) and
  stops loudly on the next unsupported instruction: word `0x7c0100ce`
  (primary opcode 31, extended opcode 103 = Altivec/VMX `lvx`, a 16-byte
  vector load from the stack). No further PRX import is reached before this
  VMX gap.

### Commands and results

- `cargo build --release --locked --workspace` -> exit 0 (only pre-existing
  legacy-crate warnings).
- `cargo test --release --locked --workspace` -> exit 0: tombox-ps3 163 unit
  tests + 4 integration tests; tombox-launcher 11 unit tests.
- Real EBOOT: `ps3-run <temp EBOOT> --max-steps 100000000` -> exit 1, 28,467,200
  bytes mapped, `execution stopped at PC 0xa92244 after 1983320
  instruction(s): unsupported: unsupported instruction 0x7c0100ce at PC
  0xa92244 (primary opcode 31, extended opcode 103)`.
- `ps3-boot <GTA IV ISO> --dkey ...` -> exit 0, `RESULT: preflight passed`,
  updated execution-backend wording. `playbox-launcher --launch <GTA IV ISO>
  --dkey ...` -> preflight passed, `Game execution failed: unsupported:
  unsupported instruction 0x7c0100ce at PC 0xa92244 (primary opcode 31,
  extended opcode 103)`, `Launch outcome: ExecutionFailed("unsupported:
  unsupported instruction 0x7c0100ce at PC 0xa92244 (primary opcode 31,
  extended opcode 103)")`, exit 1.
- `git diff --check` -> exit 0. Temp debug example, trace and decrypted temp
  EBOOT removed; MSI/release assets were not rebuilt.

## 2026-12-19 — full cellSync HLE family (38 public exports + hidden ...2 NIDs)

- Implemented all 38 public `cellSync` NIDs in `imports.rs`/`ppc.rs`: Mutex
  (`Initialize`, `Lock`, `TryLock`, `Unlock`), Barrier (`Initialize`,
  `Notify`, `TryNotify`, `Wait`, `TryWait`), Rwm (`Initialize`, `Read`,
  `TryRead`, `Write`, `TryWrite`), Queue (`Initialize`, `Push`, `TryPush`,
  `Pop`, `TryPop`, `Peek`, `TryPeek`, `Size`, `Clear`) and LFQueue
  (`Initialize`, `Clear`, `Size`, `Depth`, `GetDirection`, `GetEntrySize`,
  `GetSignalAddress`, `AttachLv2EventQueue`, `DetachLv2EventQueue`,
  `GetPushPointer`, `CompletePushPointer`, `PushBody`, `GetPopPointer`,
  `CompletePopPointer`, `PopBody`). Added constants/names for the four hidden
  `_cellSyncLFQueue...2` NIDs (`0x6bb4ef9d`, `0x35bbdad2`, `0x46356fe0`,
  `0x7a51deee`), which dispatch to loud `Error::Unsupported`. Semantics follow
  RPCS3 `cellSync.h`/`cellSync.cpp` single-thread model, with LP64 guest
  layouts (Rwm 16 bytes align 16; Queue 32 bytes align 32 with reserved u64)
  and error codes (NULL/ALIGN/INVAL/PERM/BUSY/AGAIN/STAT). Blocking
  waits/notifies that would wait, waiter callbacks, LFQueue ANY2ANY low-level
  push/pop and event-queue attach/detach with `num > 0` fail loudly with
  `Error::Unsupported`; invalid/misaligned/unmapped ranges fail loudly. Fixed
  handshake-array out-of-range panic, and loud errors leave RWM control words
  and LFQueue push2/pop2/push1/pop1 unchanged.
- Added `Lv2::sdk_version` parsed from `PT_PROC_PARAM` `0x0c..0x10` (default
  `-1`); `cellSyncLFQueueInitialize` uses it for the SDK > `0x17ffff` zero-queue
  / `init` gates (fallback `0x460000`).
- Added seven `exec::tests`: `hle_cell_sync_mutex_lock_trylock_unlock_and_errors`,
  `hle_cell_sync_barrier_notify_wait_and_errors`,
  `hle_cell_sync_rwm_read_write_and_errors`,
  `hle_cell_sync_queue_push_pop_peek_and_errors`,
  `hle_cell_sync_lfqueue_initialize_queries_and_errors`,
  `hle_cell_sync_lfqueue_low_level_push_pop_and_errors`,
  `hle_cell_sync_lfqueue_pointer_wrap_and_handshake_errors` (focused run 8/8
  including the existing mutex initialize test). Module docs in `ppc.rs`,
  `exec.rs` and `boot.rs` preflight wording and docs (`CLAUDE.md`, `README.md`,
  `docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/PS3_RESEARCH.md`, `docs/GTA_IV_ANALYSIS.md`, `docs/DECISIONS.md`
  PS3-ADR-018, `installer/notice.rtf`) updated.

### Commands and results

- `cargo test --release --locked -p tombox-ps3 hle_cell_sync` -> exit 0
  (8 passed).
- `cargo build --release --locked --workspace` -> exit 0 (pre-existing legacy
  crate warnings only).
- `cargo test --release --locked --workspace` -> exit 0: tombox-ps3 170 unit
  tests + 4 integration tests; tombox-launcher 11 unit tests.
- Real EBOOT: `ps3-run <temp EBOOT> --max-steps 100000000` -> exit 1,
  28,467,200 bytes mapped, entry `0x10230`, `execution stopped at PC 0xa92244
  after 1983320 instruction(s): unsupported: unsupported instruction
  0x7c0100ce at PC 0xa92244 (primary opcode 31, extended opcode 103)`;
  only `cellSyncMutexInitialize` is reached before the VMX gap.
- `ps3-boot <GTA IV ISO> --dkey ...` -> exit 0, `RESULT: preflight passed`
  with the updated execution-backend wording. `playbox-launcher --launch
  <GTA IV ISO> --dkey ...` -> preflight passed, same `Game execution failed`
  VMX `lvx` message and `ExecutionFailed(...)`, exit 1.
- `git diff --check` -> exit 0. Temp EBOOT and logs removed; MSI/release
  assets were not rebuilt.

## 2026-12-20 — ANY2ANY algorithm, VMX subset, LV2 semaphores, SPURS/startup HLE, real EBOOT to SPURS event wait

- Implemented the hidden ANY2ANY LFQueue helpers in `ppc.rs`
  (`_cellSyncLFQueueGetPushPointer2`, `CompletePushPointer2`,
  `GetPopPointer2`, `CompletePopPointer2`) with a reserve/complete algorithm
  modelled on RPCS3/libsre queue layout (in-flight counters, pointer packs,
  waiter checks); `PushBody`/`PopBody` work through them and fail loudly only
  when they would block. Added `exec.rs` tests covering round-trips, full/empty
  try paths, wrap, and hidden `...2` NIDs on non-ANY2ANY queues.
- Extended the PPE interpreter (`ppc.rs`): 128-bit big-endian VMX vector
  registers and subset (`lvx`/`lvxl`/`stvx`/`stvxl`, `lvsl`/`lvsr`, element
  loads/stores, wrapping/saturating integer add/sub with VSCR[SAT], logical,
  pack/merge/splat, min/max, rotate/shift, multiply, compares with CR6 dot
  record, `vperm`/`vsel`/`vsldoi`, vector FP add/sub/max/min/compare,
  `vmaddfp`/`vnmsubfp`, `mfvscr`/`mtvscr`; vector estimates fail loudly),
  `mftb` TB/TBU, VRSAVE, `fctid`/`fctidz`, `frin`/`frip`/`friz`/`frim` and
  exact `fre`/`fres`/`frsqrte`/`frsqrtes` estimates.
- LV2 (`lv2.rs`): semaphore syscalls 90-94/114, `sys_spu_initialize` 169,
  time base, atexit/netctl state; blocking semaphore waits fail loudly.
- HLE imports (`ppc.rs`/`imports.rs`): `_sys_process_atexitspawn`,
  `_sys_process_at_Exitspawn`, `sys_net_initialize_network_ex`,
  `cellNetCtlInit`/`Term`/`GetState`, and `cellSpurs` job-chain attribute
  initialize/halt-on-error/create, taskset create, event-flag initialize/
  attach/wait/try-wait, task LS-pattern/context-size/generate-LS-pattern and
  create-task bookkeeping; blocking event-flag waits fail loudly when no SPU
  producer exists.
- Added unit tests for VMX load/store/arithmetic/permute/saturation, `mftb`,
  `fctidz` and LV2 semaphores/`sys_spu_initialize`.
- Real EBOOT: `ps3-run --max-steps 100000000` runs 4,036,871 instructions and
  stops loudly at `cellSpursEventFlagWait` (event flag `0x195b400`, events
  `0x0000`, mask `0xffff`) because no SPU task can run or signal; the next
  missing subsystem is SPU execution plus the SPURS task/job runtime and LV2
  event queues/threads.
- Docs updated: `CLAUDE.md`, `README.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/PS3_RESEARCH.md`,
  `docs/GTA_IV_ANALYSIS.md`, `crates/tombox-ps3/src/boot.rs` preflight
  wording, `installer/notice.rtf`, module docs and `docs/DECISIONS.md`
  (PS3-ADR-019).

## 2026-12-20 — SPU interpreter and first SPURS task execution; real EBOOT to sys_ppu_thread_create

- Added `crates/tombox-ps3/src/spu.rs`: a fail-loud SPU interpreter with a
  96-mnemonic integer subset, 256 KiB local store, 128 registers, MFC channels
  and DMA (`GET`/`PUT`/`GETLAR`/`PUTLLC`/`PUTLLUC`, tag and atomic status),
  SPURS context setup from `Taskset`/`cellSpursCreateTask` and SPURS syscalls
  `EXIT`, `YIELD`, `WAIT_SIGNAL`, `POLL`, `RECV_WKL_FLAG`. One task runs at a
  time; unsupported instructions, channels and commands fail loudly.
- `cellSpursCreateTask` now builds the task from its `TaskInfo` and ELF and
  runs it in the SPU interpreter until it blocks or exits. On the real EBOOT
  the task does `GETLLAR`/`PUTLLC` on event flag `0x195b400`, sets bit 0,
  registers its wait slot in event flag `0x195b380` and blocks in
  `WAIT_SIGNAL`; `cellSpursEventFlagWait` passes.
- Fixed four interpreter/setup bugs found with the real task: the management
  area check now uses `ls_bytes[0] & 0xfc != 0`; `andc` computes `ra & ~rb`;
  `PUTLLC` compares memory with the `GETLLAR` reservation snapshot before it
  writes the new local-store data; planted `SpursTasksetContext` fields use
  offsets `base+0x8b0..0x8d4`.
- Added four SPU unit tests (`andc_uses_ra_and_not_rb`,
  `shufb_selects_bytes_and_special_values`, `putllc_checks_the_reservation_snapshot`,
  `from_taskset_plants_context_and_registers`).
- Real EBOOT: `ps3-run --max-steps 100000000` runs 4,037,066 instructions and
  stops loudly at `sysPrxForUser` `sys_ppu_thread_create` (NID `0x24a1ea07`,
  stub `0xe772ec`, HLE PC `0x3f0102d8`, LR `0x962a1c`).
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/PS3_RESEARCH.md`,
  `docs/GTA_IV_ANALYSIS.md`, `crates/tombox-ps3/src/boot.rs` preflight
  wording, `installer/notice.rtf`, launcher UI text and `docs/DECISIONS.md`
  (PS3-ADR-020).
- Checks: `cargo test --release --locked -p tombox-ps3 --lib spu::tests`
  (4 passed) and `cargo test --release --locked -p tombox-ps3` (184 passed,
  plus 4 integration tests) pass. Temporary research files removed.

## 2026-12-20 — PPU threads and `sys_ppu_thread_create`; real EBOOT to `sys_fs` `cellFsStat`

- Added minimal LV2 PPU thread support in `ppc.rs`: per-thread saved register
  state (`PpuCpuState`), thread status (ready/running/blocked/exited), main
  thread id 1 plus new ids from 2, a cooperative round-robin scheduler with a
  10,000-instruction time slice, thread exit via syscall 41, HLE
  `sys_ppu_thread_exit` (NID `0xaff080a4`) or a `blr` return to synthetic PC
  `0x3f020000`, and per-thread `sys_ppu_thread_get_id`/priority lookup.
- Implemented `sysPrxForUser` `sys_ppu_thread_create` (NID `0x24a1ea07`):
  validates the output pointer, OPD entry `{code, rtoc}`, priority range
  -512..3071, flags (joinable+interrupt returns EPERM; the interrupt flag
  returns a loud unsupported error), optional thread name
  and stack size; allocates a 64 KiB-aligned stack from `0x2000_0000` and a
  TLS block after the main TLS area; sets r1=stack top-0x70, r2=rtoc, r3=arg,
  r4=0, LR=`0x3f020000`, writes the thread id and schedules the thread.
- Added cooperative blocking: `sys_semaphore_wait` (92) blocks the calling
  thread for timeout 0 and retries after `sys_semaphore_post` (94) wakes it
  (timed waits fail loudly); `sys_lwmutex_lock` blocks on a mutex owned by
  another thread and `sys_lwmutex_unlock` wakes waiters; per-thread owner ids
  replace the hard-coded thread 1 in lwmutex.
- Added unit tests: `hle_sys_ppu_thread_create_runs_thread_tls_and_exit`
  (OPD entry, TLS block, stack, arg, `blr` exit, ids),
  `ppu_threads_block_on_semaphores_and_wake` (semaphore wait/post across two
  threads and per-thread `get_id`),
  `ppu_thread_lwmutex_block_priority_and_hle_exit` (cross-thread lwmutex
  block/wake, syscall 48 priority for thread 2, HLE `sys_ppu_thread_exit`),
  `ppu_thread_create_rejects_interrupt_flag_loudly`, and
  `thread_switch_invalidates_lwarx_reservation`. PPU thread switches now drop
  saved `lwarx` reservations so another thread's store cannot leave a stale
  reservation valid.
- Real EBOOT: `ps3-run --max-steps 100000000` runs 4,041,953 instructions;
  `sys_ppu_thread_create` creates worker thread 2, the worker blocks on
  semaphore `0x96000100`, the main thread posts it, and execution stops
  loudly at `sys_fs` `cellFsStat` (NID `0x7de6dced`, stub `0xe76a4c`, HLE PC
  `0x3f0101c4`, LR `0x981078`; r3=`0x7ffeead4` path, r4=`0x7ffeeaa0` stat
  output).
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/PS3_RESEARCH.md`,
  `docs/GTA_IV_ANALYSIS.md`, `crates/tombox-ps3/src/boot.rs` preflight
  wording, `installer/notice.rtf`, launcher UI text and `docs/DECISIONS.md`
  (PS3-ADR-021).
- Checks: `cargo test --release --locked -p tombox-ps3` and
  `cargo build --release --locked --bin ps3-run` pass.

## 2026-12-20 — Minimal `sys_fs` `cellFsStat`; real EBOOT to `cellFsOpen`

- Added `sys_fs` library/NID lookup (`NID_CELL_FS_STAT` `0x7de6dced`,
  `NID_CELL_FS_OPEN` `0x718bf5f8` named for the next fail-loud error).
- Implemented HLE `sys_fs` `cellFsStat(path, sb)` in `ppc.rs` with the 52-byte
  big-endian `CellFsStat` layout (mode `0x00`, uid `0x04`, gid `0x08`, atime
  `0x0c`, mtime `0x14`, ctime `0x1c`, size `0x24`, blksize `0x2c`). It
  validates the guest path and stat pointers (`CELL_EFAULT`), accepts paths up
  to 1024 bytes before NUL (1025 bytes return `CELL_ENAMETOOLONG`), rejects
  relative/empty paths (`CELL_ENOENT`), and models `/` (`IFDIR|0711`, size 258,
  block size 512, uid/gid/time -1) plus mounted device roots `/dev_bdvd`,
  `/app_home`, `/dev_flash`, `/dev_flash2`, `/dev_flash3` (read-only,
  uid/gid -1) and `/dev_hdd0` (writable, uid/gid 0), with times -1 and
  directory size equal to the RPCS3 mount block size (`/dev_bdvd` 2048,
  `/app_home` 512, `/dev_flash*` 8192, `/dev_hdd0` 4096). Paths below a device
  root return `CELL_ENOENT` until a disc/HDD VFS exists; unknown devices return
  `CELL_ENOTMOUNTED`; error paths leave all 52 stat bytes unchanged.
- Added three `exec::tests` unit tests: `hle_cell_fs_stat_fills_root_and_device_roots`
  (all device roots, per-mount block sizes, `/dev_flash2`/`/dev_flash3`),
  `hle_cell_fs_stat_reports_missing_and_unmounted_paths` (including 1024-byte
  accepted and 1025-byte rejected paths and 52-byte untouched stat errors) and
  `hle_cell_fs_stat_validates_guest_pointers` (null/unmapped/cross-page
  pointers).
- Real EBOOT: `ps3-run --max-steps 100000000` calls `cellFsStat` for
  `/dev_bdvd/PS3_GAME/USRDIR/common.rpf` (r3=`0x7ffeead4`, r4=`0x7ffeeaa0`, LR
  `0x981078`); the minimal VFS returns `CELL_ENOENT`, and the EBOOT continues
  to `sys_fs` `cellFsOpen` (NID `0x718bf5f8`, stub `0xe76a2c`, HLE PC
  `0x3f0101c0`, LR `0x981474`), which stops loudly after 4,043,028
  instructions (r3=`0x7ffeeb94` path, r4=0 flags, r5=`0x7ffeeb90` fd output).
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/PS3_RESEARCH.md`,
  `docs/GTA_IV_ANALYSIS.md`, `crates/tombox-ps3/src/boot.rs` preflight
  wording, `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-022).
- Checks: `cargo test --release --locked -p tombox-ps3` and
  `cargo build --release --locked --bin ps3-run` pass; temporary EBOOT deleted
  before the final reply.

## 2026-12-20 — Minimal `sys_fs` `cellFsOpen` with attached-disc `/dev_bdvd`; real EBOOT to `cellFsLseek`

- Added `NID_CELL_FS_OPEN` (`0x718bf5f8`) dispatch and `NID_CELL_FS_LSEEK`
  (`0xa397d042`) name mapping for the next fail-loud error.
- Added `DiscImage::try_stat` (`disc.rs`: only `Error::Format("path not found:...")`
  maps to `Ok(None)`; other errors propagate) and disc attachment to `Ppc64`
  (`set_disc_image` with a shared `DiscImage`; `run_disc_with_key` attaches
  the opened disc before execution; `ps3-run --disc <iso> [--dkey <spec>]`
  attaches a disc from the CLI).
- Implemented minimal read-only `sys_fs` `cellFsOpen(path, flags, fd, arg, size)`
  in `ppc.rs`: validates `fd` (`CELL_EFAULT`), fails loudly for flags other
  than `CELL_FS_O_RDONLY = 0` or non-null `arg`/`size` before path
  resolution, then validates the path and returns `CELL_EISDIR` for `/`,
  device roots and disc directories, `CELL_ENOTMOUNTED` for unknown devices,
  and `CELL_ENOENT` for relative/missing paths and mounts without a backing
  store; attached-disc `/dev_bdvd` files get sequential descriptors from 3
  written to `fd`. `cellFsStat` now reports attached-disc `/dev_bdvd` files
  (`IFREG|0444`, real size, uid/gid -1, block size 2048) and directories
  (`IFDIR|0555`, size 2048).
- Added five `exec::tests` tests and one `disc.rs` test: open
  argument/pointer validation (including unsupported flags/arguments before
  path classification), missing/directory/unmounted paths, attached-disc open
  and stat fields, sequential descriptors 3 then 4 for two disc files,
  `run_disc` attaching its disc so a synthetic EBOOT opens
  `/dev_bdvd/PS3_GAME/USRDIR/common.rpf`, and direct `try_stat` results (file,
  directory, missing); updated existing stat tests.
- Real EBOOT: returning `CELL_ENOENT` for `cellFsOpen` crashed the guest at
  `0x44923c` (`unmapped memory write at 0x0`, 4,043,086 instructions) because
  the open wrapper returns -1 and the caller writes through null. With the
  attached GTA IV disc, `ps3-run --disc ... --dkey ... --max-steps 100000000`
  opens `common.rpf` (fd 3) and reaches 4,045,103 instructions, stopping
  loudly at `sys_fs` `cellFsLseek` (NID `0xa397d042`, stub `0xe76a8c`, HLE PC
  `0x3f0101cc`, LR `0x980994`; r3=3, r4=0, r5=0, r6=`0x7ffeec78`).
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/PS3_RESEARCH.md`,
  `docs/GTA_IV_ANALYSIS.md`, `crates/tombox-ps3/src/boot.rs` preflight
  wording, `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-023).
- Checks: `cargo test --release --locked -p tombox-ps3` and
  `cargo build --release --locked --bin ps3-run` pass; temporary EBOOT and logs
  deleted before the final reply.

## 2026-12-20 — Minimal `sys_fs` `cellFsLseek` with per-descriptor offsets; real EBOOT to `cellFsRead`

- Added `NID_CELL_FS_READ` (`0x4d5ff8e2`, name `cellFsRead`) to `imports.rs`
  for the next fail-loud error; dispatch `NID_CELL_FS_LSEEK`
  (`0xa397d042`) to the new handler in `ppc.rs`.
- `ppc.rs`: `cellFsOpen` now records each read-only `/dev_bdvd` descriptor in
  an `open_files` map (size at open, initial offset 0), keeping sequential
  descriptors from 3. New `cellFsLseek(fd, offset, whence, pos)` validates
  `pos` (8 mapped bytes, `CELL_EFAULT`), the descriptor (`CELL_EBADF =
  0x8001002a`), then `whence` (`CELL_FS_SEEK_SET=0`, `CUR=1`, `END=2`) and
  the result range (`CELL_EINVAL` for unknown whence or negative/overflowing
  result); supports seeking past EOF; writes the big-endian u64 position,
  updates the descriptor offset and returns 0. On every error `pos` and the
  descriptor offset stay unchanged; descriptors track offsets independently.
- Added three `exec::tests` tests:
  `hle_cell_fs_lseek_repositions_open_disc_file` (8 seeks on fd 3 covering
  initial 0, SET/CUR/END, negative offsets and past EOF),
  `hle_cell_fs_lseek_validates_pointer_fd_whence_and_ranges` (unopened fd,
  null/unmapped/cross-page `pos`, invalid fds/whences/negative ranges,
  untouched outputs and descriptor offset) and
  `hle_cell_fs_lseek_tracks_descriptors_independently` (two disc files with
  independent offsets and `SEEK_END` sizes, plus 64-bit offsets/positions in
  the first test); extended the synthetic EBOOT test
  `run_disc_attaches_disc_image_for_sys_fs_open_lseek_and_read` to open, seek
  and read fd 3 via `run_disc`.
- Real EBOOT: `ps3-run /tmp/playbox-eboot.bin --disc <gta4 iso> --dkey <dkey>
  --max-steps 100000000` calls `cellFsLseek` with r3=3, r4=0 (`SEEK_SET`),
  r5=0, r6=`0x7ffeec78` at 4,045,103 instructions; it succeeds (writes
  position 0), then execution stops after 4,045,120 instructions at `sys_fs`
  `cellFsRead` (NID `0x4d5ff8e2`, stub `0xe769ec`, HLE PC `0x3f0101b8`, LR
  `0x9809ec`; r3=3, r4=`0x7ffef020`, r5=0x14, r6=`0x7ffeec70`).
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/PS3_RESEARCH.md`,
  `docs/GTA_IV_ANALYSIS.md`, `crates/tombox-ps3/src/boot.rs` preflight
  wording, `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-024).
- Checks: `cargo test --release --locked -p tombox-ps3` passes (201 unit
  tests, 4 integration tests) and `cargo build --release --locked --bin
  ps3-run` passes; temporary EBOOT deleted before the final reply.

## 2026-12-20 — Minimal `sys_fs` `cellFsRead` from descriptor offsets; real EBOOT to `cellSysutilRegisterCallback`

- Added `CELL_SYSUTIL` / `NID_CELL_SYSUTIL_REGISTER_CALLBACK` (`0x9d98afa0`,
  name `cellSysutilRegisterCallback`) to `imports.rs` for the next fail-loud
  error; dispatch `NID_CELL_FS_READ` (`0x4d5ff8e2`) to the new handler in
  `ppc.rs`.
- `disc.rs`: added `DiscImage::read_range(path, offset, len)` for ISO9660 and
  UDF files (UDF `read_extents_at` handles offset, recorded and sparse extents;
  fails loudly for missing paths, directories or an offset past EOF). Added
  `disc::tests::udf_read_range_uses_file_offset_and_reports_errors` (non-zero
  offsets, partial EOF, EOF read returning empty, past-EOF/missing/directory
  errors on the synthetic UDF image).
- `ppc.rs`: `CellFsOpenFile` now stores the disc-relative path with the size
  and offset. New `cellFsRead(fd, buf, nbytes, nread)` validates `nread` (8
  mapped bytes, `CELL_EFAULT`, untouched on error), null `buf` (`CELL_EFAULT`),
  descriptor (`CELL_EBADF`), then the buffer range for
  `want = min(nbytes, size - offset)` (`CELL_EFAULT`), zeroing `nread` on the
  buffer/descriptor errors and leaving `buf` and the offset unchanged; a
  zero-byte or EOF/past-EOF read writes `nread = 0` without touching `buf` or
  the offset; otherwise it reads `want` bytes from the shared attached disc at
  the stored path/offset, copies them to `buf`, advances the offset by the
  bytes read, writes the big-endian u64 byte count to `nread` and returns 0.
  Descriptors track offsets independently. Null `nread` returns `CELL_EFAULT`
  (RPCS3 substitutes a dummy pointer; this port requires a mapped pointer).
- Added three `exec::tests` tests:
  `hle_cell_fs_read_uses_descriptor_offset_and_advances` (reads, partial EOF,
  EOF/past-EOF, zero-byte read, reposition and a range across a 2048-byte
  sector boundary on a second descriptor),
  `hle_cell_fs_read_validates_pointers_fd_and_nbytes` (pointer/fd/buffer
  validation, `nread` zeroing, untouched buffers, failed reads leaving the
  offset unchanged) and
  `hle_cell_fs_read_tracks_descriptor_offsets_independently` (two disc files,
  alternating reads on fds 3 and 4). Extended and renamed the synthetic EBOOT
  test `run_disc_attaches_disc_image_for_sys_fs_open_lseek_and_read`, which
  opens, seeks and reads 4 bytes via `run_disc` and exits with the first word
  `0x52414745` ("RAGE").
- Real EBOOT: `ps3-run /tmp/playbox-eboot.bin --disc <gta4 iso> --dkey <dkey>
  --max-steps 100000000` calls `cellFsRead(3, 0x7ffef020, 0x14, 0x7ffeec70)`
  at 4,045,120 instructions; it reads 20 bytes from `common.rpf` at offset 0
  and advances fd 3. Execution continues to 70,484,554 instructions and stops
  at `cellSysutil` NID `0x9d98afa0` (`cellSysutilRegisterCallback`, stub
  `0xe7686c`, HLE PC `0x3f010188`, LR `0xa27f24`; r3=0 slot,
  r4=`0x112ba48` callback, r5=`0x40003b10` userdata, r6=0, r7=`0x6e`,
  r8=`0x6e`, r9=`0xf1bf10`, r10=`0x40003ca0`, r11=`0x77`).
- Launcher run: `playbox-launcher --launch <gta4 iso> --dkey <dkey>` passes
  preflight and stops at the 50,000,000 default instruction limit (PC
  `0x988c04`, `Launch outcome: RunLimitReached { steps: 50000000 }`, exit 1);
  the 70,484,554-instruction stop at `cellSysutilRegisterCallback` is observed
  with `ps3-run --max-steps 100000000`.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/PS3_RESEARCH.md`,
  `docs/GTA_IV_ANALYSIS.md`, `crates/tombox-ps3/src/boot.rs` preflight
  wording, `installer/notice.rtf` and `docs/DECISIONS.md` (PS3-ADR-025).
- Checks: `cargo test --release --locked -p tombox-ps3` passes (205 unit
  tests, 4 integration tests), `cargo build --release --locked --bin ps3-run`
  and `cargo build --release --locked -p tombox-launcher --bin
  playbox-launcher` pass, and `git diff --check` passes; temporary EBOOT
  deleted before the final reply.

## 2026-12-20 — Minimal `cellSysutil` `cellSysutilRegisterCallback`; real EBOOT to `cellGcmSys`

- `ppc.rs`: added `CELL_SYSUTIL_CALLBACK_SLOTS = 4`,
  `CELL_SYSUTIL_ERROR_VALUE = 0x8002b102` and
  `Ppc64::sysutil_callbacks: [Option<(u64, u64)>; 4]`; dispatch
  `NID_CELL_SYSUTIL_REGISTER_CALLBACK` (`0x9d98afa0`) to
  `hle_cell_sysutil_register_callback`. The handler stores `(func, userdata)`
  as low-32-bit guest pointers in slot 0-3 and returns 0, or returns
  `CELL_SYSUTIL_ERROR_VALUE` for slot >= 4 without changing any slot. No guest
  memory is read and callbacks are not invoked.
- `imports.rs`: added `CELL_GCM_SYS = "cellGcmSys"` and
  `NID_CELL_GCM_INIT2_X_B70B4AD3 = 0xb70b4ad3` (name
  `cellGcmInit2_xB70B4AD3`) for the next fail-loud error only.
- Added two `exec::tests` tests:
  `hle_cell_sysutil_register_callback_stores_and_overwrites_slots` (slots
  0-3, overwrite slot 2, high 32 bits in r4/r5 truncated, exit 0, registry
  contents) and
  `hle_cell_sysutil_register_callback_rejects_slots_above_three` (slots 4, 5,
  `0xffff_ffff` return `0x8002b102`, slot 0 unchanged).
- Real EBOOT: `ps3-run /tmp/playbox-eboot.bin --disc <gta4 iso> --dkey <dkey>
  --max-steps 100000000` calls `cellSysutilRegisterCallback(0, 0x112ba48,
  0x40003b10)` at 70,484,554 instructions; it returns 0 and stores slot 0.
  Execution continues to 70,486,573 instructions and stops at `cellGcmSys`
  NID `0xb70b4ad3` (`cellGcmInit2_xB70B4AD3`, stub `0xe7664c`, HLE PC
  `0x3f010144`, LR `0xa15f78`; r3=`0x19f4e30` context, r4=`0x300000` command
  size, r5=0 I/O size, r6=0 I/O address, r7=0 is-main-memory).
- The launcher's 50,000,000-step default limit was previously observed to
  stop with `RunLimitReached { steps: 50000000 }` at PC `0x988c04` (exit 1)
  before this import; the 70,486,573-instruction stop is observed with
  `ps3-run --max-steps 100000000`.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/PS3_RESEARCH.md`
  (section 8g), `docs/GTA_IV_ANALYSIS.md`, `crates/tombox-ps3/src/boot.rs`
  preflight wording, `installer/notice.rtf` and `docs/DECISIONS.md`
  (PS3-ADR-026).
- Checks: `cargo test --release --locked -p tombox-ps3` passes (207 unit
  tests, 4 integration tests), `cargo build --release --locked --bin ps3-run`
  and `cargo build --release --locked -p tombox-launcher --bin
  playbox-launcher` pass, and `git diff --check` passes; temporary EBOOT
  deleted before the final reply.

## 2026-12-20 — Minimal `cellGcmSys` `cellGcmInit2_xB70B4AD3`; real EBOOT to `cellGcmMapEaIoAddress`

- `ppc.rs`: added `CellGcmContextData`, `CellGcmConfig`, `CellGcmState` and
  `Ppc64::gcm: Option<CellGcmState>`, plus constants for the RSX local-memory
  base `0xC0000000`, synthetic context page `0x6E000000`, 4 KiB command-buffer
  reserve, 32 KiB first segment, GCM error codes (`INVALID_VALUE`
  `0x80210003`, `INVALID_ALIGNMENT` `0x80210004`) and frequencies
  (650/500 MHz). Dispatched `(cellGcmSys, NID_CELL_GCM_INIT2_X_B70B4AD3)` to
  `hle_cell_gcm_init2`.
- `hle_cell_gcm_init2` follows RPCS3 `cellGcmInitInternal` for
  `is_main_memory=0`: validates a mapped 4-byte-aligned context pointer (null ->
  `INVALID_VALUE`, misaligned -> `INVALID_ALIGNMENT`, unmapped -> loud
  `Execution` error), checks for already-mapped target pages and that the
  page-rounded local+context mapping fits the 256 MiB budget before mapping
  any page (failure -> loud `Execution`/`Unsupported` error with no partial
  mapping), maps `4096 + max(cmdSize, 32768)` bytes at `0xC0000000`
  (`0x301000` for the real `0x300000` command size) and a context page at
  `0x6E000000`, writes big-endian `CellGcmContextData`
  `{begin=0xC0001000, end=0xC0007FFC, current=0xC0001000, callback=0}` there,
  writes `0x6E000000` to `*context` (low 32 bits of r3), records
  `CellGcmConfig` (local/io address `0xC0000000`, local size from SDK
  `gcm_local_memory_size`: `0x210001` -> `0x0F200000`, ioSize, 650/500 MHz),
  stores `Ppc64::gcm` (config and context address; the context data stays in
  guest memory) and returns 0. `is_main_memory != 0` fails loudly with
  `Error::Unsupported`; no RSX device context, FIFO/control register, overflow
  callback, interrupt thread or full local-memory mapping exists.
- `imports.rs`: added `NID_CELL_GCM_MAP_EA_IO_ADDRESS = 0x6344_1cb4` and its
  `cellGcmMapEaIoAddress` name for the next fail-loud error.
- Added three `exec::tests` tests:
  `hle_cell_gcm_init2_writes_context_and_config` (high 32 bits of r3 ignored,
  `*context`, big-endian context fields, mapped boundary, next page unmapped,
  state context address and config),
  `hle_cell_gcm_init2_validates_pointer_and_rejects_main_memory` (null,
  misaligned, unmapped and `is_main_memory=1` cases with no side effects on
  errors), and `hle_cell_gcm_init2_handles_edge_cmd_sizes_sdk_io_and_failures`
  (SDK thresholds/fallback, small cmdSize fallback, nonzero ioSize, local and
  context page collisions, and oversized cmdSize exceeding the memory budget
  with no partial mapping).
- Real EBOOT: `ps3-run /tmp/playbox-eboot.bin --disc <gta4 iso> --dkey <dkey>
  --max-steps 100000000` calls `cellGcmInit2_xB70B4AD3(0x19f4e30, 0x300000,
  0, 0, 0)` at 70,486,573 instructions; it returns 0. Execution continues to
  70,486,597 instructions and stops at `cellGcmSys` NID `0x63441cb4`
  (`cellGcmMapEaIoAddress`, stub `0xe765ac`, HLE PC `0x3f010130`, LR
  `0xa15fb4`; r3=`0x40000000` main-memory address, r4=0 I/O offset,
  r5=`0x0d000000` 208 MiB size, r6=0, r7=0). A rerun after the collision/budget
  hardening reaches the same stop.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/PS3_RESEARCH.md`
  (section 8h), `docs/GTA_IV_ANALYSIS.md`, `crates/tombox-ps3/src/boot.rs`
  preflight wording, `installer/notice.rtf` and `docs/DECISIONS.md`
  (PS3-ADR-027).
- Checks: `cargo test --release --locked -p tombox-ps3` passes (210 unit
  tests, 4 integration tests), builds pass, and `git diff --check` passes;
  temporary EBOOT deleted before the final reply.

---

## 2026-12-20 — Minimal cellGcmMapEaIoAddress; real EBOOT to cellGcmGetConfiguration

### Changes

- `ppc.rs`: added `CELL_GCM_ERROR_FAILURE`, `CELL_GCM_PAGE_SIZE`,
  `CELL_GCM_EA_PAGE_COUNT`, `CELL_GCM_IO_PAGE_COUNT`,
  `CELL_GCM_MAIN_MEMORY_SIZE`, `CELL_GCM_MAX_IO_MAP_SIZE` and
  `CELL_GCM_UNMAPPED_PAGE`; `CellGcmState` gained internal `ea_to_io` (0xC00)
  and `io_to_ea` (0x200) `u16` page tables initialized to `0xFFFF` and no
  longer derives `Copy`. Added `hle_cell_gcm_map_ea_io_address` and dispatch
  for NID `0x63441cb4` (`cellGcmMapEaIoAddress`). The handler checks nonzero
  `size`, 1 MiB-aligned `ea`/`io`/`size` and initialized GCM state (`0x802100ff`),
  then `size <= 0x20000000`, `io + size <= 0x10000000`, no 32-bit `ea + size`
  overflow, EA page range inside 0xC00, IO page range inside 0x200 and the
  whole EA range mapped (`CELL_EINVAL` `0x80010002`). Overlapping/duplicate
  remap fails loudly with `Error::Unsupported` before any state change; a
  valid call records each 1 MiB page in both tables and returns 0. No
  guest-visible offset table, address translation, IO space or unmap exists.
- `imports.rs`: updated the `NID_CELL_GCM_MAP_EA_IO_ADDRESS` comment and
  added `NID_CELL_GCM_GET_CONFIGURATION = 0xe315a0b2` with name
  `cellGcmGetConfiguration` for the next fail-loud error.
- Added two `exec::tests` tests:
  `hle_cell_gcm_map_ea_io_address_records_pages` (two mappings plus an
  `ea=0`/`io=0` mapping, page entries and untouched sentinels) and
  `hle_cell_gcm_map_ea_io_address_validates_args_and_rejects_overlap` (before
  init, zero size and misaligned `ea`/`io`/`size`, IO/size/EA/overflow range
  and unmapped-EA errors, EA-only and IO-only collision loud errors with
  unchanged tables); existing GCM init tests borrow `cpu.gcm` because
  `CellGcmState` is no longer `Copy`.
- Real EBOOT: `ps3-run /tmp/playbox-eboot.bin --disc <gta4 iso> --dkey <dkey>
  --max-steps 100000000` calls
  `cellGcmMapEaIoAddress(0x40000000, 0, 0x0d000000)` at 70,486,597
  instructions; it returns 0. Execution continues to 70,486,611 instructions
  and stops loudly at `cellGcmSys` NID `0xe315a0b2`
  (`cellGcmGetConfiguration`, stub `0xe766cc`, HLE PC `0x3f010154`, LR
  `0xa15fc8`; r3=`0x7ffefa48` output config pointer, r4=0, r5=`0x0d000000`,
  r6=0, r7=0), exit 1.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/PS3_RESEARCH.md` (section 8i),
  `crates/tombox-ps3/src/boot.rs` preflight wording, `installer/notice.rtf`
  and `docs/DECISIONS.md` (PS3-ADR-028).
- Checks: `cargo test --release --locked -p tombox-ps3` passes (212 unit
  tests, 4 integration tests), release builds of `ps3-run`, `ps3-boot` and
  `playbox-launcher` pass, and `git diff --check` passes; temporary EBOOT
  deleted before the final reply.

---

## 2026-12-20 — Minimal cellGcmGetConfiguration; real EBOOT to cellGcmGetControlRegister

### Changes

- `ppc.rs`: added `CELL_GCM_CONFIG_SIZE` (24 bytes), updated `CellGcmConfig`
  and module docs, and added `hle_cell_gcm_get_configuration` with dispatch
  for NID `0xe315a0b2`. The RPCS3 getter returns void (leaves r3 unchanged),
  is a no-op before GCM init even for null/unmapped pointers, and after init
  checks the 32-bit output pointer (non-null, 4-byte aligned, 24-byte range
  mapped; else loud `Error::Execution` with no partial write because the API
  has no error return), then writes the six big-endian `CellGcmConfig` fields
  (`localAddress`, `ioAddress`, `localSize`, `ioSize`, `memoryFrequency`,
  `coreFrequency`) recorded by `cellGcmInit2_xB70B4AD3`.
- `imports.rs`: updated the `NID_CELL_GCM_GET_CONFIGURATION` comment and added
  `NID_CELL_GCM_GET_CONTROL_REGISTER = 0xa547adde` with name
  `cellGcmGetControlRegister` for the next fail-loud error.
- Added two `exec::tests` tests:
  `hle_cell_gcm_get_configuration_writes_config_after_init` (SDK `0x0022_0000`
  and ioSize `0x0040_0000`, high 32 bits of r3 ignored, exact 24-byte
  big-endian layout, sentinel after the struct untouched, exit code equals
  the low 32 bits of the unchanged r3 `0x11f00`) and
  `hle_cell_gcm_get_configuration_handles_uninitialized_and_invalid_pointers`
  (before-init no-ops for mapped and unmapped pointers; after-init null,
  misaligned, unmapped and page-crossing ranges fail loudly with no partial
  write).
- Real EBOOT: `ps3-run /tmp/playbox-eboot.bin --disc <gta4 iso> --dkey <dkey>
  --max-steps 100000000` calls `cellGcmGetConfiguration(0x7ffefa48)` at
  70,486,611 instructions; it returns void and writes the recorded config.
  Execution continues to 70,486,622 instructions and stops loudly at
  `cellGcmSys` NID `0xa547adde` (`cellGcmGetControlRegister`, stub `0xe7662c`,
  HLE PC `0x3f010140`, LR `0xa15fd0`; r3=`0x7ffefa48`, r4=0,
  r5=`0x0d000000`, r6=0, r7=0), exit 1.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/PS3_RESEARCH.md` (section 8j),
  `crates/tombox-ps3/src/boot.rs` preflight wording, `installer/notice.rtf`
  and `docs/DECISIONS.md` (PS3-ADR-029).
- Checks: `cargo test --release --locked -p tombox-ps3` passes (214 unit
  tests, 4 integration tests), release builds of `ps3-run`, `ps3-boot` and
  `playbox-launcher` pass, and `git diff --check` passes; temporary EBOOT
  deleted before the final reply.

---

## 2026-12-20 — Minimal cellGcmGetControlRegister; real EBOOT to cellGcmGetLabelAddress

### Changes

- `ppc.rs`: added `CELL_GCM_CONTROL_OFFSET` (`0x40`),
  `CELL_GCM_CONTROL_ADDR` (`0x6E000040`, in the synthetic context page),
  `CELL_GCM_INITIAL_FIFO_OFFSET` (`0x1000`), `CELL_GCM_INITIAL_REF`
  (`0xffffffff`) and `hle_cell_gcm_get_control_register` with dispatch for NID
  `0xa547adde`; added `control_addr` to `CellGcmState`. The RPCS3 getter takes
  no arguments and returns `gcm_info.control_addr`; this handler returns 0
  before init and, after init, the recorded `control_addr` in r3 with the high
  32 bits cleared. `cellGcmInit2_xB70B4AD3` now initializes big-endian
  `CellGcmControl` (`put`/`get`/`ref` = `0x1000`/`0x1000`/`0xffffffff`) at
  `0x6E000040`; there is no RSX FIFO consumer, so guest writes change memory
  only.
- `imports.rs`: updated the `NID_CELL_GCM_GET_CONTROL_REGISTER` comment and
  added `NID_CELL_GCM_GET_LABEL_ADDRESS = 0xf80196c1` with name
  `cellGcmGetLabelAddress` for the next fail-loud error.
- Added two `exec::tests` tests:
  `hle_cell_gcm_get_control_register_returns_initialized_control_address`
  (init, guest saves the control words and writes a `ref` sentinel
  `0x11223344`, garbage r3 before the call, exit code equals low 32 bits
  `0x6E000040`, stored full 64-bit r3 is zero-extended, saved initial words
  are big-endian `put`/`get` = `0x1000` and `ref` = `0xffffffff`, mapped
  address keeps the `ref` sentinel after the getter, state records
  `context_addr`/`control_addr`) and
  `hle_cell_gcm_get_control_register_before_init_returns_zero` (returns 0
  before init, GCM stays uninitialized, synthetic page not mapped).
- Real EBOOT: `ps3-run /tmp/playbox-eboot.bin --disc <gta4 iso> --dkey <dkey>
  --max-steps 100000000` calls `cellGcmGetControlRegister()` (no arguments)
  at the earlier stop count; it returns `0x6E000040` in r3. Execution
  continues to 70,486,737 instructions and stops loudly at `cellGcmSys` NID
  `0xf80196c1` (`cellGcmGetLabelAddress`, stub `0xe766ec`, HLE PC
  `0x3f010158`, LR `0xa16080`; r3=0x40, r4=1, r5=1, r6=`0x19f9db0`, r7=1),
  exit 1.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/PS3_RESEARCH.md` (section 8k),
  `crates/tombox-ps3/src/boot.rs` preflight wording, `installer/notice.rtf`
  and `docs/DECISIONS.md` (PS3-ADR-030).
- Checks: `cargo test --release --locked -p tombox-ps3` passes (216 unit
  tests, 4 integration tests), release builds of `ps3-run`, `ps3-boot` and
  `playbox-launcher` pass, and `git diff --check` passes; temporary EBOOT
  deleted before the final reply.

---

## 2026-12-20 — Minimal cellGcmGetLabelAddress; real EBOOT to cellSysutil cellVideoOutGetState

### Changes

- `ppc.rs`: added `CELL_GCM_LABEL_ADDR` (`0x6E001000`, synthetic reports/label
  page = context page + 4 KiB), `CELL_GCM_LABEL_STRIDE` (`0x10`), `label_addr`
  in `CellGcmState`, dispatch for NID `0xf80196c1` and
  `hle_cell_gcm_get_label_address`. RPCS3 returns `fw.label_addr + 0x10 * u8
  index`; the handler returns `label_addr + 0x10 * (r3 as u8)` in r3 with the
  high 32 bits cleared, so all 256 `u8` indices resolve to mapped 16-byte slots
  in `0x6E001000..=0x6E001FF0`. `cellGcmInit2_xB70B4AD3` maps the zeroed label
  page, counts it and the context page in the 256 MiB memory limit, and fails
  loudly before any mapping if the label page is already mapped. Before init
  the getter fails loudly with `Error::Execution` because no label page is
  mapped (RPCS3 has no init guard). Labels are plain writable guest memory; no
  RSX consumer reads or writes them.
- `imports.rs`: marked `NID_CELL_GCM_GET_LABEL_ADDRESS` implemented and added
  `NID_CELL_SYSUTIL_VIDEO_OUT_GET_STATE = 0x887572d5` with name
  `cellVideoOutGetState` for `cellSysutil` (RPCS3 `cellVideoOut.cpp`
  `cellSysutil_VideoOut_init` registers it under `cellSysutil`; psdevwiki
  `Nids.txt` maps the NID; not implemented yet).
- Added two `exec::tests` tests:
  `hle_cell_gcm_get_label_address_returns_mapped_u8_slots_after_init`
  (garbage high r3 bits for indices 0, 0x40 and 0xff; stored full 64-bit r3
  values are zero-extended `0x6E001000`, `0x6E001400`, `0x6E001FF0`; exit code
  equals low 32 bits; first and last slots mapped/zero; guest `stw` writes
  `0xcafebabe` to slot 0x40 and reads it back; state records
  `context_addr`/`control_addr`/`label_addr`) and
  `hle_cell_gcm_get_label_address_before_init_fails_loudly` (loud
  `Error::Execution`, GCM stays `None`, label page stays unmapped).
  `hle_cell_gcm_init2_writes_context_and_config` also checks the label page is
  mapped/zeroed with the next page unmapped and records `label_addr`;
  `hle_cell_gcm_init2_handles_edge_cmd_sizes_sdk_io_and_failures` also checks
  an already-mapped label page fails loudly before any mapping and a near-limit
  `cmdSize` where local memory plus the context page fit but the label page
  pushes the total past the 256 MiB limit fails with `Error::Unsupported`
  before any mapping.
- Real EBOOT: `ps3-run /tmp/playbox-eboot.bin --disc <gta4 iso> --dkey <dkey>
  --max-steps 100000000` calls `cellGcmGetLabelAddress(0x40)` at 70,486,737
  instructions (stub `0xe766ec`, HLE PC `0x3f010158`, LR `0xa16080`); it
  returns `0x6E001400` in r3. Execution continues to 70,487,361 instructions
  and stops loudly at `cellSysutil` NID `0x887572d5` (`cellVideoOutGetState`,
  stub `0xe7680c`, HLE PC `0x3f01017c`, LR `0xa16278`; r3=0, r4=0,
  r5=`0x7ffefa18`, r6=`0x11d6040`, r7=0), exit 1.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/PS3_RESEARCH.md` (section 8l),
  `crates/tombox-ps3/src/boot.rs` preflight wording, `installer/notice.rtf`
  and `docs/DECISIONS.md` (PS3-ADR-031).
- Checks: `cargo test --release --locked -p tombox-ps3` passes (218 unit
  tests, 4 integration tests), release builds of `ps3-run`, `ps3-boot` and
  `playbox-launcher` pass, and `git diff --check` passes; temporary EBOOT
  deleted before the final reply.

---

## 2026-12-20 — Minimal cellSysutil cellVideoOutGetState; real EBOOT to cellVideoOutGetResolution

### Changes

- `ppc.rs`: added `CELL_VIDEO_OUT_STATE_SIZE`/modeled state constants and
  `hle_cell_video_out_get_state`, dispatch arm for `cellSysutil` NID
  `0x887572d5`. Primary output `(0, 0)` writes a fixed 16-byte big-endian
  `CellVideoOutState` (enabled 0, RGB 1, six zero reserved bytes, 720p
  resolutionId 2, progressive scan 1, conversion none 0, 16:9 aspect 2, two
  zero reserved bytes, 59.94 Hz refresh 1) and returns 0. Null state returns
  `CELL_VIDEO_OUT_ERROR_ILLEGAL_PARAMETER` `0x8002b222` before other checks;
  primary deviceIndex >= 1 or secondary returns
  `CELL_VIDEO_OUT_ERROR_DEVICE_NOT_FOUND` `0x8002b224`; other videoOut returns
  `CELL_VIDEO_OUT_ERROR_UNSUPPORTED_VIDEO_OUT` `0x8002b225`; an unmapped
  16-byte output fails loudly with `Error::Execution`; high 32 bits of r3-r5
  are ignored. No video backend exists.
- `imports.rs`: marked `NID_CELL_SYSUTIL_VIDEO_OUT_GET_STATE` implemented and
  added `NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION = 0xe558748d` with name
  `cellVideoOutGetResolution` for `cellSysutil` (RPCS3 `cellVideoOut.cpp`
  registers it; psdevwiki `Nids.txt` maps the NID; not implemented yet).
- Added three `exec::tests` tests:
  `hle_cell_video_out_get_state_writes_modeled_primary_state`,
  `hle_cell_video_out_get_state_validates_parameters` and
  `hle_cell_video_out_get_state_unmapped_state_fails_loudly`; 221 unit tests
  and 4 integration tests pass.
- Real EBOOT: `ps3-run ... --max-steps 100000000` calls `cellVideoOutGetState(0,
  0, 0x7ffefa18)` at 70,487,361 instructions (stub `0xe7680c`, HLE PC
  `0x3f01017c`, LR `0xa16278`); it returns 0 and writes the modeled 16-byte
  state. Execution continues 13 instructions to 70,487,374 and stops loudly at
  `cellSysutil` NID `0xe558748d` (`cellVideoOutGetResolution`, stub `0xe768ec`,
  HLE PC `0x3f010198`, LR `0xa16288`; r3=2, r4=`0x7ffefa10`, r5=`0x7ffefa18`,
  r6=`0x11d6040`, r7=0), exit 1.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/GTA_IV_ANALYSIS.md`,
  `docs/PS3_RESEARCH.md` (section 8m), `crates/tombox-ps3/src/boot.rs`
  preflight wording, `installer/notice.rtf` and `docs/DECISIONS.md`
  (PS3-ADR-032).
- Checks: `cargo test --release --locked -p tombox-ps3` passes (221 unit
  tests, 4 integration tests), release builds of `ps3-run`, `ps3-boot` and
  `playbox-launcher` pass, and `git diff --check` passes; temporary EBOOT
  deleted before the final reply.

---

## 2026-12-20 — Minimal cellSysutil cellVideoOutGetResolution; real EBOOT to cellVideoOutGetResolutionAvailability

### Changes

- `ppc.rs`: added `CELL_VIDEO_OUT_RESOLUTION_SIZE`/resolution ID constants and
  `cell_video_out_resolution` (RPCS3 `_IntGetResolutionInfo` table: 23 IDs,
  including raw IDs 0x64/0x82/0x83/0x92/0xa1), plus
  `hle_cell_video_out_get_resolution` and a dispatch arm for `cellSysutil` NID
  `0xe558748d`. Low 32 bits of r3/r4 are resolutionId and the 4-byte
  `CellVideoOutResolution *resolution` pointer (high 32 bits ignored). Null
  pointer returns `ILLEGAL_PARAMETER` `0x8002b222` first; known IDs write
  big-endian `u16 width`/`u16 height` and return 0; unknown IDs return
  `ILLEGAL_PARAMETER` `0x8002b222` without writing; an unmapped 4-byte output
  for a known ID fails loudly with `Error::Execution`. No video backend exists.
- `imports.rs`: marked `NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION` implemented
  and added `NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION_AVAILABILITY =
  0xa322db75` with name `cellVideoOutGetResolutionAvailability` for
  `cellSysutil` (RPCS3 `cellVideoOut.cpp` registers it; ps3ida `fnids.idh` and
  the psdevwiki VSH export list map the NID; not implemented yet).
- Added four `exec::tests` tests:
  `hle_cell_video_out_get_resolution_writes_modeled_resolution`,
  `hle_cell_video_out_get_resolution_maps_supported_ids`,
  `hle_cell_video_out_get_resolution_validates_parameters` and
  `hle_cell_video_out_get_resolution_unmapped_resolution_fails_loudly`;
  225 unit tests and 4 integration tests pass.
- Real EBOOT: `ps3-run ... --max-steps 100000000` calls
  `cellVideoOutGetResolution(2, 0x7ffefa10)` at 70,487,374 instructions (stub
  `0xe768ec`, HLE PC `0x3f010198`, LR `0xa16288`); it returns 0 and writes the
  modeled 4-byte 1280x720 resolution. Execution continues 69 instructions to
  70,487,443 and stops loudly at `cellSysutil` NID `0xa322db75`
  (`cellVideoOutGetResolutionAvailability`, stub `0xe7688c`, HLE PC
  `0x3f01018c`, LR `0xa16300`; r3=0, r4=2, r5=2, r6=0, r7=0), exit 1.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/GTA_IV_ANALYSIS.md`,
  `docs/PS3_RESEARCH.md` (section 8n), `crates/tombox-ps3/src/boot.rs`
  preflight wording, `installer/notice.rtf` and `docs/DECISIONS.md`
  (PS3-ADR-033).
- Checks: `cargo test --release --locked -p tombox-ps3` passes (225 unit
  tests, 4 integration tests), release builds of `ps3-run`, `ps3-boot` and
  `playbox-launcher` pass, and `git diff --check` passes; temporary EBOOT
  deleted before the final reply.

---

## 2026-12-20 — Minimal cellSysutil cellVideoOutGetResolutionAvailability; real EBOOT to cellGcmSetFlipMode

### Changes

- `ppc.rs`: added `CELL_VIDEO_OUT_ASPECT_AUTO` and
  `hle_cell_video_out_get_resolution_availability` plus a dispatch arm for
  `cellSysutil` NID `0xa322db75`. Low 32 bits of r3-r6 are videoOut,
  resolutionId, aspect and option (high 32 bits and r7 ignored). For valid
  videoOut, r3 is a boolean (0 or 1), not an error: primary output 0 returns
  1 only for resolutionId 720 (2) with aspect AUTO (0) or modeled 16:9 (2);
  all other resolution IDs/aspects and secondary output 1 return 0; other
  videoOut returns `UNSUPPORTED_VIDEO_OUT` `0x8002b225`. `option` is ignored,
  no guest memory is accessed, stereo is disabled (3D/dualview IDs stay 0),
  and no video backend exists.
- `imports.rs`: marked `NID_CELL_SYSUTIL_VIDEO_OUT_GET_RESOLUTION_AVAILABILITY`
  implemented and added `NID_CELL_GCM_SET_FLIP_MODE = 0x4ae8d215` with name
  `cellGcmSetFlipMode` for `cellGcmSys` (RPCS3 `cellGcmSys.cpp`
  `REG_FUNC(cellGcmSys, cellGcmSetFlipMode)`; ps3ida `fnids.idh` and the
  psdevwiki VSH export list agree; not implemented yet).
- Added three `exec::tests` tests:
  `hle_cell_video_out_get_resolution_availability_accepts_modeled_primary_mode`,
  `hle_cell_video_out_get_resolution_availability_rejects_unavailable_modes`
  and
  `hle_cell_video_out_get_resolution_availability_rejects_unsupported_video_out`;
  228 unit tests and 4 integration tests pass.
- Real EBOOT: `ps3-run ... --max-steps 100000000` calls
  `cellVideoOutGetResolutionAvailability(0, 2, 2, 0)` at 70,487,443
  instructions (stub `0xe7688c`, HLE PC `0x3f01018c`, LR `0xa16300`); it
  returns 1 for the modeled primary 720p 16:9 mode. Execution continues 92
  instructions to 70,487,535 and stops loudly at `cellGcmSys` NID `0x4ae8d215`
  (`cellGcmSetFlipMode`, stub `0xe7658c`, HLE PC `0x3f01012c`, LR `0xa16464`;
  r3=2 (VSYNC), r4=`0x500`, r5=`0x2d0`, r6=`0x19f4ebc`, r7=`0x19f4ec0`),
  exit 1.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/GTA_IV_ANALYSIS.md`,
  `docs/PS3_RESEARCH.md` (section 8o), `crates/tombox-ps3/src/boot.rs`
  preflight wording, `installer/notice.rtf` and `docs/DECISIONS.md`
  (PS3-ADR-034).
- Checks: `cargo test --release --locked -p tombox-ps3` passes (228 unit
  tests, 4 integration tests), release builds of `ps3-run`, `ps3-boot` and
  `playbox-launcher` pass, and `git diff --check` passes; temporary EBOOT
  deleted before the final reply.

---

## 2026-12-20 — Minimal cellGcmSys cellGcmSetFlipMode; real EBOOT to cellGcmSetDisplayBuffer

### Changes

- `ppc.rs`: added `hle_cell_gcm_set_flip_mode` and a dispatch arm for
  `cellGcmSys` NID `0x4ae8d215`, plus `CELL_GCM_DISPLAY_VSYNC = 2` and a
  `Ppc64::requested_vsync` boolean independent of GCM init. Low 32 bits of r3
  are mode; high 32 bits ignored; stores `requested_vsync = (mode == 2)` and
  clears it for all other modes. Leaves all 64 bits of r3 unchanged, checks
  no GCM init, returns no error, accesses no guest memory, and no RSX backend
  consumes the boolean.
- `imports.rs`: marks NID `0x4ae8d215` implemented and adds next
  `cellGcmSys` NID `0xa53d12ae` as `cellGcmSetDisplayBuffer` (RPCS3
  `cellGcmSys.cpp` `REG_FUNC(cellGcmSys, cellGcmSetDisplayBuffer)`; ps3ida
  `fnids.idh` agrees; not implemented yet).
- Added `hle_cell_gcm_set_flip_mode_tracks_requested_vsync` covering NID name
  mappings, VSYNC and non-VSYNC modes, high-bit masking, r3 preservation,
  before/after GCM init and no GCM state/memory creation; 229 unit tests and
  4 integration tests pass.
- Real EBOOT: `ps3-run ... --max-steps 100000000` calls `cellGcmSetFlipMode(2)`
  at 70,487,535 instructions (stub `0xe7658c`, HLE PC `0x3f01012c`, LR
  `0xa16464`; r3=2 (VSYNC), r4=`0x500`, r5=`0x2d0`, r6=`0x19f4ebc`,
  r7=`0x19f4ec0`), which records `requested_vsync=true`. Execution continues
  28,889 instructions to 70,516,424 and stops loudly at `cellGcmSys` NID
  `0xa53d12ae` (`cellGcmSetDisplayBuffer`, stub `0xe7660c`, HLE PC
  `0x3f01013c`, LR `0xa1667c`; r3=0 id, r4=`0x400000` offset, r5=`0x1400`
  pitch, r6=`0x500` width, r7=`0x2d0` height), exit 1.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/GTA_IV_ANALYSIS.md`,
  `docs/PS3_RESEARCH.md` (section 8p), `crates/tombox-ps3/src/boot.rs`
  preflight wording, `installer/notice.rtf` and `docs/DECISIONS.md`
  (PS3-ADR-035).
- Checks: `cargo test --release --locked -p tombox-ps3` passes (229 unit
  tests, 4 integration tests), release builds of `ps3-run`, `ps3-boot` and
  `playbox-launcher` pass, and `git diff --check` passes; temporary EBOOT
  deleted before the final reply.

---

## 2026-12-20 — Minimal cellGcmSys cellGcmSetDisplayBuffer; real EBOOT to cellSysutil cellVideoOutConfigure

### Changes

- `ppc.rs`: added `CELL_GCM_MAX_DISPLAY_BUFFERS = 8`,
  `CellGcmDisplayInfo { offset, pitch, width, height }`, and
  `CellGcmState.display_buffers` / `display_buffers_count` (zeroed at init);
  added `hle_cell_gcm_set_display_buffer` and dispatch arm for `cellGcmSys` NID
  `0xa53d12ae`. Low 8 bits of r3 are id; low 32 bits of r4-r7 are
  offset/pitch/width/height; high bits ignored. `id > 7` returns
  `CELL_GCM_ERROR_FAILURE` `0x802100ff` first (also before init); a valid call
  before init fails loudly ("GCM is not initialized"); after init it records
  the slot, raises the count to at least `id + 1`, and returns 0. No
  guest-visible display-info array or RSX consumer exists.
- `imports.rs`: marks NID `0xa53d12ae` implemented and adds next `cellSysutil`
  NID `0x0bae8772` as `cellVideoOutConfigure` (RPCS3 `cellVideoOut.cpp`
  signature; ps3ida `fnids.idh` agrees; not implemented yet).
- Added `hle_cell_gcm_set_display_buffer_records_slots_and_count` and
  `hle_cell_gcm_set_display_buffer_validates_id_and_requires_init` covering
  NID name mappings, slot writes/overwrites, count high-water behavior, high
  bit masking, `id > 7` errors, loud pre-init failure, and invalid calls leaving
  state unchanged; 231 unit tests and 4 integration tests pass.
- Real EBOOT: `ps3-run ... --max-steps 100000000` calls
  `cellGcmSetDisplayBuffer(0, 0x400000, 0x1400, 0x500, 0x2d0)` at 70,516,424
  instructions (stub `0xe7660c`, HLE PC `0x3f01013c`, LR `0xa1667c`; r3=0 id,
  r4=`0x400000` offset, r5=`0x1400` pitch, r6=`0x500` width, r7=`0x2d0`
  height), which returns 0 and records display buffer 0. Execution continues
  87 instructions to 70,516,511 and stops loudly at `cellSysutil` NID
  `0x0bae8772` (`cellVideoOutConfigure`, stub `0xe7676c`, HLE PC `0x3f010168`,
  LR `0xa16718`; r3=0 videoOut, r4=`0x7ffefa28` config pointer, r5=0 option,
  r6=1 waitForEvent, r7=`0x2d0`), exit 1.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/GTA_IV_ANALYSIS.md`,
  `docs/PS3_RESEARCH.md` (section 8q), `crates/tombox-ps3/src/boot.rs`
  preflight wording, `installer/notice.rtf` and `docs/DECISIONS.md`
  (PS3-ADR-036).
- Checks: `cargo test --release --locked -p tombox-ps3` passes (231 unit
  tests, 4 integration tests), release builds of `ps3-run`, `ps3-boot` and
  `playbox-launcher` pass, and `git diff --check` passes; temporary EBOOT
  deleted before the final reply.

---

## 2026-12-20 — Minimal cellSysutil cellVideoOutConfigure; real EBOOT to cellGcmSys cellGcmAddressToOffset

### Changes

- `ppc.rs`: added `CELL_VIDEO_OUT_CONFIGURATION_SIZE = 16`,
  `CELL_VIDEO_OUT_ASPECT_4_3 = 1`, `ILLEGAL_CONFIGURATION`,
  `UNSUPPORTED_DISPLAY_MODE`, `CellVideoOutConfig` and
  `Ppc64.video_out_config`; added `hle_cell_video_out_configure` and a
  dispatch arm for `cellSysutil` NID `0x0bae8772`. Low 32 bits of r3-r6 are
  videoOut, config pointer, option and waitForEvent; high bits ignored. The
  handler checks in RPCS3 order: null config -> `ILLEGAL_PARAMETER`
  `0x8002b222`; zero pitch -> `PARAMETER_OUT_OF_RANGE` `0x8002b223`;
  resolutionId 0x92/0xa1 -> `ILLEGAL_CONFIGURATION` `0x8002b221`; unknown ID or
  ID >= 0x81 with stereo disabled -> `UNSUPPORTED_DISPLAY_MODE` `0x8002b226`.
  Success records resolutionId/format/pitch and resolved aspect (4:3 stays
  4:3, AUTO/unknown becomes modeled 16:9), sets `requested_vsync = true` and
  returns 0; `videoOut`, `option`, `waitForEvent`, format and aspect are not
  validated and `option` is never dereferenced. An unmapped 16-byte config
  fails loudly. `cellVideoOutGetState` now reports the recorded
  resolutionId/aspect for primary device 0, defaulting to 720p/16:9.
- `imports.rs`: marks NID `0x0bae8772` implemented and adds the next
  `cellGcmSys` NID `0x21ac3697` as `cellGcmAddressToOffset` (RPCS3
  `REG_FUNC(cellGcmSys, cellGcmAddressToOffset)`, ps3ida `fnids.idh` and
  sp00nznet flow `imports.json` agree; not implemented yet).
- Added four `exec::tests` tests:
  `hle_cell_video_out_configure_records_config_and_updates_state`,
  `hle_cell_video_out_configure_accepts_normal_modes_and_resolves_aspects`,
  `hle_cell_video_out_configure_validates_config_order_and_state` and
  `hle_cell_video_out_configure_unmapped_config_fails_loudly`; 235 unit tests
  and 4 integration tests pass.
- Real EBOOT: `ps3-run ... --max-steps 100000000` reaches
  `cellVideoOutConfigure(0, 0x7ffefa28, 0, 1)` at 70,516,511 instructions
  (stub `0xe7676c`, HLE PC `0x3f010168`, LR `0xa16718`; r3=0 videoOut,
  r4=`0x7ffefa28` config pointer, r5=0 option, r6=1 waitForEvent, r7=`0x2d0`);
  it is accepted and no longer stops execution. Execution continues 59,471
  instructions to 70,575,982 and stops loudly at `cellGcmSys` NID `0x21ac3697`
  (`cellGcmAddressToOffset`, stub `0xe7652c`, HLE PC `0x3f010120`, LR
  `0xa0a358`; r3=`0xc0b08000` address, r4=`0x40087604` offset pointer,
  r5=`0x40087980`, r6=`0x40087980`, r7=`0x40087940`, r8=`0x40087940`,
  r9=`0x40087600`, r10=`0x40087980`, r11=`0x40087600`, r12=`0x3f000240`,
  r29=`0x400000`), exit 1.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/GTA_IV_ANALYSIS.md`,
  `docs/PS3_RESEARCH.md` (section 8r), `crates/tombox-ps3/src/boot.rs`
  preflight wording, `installer/notice.rtf` and `docs/DECISIONS.md`
  (PS3-ADR-037).
- Checks: `cargo test --release --locked -p tombox-ps3` passes (235 unit
  tests, 4 integration tests), release builds of `ps3-run`, `ps3-boot` and
  `playbox-launcher` pass, and `git diff --check` passes; temporary EBOOT
  deleted before the final reply.

---

## 2026-12-20 - Minimal cellGcmSys cellGcmAddressToOffset

### Changes

- `ppc.rs`: added `hle_cell_gcm_address_to_offset` and a dispatch arm for
  `cellGcmSys` NID `0x21ac3697`. Low 32 bits of r3/r4 are address and output
  pointer (high bits ignored); before GCM init it fails loudly with
  `Error::Execution("HLE cellGcmSys cellGcmAddressToOffset: GCM is not
  initialized")`. `address - local_address` (32-bit wrapping) maps to local
  offset when below `local_size`; otherwise the 1 MiB EA page `address >> 20`
  indexes the `0xC00`-entry `ea_to_io` table and accepts `(io_page << 20) |
  (address & 0xFFFFF)` only when `io_page << 20` is below `0x10000000` (256
  MiB). An unmapped `0xffff` sentinel, an EA page outside the table or an IO
  page at or above 256 MiB returns `CELL_GCM_ERROR_FAILURE` `0x802100ff` before
  any output-pointer check and without writing `*offset`. Success writes the
  big-endian u32 offset, returns 0 in r3, and fails loudly for a null or
  unmapped 4-byte output range. No RSX IO space or consumer exists.
- `imports.rs`: marks NID `0x21ac3697` implemented and promotes the next
  blocker NID `0x68aaeba9` to
  `pub const NID_CELL_SPURS_JOB_GUARD_INITIALIZE: u32 = 0x68aa_eba9`, named
  `cellSpursJobGuardInitialize` in `nid_name` (no handler).
- Added five `exec::tests` tests:
  `hle_cell_gcm_address_to_offset_maps_local_and_main_memory`,
  `hle_cell_gcm_address_to_offset_rejects_unmapped_addresses_before_output_checks`,
  `hle_cell_gcm_address_to_offset_success_validates_output_pointer`,
  `hle_cell_gcm_address_to_offset_before_init_fails_loudly` and
  `hle_cell_gcm_address_to_offset_enforces_io_page_limit`; 240 unit tests and
  4 integration tests pass.
- Real EBOOT: `ps3-run ... --max-steps 100000000` calls
  `cellGcmAddressToOffset(0xc0b08000, 0x40087604)` at 70,575,982 instructions
  (stub `0xe7652c`, HLE PC `0x3f010120`, LR `0xa0a358`; r3=`0xc0b08000`
  address, r4=`0x40087604` offset pointer, r5=`0x40087980`, r6=`0x40087980`,
  r7=`0x40087940`, r8=`0x40087940`, r9=`0x40087600`, r10=`0x40087980`,
  r11=`0x40087600`, r12=`0x3f000240`, r29=`0x400000`); it succeeds, writing
  local offset `0x00b08000` big-endian to `0x40087604` and returning 0.
  Execution continues 63,534 instructions to 70,639,516 and stops loudly at
  `cellSpurs` NID `0x68aaeba9` (`cellSpursJobGuardInitialize`, stub `0xe76e8c`,
  HLE PC `0x3f01024c`, LR `0xa0a774`; r3=`0x40087a00` job guard pointer,
  r4=`0x4008c080`, r5=1, r6=0, r7=1, r8=4, r9=`0x7ffef950`, r10=5, r11=5,
  r12=`0x3f000498`, r29=0), exit 1.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/GTA_IV_ANALYSIS.md`,
  `docs/PS3_RESEARCH.md` (section 8s), `crates/tombox-ps3/src/boot.rs`
  preflight wording, `installer/notice.rtf`, `docs/DECISIONS.md` (PS3-ADR-038)
  and the committed `AI_README.md` handoff.
- Checks: `cargo test --release --locked -p tombox-ps3` passes (240 unit
  tests, 4 integration tests), `cargo build --release --locked -p tombox-ps3
  --bin ps3-inspect --bin ps3-run --bin ps3-boot` passes, `cargo build --release
  --locked -p tombox-launcher` passes, `cargo test --release --locked -p
  tombox-launcher` passes (11 tests), and `git diff --check` passes; temporary
  files deleted before the final reply. The commit also includes the
  pre-existing uncommitted 2026-12-19/2026-12-20 PS3 work (`imports.rs`,
  `spu.rs`, modified source and docs).

---

## 2026-12-20 - Minimal cellSpurs cellSpursJobGuardInitialize

### Changes

- `ppc.rs`: added `CELL_SPURS_JOB_GUARD_SIZE = 0x80`,
  `CELL_SPURS_MAX_WORKLOAD2 = 32`, `hle_cell_spurs_job_guard_initialize` and a
  dispatch arm for `cellSpurs` NID `0x68aaeba9`. Low 32 bits of r3-r5 are
  jobChain, jobGuard and notifyCount, and low 8 bits of r6/r7 are
  requestSpuCount and autoReset; high bits ignored. Check order: null jobChain
  or jobGuard returns `CELL_SPURS_JOB_ERROR_NULL_POINTER` `0x80410a11`; either
  pointer not 128-byte aligned returns `CELL_SPURS_JOB_ERROR_ALIGN`
  `0x80410a10`; the mapped 0x110-byte job chain is required (else loud
  `Error::Execution`) and `workloadId` at +0x74 >= 32 returns
  `CELL_SPURS_JOB_ERROR_INVAL` `0x80410a02`; the mapped 0x80-byte job guard is
  required (else loud `Error::Execution`), then zeroed and filled with
  `ncount0` +0x00 and `ncount1` +0x04 = notifyCount, `jobChain` +0x08,
  `requestSpuCount` +0x10 and `autoReset` +0x20 zero-extended to u32, `zero`
  +0x30 = 0, returning 0 in r3. Errors leave the guard untouched. No job chain
  or guard is executed.
- `imports.rs`: marks NID `0x68aaeba9` (`cellSpursJobGuardInitialize`)
  implemented and promotes the next blocker `cellSpurs` NID `0x00af2519` to
  `pub const NID_CELL_SPURS_JOB_GUARD_RESET: u32 = 0x00af_2519`, named
  `cellSpursJobGuardReset` in `nid_name` (no handler).
- Added three `exec::tests` tests:
  `hle_cell_spurs_job_guard_initialize_records_guard_fields`,
  `hle_cell_spurs_job_guard_initialize_validates_order_and_state` and
  `hle_cell_spurs_job_guard_initialize_unmapped_pointers_fail_loudly`; 243 unit
  tests and 4 integration tests pass.
- Real EBOOT: `ps3-run ... --max-steps 100000000` calls
  `cellSpursJobGuardInitialize(0x40087a00, 0x4008c080, 1, 0, 1)` at 70,639,516
  instructions (stub `0xe76e8c`, HLE PC `0x3f01024c`, LR `0xa0a774`;
  r3=`0x40087a00` job chain pointer, r4=`0x4008c080` job guard pointer, r5=1
  notifyCount, r6=0 requestSpuCount, r7=1 autoReset, r8=4, r9=`0x7ffef950`,
  r10=5, r11=5, r12=`0x3f000498`, r29=0); it succeeds, clearing/filling the
  0x80-byte job guard and returning 0. Execution continues 17 instructions to
  70,639,533 and stops loudly at `cellSpurs` NID `0x00af2519`
  (`cellSpursJobGuardReset`, stub `0xe76d2c`, HLE PC `0x3f010220`, LR
  `0xa0a72c`; r3=`0x4008c080` job guard pointer, r4=`0x4008c080`, r5=0, r6=0,
  r7=1, r8=4, r9=`0x7ffef950`, r10=5, r11=5, r12=`0x3f000440`, r29=0), exit 1.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/GTA_IV_ANALYSIS.md`,
  `docs/PS3_RESEARCH.md` (section 8t), `crates/tombox-ps3/src/boot.rs`
  preflight wording, `installer/notice.rtf`, `docs/DECISIONS.md` (PS3-ADR-039)
  and `AI_README.md`.
- Checks: `cargo test --release --locked -p tombox-ps3` passes (243 unit
  tests, 4 integration tests), `cargo build --release --locked -p tombox-ps3
  --bin ps3-inspect --bin ps3-run --bin ps3-boot` passes, `cargo build --release
  --locked -p tombox-launcher` passes, `cargo test --release --locked -p
  tombox-launcher` passes (11 tests), and `git diff --check` passes; temporary
  files deleted before the final reply.

---

## 2026-12-20 - Minimal cellSpurs cellSpursJobGuardReset

### Changes

- `ppc.rs`: added `hle_cell_spurs_job_guard_reset` and a dispatch arm for
  `cellSpurs` NID `0x00af2519` after the Initialize arm. The low 32 bits of r3
  are the job guard pointer (high bits ignored). Null returns
  `CELL_SPURS_JOB_ERROR_NULL_POINTER` `0x80410a11` first; a pointer not
  128-byte aligned returns `CELL_SPURS_JOB_ERROR_ALIGN` `0x80410a10`; then the
  mapped 0x80-byte job guard is required (else loud `Error::Execution` naming
  `cellSpursJobGuardReset` and the pointer). On success it copies the
  big-endian u32 `ncount1` at +0x04 to `ncount0` at +0x00, leaves all other
  guard bytes untouched and returns 0 in r3.
- `imports.rs`: marks NID `0x00af2519` (`cellSpursJobGuardReset`) implemented
  and promotes the next blocker `cellSpurs` NID `0xf31731bb` to
  `pub const NID_CELL_SPURS_RUN_JOB_CHAIN: u32 = 0xf317_31bb`, named
  `cellSpursRunJobChain` in `nid_name` by replacing the hardcoded name (named
  only, no handler or dispatch arm).
- Added three `exec::tests` tests:
  `hle_cell_spurs_job_guard_reset_copies_ncount1_to_ncount0`,
  `hle_cell_spurs_job_guard_reset_validates_order_and_state` and
  `hle_cell_spurs_job_guard_reset_unmapped_pointer_fails_loudly`.
- Real EBOOT: `ps3-run ... --max-steps 100000000` calls
  `cellSpursJobGuardReset(0x4008c080)` at 70,639,533 instructions (stub
  `0xe76d2c`, HLE PC `0x3f010220`, LR `0xa0a72c`; r3=`0x4008c080` job guard
  pointer, r4=`0x4008c080`, r5=0, r6=0, r7=1, r8=4, r9=`0x7ffef950`, r10=5,
  r11=5, r12=`0x3f000440`, r29=0); it succeeds, restoring `ncount0` from
  `ncount1` and returning 0. Execution continues 680 instructions to
  70,640,213 and stops loudly at `cellSpurs` NID `0xf31731bb`
  (`cellSpursRunJobChain`, stub `0xe7710c`, HLE PC `0x3f01029c`, LR
  `0xa0a6b0`; r3=`0x40087a00` job chain pointer, r4=`0x4008c800`, r5=0, r6=0,
  r7=1, r8=4, r9=`0x10`, r10=5, r11=5, r12=`0x3f000538`, r29=`0x780`), exit 1.
  Error text: `execution stopped at PC 0x3f01029c after 70640213 instruction(s):
  unsupported: PRX import cellSpurs NID 0xf31731bb (cellSpursRunJobChain)
  (stub 0xe7710c) is not implemented (HLE dispatch at PC 0x3f01029c)`.
- Docs updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
  `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/GTA_IV_ANALYSIS.md`,
  `docs/PS3_RESEARCH.md` (section 8u), `crates/tombox-ps3/src/boot.rs`
  preflight wording and tests, `installer/notice.rtf`, `docs/DECISIONS.md`
  (PS3-ADR-040) and `AI_README.md`.
- Checks: `cargo test --release --locked -p tombox-ps3` passes (246 unit tests,
  4 integration tests), `cargo build --release --locked -p tombox-ps3 --bin
  ps3-inspect --bin ps3-run --bin ps3-boot` passes, `cargo build --release
  --locked -p tombox-launcher` passes, `cargo test --release --locked -p
  tombox-launcher` passes (11 tests), and `git diff --check` exits 0 (only
  LF/CRLF working-copy warnings); temporary files deleted before the final
  reply.

---

## 2026-12-20 - Minimal cellSpurs cellSpursRunJobChain

### Changes

- `ppc.rs`: added `hle_cell_spurs_run_job_chain` and a dispatch arm for
  `cellSpurs` NID `0xf31731bb` after the JobGuardReset arm, plus error
  constants (`CELL_SPURS_JOB_ERROR_PERM/STAT`,
  `CELL_SPURS_POLICY_MODULE_ERROR_ALIGN/NULL_POINTER`), `CELL_SPURS_JOB_REVISION_1`,
  `CELL_SPURS_WKL_STATE_RUNNABLE`, signal/state/exception offsets. The low 32
  bits of r3 are the job chain pointer (high bits ignored). Validation follows
  RPCS3 order: null -> `CELL_SPURS_JOB_ERROR_NULL_POINTER` `0x80410a11`;
  not 128-byte aligned -> `CELL_SPURS_JOB_ERROR_ALIGN` `0x80410a10`; the
  mapped 0x110-byte job chain is required (else loud `Error::Execution` naming
  the call and pointer); `workloadId` at +0x74 >= 32 ->
  `CELL_SPURS_JOB_ERROR_INVAL` `0x80410a02`; `jmVer` at +0x2d <= 1 ->
  `CELL_SPURS_JOB_ERROR_PERM` `0x80410a09`. It reads the big-endian u64
  `spurs` pointer at +0x78 (low 32 bits used): null or misaligned returns the
  WakeUp policy error `0x80410811`/`0x80410810` unchanged without
  dereferencing; an aligned pointer requires the mapped prefix through +0xd70
  (else loud `Error::Execution`). The ignored `SendWorkloadSignal` result is
  modeled by setting bit `0x8000 >> (wid % 16)` in `wklSignal1` (+0x70) or
  `wklSignal2` (+0x78) only for a valid workload (`flags1` +0x74 /
  `SF1_32_WORKLOADS`, `wklEnabled` +0xb0, clear exception +0xd6c and state
  RUNNABLE=2 in `wklState1`/`wklState2` +0x80/+0xd0). `WakeUp` returns
  `CELL_SPURS_JOB_ERROR_STAT` `0x80410a0f` on a nonzero exception, otherwise
  sets `handlerDirty` (+0xd64) = 1 and returns 0. No handler thread exists, so
  `handlerWaiting` is left untouched.
- `imports.rs`: marks NID `0xf31731bb` (`cellSpursRunJobChain`) implemented;
  no new NID was added because the next stop is not an import.
- Added three `exec::tests` tests:
  `hle_cell_spurs_run_job_chain_signals_workload_and_marks_handler_dirty`,
  `hle_cell_spurs_run_job_chain_validates_order_and_state` and
  `hle_cell_spurs_run_job_chain_unmapped_pointers_fail_loudly`.
- Real EBOOT: after `cellSpursJobGuardReset` succeeds at 70,639,533
  instructions, execution continues 680 instructions and calls
  `cellSpursRunJobChain(0x40087a00)` at 70,640,213 instructions (stub
  `0xe7710c`, HLE PC `0x3f01029c`, LR `0xa0a6b0`; r3=`0x40087a00` job chain
  pointer, r4=`0x4008c800`, r5=0, r6=0, r7=1, r8=4, r9=`0x10`, r10=5, r11=5,
  r12=`0x3f000538`, r29=`0x780`). The job chain has `jmVer=2`, `workloadId=6`
  and spurs pointer `0x1939b80`; the modeled SPURS has `flags1=0`,
  `wklEnabled=0xffff`, `exception=0`, `handlerWaiting=0`, `wklState1[6]=0`.
  The call succeeds: `handlerDirty=1` and r3=0 at 70,640,214 instructions; no
  workload signal bit is set because the state model registers no workload
  state. Execution continues 199,740 instructions and stops at 70,839,954
  instructions with `Error::Execution("unmapped memory write at
  0xc0f08080")`, exit 1 (PC `0x6fa398`, LR `0xa20174`, instruction word
  `0xf8e60000` = `std r7,0(r6)`, r6=`0xc0f08080`, r7=`0x81e9c00000000`).
  A probe traced the address to `add r0,r0,r9` at PC `0x95f514`
  (`r0=0xc0000000`, `r9=0xf08080`): local offset `0xf08080` is inside the
  recorded local size `0x0F200000` but beyond the `0x301000` bytes mapped by
  `cellGcmInit2_xB70B4AD3` at `0xC0000000`; mapping the full local size would
  exceed the modeled 256 MiB memory limit. This next blocker is non-import.
- Docs updated: `README.md`, `CLAUDE.md`, `AI_README.md`,
  `docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
  `docs/GTA_IV_ANALYSIS.md`, `docs/PS3_RESEARCH.md` (section 8v),
  `crates/tombox-ps3/src/boot.rs` preflight wording, `installer/notice.rtf` and
  `docs/DECISIONS.md` (PS3-ADR-041).
- Checks: `cargo test --release --locked -p tombox-ps3` passes (249 unit tests,
  4 integration tests), `cargo build --release --locked -p tombox-ps3 --bin
  ps3-inspect --bin ps3-run --bin ps3-boot` passes, `cargo build --release
  --locked -p tombox-launcher` passes, `cargo test --release --locked -p
  tombox-launcher` passes (11 tests), and `git diff --check` exits 0 (only
  LF/CRLF working-copy warnings); temporary files deleted before the final
  reply.