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
| RAGE RPF2/RPF3 package parser (`tombox_ps3::rpf`) | implemented, unit-tested (synthetic fixtures): plaintext header, table of contents, directory tree, data extent checks and uncompressed binary files; encrypted tables/files, compressed entries and resource entries fail loudly |
| Boot preflight (`ps3-boot`) | implemented; fails loudly on the test disc |
| Cell PPE interpreter (big-endian PPC64, integer/FP subset) | implemented, unit-tested, runs the small test ELF |
| Game execution (`tombox_ps3::exec`) | implemented, unit-tested on synthetic ISO, ELF and SELF images: loads `PS3_GAME/USRDIR/EBOOT.BIN` (plain ELF64 or plaintext SELF, `ET_EXEC`) and runs it on the PPE interpreter |
| LV2 syscalls (`lv2.rs`) | subset implemented (pid, process/thread exit, sleep, time, memory allocate/free, TTY read/write); every other syscall fails loudly with its number |
| RSX shader translation (`rsx.rs`) and shader precompilation (`shaders.rs`) | implemented subset: CgBinaryProgram vertex (7003) and fragment (7004) microcode to GLSL 330 text files and manifest; unsupported opcodes fail loudly; `.rpf` packages are not scanned |
| Windows launcher (`playbox-launcher`, MSI installer) | implemented, unit-tested; headless flows run on the GTA IV ISO; GUI built; exe and MSI signed with a self-signed certificate |
| Cell SPU emulation | not started |
| RSX GPU backend (command stream and drawing) | not started |
| PRX/NID system-library layer | not started |
| Audio, input, storage | not started |

**The test disc cannot boot yet.** `ps3-boot` stops at two blockers on the
provided GTA IV disc:

1. `EBOOT.BIN` is not a plaintext PS3 SELF or ELF file. It is encrypted
   retail disc data: sector 0 of the ISO lists the game-data sectors
   `0x69f..0x521840` as encrypted, and `EBOOT.BIN` starts at sector `0x517cba`
   (entropy 7.9998 bits/byte, first bytes `5d 20 2f 86 ...`).
2. All 38 `.rpf` packages (3 top-level: `audio.rpf`, `common.rpf`, `ps3.rpf`;
   35 under `PS3_GAME/USRDIR/ps3/audio/sfx/`) start in the same encrypted
   sector range, so they have no plaintext RPF header.

The disc key is not in the image, and decryption is out of scope for this
project (no console-security circumvention or package decryption, `CLAUDE.md`
rule 4). Even with a decrypted image, the port has no SPU emulation, no
PRX/NID layer, no RSX GPU backend and no input, audio or storage, so GTA IV
cannot run yet.

The disc metadata is valid: `PARAM.SFO` reports `Grand Theft Auto IV`
(`BLUS30127`, version 01.01, `BOOTABLE 1`). See `docs/GTA_IV_ANALYSIS.md`.

Even with a real, readable disc, TomBox's Xbox execution model does not apply
to PS3. The Cell PPE is 64-bit big-endian PowerPC (`EM_PPC64`), the SPUs are a
separate ISA, and the GPU is the RSX. The port now has a Cell PPE interpreter,
an LV2 syscall subset, game execution for plain ELF64 `ET_EXEC` executables
(plain or plaintext SELF) and a subset RSX shader translator that writes GLSL
330 text. It still needs SPU emulation, a PRX/NID system layer, an RSX GPU
backend that consumes the translated shaders, and a real game executable to
test against; see `docs/ARCHITECTURE.md`.

## First instructions

`ps3-run` loads a plain ELF64 big-endian PowerPC64 (`ET_EXEC`) file and runs it
on the Cell PPE interpreter. The test ELF
`crates/tombox-ps3/tests/fixtures/ppc64-sum.elf` (17 instructions) computes
1 + 2 + ... + 10, calls a function, stores the results and loops:

```
ps3-run crates/tombox-ps3/tests/fixtures/ppc64-sum.elf --max-steps 200
```

It stops after 200 instructions at PC `0x10034` with `r3 = 0x37` (55) and
`r7 = 7`; memory at `0x10100` holds 55 and at `0x10108` holds 7. `sc` calls
the LV2 syscall subset (`lv2.rs`); unsupported instructions, LV2 syscalls
outside the subset, traps, unmapped memory and privileged instructions fail
loudly with the PC and instruction word.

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
   - **Compile Shaders Now** translates the disc's RSX shaders to GLSL text in
     `%LOCALAPPDATA%\PlayBox\shader-cache` before launch.
   - **Compile shaders on launch** makes **Launch Game** run the shader step
     right before the launch attempt.
4. Press **Launch Game**. If "Compile shaders on launch" is ticked, the
   launcher compiles the shaders first and stops on a shader error. It then
   runs the PS3 boot preflight and, when the preflight passes, loads
   `PS3_GAME/USRDIR/EBOOT.BIN` and runs it on the Cell PPE interpreter with the
   LV2 syscall subset. The log shows the preflight steps, TTY output, the
   instruction count and the result. In `--launch` mode the exit code is the
   game's exit code (low 8 bits) after a normal game exit, and 1 for every
   other outcome.

**What works and what fails loudly.** See `docs/COMPATIBILITY.md` for the full
list. The short version:

- **Game execution** runs plain ELF64 big-endian `ET_EXEC` executables and
  plaintext SELF wrappers around them. Encrypted or compressed SELF payloads,
  PRX/`ET_DYN` modules, SPU code, PRX/NID imports (there is no PRX layer yet)
  and LV2 syscalls outside the subset stop the run with an explicit error. A
  run also stops at the 50,000,000-instruction limit (`RunLimitReached`). One
  emulated thread runs; there is no RSX drawing, input, audio or storage yet.
- **Shader precompilation** scans `EBOOT.BIN` (up to 64 MiB) and loose
  `.vpo`, `.fpo`, `.cgb`, `.sprx`, `.self`, `.elf` and `.bin` files (up to
  16 MiB each) for CgBinaryProgram blobs (vertex profile 7003, fragment
  profile 7004). It translates all of them to GLSL 330, writes one
  `<vp|fp>-<sha256>.glsl` file per distinct program plus `manifest.txt`, and
  writes nothing if any shader uses an unsupported feature (the error names
  the source, program kind and instruction count). `.rpf` packages are not
  scanned yet: the RPF parser exists (`rpf.rs`), but shader precompilation
  does not read package contents yet. A disc with no CgBinaryProgram shader
  fails with an explicit error.
- **RAGE package parser** (`tombox_ps3::rpf`): reads plaintext RPF2 (GTA IV)
  and RPF3 (GTA IV audio) archives: header, table of contents, directory tree,
  data extent checks and uncompressed binary files. Encrypted tables or file
  contents, compressed entries, RAGE resource entries and malformed data fail
  loudly; nothing is decrypted or decompressed. `ps3-inspect <iso> --rpf
  <disc-path>` lists a package's files. Tested with synthetic archives only.
- **GTA IV test disc**: `EBOOT.BIN` and all 38 `.rpf` packages start in the
  encrypted sector range of the retail disc image (decryption out of scope),
  so `--compile-shaders` fails with "no RSX shader programs found" (RPF not
  scanned), `--launch` reports `PreflightBlocked(2)`, and
  `--launch --compile-shaders-on-launch` stops with `ShaderCompileFailed`.
  No PS3 game has run yet; execution is tested with synthetic ELF, SELF and
  ISO images built inside the test suite.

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

To build the Windows MSI installer (needs WiX Toolset v6, its UI extension
`wix extension add -g WixToolset.UI.wixext/6.0.2`, and `signtool.exe` from the
Windows SDK):

```
./tools/create-self-signed-cert.sh      # once per PC: create and trust the cert
./tools/build-launcher-msi.sh
```

`tools/build-launcher-msi.sh` builds the release exe, signs the exe, builds
the MSI with WiX and signs the MSI (SHA-256, RFC 3161 timestamp). The MSI is
written to `target/msi/PlayBoxLauncher-0.1.0-x64.msi`. Set
`PLAYBOX_SKIP_SIGN=1` to build unsigned artifacts.

**Signing.** The exe and MSI are signed with a self-signed code-signing
certificate (`CN=PlayBox`, RSA-3072, SHA-256, 3 years). The public certificate
is `installer/playbox-codesign.cer`; the private key stays in the current
user's key store and is never written to the repository.
`tools/create-self-signed-cert.sh` (Git Bash, openssl and the .NET Framework
`csc.exe`, which compiles `tools/CertStoreTool.cs` into a temporary folder)
adds the certificate and private key to `CurrentUser\My` and the public
certificate to `CurrentUser\Root` and `CurrentUser\TrustedPublisher`; Windows
shows a security confirmation dialog for the Root store add. `install` keeps
the existing certificate when it is already installed and trusted; run
`remove` first to replace it. The script also takes `status`, `trust` and
`remove`. `tools/sign-artifact.sh <file>` signs and
verifies artifacts (`PLAYBOX_SIGN_CERT_SUBJECT`, `PLAYBOX_SIGN_CERT_SHA1`,
`PLAYBOX_SIGNTOOL`, `PLAYBOX_TIMESTAMP_URL` override the defaults). On a PC
that does not trust the certificate, Windows shows an unknown publisher;
trust `installer/playbox-codesign.cer` in the current user's Root and
TrustedPublisher stores (or import it with `certmgr.msc`) to show PlayBox as
the publisher.

## Usage

```
ps3-inspect <disc.iso> [--tree] [--sfo] [--eboot] [--all] [--depth N] [--file <path>] [--rpf <path>]
ps3-boot <disc.iso>
ps3-run <elf-file> [--max-steps N]
```

`ps3-inspect` reads the disc filesystem and prints facts; `--rpf <path>` parses
an RPF2/RPF3 package on the disc and lists its files (it fails loudly for
encrypted or malformed packages). `ps3-boot` runs the
boot preflight and exits non-zero when a required platform layer is missing.
`ps3-run` runs a plain ELF64 PPC64 file on the Cell PPE interpreter and exits
non-zero when an instruction or system layer is not supported.

Example on the test disc:

```
ps3-boot "GTAIV/Grand Theft Auto IV (USA) (En,Fr,De,Es,It).iso"
```

## Repository layout

```
crates/tombox-ps3       PS3 port foundation (disc, SFO, ELF, SELF, RPF parser, PPE interpreter, LV2 subset, game execution, RSX shader translator, boot preflight, shader precompile)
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
tools/                  MSI build and signing scripts (build-launcher-msi.sh, sign-artifact.sh, create-self-signed-cert.sh, CertStoreTool.cs) and Xbox-era scripts (legacy)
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
  as unsupported; the RPF parser reads plaintext tables and uncompressed
  files only and reports encrypted or compressed entries as unsupported.
- Game executables and assets are not distributed with this project.
- Not affiliated with Microsoft, Sony or any game publisher. PlayStation, PS3
  and Xbox are trademarks of their owners.
