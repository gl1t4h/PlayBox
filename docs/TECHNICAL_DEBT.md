# Technical Debt / Known Gaps / Unverified Assumptions

Honest ledger for the PS3 port. Updated continuously.

## Not implemented

- **Cell SPU emulation**: not started.
- **Cell PPE interpreter gaps**: see "PPE interpreter (`ppc.rs`)" below.
- **LV2 syscalls** (memory, threads, synchronization, timers, filesystem,
  process): not started.
- **PRX / NID system-library layer**: not started.
- **RSX GPU backend** and shader translation: not started.
- **RSX shader precompilation**: `tombox_ps3::shaders::precompile` fails
  loudly because there is no RSX shader parser, translator or shader cache
  writer, so the launcher's shader step cannot compile anything yet.
- **SELF payload decryption / decompression**: out of scope for decryption;
  zlib decompression of plaintext compressed segments is not implemented.
- **RAGE RPF2/RPF3 package parsing**: not started. The test disc's `.rpf`
  files are filler, so a parser cannot be validated against it.
- **Audio, input, save data, networking**: not started.

## Parser limits and assumptions

### Disc reader (`disc.rs`)

- UDF partition maps: physical (type 1) and metadata (type 2) are supported.
  Virtual, sparable and other map types fail with an explicit unsupported
  error.
- Metadata partition mapping rule (blocks below the metadata file size map
  through the metadata file; blocks at or above it map directly to the physical
  partition) is observed on one disc (GTA IV BLUS30127). It matches the UDF
  2.50 metadata partition model but has not been checked on a second disc.
- UDF File Entries: tags 261 (File Entry) and 266 (Extended File Entry).
  Allocation descriptor types 0 (recorded), 1/2 (not recorded, zero-filled) and
  3 (long_ad) are handled. Extended attributes are skipped by length.
- UDF directory sizes and file reads are capped (16 MiB for directories,
  caller-provided limit for files) before allocation.
- ISO9660 fallback: ASCII names, multi-extent merging. No Rock Ridge, Joliet or
  El Torito support.
- Path lookup is case-insensitive ASCII; `..` is rejected.

### PARAM.SFO (`sfo.rs`)

- Formats `0x0204` (UTF-8 string) and `0x0404` (u32) are decoded; other formats
  are preserved as raw bytes.
- Keys and strings must be valid UTF-8; invalid data fails loudly.

### ELF (`elf.rs`)

- Reads headers only (ELF header, program headers, section headers, section
  names). No symbol table, relocation, dynamic section or PRX module-info
  parsing yet.
- Requires ELF64, big-endian, `EM_PPC64`. Other machines/encodings are rejected
  with an explicit message.
- Extended section numbering (`e_shnum == 0` / `e_shstrndx == SHN_XINDEX`) is
  not handled.

### SELF (`self_file.rs`)

- Parses the plaintext wrapper only: SCE header, extended header, ELF header,
  program headers, segment-info table, and section headers when they fall
  inside the inspected prefix.
- Does not decrypt or decompress payloads. Encrypted segments (key revision
  other than `0x8000` and encryption field non-zero) and zlib-compressed
  segments are reported as unsupported.
- The boot preflight reads the first 1 MiB of `EBOOT.BIN`. A real SELF whose
  section headers lie beyond 1 MiB gets a note and no section list; the ELF
  header, program headers and segment-info table are normally inside the first
  MiB.
- The segment-info table entry count is assumed to equal `e_phnum` (documented
  on psdevwiki: one entry per ELF program header).

### PPE interpreter (`ppc.rs`)

- Supported subset: integer arithmetic and carry/overflow, compares, logical,
  rotate/shift (word and doubleword; word rotates follow the 64-bit ROTL32
  and MASK(MB+32, ME+32) rules), branches (`b`, `bc`, `bclr`, `bcctr`), CR
  logical ops, `mcrf`, big-endian integer loads/stores (byte, halfword, word,
  doubleword, byte-reversed, indexed and update forms), D-form floating-point
  loads/stores and basic arithmetic/compare/conversion, `mfspr`/`mtspr` for
  LR, CTR and XER, `mfcr`/`mtcrf`, and cache/sync hints as no-ops. `mullw`
  writes the full 64-bit product of the low-order 32 bits. Store-with-update
  forms and FP load-with-update forms are invalid only for RA=0, so RA=RS
  (`stwu`/`stdu` prologues) and RA=FRT (`lfsu f1,4(r1)`) are valid; integer
  load-with-update forms reject RA=0 or RA=RT.
- Floating point: `frsp`, `fctiw` and `fcfid` honor FPSCR[RN]; `fctiwz`
  truncates. `stfs`/`stfsu` use the Power ISA `SINGLE` storage conversion:
  the fraction is truncated regardless of FPSCR[RN], values with double
  exponents 874..=896 are denormalized, larger magnitudes copy the
  exponent/fraction bits as the ISA defines (wrapping for out-of-range
  values), and values below the denormal range store ±0 (an ISA-undefined
  result). Arithmetic (`fadd`, `fsub`, `fmul`, `fdiv`, `fsqrt`, fused
  multiply-add) supports only round-to-nearest-even and fails loudly for
  other RN modes. `fctiw`/`fctiwz` saturate to `0x7fff_ffff`/`0x8000_0000`
  and map NaN to `0x8000_0000`. FPSCR exception flags and traps
  (VX/FEX/FX/OX/UX/ZX) are not modelled.
- `mfocrf` is decoded as `mfcr` (all CR fields are returned; the ISA leaves
  the unselected bits undefined).
- Fails loudly: `sc` (no LV2 system layer), privileged instructions (`mfmsr`,
  `mtmsr`, `rfi`, TLB ops), atomic reservations (`lwarx`, `stwcx.`, `ldarx`,
  `stdcx.`), `mftb` and other SPRs, `dcbz`, `fres`/`frsqrte`, indexed
  floating-point loads/stores, FP `Rc=1`, `lmw`/`stmw`, non-default FPSCR
  rounding for arithmetic, invalid forms (`mulh*` with OE=1, integer load
  update with RA=0 or RA=RT, store or FP load update with RA=0), taken traps,
  division by zero or signed overflow with OE=0, unmapped memory, and every
  unsupported opcode. Division by zero or signed overflow with OE=1 sets
  OV/SO and leaves RT unchanged (the ISA leaves RT undefined).
- No exceptions/interrupts, MMU/address translation, alignment exceptions
  (unaligned multi-byte accesses succeed), privilege levels, multi-threading,
  time base, vector/AltiVec or SPU execution.
- `ppc.rs` is one large module; load/store handling uses shared helpers
  (`gpr_load`, `gpr_store`, `fp_load`, `fp_store`), but splitting
  memory/integer/FP code is future cleanup.
- `Ppc64::load_elf` accepts only plain ELF64 `ET_EXEC` `PT_LOAD` segments.
  `ET_DYN`/PRX loading, relocations, dynamic linking and NID resolution are not
  implemented. The stack is a fixed 1 MiB region below `STACK_TOP`.
- The interpreter is single-threaded and has no code cache; cache management
  instructions are no-ops.

### Boot preflight (`boot.rs`)

- Checks `PS3_DISC.SFB`, `PARAM.SFO`, `.rpf` headers anywhere under
  `PS3_GAME/USRDIR` (recursive walk; 38 packages on the test disc), `EBOOT.BIN`
  and the execution backend.
- RPF header check only tests the `RPF` + digit magic; it does not parse the
  archive.
- The "execution backend" step always fails until SPU emulation, an LV2/PRX
  system layer and an RSX GPU backend exist; the PPE interpreter alone cannot
  run a PS3 title.

### Launcher (`tombox-launcher`)

- `playbox-launcher` saves the game folder, selected ISO and the
  "compile shaders on launch" flag in `%APPDATA%\PlayBox\launcher.conf`.
  Folder scanning reads only direct-child `.iso` files, not subfolders.
- "Compile Shaders Now" and "compile shaders on launch" call
  `tombox_ps3::shaders::precompile`, which validates that the disc opens and
  then fails loudly: no RSX shader parser, translator or cache writer exists
  yet. With "compile shaders on launch" on, a failed shader step stops the
  launch.
- "Launch Game" runs `tombox_ps3::boot::preflight` and shows its steps and
  blockers. There is no game execution backend yet, so it never starts a
  game. The headless `--launch` command reports the same outcome and exits
  non-zero.
- The GUI (eframe/egui with glow, rfd folder dialog) window was viewed: all
  controls, the status line and the startup notice are visible. No automated
  test clicks its controls. The core logic and headless modes have unit
  tests.
- The MSI (`installer/PlayBoxLauncher.wxs`) is per-user (no admin rights),
  x64, installs under `%LOCALAPPDATA%\PlayBox` by default with a
  `WixUI_InstallDir` page to choose another folder, and adds a Start menu
  shortcut. The wizard pages were confirmed by decompiling the MSI, and
  silent install with `INSTALLFOLDER=` was tested; the wizard pages were not
  clicked. It is not code-signed, so Windows SmartScreen may warn on
  download.

## Test disc caveat

The provided GTA IV PS3 ISO has valid metadata (`PARAM.SFO`, `PS3_DISC.SFB`,
PNG/AT3/PUP headers) but its executable and package payloads (`EBOOT.BIN` and
all 38 `.rpf` files, 3 top-level plus 35 under `ps3/audio/sfx/`) are
high-entropy filler with no SELF, ELF or RPF magic. The SELF/ELF/RPF paths
therefore have only synthetic-fixture coverage, not real-game coverage. The
PPE interpreter is tested with the hand-built fixture
`crates/tombox-ps3/tests/fixtures/ppc64-sum.elf`, not with real PS3 game code.

## Legacy Xbox code

The Xbox-era crates, `analysis/`, `tools/` and `ue/` remain in the tree for
reference. They are not part of the PS3 port and are not used by
`crates/tombox-ps3`. Their old progress record is archived under `docs/xbox/`.
