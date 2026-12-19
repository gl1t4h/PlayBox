# Technical Debt / Known Gaps / Unverified Assumptions

Honest ledger for the PS3 port. Updated continuously.

## Not implemented

- **Cell SPU emulation**: not started.
- **Cell PPE interpreter gaps**: see "PPE interpreter (`ppc.rs`)" below.
- **LV2 syscalls beyond the subset** (threads, synchronization, SPU, filesystem,
  PRX, RSX, ...): not implemented. See "LV2 syscall subset (`lv2.rs`)" below.
- **PRX / NID system-library layer**: not started. Imported PRX libraries
  cannot be resolved, so real PS3 titles cannot get past their imports.
- **RSX GPU backend** (command stream decoding, resources, host renderer that
  compiles and draws with the translated GLSL, presentation): not started.
- **RSX shader translation beyond the subset**: texture fetches, KIL,
  packs/unpacks, derivatives, flow control, fp16 registers, condition codes,
  indexed constants and vertex branches/calls fail loudly. See "RSX shader
  translation (`rsx.rs`)" below.
- **Shaders inside `.rpf` packages**: `shaders.rs` does not read `.rpf`
  files yet, although the RPF parser (`rpf.rs`) exists; only `EBOOT.BIN` and
  loose files are scanned.
- **SELF segment decryption / decompression**: the SELF wrapper is parsed,
  including the real GTA IV `EBOOT.BIN` wrapper after disc decryption, but
  encrypted segments (AES-CTR with the metadata key table and loader key
  sets) are not decrypted, and zlib decompression of plaintext compressed
  segments is not implemented. The real `EBOOT.BIN` payload cannot be loaded.
- **RAGE RPF beyond table/TOC decryption**: RPF2/RPF3 headers, tables of
  contents (decrypted with the GTA IV RAGE cipher when tagged), directory
  trees, uncompressed binary files and DEFLATE-compressed binary entries
  (`inflate.rs`) are handled (`rpf.rs`). RAGE resource entries are not
  extracted, RPF3 name hashes are not resolved to real names, archives with a
  non-zero `FileDecryptionTag` are refused, and RPF0/RPF1/RPF4+ are not
  supported. Disc-sector decryption uses a user-supplied per-disc key; the
  key is not in the image.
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
- Disc-sector decryption (`DiscImage::open_with_key`): requires a 16-byte
  disc key (32 hex digits or a 16-byte/32-hex key file). The key is checked
  only indirectly (a wrong key gives wrong plaintext; the preflight and RPF
  parser then fail loudly). The sector 0 region table must be valid when a
  key is supplied. Decryption applies to whole 2048-byte sectors in encrypted
  regions; reads that are not sector-aligned decrypt the whole sector and
  return the requested slice. IV = 12 zero bytes || big-endian sector number
  (confirmed on the GTA IV disc: decrypted RPF/SELF headers parse and extracted
  files match plaintext files on the same disc).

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
- SELF segment decryption and decompression are not implemented. Encrypted
  segments (key revision other than `0x8000` and encryption field non-zero)
  and zlib-compressed segments are reported as unsupported.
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
- Fails loudly: `sc` outside the LV2 subset, privileged instructions (`mfmsr`,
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
- `Ppc64::load_elf` accepts only plain ELF64 `ET_EXEC` `PT_LOAD` segments;
  `Ppc64::load_self` accepts a plaintext SELF wrapper around an `ET_EXEC`.
  `ET_DYN`/PRX loading, relocations, dynamic linking and NID resolution are not
  implemented. The stack is a fixed 1 MiB region below `STACK_TOP`.
- The interpreter is single-threaded and has no code cache; cache management
  instructions are no-ops.

### LV2 syscall subset (`lv2.rs`)

- Implemented: 1 `sys_process_getpid` (returns 1); 3, 22, 26 process exit and
  41 `sys_ppu_thread_exit` (record the exit code and stop the CPU); 141/142
  microsecond/second sleep (blocks the host thread); 144 timezone (writes 0,
  0); 145 current UTC time; 147 timebase frequency (79,800,000); 149 system
  time in microseconds since start; 348 `sys_memory_allocate` and 349
  `sys_memory_free`; 402 `sys_tty_read` (always 0 bytes); 403 `sys_tty_write`.
- Calling convention: syscall number in r11, arguments in r3-r10, result in
  r3. Errors are 32-bit `CELL_E*` codes (`CELL_EINVAL` 0x80010002,
  `CELL_ENOMEM` 0x80010004, `CELL_EFAULT` 0x8001000d); there is no CR0.SO
  error flag.
- User heap: 64 MiB at `0x2000_0000`, allocations rounded up to 64 KiB.
  `sys_memory_free` removes the allocation record but leaves the pages mapped
  (no unmap, no address reuse). TTY output is buffered up to 4 MiB per run,
  with a 1 MiB per-call cap.
- `sys_ppu_thread_exit` is treated as process exit because there is one
  emulated thread. There are no threads, synchronization, filesystem, SPU, PRX
  or RSX syscalls; any other syscall fails loudly with its number and the
  first four arguments.

### Game execution (`exec.rs`)

- `run_disc` reads `PS3_GAME/USRDIR/EBOOT.BIN` (loader limit 64 MiB) and runs
  it with `run_bytes`; `load_executable` accepts a plain ELF64 big-endian
  `ET_EXEC` or a plaintext SELF wrapper around one. Encrypted or compressed
  SELF segments, `ET_DYN`/PRX modules and other payloads fail loudly.
- A run ends on an exit syscall (`RunStop::Exited(code)`) or after the
  instruction limit (`RunStop::StepLimit`; the launcher passes 50,000,000).
  There is no thread scheduler, no time slicing, no PRX/NID import
  resolution and no SPU execution. TTY bytes are decoded as UTF-8 with
  replacement characters.
- Tested with synthetic ELF, SELF and ISO images (hello program with TTY
  output and exit code, plaintext SELF, memory allocate/free, zero-size
  allocation error, unknown syscall error, step limit, non-executable
  EBOOT.BIN). Not yet tested with a real PS3 executable: the test disc's
  `EBOOT.BIN` is inside the encrypted disc sector range (decryption out of
  scope), so no readable real executable is available.

### RSX shader translation (`rsx.rs`) and precompilation (`shaders.rs`)

- `rsx.rs` parses big-endian CgBinaryProgram blobs for profiles 7003
  (vertex) and 7004 (fragment): 32-byte header, 24-byte profile domain header
  and microcode at `ucode_offset`/`ucode_size` (limit 1 MiB, 1024
  instructions). Layouts follow public documentation and RPCS3's
  `CgBinaryProgram.h`, `RSXVertexProgram.h` and `RSXFragmentProgram.h`.
- Vertex subset: NOP, MOV, MUL, ADD, MAD, DP3, DPH, DP4, DST, MIN, MAX, SLT,
  SGE, FRC, FLR, SEQ, SFL, SGT, SLE, SNE, STR, SSG (vector) and NOP, MOV,
  RCP, RCC, RSQ, EXP, LOG, LG2, EX2, SIN, COS (scalar), with swizzles,
  negate, abs, write masks, saturate and static constants below 468. Not
  supported (loud error): ARL, TXL, LIT, branches/calls/stack ops, relative
  constant addressing and condition-code registers (`cond_test_enable` with
  `cond != 7`, or any instruction with `cond_update`). Outputs are the 22
  registers `o[0..21]`; all 22 are initialized to `vec4(0, 0, 0, 1)` before
  the program runs, like RPCS3.
- Fragment subset: NOP, MOV, MUL, ADD, MAD, DP3, DP4, DST, MIN, MAX, SLT,
  SGE, SLE, SGT, SNE, SEQ, FRC, FLR, RCP, RSQ, EX2, LG2, LRP, STR, SFL, COS,
  SIN, DP2, DIV with swizzles, negate, abs, write masks, scale, saturate,
  precision clamps and inline 4-lane constants. Destination precision clamps
  and source precision modifiers use GLSL helpers that mirror RPCS3's
  FragmentProgramDecompiler: `_pb_precision_clamp` flushes NaNs, -0 and
  denormals to +0 before clamping (FIXED12 -2..2, FIXED9 -1..1, SATURATE
  0..1), `_pb_f16_quantize` is the HALF source modifier (10-bit mantissa,
  |x| >= 65536 to signed infinity) and `_pb_f16_32_clamp` is the HALF
  destination clamp (flushes denormals, |x| >= 65536 to signed infinity).
  MIN, MAX, FRC, LG2, COS and SIN are exempt from the destination clamp,
  like RPCS3. Not supported (loud error): TEX/TXP/TXD/TXB/TXL, KIL, a
  non-zero pixel-kill header flag, depth replacement (non-zero
  `depth_replace`), packs/unpacks, derivatives, flow control, fp16 registers,
  condition-code registers, partial `exec_if` predication, indexed attribute
  reads, perspective-corrected texture coordinates. Registers are f32
  `R0`-`R47`.
- Simplifications: fragment inputs COL0/COL1 are clamped to [0, 1]; texcoord
  2D/point-sprite masks depend on RSX state that is not in the
  CgBinaryProgram and are not applied; the output is GLSL 330 source text
  only (not compiled or checked by a GLSL compiler, not linked or drawn;
  this includes the emitted precision helper functions). Attribute/uniform
  bindings are left to a future host renderer. `rsx.rs` is one large module
  (parser, translator and tests) like `ppc.rs`; split it when the RSX command
  stream or more opcodes are added.
- `shaders.rs` scans `EBOOT.BIN` (up to 64 MiB) and loose `.vpo .fpo .cgb
  .sprx .self .elf .bin` files (up to 16 MiB each) for the big-endian
  profile magic. `.rpf` packages are not scanned. All found shaders must
  translate or the call fails loudly (naming source, kind and instruction
  count) and writes nothing. On success it writes one `<vp|fp>-<sha256>.glsl`
  per distinct kind+microcode pair plus `manifest.txt`; duplicates share a
  file. Tested with synthetic blobs only; no real game shader has been seen
  yet.

### RAGE RPF archive (`rpf.rs`)

- Format sources: GTAMods "RPF archive", Swage `rpf.md`,
  ThirteenAG GTAIV.EFLC.FusionFix `rpfloader.ixx` and the `rage-rpf` crate.
  Header: magic `RPF2`/`RPF3`, table-of-contents size, entry count, unknown
  word, header decryption tag, and (GTA IV, offset 20) `FileDecryptionTag`.
  Table of contents at `0x800`: `entry_count` 16-byte entries, then the RPF2
  name table. RPF3 has no name table: entries carry 32-bit name hashes and the
  parser shows them as `0xXXXXXXXX` placeholders.
- Entry words: name offset/hash; size (binary) or on-disk size (resource) or
  flags (directory); offset, or content index with bit 31 = directory; last
  word with bit 31 = resource, bit 30 = compressed, low 30 bits = size in
  archive (binary), entry count (directory) or resource flags. For resource
  entries the low byte of the offset word is the resource type and the stored
  size is the second word.
- Byte order: big-endian (PS3) is tried first; little-endian (PC) is accepted
  when the big-endian fields are implausible and the little-endian fields are
  plausible. If both interpretations are plausible, a failed table parse is
  retried in the other order; a both-orders-plausible little-endian archive is
  covered by a test. Caps: `1..=16,777,216` entries and a table of contents up
  to 256 MiB.
- Strict validation (checked against synthic fixtures and all 38 retail GTA
  IV packages): entry 0 is the root directory; every entry is reachable from
  the root exactly once (no cycles, shared children, or orphan entries);
  directory child ranges are inside the entry table; nesting depth is at most
  64 levels (bounds path building in `files()` on hostile archives); RPF2
  names are NUL-terminated UTF-8 without `/`, `\`, `.`, `..` or control
  characters, except that the root directory may be named `/` (observed on
  the GTA IV disc); uncompressed binary entries must have on-disk size equal
  to size; data ranges must start after the table of contents and end inside
  the archive size. One helper (`checked_data_range`) owns these range checks
  for both `validate_extents` and `read`. Overlapping file ranges are not
  checked.
- Mask conflict: directory `entries_count` is read from the low 30 bits
  (Swage, `rage-rpf`); ThirteenAG FusionFix masks `0x0FFFFFFF` (28 bits). The
  parser uses 30 bits; retail GTA IV archives with small counts parse with it,
  but no archive on the disc has a directory count above `0x0FFFFFFF`, so the
  conflict is not settled by them.
- Table of contents encryption: a non-zero header tag (retail GTA IV archives:
  `0xffffffff`) makes `RpfArchive::parse` decrypt the `toc_size` bytes at
  `0x800` with the GTA IV RAGE cipher (16 chained AES-256-ECB operations per
  16-byte block, public GTA IV key, trailing partial block untouched).
  Verified against all 38 GTA IV packages and by extracting files.
- `RpfArchive::read` refuses archives with `FileDecryptionTag` non-zero, RAGE
  resource entries (`not extracted yet`) and deflate data that is malformed or
  does not inflate to exactly the entry's uncompressed size. Uncompressed
  binary entries return the stored bytes; compressed binary entries are
  inflated (`inflate.rs`: raw DEFLATE, or zlib if a valid zlib header is
  present; bounded by the expected size). `find` walks the tree directly (no
  full path list allocation).
- `RpfArchive::from_disc` is the one disc loader, used by the boot preflight
  and `ps3-inspect --rpf`: read a 64 KiB prefix, reject data without an `RPF`
  + digit magic (size, first bytes, entropy), refuse `FileDecryptionTag`
  non-zero, refuse tables over 64 MiB, refuse tables that extend past the
  file, re-read up to the TOC end when it is larger than the prefix, parse
  (decrypting a tagged TOC) and validate extents against the file size.
  `parse(&[u8])` copies its input; a disc-loaded archive keeps only the
  prefix or TOC bytes, so `read` on it fails with "extends past the available
  ... bytes" for file data beyond that buffer. `ps3-inspect --rpf-extract`
  therefore reads the whole package (up to 1 GiB) before extracting.
- Tests (synthetic RPF2/RPF3 archives from `test_support.rs`, plus the GTA IV
  retail disc for the preflight and `ps3-inspect`): `rpf.rs` unit tests cover
  big-endian, little-endian, both-orders-plausible, RAGE-encrypted TOC, root
  named `/`, RPF3 hashes, `FileDecryptionTag`, compressed entries (raw
  DEFLATE, zlib, wrong size, corrupt), resource entries, malformed
  trees/names/ranges, depth limit. `boot.rs` tests cover plaintext OK, file
  encryption tag and corrupt TOC, malformed header, 5000-entry TOC re-read,
  truncated and oversized tables, and an encrypted synthetic ISO read with and
  without a disc key (and with a wrong key).

### Boot preflight (`boot.rs`)

- Checks `PS3_DISC.SFB`, `PARAM.SFO`, the sector 0 disc encryption region
  table, `.rpf` headers anywhere under `PS3_GAME/USRDIR` (recursive walk; 38
  packages on the test disc), `EBOOT.BIN` and the execution backend.
- `DiscRegions` (`disc.rs`) parses the sector 0 region table (big-endian
  unencrypted region count at offset 0, boundaries at offsets 12, 16, 20 ...;
  the final boundary is the last sector index). `parse_opt` returns `None` for
  a zero count (plain, decrypted or synthetic image) and an error for a
  non-zero malformed table. The preflight reports a `disc encryption` step:
  `Ok` with the ranges (printed `[start, end)`, so the last region ends at
  `total_sectors`), `Skipped` when absent, `Failed` with the parse error when
  malformed. With a disc key the step says the key was supplied and encrypted
  sectors are decrypted; without one, packages or `EBOOT.BIN` starting in an
  encrypted range keep the range in the failure message and name `--dkey` as
  the way to supply the key; with a key applied the message says the sectors
  were read with the supplied key but the data still has no plaintext header
  (wrong key or another layer).
- The `RAGE packages` step uses the RPF parser's disc loader
  (`RpfArchive::from_disc` in `rpf.rs`): the header, table of contents (RAGE
  TOC decryption when tagged) and tree are parsed, data extents are checked
  against the file size, and the step reports version, entry count and file
  counts. Encrypted file payloads, malformed headers/trees, truncated or
  oversized TOCs and data without an `RPF` + digit magic fail with the
  reason. On the GTA IV disc with the disc key all 38 packages are Ok.
- The "execution backend" step is Ok for a plain ELF or plaintext SELF
  `ET_EXEC` and fails for `ET_DYN`/PRX modules or unreadable executables. It
  does not check PRX/NID imports: a real title still stops at its first
  unsupported import or syscall.

### Launcher (`tombox-launcher`)

- `playbox-launcher` saves the game folder, selected ISO, the "compile
  shaders on launch" flag and the optional disc key in
  `%APPDATA%\PlayBox\launcher.conf` (local user configuration; the key is
  never committed). Folder scanning reads only direct-child `.iso` files, not
  subfolders. `--launch ... --dkey <spec>` overrides the saved key; without
  `--dkey`, headless `--launch` uses the key saved in `launcher.conf`. An
  invalid key stops the launch with `InvalidDiscKey`. The GUI Disc key field
  (masked, saved on every change) was added but not clicked/viewed.
- "Compile Shaders Now" and "compile shaders on launch" call
  `tombox_ps3::shaders::precompile` with `%LOCALAPPDATA%\PlayBox\shader-cache`
  and log the found/compiled counts, cache files and manifest. A disc with no
  CgBinaryProgram shader (like the test disc), `.rpf`-only shaders or
  any untranslatable shader fails loudly; with "compile shaders on launch" on,
  a failed shader step stops the launch.
-   "Launch Game" runs `tombox_ps3::boot::preflight_with_key` and shows its steps and
  blockers. When the preflight passes it calls `tombox_ps3::run_disc` with the
  50,000,000-instruction limit, logs `[tty]` lines, instruction count and
  `GameExited { code, steps }` or `RunLimitReached { steps }`, or
  `ExecutionFailed` with the error. The headless `--launch` command exits with
  the game exit code (low 8 bits) for `GameExited` and 1 for every other
  outcome. The GUI controls and the new run path were not clicked/viewed in
  the GUI; headless flows and unit tests cover them.
- The GUI (eframe/egui with glow, rfd folder dialog) window was viewed: all
  controls, the status line and the startup notice are visible. No automated
  test clicks its controls. The core logic and headless modes have unit
  tests.
- The MSI (`installer/PlayBoxLauncher.wxs`) is per-user (no admin rights),
  x64, installs under `%LOCALAPPDATA%\PlayBox` by default with a
  `WixUI_InstallDir` page to choose another folder, and adds a Start menu
  shortcut. The wizard pages were confirmed by decompiling the MSI, and
  silent install with `INSTALLFOLDER=` was tested; the wizard pages were not
  clicked.
- The exe and MSI are signed with a self-signed code-signing certificate
  (`CN=PlayBox`, RSA-3072, SHA-256, 3 years, SHA-1 thumbprint
  `DEC177E31D2FA2CA963E809B420E9711B8EE5317`) with an RFC 3161 timestamp.
  `tools/create-self-signed-cert.sh` creates and trusts the certificate for
  the current user (`CurrentUser\My`, `Root`, `TrustedPublisher`); Windows
  shows a confirmation dialog for the Root add. `install` keeps the existing
  certificate when `installer/playbox-codesign.cer` is already installed and
  trusted (run `remove` first to replace it), and installing or trusting a
  certificate removes other `CN=PlayBox` certificates with a different
  thumbprint from those three current-user stores. The private key stays in the
  user's key store and is never committed; only the public certificate
  `installer/playbox-codesign.cer` is. Other PCs show an unknown publisher
  until that certificate is trusted there (or the artifacts are re-signed with
  a CA-issued certificate). `PLAYBOX_SKIP_SIGN=1` builds unsigned artifacts.
  Silent install to a chosen directory and uninstall were re-tested for the
  signed MSI: install writes the signed exe and Start menu shortcut, uninstall
  removes the exe and the product registration and exits 0. On this PC the
  Start menu shortcut and `HKCU\Software\PlayBox\Launcher` stayed behind
  because an earlier test install of the previous MSI left a stale product
  registration that makes Windows Installer treat the shared components as
  still in use (the uninstall log says "Disallowing uninstallation of
  component ... since another client exists"); that stale key could not be
  removed (access denied).

## Test disc caveat

The provided GTA IV PS3 ISO is a retail disc dump (same size, title data and
file tree as Redump BLUS30127 v01.01). Its metadata (`PARAM.SFO`,
`PS3_DISC.SFB`, PNG/AT3/PUP headers) is plaintext and valid, but its game data
is in the disc's encrypted sector range: the sector 0 region table lists
sectors `0x69f..0x521840` as encrypted, and `EBOOT.BIN` (sector `0x517cba`),
all 38 `.rpf` files (3 top-level plus 35 under `ps3/audio/sfx/`) and the
`.img`/`.bik` files start in that range. Their data is high-entropy and has no
plaintext SELF, ELF or RPF header. Retail `EBOOT.BIN` is also a SELF container
with encrypted segments, and PS3 RPF payloads are RAGE-encrypted. The disc key
is not in the image; with the public BLUS30127 disc key supplied via `--dkey`
the disc sectors decrypt, all 38 `.rpf` packages parse (RAGE TOCs decrypted,
compressed files inflate; extracted compressed `gta4ps3.png` equals the disc's
plaintext `ICON0.PNG`) and the `EBOOT.BIN` SELF wrapper is parsed. The SELF
segment payloads remain encrypted (SELF segment decryption not implemented),
so the real ELF payload still cannot be executed; the PPE interpreter is
tested with the hand-built fixture
`crates/tombox-ps3/tests/fixtures/ppc64-sum.elf`, not with real PS3 game code.
GTA IV also still needs SPU, PRX/NID and RSX GPU emulation. Rule 4 allows
decryption for local use; decrypted game files must not be committed or
published in the repository.

## Legacy Xbox code

The Xbox-era crates, `analysis/`, `tools/` and `ue/` remain in the tree for
reference. They are not part of the PS3 port and are not used by
`crates/tombox-ps3`. Their old progress record is archived under `docs/xbox/`.
