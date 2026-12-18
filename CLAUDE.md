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
  SELF plaintext wrapper, Cell PPE interpreter (`ppc.rs`), fail-loud boot
  preflight, RSX shader precompilation hook (`shaders.rs`, fails loudly).
  53 unit tests and 4 integration tests pass.
- `ps3-inspect`, `ps3-boot` and `ps3-run` binaries.
- `crates/tombox-launcher`: Windows launcher (`playbox-launcher.exe`, eframe
  GUI + headless flags) with a saved game folder, `.iso` list, "Compile
  Shaders Now", "Compile shaders on launch" and "Launch Game". Launch calls
  `tombox_ps3::boot::preflight`; shader compilation calls
  `tombox_ps3::shaders::precompile`. Both fail loudly while the execution
  backend and RSX shader translator are missing. 5 unit tests. Packaged as a
  per-user MSI with a user-selectable install folder
  (`installer/PlayBoxLauncher.wxs`, `tools/build-launcher-msi.sh`).
- Cell PPE interpreter: integer, branch, integer load/store and basic
  floating-point subset for plain ELF64 PPC64 `ET_EXEC`. Runs the 17-instruction
  test ELF `crates/tombox-ps3/tests/fixtures/ppc64-sum.elf` (sum 1..10 = 55,
  function call, store, loop). Unsupported instructions, SPRs, invalid forms,
  non-default FPSCR rounding for arithmetic and `sc` fail loudly; FPSCR
  exception flags and alignment exceptions are not modelled.
- Test disc: metadata valid (GTA IV, BLUS30127, BOOTABLE 1); EBOOT.BIN and all
  38 .rpf packages are high-entropy filler, not valid SELF/RPF data.
- Not started: Cell SPU emulation, LV2 syscalls, PRX/NID HLE, ET_DYN/PRX
  loading, RSX GPU, shader translation, audio, input, storage.

## Next steps

1. Validate the parsers on a disc with real SELF/RPF payloads (or a decrypted
   homebrew ELF fixture).
2. Parse PRX module info and NID import/export tables; add ET_DYN/PRX loading.
3. Add RPF2/RPF3 header parsing for GTA IV packages.
4. Expand the Cell PPE interpreter (exceptions, time base, atomics, remaining
   instructions) and start the SPU interpreter.
5. Keep docs synchronized with the implementation.
