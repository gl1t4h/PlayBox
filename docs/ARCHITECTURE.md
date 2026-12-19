# Architecture — PlayStation 3 port

> Status: design record for the PS3 port. The Xbox-era architecture is archived
> in `docs/xbox/ARCHITECTURE.md`.

## Why the Xbox model does not transfer

TomBox's Xbox Series X|S runtime works because Xbox game code is native x86-64
and its graphics API is a variant of Direct3D 12. The PS3 is different at every
one of those boundaries:

| Layer | Xbox Series X|S (TomBox) | PlayStation 3 (this port) |
|---|---|---|
| CPU | AMD Zen 2, x86-64, little-endian | Cell BE: one 64-bit big-endian PowerPC PPE (2 threads) + 8 SPUs (7 usable, 6 for games) |
| Execution model | Run game code natively on the host CPU | Must emulate or recompile PPC64 big-endian and SPU code |
| GPU | RDNA 2, Direct3D 12.x | RSX (NV47/7800-class), 256 MB GDDR3, custom command stream |
| Executable | PE32+ (x86-64) | SELF wrapper around ELF64 big-endian `EM_PPC64`; PRX modules |
| Imports | Named DLL imports | PRX libraries resolved by 32-bit NIDs |
| Shaders | DXBC containers with RDNA2 machine code | RSX shader programs |
| System services | GDK DLLs (`xgameruntime`, `d3d12_xs`, ...) | LV2 syscalls and cellOS PRX libraries |
| Disc | Loose files / package | Hybrid ISO9660 + UDF 2.50 with Metadata Partition |

Consequence: the PS3 port is an emulator-style runtime with high-level
emulation of system libraries, not a native-execution shim. The Xbox loader,
D3D12.x wrapper and RDNA2 shader translator are not reused by the PS3 path.

## Planned layers

```
┌──────────────────────────────────────────────────────────────────────┐
│ host process (Windows x64)                                           │
│                                                                      │
│  ┌──────────────┐   ┌──────────────────┐   ┌──────────────────────┐  │
│  │ disc image   │──▶│ executable loader│──▶│ CPU: Cell PPE + SPUs │  │
│  │ UDF / ISO    │   │ SELF / ELF / PRX │   │ interpreter / JIT    │  │
│  └──────────────┘   └────────┬─────────┘   └──────────┬───────────┘  │
│                              │                        │ syscalls     │
│                     ┌────────▼─────────┐   ┌──────────▼───────────┐  │
│                     │ PRX / NID layer  │──▶│ LV2 + cellOS HLE     │  │
│                     │ module registry  │   │ (fs, pad, audio, ...)│  │
│                     └──────────────────┘   └──────────┬───────────┘  │
│                                                       │             │
│                     ┌──────────────────┐   ┌──────────▼───────────┐  │
│                     │ host services    │◀──│ RSX GPU backend      │  │
│                     │ window/input/fs  │   │ command stream +     │  │
│                     │ audio/clock      │   │ shader translation   │  │
│                     └──────────────────┘   └──────────────────────┘  │
└──────────────────────────────────────────────────────────────────────┘
```

### 1. Disc image layer — implemented

`crates/tombox-ps3/src/disc.rs` reads PS3 disc images directly:

- UDF 2.50: anchor (sector 256), volume descriptor sequence, partition
  descriptor, logical volume descriptor, physical and metadata partition maps,
  metadata file File Entry, File Set Descriptor, FIDs, File Entries (tags 261
  and 266), short and long allocation descriptors, OSTA names.
- ISO9660 fallback: primary volume descriptor, directory records, multi-extent
  file merging.
- Metadata partition rule observed on the GTA IV disc: virtual blocks below the
  metadata file size map through the metadata file extents; blocks at or above
  it map directly to the physical partition.
- Sector 0 disc encryption region table (`DiscRegions`): count, boundaries and
  encrypted/unencrypted sector ranges.
- Disc-sector decryption (`crypto.rs`, `DiscKey`, `DiscImage::open_with_key`):
  with a supplied 16-byte per-disc key (32 hex digits or key file), every read
  decrypts the 2048-byte sectors that sector 0 marks as encrypted
  (AES-128-CBC, IV = 12 zero bytes || big-endian sector number, chaining reset
  per sector). Without a key the image is read as stored. The key is not in the
  image and is never committed.

### 2. Executable and package layer — parsers implemented

- `sfo.rs`: `PARAM.SFO` (title, title ID, version, bootable flag, ...).
- `elf.rs`: ELF64 big-endian `EM_PPC64` header, program headers, section
  headers and section names.
- `self_file.rs`: SELF wrapper (SCE header, extended header, embedded ELF
  header, program headers, segment-info table). Encrypted or compressed SELF
  segments are reported as unsupported; segment decryption and zlib
  decompression of SELF payloads are not implemented yet.
- `crypto.rs`: zero-dependency AES-128/AES-256 (FIPS-197), CBC mode, and the
  GTA IV RAGE block cipher (16 chained AES-256-ECB operations per 16-byte
  block). Checked against FIPS-197 and NIST SP 800-38A vectors.
- `inflate.rs`: zero-dependency DEFLATE decoder (stored, fixed and dynamic
  Huffman blocks) plus zlib wrapper/Adler-32 check, bounded by the expected
  output size.
- `rpf.rs`: RAGE package (RPF2/RPF3) archives: header (magic, TOC size, entry
  count, header/file decryption tags), table of contents at `0x800`, RPF2 name
  table or RPF3 name hashes, directory tree validation (one tree from root
  entry 0, no cycles, depth limit 64, root may be named `/`), data extent
  checks against the archive size, and file reads. Big-endian (PS3) and
  little-endian (PC) header fields with a retry in the other order when both
  look plausible. A non-zero header decryption tag (retail GTA IV: `0xffffffff`)
  makes the parser decrypt the TOC with the public GTA IV RAGE key. Binary
  entries are returned as stored or inflated (raw DEFLATE or zlib) with the
  decompressed size checked against the entry size. Archives with
  `FileDecryptionTag` non-zero, RAGE resource entries, RPF0/1/4+ and malformed
  packages fail loudly. Not yet: resource extraction, RPF3 hash-to-name lookup,
  file-payload decryption for `FileDecryptionTag` archives, RPF4+.
- Not yet: PRX module info, NID import/export tables, relocation tables.

### 3. Boot preflight — implemented

`boot.rs` walks the boot chain and reports each step:

1. Open the disc image.
2. Check `PS3_DISC.SFB`.
3. Parse `PS3_GAME/PARAM.SFO`.
4. Read the sector 0 disc encryption region table and report the encrypted and
   unencrypted sector ranges plus whether a disc key was supplied and applied:
   `Ok` when present, `Skipped` when sector 0 has a zero region count, `Failed`
   with the parse error when a non-zero table is malformed. With a disc key,
   the preflight opens the image with `DiscImage::open_with_key`, so all later
   reads of encrypted sectors are decrypted.
5. Parse the `.rpf` packages in `PS3_GAME/USRDIR` with the RPF2/RPF3 parser
   (header, table of contents with GTA IV RAGE decryption, tree, data
   extents); encrypted or malformed packages fail with the reason, and if the
   packages start in an encrypted disc range the failure message says whether
   a key was applied.
6. Identify `PS3_GAME/USRDIR/EBOOT.BIN` (SELF, ELF or unknown payload); if it
   starts in an encrypted range, the failure message names the range and
   whether a key was applied. A readable SELF with encrypted segments fails
   loudly (`SELF segment decryption is not implemented`).
7. Check the executable for the execution backend: a plain ELF or plaintext
   SELF `ET_EXEC` is Ok; `ET_DYN`/PRX modules and unreadable executables fail
   loudly with the reason.

The preflight never claims a game can run when a required layer is missing.

### 4. CPU layer — PPE interpreter started

- `ppc.rs`: Cell PPE interpreter for 64-bit big-endian PowerPC. It implements
  integer arithmetic (carry/overflow), compares, logical and rotate/shift
  instructions (including the 64-bit ROTL32/MASK rules for word rotates),
  branches (`b`, `bc`, `bclr`, `bcctr`), CR logical ops, big-endian integer
  loads/stores (byte, halfword, word, doubleword, byte-reversed, indexed and
  update forms), D-form floating-point loads/stores and basic arithmetic/
  compare/conversion, and `mfspr`/`mtspr` for LR, CTR and XER.
- `Ppc64::load_elf`: loads plain ELF64 PPC64 `ET_EXEC` `PT_LOAD` segments,
  maps a 1 MiB stack and sets PC to the entry point. `load_self`: loads a
  plaintext SELF wrapper around an `ET_EXEC` ELF. `ET_DYN`/PRX files are
  rejected until relocation and a module layer exist.
- `sc` (syscall) dispatches to the LV2 subset in `lv2.rs` with the syscall
  number in r11 and arguments in r3-r10; the result goes to r3. `run()` stops
  when a process/thread exit syscall sets the exit code.
- Fail-loud gaps: `sc` outside the LV2 subset, privileged instructions
  (`mfmsr`, `mtmsr`, `rfi`, TLB ops), atomic reservations, time base, other
  SPRs, `dcbz`, `fres`/`frsqrte`, indexed FP loads/stores, FP `Rc=1`,
  `lmw`/`stmw`, non-default FPSCR rounding for arithmetic, invalid forms
  (`mulh*` OE=1, integer load update RA=0/RA=RT, store or FP load update
  RA=0), and every unsupported opcode. FPSCR exception flags/traps and
  alignment exceptions are not modelled (unaligned accesses succeed);
  `frsp`/`fctiw`/`fcfid` honor FPSCR[RN] and `stfs`/`stfsu` use the ISA
  truncating `SINGLE` conversion.
- SPUs: separate ISA interpreter or JIT, local store, channels, MFC — not
  started.
- Test ELF: `crates/tombox-ps3/tests/fixtures/ppc64-sum.elf` (17 instructions)
  runs on the interpreter; see `ps3-run`.

### 4a. LV2 system layer — small subset

`lv2.rs` implements a fail-loud subset of LV2 syscalls (numbers from psdevwiki
"LV2 Functions and Syscalls" and RPCS3's syscall table):

| No. | Syscall | Behaviour |
|---|---|---|
| 1 | `sys_process_getpid` | returns 1 |
| 3, 22, 26 | process exit | records the exit code and stops the CPU |
| 41 | `sys_ppu_thread_exit` | records the exit code and stops the CPU |
| 141, 142 | `sys_timer_usleep`, `sys_timer_sleep` | host sleep |
| 144 | `sys_time_get_timezone` | writes 0 and 0 |
| 145 | `sys_time_get_current_time` | host UTC seconds and nanoseconds; `CELL_EFAULT` for null or unmapped pointers |
| 147 | `sys_time_get_timebase_frequency` | returns 79,800,000 |
| 149 | `sys_time_get_system_time` | microseconds since start |
| 348, 349 | `sys_memory_allocate`, `sys_memory_free` | 64 KiB-aligned user heap at `0x2000_0000` (64 MiB); free removes the record only |
| 402 | `sys_tty_read` | reports 0 bytes read |
| 403 | `sys_tty_write` | appends bytes to the TTY buffer (4 MiB cap) |

Errors use 32-bit `CELL_E*` codes in r3 (`CELL_EINVAL`, `CELL_ENOMEM`,
`CELL_EFAULT`). Every other syscall fails loudly with the number and the first
arguments. Threads, synchronization, SPU, filesystem, PRX and RSX syscalls are
not implemented.

### 4b. Game execution — `exec.rs`

`run_disc(iso, max_steps)` opens the disc, reads `PS3_GAME/USRDIR/EBOOT.BIN`
(limit 64 MiB), loads it with `load_executable` (plain ELF or plaintext SELF)
and runs it on the PPE interpreter with the LV2 subset. `run_bytes` does the
same for bytes. `RunReport` reports the executable format, instructions
executed, PC at stop, TTY output and `RunStop::Exited(code)` or
`RunStop::StepLimit`. The default limit is 50,000,000 instructions. Encrypted
or compressed SELF payloads, `ET_DYN`/PRX modules, non-executable
`EBOOT.BIN` files and unknown syscalls fail loudly.

### 5. PRX / NID system-library layer — not started

- Parse PRX module info and NID tables.
- Resolve `(module, NID)` imports against high-level reimplementations.
- Fail loudly on unknown NIDs.

### 6. RSX GPU backend — shader translation implemented; command stream not started

- `rsx.rs`: parses big-endian CgBinaryProgram shader blobs (profiles 7003
  vertex and 7004 fragment: 32-byte header, profile domain header, RSX/NV47
  microcode) and translates a documented opcode subset to GLSL 330 text:
  vertex vector/scalar arithmetic, dot products, compares, min/max/frac/floor
  and basic scalar ops; all 22 outputs `o[0..21]` start as `vec4(0, 0, 0, 1)`;
  fragment arithmetic, dot products, compares, LRP, RCP/RSQ/EX2/LG2, SIN/COS,
  DIV, swizzles, negate, abs, write masks, scale, saturate, precision clamps
  and inline 4-lane constants. Destination precision clamps and source
  precision modifiers use GLSL helpers that mirror RPCS3's
  FragmentProgramDecompiler (`_pb_precision_clamp`, `_pb_f16_quantize`,
  `_pb_f16_32_clamp`); MIN, MAX, FRC, LG2, COS and SIN are exempt from the
  destination clamp, like RPCS3. Texture fetches (TEX/TXP/TXD/TXB/TXL), KIL,
  a non-zero pixel-kill header flag, depth replacement (`depth_replace`),
  packs/unpacks, derivatives, flow control, fp16 registers, condition-code
  registers (including any vertex `cond_update`), indexed constant reads,
  vertex branches/calls and other unsupported opcodes fail loudly with the
  opcode name and instruction index. The translator emits GLSL text only;
  it does not compile or draw with it.
- `shaders.rs`: `precompile(iso, cache_dir)` scans `EBOOT.BIN` (up to 64 MiB)
  and loose `.vpo .fpo .cgb .sprx .self .elf .bin` files (up to 16 MiB each)
  for CgBinaryProgram profile magic, translates every shader found and writes
  `<vp|fp>-<sha256>.glsl` (deduped by kind and microcode) plus `manifest.txt`.
  No shaders found, or any untranslatable shader, fails loudly and writes
  nothing. `.rpf` packages are not scanned yet: the RPF parser exists in
  `rpf.rs`, but shader precompilation does not read package contents yet.
- Not started: RSX command buffers and method calls, resources, a host GPU
  backend (Vulkan or Direct3D 12) that compiles and draws with the GLSL, and
  presentation.

### 7. Host services — not started

Window, input, audio, storage and timing behind host-agnostic interfaces.

### 8. Windows launcher — implemented

`crates/tombox-launcher` builds `playbox-launcher.exe`:

- saves a game folder and selected ISO in `%APPDATA%\PlayBox\launcher.conf`
  and scans the folder for direct-child `.iso` files;
- calls `tombox_ps3::shaders::precompile` for "Compile Shaders Now" and for
  the "compile shaders on launch" option and writes the GLSL cache and
  manifest to `%LOCALAPPDATA%\PlayBox\shader-cache`; a shader step that fails
  stops the launch and shows the error;
- calls `tombox_ps3::boot::preflight_with_key` on launch (with the saved or `--dkey` disc key) and shows its real steps and
  blockers; when the preflight passes it calls `tombox_ps3::run_disc` (50
  million instruction limit) and logs TTY output, instruction count and
  `GameExited { code, steps }` or `RunLimitReached { steps }`, or
  `ExecutionFailed` with the error;
- is packaged as a per-user x64 MSI (WiX v6, `WixUI_InstallDir`, so the user
  can choose the install folder) by `tools/build-launcher-msi.sh`, which signs
  the exe and the MSI with `tools/sign-artifact.sh` using the self-signed
  `CN=PlayBox` certificate created and trusted by
  `tools/create-self-signed-cert.sh`.

## Design rules

1. **Fail loud.** Unsupported relocations, imports, partition maps, encryption
   or instructions produce an explicit error naming the feature.
2. **Evidence-gated.** Build each subsystem from observed disc/binary facts and
   documented formats. Do not invent structures.
3. **Zero-dependency parsers.** Untrusted game images are parsed by small,
   bounds-checked, auditable Rust modules.
4. **Host code behind interfaces.** Keep OS/GPU specifics behind traits so the
   core stays testable.
5. **Independently testable.** Each subsystem ships with synthetic fixtures and
   tests before game integration.

## Data flow to "first frame" (target path)

1. Open the disc image and read `PARAM.SFO`. — done
2. Locate and parse `EBOOT.BIN` (SELF or ELF) and the RPF2/RPF3 packages. — done for plain data and, with the disc key, for the retail test disc: disc sectors are decrypted on read, all 38 `.rpf` packages parse (RAGE TOC decrypted, compressed files inflate) and the `EBOOT.BIN` SELF wrapper is read; SELF segment decryption is the remaining blocker
3. Load the ELF segments and PRX dependencies. — plain ELF64 ET_EXEC loading done; PRX dependencies not started
4. Start the Cell PPE at the entry point with the LV2 environment. — PPE interpreter, ET_EXEC/SELF entry, LV2 syscall subset and EBOOT.BIN run (single thread) done
5. Serve syscalls and PRX imports from HLE libraries. — LV2 subset done; PRX/NID HLE not started
6. Initialize the RSX GPU backend and present the first frame. — CgBinaryProgram to GLSL 330 text translation done; command stream, host GPU backend and presentation not started
