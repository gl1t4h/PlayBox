# TomBox — PlayStation 3 port

TomBox began as an Xbox Series X|S compatibility runtime for Windows PCs. This
branch resets that progress record and starts a port to the **PlayStation 3**.

## Status

The Xbox progress record (milestones, progress map, title notes) has been reset
and archived under `docs/xbox/`. The Xbox-era crates remain in the tree for
reference, but they are not part of the PS3 port.

The PS3 port is at the start of the work. What exists now:

| Area | State |
|---|---|
| PS3 disc image reader (UDF 2.50 hybrid + ISO9660 fallback) | implemented, unit-tested, run on the GTA IV PS3 disc |
| PARAM.SFO parser | implemented, unit-tested, run on the GTA IV PS3 disc |
| ELF64 big-endian PowerPC64 parser | implemented, unit-tested (synthetic fixture) |
| PS3 SELF wrapper parser (plaintext headers only, no decryption) | implemented, unit-tested (synthetic fixture) |
| Boot preflight (`ps3-boot`) | implemented; fails loudly on the test disc |
| Cell PPE interpreter (big-endian PPC64, integer/FP subset) | implemented, unit-tested, runs the small test ELF |
| Windows launcher (`playbox-launcher`, MSI installer) | implemented, unit-tested; headless flows run on the GTA IV ISO; GUI built |
| Cell SPU emulation | not started |
| RSX GPU backend | not started |
| PRX/NID system-library layer | not started |
| Audio, input, storage | not started |

**The test disc cannot boot yet.** `ps3-boot` stops at two blockers on the
provided GTA IV disc:

1. `EBOOT.BIN` is not a PS3 SELF or ELF file. It is high-entropy filler
   (entropy 7.9998 bits/byte, first bytes `5d 20 2f 86 ...`).
2. All 38 `.rpf` packages (3 top-level: `audio.rpf`, `common.rpf`, `ps3.rpf`;
   35 under `PS3_GAME/USRDIR/ps3/audio/sfx/`) do not start with an RPF header;
   they are high-entropy filler too.

The disc metadata is valid: `PARAM.SFO` reports `Grand Theft Auto IV`
(`BLUS30127`, version 01.01, `BOOTABLE 1`). See `docs/GTA_IV_ANALYSIS.md`.

Even with a real, readable disc, TomBox's Xbox execution model does not apply
to PS3. The Cell PPE is 64-bit big-endian PowerPC (`EM_PPC64`), the SPUs are a
separate ISA, and the GPU is the RSX. The port now has a Cell PPE interpreter
for plain ELF64 PPC64 code, but it still needs SPU emulation, an LV2/PRX
system layer and an RSX GPU backend; see `docs/ARCHITECTURE.md`.

## First instructions

`ps3-run` loads a plain ELF64 big-endian PowerPC64 (`ET_EXEC`) file and runs it
on the Cell PPE interpreter. The test ELF
`crates/tombox-ps3/tests/fixtures/ppc64-sum.elf` (17 instructions) computes
1 + 2 + ... + 10, calls a function, stores the results and loops:

```
ps3-run crates/tombox-ps3/tests/fixtures/ppc64-sum.elf --max-steps 200
```

It stops after 200 instructions at PC `0x10034` with `r3 = 0x37` (55) and
`r7 = 7`; memory at `0x10100` holds 55 and at `0x10108` holds 7. Unsupported
instructions, system calls (`sc`), traps, unmapped memory and privileged
instructions fail loudly with the PC and instruction word.

## Launcher (Windows)

`playbox-launcher` is the Windows launcher for TomBox. Download the MSI
installer from the GitHub releases page
(<https://github.com/gl1t4h/PlayBox/releases>). It installs for the current
user (no administrator rights), and its "Destination Folder" page lets you
choose the install folder.

1. Press **Browse...** or type the folder that holds your PS3 ISO image, then
   press **Use Folder**. The launcher saves the folder and lists its `.iso`
   files.
2. Choose the ISO in **Game ISO**.
3. Choose when shaders compile:
   - **Compile Shaders Now** runs the shader compilation step before launch.
   - **Compile shaders on launch** makes **Launch Game** run the shader step
     right before the launch attempt.
4. Press **Launch Game**. The launcher runs the PS3 boot preflight and shows
   every step in the log.

**Current limits (fail loud).** Game execution is not implemented yet, so
**Launch Game** runs the real boot preflight and reports the blockers instead
of starting a game. Shader precompilation is not implemented yet (there is no
RSX shader parser or translator), so **Compile Shaders Now** and the on-launch
shader step stop with an explicit error; with "Compile shaders on launch"
ticked, the launch stops after the shader error. On the GTA IV test disc the
preflight reports 2 blockers (filler `EBOOT.BIN` and 38 filler `.rpf`
packages).

Settings are saved to `%APPDATA%\PlayBox\launcher.conf`. Headless modes:

```
playbox-launcher --scan <folder>
playbox-launcher --compile-shaders <iso>
playbox-launcher --launch <iso> [--compile-shaders-on-launch]
```

## Build

```
cargo build --release -p tombox-ps3
cargo test --release -p tombox-ps3
cargo test --release -p tombox-launcher
```

To build the Windows MSI installer (needs WiX Toolset v6 and its UI extension,
`wix extension add -g WixToolset.UI.wixext/6.0.2`):

```
./tools/build-launcher-msi.sh
```

The MSI is written to `target/msi/PlayBoxLauncher-0.1.0-x64.msi`.

## Usage

```
ps3-inspect <disc.iso> [--tree] [--sfo] [--eboot] [--all] [--depth N] [--file <path>]
ps3-boot <disc.iso>
ps3-run <elf-file> [--max-steps N]
```

`ps3-inspect` reads the disc filesystem and prints facts. `ps3-boot` runs the
boot preflight and exits non-zero when a required platform layer is missing.
`ps3-run` runs a plain ELF64 PPC64 file on the Cell PPE interpreter and exits
non-zero when an instruction or system layer is not supported.

Example on the test disc:

```
ps3-boot "GTAIV/Grand Theft Auto IV (USA) (En,Fr,De,Es,It).iso"
```

## Repository layout

```
crates/tombox-ps3       PS3 port foundation (disc, SFO, ELF, SELF, PPE interpreter, boot preflight, shader hook)
crates/tombox-launcher  Windows launcher (game folder, ISO list, shader step, launch, CLI modes)
crates/tombox-pe        Xbox-era PE32+ parser (legacy, not used by the PS3 port)
crates/tombox-cli       Xbox-era pe-inspect (legacy)
crates/tombox-archive   ZIP64 inspector (legacy)
crates/tombox-rpf       Xbox-era RAGE package inspector (legacy)
crates/tombox-viewer    Xbox-era shader test harness (legacy)
crates/tombox-disasm    x86-64 disassembler front end (legacy)
crates/tombox-xshader   Xbox RDNA2 shader translator (legacy)
crates/compat/*         Xbox compatibility DLLs (legacy)
analysis/               Xbox-era fixtures and inspection output (legacy)
docs/                   PS3 port documents
docs/xbox/              archived Xbox progress record and documents
installer/              WiX v6 MSI definition for the launcher
tools/                  Xbox-era development scripts (legacy) and build-launcher-msi.sh
ue/                     Xbox-era Unreal level import plugin (legacy)
```

## Documentation

- `docs/ARCHITECTURE.md` — why the Xbox model does not transfer and the PS3 port design
- `docs/PS3_RESEARCH.md` — PS3 platform facts with evidence tags and references
- `docs/COMPATIBILITY.md` — subsystem status matrix
- `docs/TECHNICAL_DEBT.md` — gaps, parser limits and unverified assumptions
- `docs/DEVELOPMENT_LOG.md` — chronological record of work, commands and results
- `docs/DECISIONS.md` — architecture decision records
- `docs/GTA_IV_ANALYSIS.md` — analysis of the first test disc

## Scope and legal

Interoperability research on discs and binaries the user is authorised to
analyse.

- No console-security circumvention, key extraction or package decryption.
  The SELF parser reads plaintext headers only and reports encrypted payloads
  as unsupported.
- Game executables and assets are not distributed with this project.
- Not affiliated with Microsoft, Sony or any game publisher. PlayStation, PS3
  and Xbox are trademarks of their owners.
