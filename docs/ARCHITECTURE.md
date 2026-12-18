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

### 2. Executable layer — parsers implemented

- `sfo.rs`: `PARAM.SFO` (title, title ID, version, bootable flag, ...).
- `elf.rs`: ELF64 big-endian `EM_PPC64` header, program headers, section
  headers and section names.
- `self_file.rs`: plaintext SELF wrapper (SCE header, extended header, embedded
  ELF header, program headers, segment-info table). Encrypted or compressed
  payloads are reported, never decrypted.
- Not yet: PRX module info, NID import/export tables, relocation tables.

### 3. Boot preflight — implemented

`boot.rs` walks the boot chain and reports each step:

1. Open the disc image.
2. Check `PS3_DISC.SFB`.
3. Parse `PS3_GAME/PARAM.SFO`.
4. Check the `.rpf` packages in `PS3_GAME/USRDIR` for RPF headers.
5. Identify `PS3_GAME/USRDIR/EBOOT.BIN` (SELF, ELF or unknown payload).
6. Name the missing execution backend.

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
  maps a 1 MiB stack and sets PC to the entry point. `ET_DYN`/PRX files are
  rejected until relocation and a module layer exist.
- Fail-loud gaps: `sc` (no LV2 system layer), privileged instructions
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
- LV2 syscalls: threads, memory, synchronization, timers, filesystem, process —
  not started.
- Test ELF: `crates/tombox-ps3/tests/fixtures/ppc64-sum.elf` (17 instructions)
  runs on the interpreter; see `ps3-run`.

### 5. PRX / NID system-library layer — not started

- Parse PRX module info and NID tables.
- Resolve `(module, NID)` imports against high-level reimplementations.
- Fail loudly on unknown NIDs.

### 6. RSX GPU backend — not started

- Decode RSX command buffers and method calls.
- Map RSX resources and shaders to a host backend (Vulkan or Direct3D 12).
- Translate RSX shader programs.

### 7. Host services — not started

Window, input, audio, storage and timing behind host-agnostic interfaces.

### 8. Windows launcher — implemented

`crates/tombox-launcher` builds `playbox-launcher.exe`:

- saves a game folder and selected ISO in `%APPDATA%\PlayBox\launcher.conf`
  and scans the folder for direct-child `.iso` files;
- calls `tombox_ps3::shaders::precompile` for "Compile Shaders Now" and for
  the "compile shaders on launch" option; that entry point validates the disc
  and fails loudly until an RSX shader translator exists;
- calls `tombox_ps3::boot::preflight` on launch and shows its real steps and
  blockers; it does not start a game because no execution backend exists;
- is packaged as a per-user x64 MSI (WiX v6, `WixUI_InstallDir`, so the user
  can choose the install folder) by `tools/build-launcher-msi.sh`.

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
2. Locate and parse `EBOOT.BIN` (SELF or ELF). — parsers done; test disc payload is filler
3. Load the ELF segments and PRX dependencies. — plain ELF64 ET_EXEC loading done; PRX dependencies not started
4. Start the Cell PPE at the entry point with the LV2 environment. — PPE interpreter and ET_EXEC entry done; LV2 environment not started
5. Serve syscalls and PRX imports from HLE libraries. — not started
6. Initialize the RSX GPU backend and present the first frame. — not started
