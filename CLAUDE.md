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
4. You are absolutley allowed to decrypt files if needed. Only thing is do not give decrypted files to github users (you can give decrypted items from the launcher)
5. Preserve the user's work. Do not delete legacy code or data without need.
6. Keep game data out of source control.

## Current state (2026-12-19)

- `crates/tombox-ps3`: disc reader (UDF 2.50 + ISO9660), PARAM.SFO, ELF64 PPC64,
  SELF plaintext wrapper, Cell PPE interpreter (`ppc.rs`), LV2 syscall subset
  (`lv2.rs`), game execution (`exec.rs`: `EBOOT.BIN` -> `run_disc`/`run_bytes`),
  RSX CgBinaryProgram parsing and GLSL 330 translation (`rsx.rs`), shader
  precompilation (`shaders.rs`: scans EBOOT.BIN and loose files, writes
  `<vp|fp>-<sha256>.glsl` + `manifest.txt`), AES-128/256 + CBC and the GTA IV
  RAGE block cipher (`crypto.rs`), disc-sector decryption on read with a
  supplied per-disc key (`disc.rs`: `DiscKey`, `DiscImage::open_with_key`),
  RAGE package parser/reader (`rpf.rs`: RPF2/RPF3 header, table of contents
  with GTA IV RAGE decryption when tagged, directory tree, data extent checks,
  uncompressed and DEFLATE-compressed binary files; `FileDecryptionTag`
  archives and RAGE resource entries fail loudly), fail-loud boot preflight.
  133 unit tests and 4 integration tests pass.
- `ps3-inspect` (`--dkey`, `--rpf`, `--rpf-extract`, `--extract`), `ps3-boot`
  (`--dkey`) and `ps3-run` binaries.
- `crates/tombox-launcher`: Windows launcher (`playbox-launcher.exe`, eframe
  GUI + headless flags) with a saved game folder, `.iso` list, "Compile
  Shaders Now", "Compile shaders on launch" and "Launch Game". Launch calls
  `tombox_ps3::boot::preflight_with_key` (with the saved or `--dkey` disc
  key), then `tombox_ps3::run_disc` with the LV2
  subset and reports TTY output, exit code or step limit; shader compilation
  calls `tombox_ps3::shaders::precompile` into
  `%LOCALAPPDATA%\PlayBox\shader-cache`; optional Disc key field / `--dkey`
  flag saved in `launcher.conf`. 11 unit tests. Packaged as a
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
  RAGE layers. The disc key is not in the image; with the public BLUS30127
  disc key (`--dkey`, verified on this disc) all 38 `.rpf` packages parse
  (little-endian RPF2/RPF3, RAGE-encrypted TOC, tag `0xffffffff`; compressed
  files extract; `ps3.rpf` has 988 entries / 864 files) and `EBOOT.BIN` reads
  as a SELF v2 wrapper (ELF64 ET_EXEC, entry `0x10e6e20`, 8 segments, 5
  encrypted). Rule 4 allows decryption for local use; decrypted game files
  are never committed or published. Remaining blocker: SELF segment
  decryption is not implemented.
- Not started: SELF segment decryption, Cell SPU emulation, PRX/NID HLE,
  ET_DYN/PRX loading, RAGE resource extraction, RPF3 hash-to-name lookup,
  shader scanning inside `.rpf` packages, RSX GPU command stream and drawing,
  audio, input, storage, threads and filesystem syscalls.

## Next steps

1. Decrypt SELF segments (loader key sets / AES-CTR + key table, zlib
   decompression) so the real `EBOOT.BIN` ELF payload can be loaded; validate
   execution and shader translation on real payloads.
2. Parse PRX module info and NID import/export tables; add ET_DYN/PRX loading.
3. Scan shader files inside RPF2/RPF3 packages from `shaders.rs` (the RPF
   parser now decrypts TOCs and reads/inflates binary entries; shader
   precompilation does not read package contents yet).
4. Expand the Cell PPE interpreter (exceptions, time base, atomics, remaining
   instructions), LV2 syscalls (threads, filesystem) and start the SPU
   interpreter.
5. Feed the translated GLSL 330 shaders to an RSX GPU backend (command stream
   decoding, drawing).
6. Keep docs synchronized with the implementation.
