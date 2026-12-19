# CLAUDE.md — TomBox PlayStation 3 port

## Mission

Port TomBox to the PlayStation 3. The first test target is the PS3 disc
`Grand Theft Auto IV (USA)` (`BLUS30127`) at
`C:\Users\shyew\Downloads\PlayBox\GTAIV\Grand Theft Auto IV (USA) (En,Fr,De,Es,It).iso`.

TomBox began as an Xbox Series X|S compatibility runtime for Windows x64. That
progress record was reset on 2026-12-18 and archived under `docs/xbox/`. The
Xbox-era crates stay in the tree as legacy reference; they are not part of the
PS3 port.

## Platform facts that drive the design

- PS3 CPU: Cell Broadband Engine. One 64-bit big-endian PowerPC PPE (2 threads)
  and eight SPUs (seven usable, six available to games). The SPU ISA is separate.
- PS3 GPU: RSX (NV47/7800-class), 256 MB GDDR3.
- PS3 executables: SELF wrapper around ELF64 big-endian `EM_PPC64` (21);
  `ET_EXEC` for applications, `ET_DYN` for PRX modules. PRX imports use 32-bit
  NIDs resolved against system libraries.
- PS3 discs: hybrid ISO9660 + UDF 2.50 with a Metadata Partition.
- TomBox's Xbox model (native x86-64 execution, D3D12.x shim) does not apply to
  PS3. PS3 code needs CPU emulation (PPE + SPUs), an RSX GPU backend and a
  PRX/NID system-library layer.

## Non-negotiable rules

1. Evidence over confidence. Tag claims: observed, documented, inferred,
   hypothesis, implemented, compiles, unit-tested, integration-tested, verified.
2. No fake progress. No stubs reported as done, no hardcoded success, no tests
   that only check that the program builds, no silent failure handling.
3. Fail loud. Unsupported features produce an explicit error naming the feature.
4. No console-security circumvention, key extraction or package decryption.
   The SELF parser reads plaintext headers only; encrypted payloads are
   reported as unsupported.
5. Preserve the user's work. Do not delete legacy code or data without need.
6. Keep game data out of source control.

## Current state (2026-12-18)

- `crates/tombox-ps3`: disc reader (UDF 2.50 + ISO9660), PARAM.SFO, ELF64 PPC64,
  SELF plaintext wrapper, Cell PPE interpreter (`ppc.rs`), LV2 syscall subset
  (`lv2.rs`), game execution (`exec.rs`: `EBOOT.BIN` -> `run_disc`/`run_bytes`),
  RSX CgBinaryProgram parsing and GLSL 330 translation (`rsx.rs`), shader
  precompilation (`shaders.rs`: scans EBOOT.BIN and loose files, writes
  `<vp|fp>-<sha256>.glsl` + `manifest.txt`), RAGE package parser (`rpf.rs`:
  plaintext RPF2/RPF3 header, table of contents, directory tree, data extent
  checks and uncompressed binary files; no decryption or decompression),
  fail-loud boot preflight. 118 unit tests and 4 integration tests pass.
- `ps3-inspect`, `ps3-boot` and `ps3-run` binaries.
- `crates/tombox-launcher`: Windows launcher (`playbox-launcher.exe`, eframe
  GUI + headless flags) with a saved game folder, `.iso` list, "Compile
  Shaders Now", "Compile shaders on launch" and "Launch Game". Launch calls
  `tombox_ps3::boot::preflight`, then `tombox_ps3::run_disc` with the LV2
  subset and reports TTY output, exit code or step limit; shader compilation
  calls `tombox_ps3::shaders::precompile` into
  `%LOCALAPPDATA%\PlayBox\shader-cache`. 10 unit tests. Packaged as a
  per-user MSI with a user-selectable install folder
  (`installer/PlayBoxLauncher.wxs`, `tools/build-launcher-msi.sh`); the exe
  and MSI are signed with a self-signed `CN=PlayBox` certificate
  (`tools/create-self-signed-cert.sh`, `tools/sign-artifact.sh`,
  `installer/playbox-codesign.cer`).
- Cell PPE interpreter: integer, branch, integer load/store and basic
  floating-point subset for plain ELF64 PPC64 `ET_EXEC`. Runs the 17-instruction
  test ELF `crates/tombox-ps3/tests/fixtures/ppc64-sum.elf` (sum 1..10 = 55,
  function call, store, loop). `sc` dispatches to `lv2.rs` (syscalls 1, 3, 22,
  26, 41, 141, 142, 144, 145, 147, 149, 348, 349, 402, 403); `run()` stops
  when the guest exits. Other syscalls, unsupported instructions, SPRs,
  invalid forms and non-default FPSCR rounding for arithmetic fail loudly;
  FPSCR exception flags and alignment exceptions are not modelled.
- Test disc: metadata valid (GTA IV, BLUS30127, BOOTABLE 1) and the image is a
  retail disc dump. Its game data is encrypted at the disc sector layer
  (sector 0 region table: sectors 0x69f..0x521840 encrypted; EBOOT.BIN at
  sector 0x517cba and all 38 .rpf packages start there), with nested SELF and
  RAGE encryption. No plaintext SELF/ELF/RPF header is present; decryption is
  out of scope (rule 4).
- Not started: Cell SPU emulation, PRX/NID HLE, ET_DYN/PRX loading, RPF
  entry decompression, RAGE resource extraction, shader scanning inside
  `.rpf` packages, RSX GPU command stream and drawing, audio, input, storage,
  threads and filesystem syscalls.

## Next steps

1. Validate the parsers, execution and shader translation on a decrypted or
   plaintext disc image with real SELF/RPF/shader payloads (the retail test
   disc's payloads are encrypted and decryption is out of scope, so game
   execution and shader precompile are tested with synthetic fixtures only).
2. Parse PRX module info and NID import/export tables; add ET_DYN/PRX loading.
3. Scan uncompressed shader files inside plaintext RPF2/RPF3 packages from
   `shaders.rs` (the parser in `rpf.rs` reads headers, trees and uncompressed
   binary files; decompression and resource extraction are not implemented).
4. Expand the Cell PPE interpreter (exceptions, time base, atomics, remaining
   instructions), LV2 syscalls (threads, filesystem) and start the SPU
   interpreter.
5. Feed the translated GLSL 330 shaders to an RSX GPU backend (command stream
   decoding, drawing).
6. Keep docs synchronized with the implementation.
