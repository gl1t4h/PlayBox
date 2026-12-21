# Architecture Decision Records — PlayStation 3 port

Each record: problem, evidence, options, decision, rejected alternatives, risks,
tests.

---

## PS3-ADR-001 — Reset the Xbox progress record for the PS3 port

**Date:** 2026-12-18

**Problem.** The fork carried the Xbox Series X|S progress record (README
milestones, progress map, title notes). The project is now a PlayStation 3 port,
so those claims no longer describe the project.

**Evidence.** The user asked to reset all progress stated in readmes and similar
files, then port TomBox to PS3. The Xbox-era code is still in the tree and its
tests pass.

**Options.**
1. Keep the Xbox progress claims in the main README.
2. Delete the Xbox docs and code.
3. Archive the Xbox docs and progress artifacts under `docs/xbox/`, write fresh
   PS3 docs, and keep the Xbox code as legacy reference.

**Decision.** Option 3.

**Rejected.** Option 1 misleads about the PS3 port. Option 2 destroys useful
reference material and the user's earlier work.

**Risks.** Legacy crates still build and are tested by the workspace; they are
clearly marked legacy in the README.

**Tests.** `cargo test --release --workspace` still passes; the new docs
describe only PS3 work.

---

## PS3-ADR-002 — PS3 execution requires CPU/GPU emulation, not native execution

**Date:** 2026-12-18

**Problem.** TomBox's Xbox runtime runs native x86-64 game code and translates
Direct3D 12.x calls. Does that model apply to PS3?

**Evidence.** PS3 uses a Cell BE CPU: one 64-bit big-endian PowerPC PPE and
eight SPUs with a separate ISA. The GPU is the RSX. Executables are SELF-wrapped
ELF64 big-endian `EM_PPC64` with PRX/NID imports. An x86-64 host cannot execute
that code natively.

**Options.**
1. Reuse the Xbox native-execution model.
2. Build an emulator-style runtime: Cell PPE + SPU emulation, LV2 syscall HLE,
   PRX/NID library HLE, RSX GPU backend.
3. Static recompilation of PPC64/SPU code to x86-64.

**Decision.** Option 2 as the architecture. Option 3 can be evaluated later for
specific hot code, but it does not remove the need for the system layers.

**Rejected.** Option 1 is technically impossible.

**Risks.** Large scope: CPU emulation, GPU emulation, system libraries. The port
proceeds bottom-up with tested parsers and a fail-loud preflight.

**Tests.** The boot preflight names the missing execution backend explicitly.

---

## PS3-ADR-003 — First subsystem: disc, executable inspection and boot preflight

**Date:** 2026-12-18

**Problem.** What is the first useful, testable piece of the PS3 port?

**Evidence.** The test disc is a UDF 2.50 hybrid image. Before any emulation can
run, the runtime must read the disc, parse `PARAM.SFO`, locate `EBOOT.BIN`, and
parse SELF/ELF headers. The test disc's payloads turned out to be high-entropy
data (later identified as the disc's own sector encryption, PS3-ADR-010),
which the runtime must report instead of crashing or pretending.

**Options.**
1. Start with the CPU interpreter.
2. Start with disc/executable parsers and a fail-loud boot preflight.
3. Start with the RSX GPU backend.

**Decision.** Option 2: `crates/tombox-ps3` with zero-dependency parsers
(`disc`, `sfo`, `elf`, `self_file`, `boot`) and the `ps3-inspect` / `ps3-boot`
binaries.

**Rejected.** Option 1 and 3 need a way to load a disc and executable first.

**Risks.** The parsers are validated on synthetic fixtures and one disc with
encrypted payloads; real SELF/RPF payloads still need validation.

**Tests.** 12 unit tests (synthetic ISO9660 image, synthetic UDF metadata
partition image, SFO, ELF, SELF, boot). `ps3-boot` run on the GTA IV disc.

---

## PS3-ADR-004 — No decryption or console-security circumvention (superseded by PS3-ADR-012)

**Date:** 2026-12-18

**Superseded 2026-12-19.** `CLAUDE.md` rule 4 was changed (commit `cce6254`):
decryption is allowed; decrypted files must not be published on GitHub. See
PS3-ADR-012.

**Problem.** Retail PS3 executables are encrypted SELF files; RAGE packages may
be encrypted.

**Evidence.** Project scope rules prohibit console-security circumvention, key
extraction and package decryption.

**Options.**
1. Implement SELF decryption.
2. Parse only plaintext headers and report encrypted payloads as unsupported.

**Decision.** Option 2. The SELF parser reads the plaintext SCE header,
extended header, ELF header, program headers and segment-info table. Encrypted
or compressed segments fail loudly. The runtime will only execute decrypted or
plaintext binaries the user supplies.

**Rejected.** Option 1 violates project scope.

**Tests.** `self_file::tests::reports_encrypted_segment` checks that encrypted
segments are detected and not treated as plaintext.

---

## PS3-ADR-005 — Cell PPE interpreter: a small verified subset with fail-loud gaps

**Date:** 2026-12-18

**Problem.** The PS3 port needs to execute its first instructions, but there is
no complete Cell emulator, no LV2 system layer, no SPU emulation and no RSX
backend. How should the first CPU layer be built without overstating what it
can do?

**Evidence.** PS3 code is ELF64 big-endian PowerPC64 (`EM_PPC64`). The GTA IV
disc's `EBOOT.BIN` is inside the encrypted disc sector range (PS3-ADR-010), so
a hand-built test ELF is needed to validate the interpreter. The Power ISA documents the instruction encodings and
semantics (carry, overflow, CR0, shift behavior).

**Options.**
1. Wait for a complete CPU emulator before executing anything.
2. Build a small interpreter subset with explicit, loud errors for everything
   it does not implement, plus a test ELF and a `ps3-run` tool.
3. Reuse the Xbox native x86-64 execution model.

**Decision.** Option 2. `ppc.rs` implements integer, branch, load/store and
basic floating-point instructions; `Ppc64::load_elf` loads plain ELF64
`ET_EXEC`; `ps3-run` executes it. Unsupported opcodes, SPRs, `sc`, traps,
privileged instructions, atomics and unmapped memory fail loudly with the PC
and instruction word.

**Rejected.** Option 1 blocks progress and gives no feedback. Option 3 is
impossible: an x86-64 host cannot run big-endian PPC64 code natively.

**Risks.** The interpreter is a subset: no exceptions/interrupts, FPSCR
exception flags/traps, alignment exceptions (unaligned multi-byte accesses
succeed), MMU, privilege levels, time base, atomics, vector/AltiVec or SPUs.
`frsp`/`fctiw`/`fcfid` honor FPSCR[RN] and `stfs`/`stfsu` use the ISA
truncating `SINGLE` conversion, but arithmetic supports only
round-to-nearest-even and fails loudly for other modes; `lmw`/`stmw` and
invalid forms fail loudly. `ET_DYN`/PRX loading is rejected. The test ELF is
hand-built and is not real PS3 game code.

**Tests.** 53 unit tests and 4 integration tests; `ps3-run` on
`tests/fixtures/ppc64-sum.elf` produces `r3 = 55`, `r7 = 7`, and stores both
values in memory.

---

## PS3-ADR-006 — Launcher: eframe GUI, fail-loud shader step, per-user MSI with folder page

**Date:** 2026-12-18

**Problem.** Users need a simple Windows launcher that keeps a game folder,
finds the ISO, offers shader compilation before launch or right before launch,
and ships as an MSI where the install folder can be chosen. The PS3 port has
no game execution backend and no RSX shader compiler yet.

**Decision.** Add `crates/tombox-launcher` (eframe/egui with glow, rfd folder
dialog) over the existing `tombox-ps3` library. The launcher saves
`%APPDATA%\PlayBox\launcher.conf`, scans the chosen folder for `.iso` files,
calls `tombox_ps3::shaders::precompile` for both shader modes, and calls
`tombox_ps3::boot::preflight` on launch. `precompile` fails loudly until an
RSX shader translator exists; launch never claims to start a game and reports
the real preflight blockers. Ship a per-user x64 MSI built with WiX v6
(`WixUI_InstallDir`) so the user can pick the install folder without admin
rights; `tools/build-launcher-msi.sh` builds it.

**Rejected.** A CLI-only launcher (worse Windows user experience); a launcher
that reports "launched" without an execution backend (fake progress);
per-machine MSI (needs elevation; per-user still allows any writable folder).

**Risks.** No shader compilation or game execution yet; the MSI is unsigned;
the GUI controls have no automated interaction test. (Superseded by
PS3-ADR-007, PS3-ADR-008 and PS3-ADR-009: game execution, RSX shader
translation and code signing are now implemented.)

---

## PS3-ADR-007 — Game execution: EBOOT.BIN on the PPE interpreter with an LV2 syscall subset

**Date:** 2026-12-18

**Problem.** The launcher could run the boot preflight but never executed a
game. The user asked to implement game execution. There is no SPU emulation,
no PRX/NID library layer and no RSX backend, and the test disc's `EBOOT.BIN`
is inside the encrypted disc sector range (PS3-ADR-010), so there is no real
readable PS3 executable to test with.

**Evidence.** PS3 `sc` passes the syscall number in r11 and arguments in
r3-r10, returns the result in r3, and reports errors as 32-bit `CELL_E*` codes
(psdevwiki "LV2 Functions and Syscalls", RPCS3 syscall table). The PPE
interpreter and plain ELF64/SELF plaintext loaders already existed.

**Options.**
1. Keep reporting "execution not implemented".
2. Load `PS3_GAME/USRDIR/EBOOT.BIN` (plain ELF64 or plaintext SELF `ET_EXEC`),
   implement a small fail-loud LV2 syscall subset and run the program on the
   PPE interpreter until exit or an instruction limit.
3. Wait for the SPU, PRX and RSX layers before running anything.

**Decision.** Option 2. `lv2.rs` implements syscalls 1, 3, 22, 26, 41, 141,
142, 144, 145, 147, 149, 348, 349, 402 and 403 (pid, exit, sleep, time,
64 KiB-aligned 64 MiB heap at `0x2000_0000`, TTY read/write) with `CELL_E*`
errors in r3; any other syscall fails loudly with its number and arguments.
`Ppc64::load_elf` was refactored so `load_self` accepts a plaintext SELF
wrapper. `exec.rs` provides `load_executable`, `run_bytes` and `run_disc`
(64 MiB executable limit, default 50,000,000 instructions) and returns
`RunReport { executable, steps, pc, stop, tty_output }` with
`RunStop::Exited(code)` or `RunStop::StepLimit`. The launcher runs it after a
passing preflight and exits with the game exit code (low 8 bits) on
`GameExited`.

**Rejected.** Option 1 leaves the requested feature missing. Option 3 blocks
progress with no way to test execution; option 2 keeps every missing layer
loud (PRX/`ET_DYN`, encrypted/compressed SELF, unknown syscalls, SPU code).

**Risks.** Execution is tested only with synthetic ISO, ELF and SELF fixtures
(hello program, TTY output, exit code, memory alloc/free, step limit, error
cases). Real PS3 titles will hit PRX/NID imports, threads, filesystem syscalls
and SPU code immediately and stop with explicit errors. There is one emulated
thread and no unmap on `sys_memory_free`.

**Tests.** 8 unit tests in `exec.rs`, LV2 unit tests and the updated `ppc.rs`
syscall test; launcher tests `launch_runs_bootable_iso_until_the_program_exits`,
`compile_on_launch_succeeds_and_then_runs_the_game` and
`launch_reports_execution_failure_for_a_bad_eboot`. Workspace
`cargo test --release --workspace --locked` passes (tombox-ps3: 118 unit + 4
integration; tombox-launcher: 10).

---

## PS3-ADR-008 — RSX shader translation: CgBinaryProgram subset to GLSL 330 text cache

**Date:** 2026-12-18

**Problem.** The launcher has a shader step ("Compile Shaders Now" and
"compile shaders on launch") that always failed because no RSX shader parser,
translator or cache writer existed. The user asked to implement RSX shader
translation. There is no RSX command stream decoder, no host GPU backend and
no readable shader blob on the test disc (EBOOT.BIN and all `.rpf` files start
in the encrypted disc sector range; PS3-ADR-010).

**Evidence.** PS3 shaders are compiled by Sony's Cg compiler into
CgBinaryProgram blobs (profiles 7003 `sce_vp_rsx` vertex and 7004
`sce_fp_rsx` fragment) with a big-endian header and RSX/NV47 microcode:
16-byte instructions plus an inline 16-byte constant after instructions that
read one (public documentation and RPCS3's `CgBinaryProgram.h`,
`RSXVertexProgram.h`, `RSXFragmentProgram.h`).

**Options.**
1. Keep failing loudly with "not implemented".
2. Parse CgBinaryProgram 7003/7004, translate a documented opcode subset to
   GLSL 330 text, write a content-addressed cache plus manifest, fail loudly
   for everything outside the subset, and guess nothing about RPF packages.
3. Emit SPIR-V or draw directly in a full RSX renderer immediately.

**Decision.** Option 2. `rsx.rs` parses the container (strict end-flag and
instruction-count checks) and translates the supported vertex/fragment
subsets to GLSL 330; unsupported opcodes and features fail with the opcode
name and instruction index. `shaders.rs::precompile` scans `EBOOT.BIN`
(≤64 MiB) and loose `.vpo .fpo .cgb .sprx .self .elf .bin` files (≤16 MiB
each) for the profile magic, translates every shader before writing, and
writes `<vp|fp>-<sha256>.glsl` (deduped by kind + microcode) plus
`manifest.txt` into the cache directory. No shaders found (or any failure)
returns an explicit error and writes nothing; `.rpf` files are not scanned
because RPF parsing was not implemented at the time (the RPF parser now
exists, PS3-ADR-011; shader precompilation still does not read package
contents). The launcher logs counts, notes and
manifest path.

**Rejected.** Option 1 leaves the feature absent. Option 3 needs an RSX
command stream and GPU backend that do not exist; GLSL text is inspectable
and testable without a GPU, and SPIR-V/Vulkan can consume it later.

**Risks.** The translator subset omits texture fetches (TEX/TXP/TXD/TXB/TXL),
KIL, packs/unpacks, derivatives, flow control, fp16 registers, condition
codes, indexed constant reads, vertex branches/calls and other opcodes; real
game shaders will hit these. Non-zero `depth_replace`/`pixel_kill` header
flags and any vertex `cond_update` instruction are rejected loudly; all 22
vertex outputs are initialized to `(0, 0, 0, 1)`. Fragment destination
precision clamps and source precision modifiers use GLSL helpers that mirror
RPCS3's FragmentProgramDecompiler (`_pb_precision_clamp`, `_pb_f16_quantize`,
`_pb_f16_32_clamp`), and MIN, MAX, FRC, LG2, COS and SIN are exempt from the
destination clamp like RPCS3. Fragment COL0/COL1 are clamped to [0, 1];
texcoord 2D/point-sprite masks are not applied. The cache holds GLSL text
only: nothing compiles, links or draws it yet, and the emitted helpers were
not compiled by a GLSL compiler. Validation uses synthetic CgBinaryProgram
blobs (tests in `rsx.rs` and `shaders.rs`), not real game shaders. The test
disc still fails the shader step with "no RSX shader programs found" because
its EBOOT.BIN is encrypted (no plaintext shader data) and `.rpf` is not scanned.

**Tests.** `rsx.rs` unit tests (container parsing, vertex/fragment decoding,
translation, loud errors), 5 `shaders.rs` tests (scan + write cache,
duplicate dedup, no shaders, untranslatable shader, missing disc) and
`compile_on_launch_succeeds_and_then_runs_the_game` in the launcher.

---

## PS3-ADR-009 — Sign the launcher exe and MSI with a self-signed code-signing certificate

**Date:** 2026-12-18

**Problem.** The user asked to sign the MSI. The project has no CA-issued
code-signing certificate. Windows only shows a publisher name for a
self-signed certificate on PCs that trust it.

**Evidence.** `signtool.exe` (Windows SDK 10.0.26100.0), openssl 3.5.9 (Git for
Windows), the .NET Framework `csc.exe` and `certutil.exe` are installed. On
this PC Windows PowerShell hangs at startup (even `Write-Output hi`), so a
PowerShell certificate script cannot run here. Adding a certificate to the
CurrentUser Root store always shows a Windows security confirmation dialog,
also the setup is interactive.

**Options.**
1. Leave the artifacts unsigned.
2. Buy or obtain a CA-issued certificate.
3. Self-signed `CN=PlayBox` code-signing certificate in the current user's
   stores, sign exe and MSI with SHA-256 and an RFC 3161 timestamp, publish
   the public certificate in the repository, and document that other PCs
   must trust it (or use their own certificate).

**Decision.** Option 3. `tools/create-self-signed-cert.sh` generates an
RSA-3072 SHA-256 certificate (`CN=PlayBox`, codeSigning EKU, digitalSignature
only, 3 years) with openssl, exports the public DER to
`installer/playbox-codesign.cer`, and uses `tools/CertStoreTool.cs` (compiled
with `csc.exe` in a temporary folder) to add the certificate and private key
to `CurrentUser\My` and the public certificate to `CurrentUser\Root` and
`CurrentUser\TrustedPublisher`. It also supports `status`, `trust` and
`remove`. `install` keeps the existing certificate when
`installer/playbox-codesign.cer` is already installed and trusted (run
`remove` first to replace it), and installing or trusting a certificate
removes other `CN=PlayBox` certificates with a different thumbprint from those
three current-user stores. The private key stays in the user's key store and
is not written to the repository. `tools/sign-artifact.sh` runs
`signtool sign /fd sha256 /td sha256 /tr <timestamp> /n PlayBox` (or
`/sha1 $PLAYBOX_SIGN_CERT_SHA1`) and `signtool verify /pa /v`;
`PLAYBOX_SKIP_SIGN=1` skips signing with a warning.
`tools/build-launcher-msi.sh` builds the release exe, signs it before WiX
packages it, builds the MSI and signs the MSI.

**Rejected.** Option 1 does not meet the request. Option 2 is not available
in this environment. A LocalMachine root install was not chosen because it
affects all users and needs administrator rights; the current-user stores are
reversible with the `remove` command.

**Risks.** A self-signed certificate proves only that the artifacts carry the
same PlayBox key; it is not a statement by a public CA. Other PCs show
"Unknown publisher" (SmartScreen may warn) until the user trusts
`installer/playbox-codesign.cer` in the current user's Root and
TrustedPublisher stores. If the private key is lost the certificate cannot be
replaced without generating a new one and re-signing. The PowerShell script
`tools/create-self-signed-cert.ps1` was replaced by the bash/C# tool because
PowerShell hangs on this PC.

**Tests.** `./tools/create-self-signed-cert.sh` → certificate thumbprint
`DEC177E31D2FA2CA963E809B420E9711B8EE5317` in `CurrentUser\My` with private
key, `Root` and `TrustedPublisher` present (`status` exits 0). Running `install`
again with the certificate already trusted keeps it and exits 0 without asking
for confirmation.
`./tools/build-launcher-msi.sh` → exe (13,327,000 bytes, SHA-256
`4b4c0a4569aa8dd7a80e50286c5805cce247447ae5b6e31092419d3bdccca112`) and MSI
(4,603,904 bytes, SHA-256
`23837c111e444b834866b01045db70b4b850ba9f7fbd8fd8487f32e3e456f1a5`) both
verified by `signtool verify /pa /v` with 0 errors and a DigiCert RFC 3161
timestamp (rebuilt after adding disc/RAGE decryption, the Disc key
field/`--dkey`, and the review fixes; the earlier build was 13,285,528 /
4,587,520 bytes). Silent install to a chosen folder installed the signed exe
(`signtool verify /pa` passes, `--version` = 0.1.0); uninstall exited 0 and
removed the exe and product registration (leftover shortcut and HKCU key on
this PC are caused by a stale registration from an earlier test install, see
`docs/TECHNICAL_DEBT.md`).

---

## PS3-ADR-010 — The test disc's payloads are encrypted retail disc data; GTA IV cannot run from this image (superseded by PS3-ADR-012)

**Date:** 2026-12-18

**Superseded 2026-12-19.** Rule 4 now allows decryption; with a supplied disc
key the preflight decrypts disc sectors and parses the RAGE packages and the
SELF wrapper. The "no decryption" decision no longer applies; the historical
observed facts below are kept. See PS3-ADR-012.

**Problem.** The user asked to get GTA IV running on the PS3 port. The boot
preflight fails on the provided disc at `EBOOT.BIN` and the 38 `.rpf`
packages. Earlier notes called those files high-entropy "filler". Was that
right, and is there a code fix that lets the game boot?

**Evidence (observed on the image).**
- ISO SHA-256 `1e49b01a223cfcd22f310b0b7b8b1a1e77ad7c04ceb48beb898ec84a121467b4`
  (recomputed; unchanged), 11,287,068,672 bytes, 178 files and 33 directories;
  title and version match the Redump entry for GTA IV PS3 BLUS30127 v01.01
  (disc 16201) and the IRD database entry for BLUS30127 01.01 (178 files, same
  size). The image is a retail disc dump.
- Sector 0 holds a PS3 disc region table (big-endian): 2 unencrypted regions,
  boundaries `0x69f`, `0x521840`, `0x54185f` (last sector). `PS3_DISC.SFB`,
  `PARAM.SFO`, icons and other metadata in `0x0..0x69f` are plaintext; the
  update PUP at `0x521840` starts with plaintext `SCEUF`. The whole range
  `0x69f..0x521840` is encrypted, and `EBOOT.BIN` (sector `0x517cba`), all 38
  `.rpf` packages and the `.img`/`.bik` files start there.
- Documented PS3 retail disc layout: encrypted sector ranges use per-sector
  AES-128-CBC with a per-disc key that is not in the image (IRD/`.dkey`).
  Retail `EBOOT.BIN` is also a SELF container with encrypted segments, and PS3
  GTA IV `.rpf` archives are RAGE-encrypted.
- The port also has no SPU emulation, PRX/NID HLE layer, RSX command stream or
  GPU drawing backend, input, audio or storage.

**Options.**
1. Decrypt the disc/SELF/RPF (download or use disc keys / console keys).
2. Keep the no-decryption rule (PS3-ADR-004); report the real reason in the
   preflight and docs; continue only with work that does not need the
   encrypted payloads.
3. Pretend the disc is valid (stub the preflight or fake a launch).

**Decision.** Option 2. No decryption or key handling is added. The boot
preflight reads the sector 0 region table (`DiscRegions` in `disc.rs`) and
reports a `disc encryption` step: `Ok` with the encrypted and unencrypted
sector ranges when a table is present, `Skipped` when sector 0 has a zero
region count (plain, decrypted or synthetic image), and `Failed` with the
parse error when a non-zero table is malformed. The `EBOOT.BIN` and RAGE
package failure messages state when files start in an encrypted range and why
this is out of scope. The incorrect "filler" diagnosis is corrected in all
docs (the data is encrypted retail disc data, not random filler). No code
change can make GTA IV boot from this image under rule 4, and the missing
SPU/PRX/RSX layers are a separate, much larger gap.

**Rejected.** Option 1 breaks the project's non-negotiable rule 4 (no
console-security circumvention, key extraction or package decryption). Option
3 is fake progress.

**Risks.** The game still cannot run. Progress on execution and shader
translation can only be validated with synthetic fixtures or a legitimately
supplied plaintext/decrypted disc image, and a full GTA IV run would still
need SPU emulation, PRX/NID libraries, an RSX GPU backend and host services.

**Tests.** New `disc.rs` tests for the region table (GTA IV layout, three-region
example, one all-unencrypted region, `parse_opt` absent vs invalid, malformed
tables); new `boot.rs` tests for the encrypted-range message and for synthetic
ISO preflights with a valid encrypted table and with a malformed one;
`ps3-boot` on the GTA IV ISO reports the `disc encryption` step and says
EBOOT.BIN (sector `0x517cba`) and all 38 `.rpf` packages start in the encrypted
range.

---

## PS3-ADR-011 — RAGE RPF2/RPF3 parser for plaintext archives; ISO decryption declined (superseded by PS3-ADR-012)

**Date:** 2026-12-19

**Superseded 2026-12-19.** Rule 4 now allows decryption. The plaintext parser
and loader decisions below still stand, but the parser now also decrypts GTA IV
RAGE tables of contents, inflates compressed entries and accepts the real
archive traits observed on the disc (little-endian PS3 fields, root name `/`).
See PS3-ADR-012.

**Problem.** The user asked to decrypt the ISO and then build the RPF parser.

**Evidence / format sources.** GTAMods "RPF archive", Swage `rpf.md`,
ThirteenAG GTAIV.EFLC.FusionFix `rpfloader.ixx` and the `rage-rpf` crate:
RPF2/RPF3 header (magic, TOC size, entry count, unknown, header decryption tag,
plus the GTA IV `FileDecryptionTag` at offset 20), TOC at `0x800` with 16-byte
entries, RPF2 name table, RPF3 name hashes, directory content ranges and the
directory/binary/compressed/resource flag bits. PS3 archives are inferred to
be big-endian (the Cell PPE is big-endian); little-endian PC archives are
accepted when the big-endian fields are implausible. The test disc's 38 `.rpf`
packages lie in the encrypted disc sector range and have no plaintext RPF
header, so no real archive is available to validate against.

**Options.**
1. Decrypt the ISO/SELF/RPF archives and then parse them.
2. Decline decryption (`CLAUDE.md` rule 4; the per-disc key is not in the
   image, PS3-ADR-010) and build a plaintext-only RPF2/RPF3 parser that fails
   loudly on encrypted, compressed and resource entries.
3. Do nothing because the test disc's packages are encrypted.

**Decision.** Option 2. `crates/tombox-ps3/src/rpf.rs` implements
`RpfHeader::parse` (magic/version, byte-order detection, header fields,
encryption tags, `describe`) and `RpfArchive` (`parse`, `from_disc`, `files`,
`find`, `entry`, `validate_extents`, `read`, `read_path`). Parsing covers the
TOC and name table, entries and strict tree checks: entry 0 is the root
directory, every entry is reachable exactly once, child ranges are inside the
table, nesting depth is at most 64 levels, RPF2 names are NUL-terminated UTF-8
without path separators or `.`/`..`. Uncompressed binary entries must have
on-disk size equal to size; one helper (`checked_data_range`) owns the range
checks for both `validate_extents` and `read`. If both byte orders look
plausible from the header fields, a failed table parse is retried in the
other order. `RpfArchive::from_disc` is the single disc loader used by
`boot.rs` and `ps3-inspect --rpf`: 64 KiB prefix, re-read up to the TOC end
(64 MiB cap), file-encryption-tag refusal, truncation checks, then parse and
extent validation against the file size. An encrypted TOC fails at parse;
`read` refuses archives with `FileDecryptionTag` non-zero (rule 4), compressed
entries (decompression not implemented) and resource entries (not extracted
yet); `find` walks the tree directly. `boot.rs` uses the loader in the
`RAGE packages` step and reports version, entry count and file counts.
`ps3-inspect --rpf <disc-path>` lists a package and no longer prints the
default SFO/USRDIR dump after it. `test_support.rs` builds synthetic plaintext
RPF2 (big-endian and little-endian) and RPF3 archives. `shaders.rs` error
text says `.rpf` packages are not scanned yet because shader precompilation
does not read package contents. Nothing is decrypted or decompressed.

**Rejected.** Option 1 breaks rule 4 and the key is not in the image. Option
3 leaves the requested parser missing. Guessing at encrypted tables or
labelling encrypted data as parsed would be fake progress.

**Risks / unverified.** All 17 `rpf.rs` tests and the 5 new `boot.rs` tests use
synthetic archives only. The strict tree rules, `stored size == size` for
uncompressed entries and the big-endian PS3 assumption are documented
inferences, not observed on a real package. Directory `entries_count` is read
from the low 30 bits (Swage, `rage-rpf`); ThirteenAG FusionFix masks
`0x0FFFFFFF` (28 bits); that conflict is unresolved without a real plaintext
archive. Overlapping file ranges are not checked. `from_disc` keeps only the
64 KiB prefix (or the TOC end when larger), so `read` works on a disc-loaded
archive only when the data range lies inside that buffer. Decompression, RAGE
resource extraction, RPF3 hash-to-name lookup and RPF0/RPF1/RPF4+ are not
implemented. The retail ISO still cannot boot.

**Tests.** 17 unit tests in `rpf.rs` (including a both-orders-plausible
little-endian archive and a 65-level directory chain) and 5 new `boot.rs`
tests (`preflight_parses_plaintext_rpf_packages`,
`preflight_fails_loudly_on_encrypted_rpf_tables_and_files`,
`preflight_fails_loudly_on_a_malformed_rpf_header`,
`preflight_rereads_a_large_rpf_table_of_contents`,
`preflight_fails_loudly_on_truncated_and_oversized_rpf_tables`); workspace
`cargo test --release --workspace --locked` passes (tombox-ps3: 118 unit + 4
integration; tombox-launcher: 10). `ps3-boot` on the GTA IV ISO still exits 1
with 2 blockers; `ps3-inspect --rpf PS3_GAME/USRDIR/ps3.rpf` fails loudly with
`no RPF2/RPF3 header: 63035392 bytes, first bytes [b6 49 af c9], entropy
7.9973 bits/byte over 65536 bytes` (exit 1).

---

## PS3-ADR-012 — Decrypt disc sectors and RAGE tables with supplied/public keys; keep decrypted data out of GitHub

**Date:** 2026-12-19

**Problem.** The user corrected the reading of `CLAUDE.md` rule 4 (changed in
commit `cce6254`): "You are absolutley allowed to decrypt files if needed.
Only thing is do not give decrypted files to github users (you can give
decrypted items from the launcher)". PS3-ADR-004, PS3-ADR-010 and PS3-ADR-011
were based on the old no-decryption rule. The real GTA IV disc needs disc
sector decryption, RAGE TOC decryption and DEFLATE inflation before its
packages and SELF wrapper can be read.

**Evidence.**
- Sector cipher: AES-128-CBC per 2048-byte sector, IV = 12 zero bytes ||
  big-endian LBA, encrypted sectors from the sector 0 region table (already
  parsed by `DiscRegions`). Public Redump disc key for BLUS30127 v01.01:
  `80004375BD894862186281CA9305C377` (not in the image).
- Observed on the disc with that key: `EBOOT.BIN` starts `SCE\0` (SELF v2, key
  revision 0x0001, ELF64 `ET_EXEC` big-endian PowerPC64, entry `0x10e6e20`, 8
  program headers, 8 segments: 5 encrypted, 0 zlib-compressed, 3 plain,
  metadata offset `0x410`, header 2432 bytes, data 18,466,440 bytes);
  `audio.rpf`, `common.rpf`, `ps3.rpf` start `RPF2` with little-endian fields,
  header tag `0xffffffff`, `FileDecryptionTag` 0, root name `/`; the 35
  `ps3/audio/sfx/*.rpf` are `RPF3`.
- RAGE TOC cipher: 16-byte blocks, each decrypted by 16 chained AES-256-ECB
  operations with the public GTA IV RAGE key
  `1AB56FED7EC3FF01227B691533975DCE47D769653FF775426A96CD6D5307565D`. With
  it all 38 packages parse: `audio.rpf` 10 files, `common.rpf` 461 files
  (333 compressed), `ps3.rpf` 864 files (179 binary, 685 resource, 174
  compressed). Compressed binary entries are raw DEFLATE (zlib accepted too)
  and must inflate to the declared size; extracted compressed
  `ps3.rpf:data/gta4ps3.png` (9415 bytes) equals plaintext `ICON0.PNG` byte for
  byte.
- Still encrypted / unsupported: SELF segment payloads (5 of 8 segments),
  RAGE resource entries, `FileDecryptionTag` archives, RPF3 hash names.

**Options.**
1. Implement decryption with user-supplied disc key and the public GTA IV RAGE
   key; write decrypted output only to user-chosen local paths; never commit
   or publish decrypted game data.
2. Keep the no-decryption rule.
3. Hardcode the disc key or commit decrypted files.

**Decision.** Option 1, as now stated by rule 4.
- `crypto.rs` (new, zero dependencies): AES-128/256, CBC, GTA IV RAGE
  encrypt/decrypt, checked with FIPS-197 and NIST SP 800-38A vectors.
- `inflate.rs` (new, zero dependencies): raw DEFLATE and zlib with Adler-32,
  bounded by the expected output size.
- `disc.rs`: `DiscKey` (32 hex digits, 16-byte or 32-hex key file; Debug
  redacts), `DiscCrypto`, `DiscImage::open_with_key`; reads decrypt encrypted
  sectors; `open` keeps reading as stored. A malformed region table plus a key
  fails at open.
- `rpf.rs`: decrypt tagged TOCs; accept root named `/`; `read`/`read_path`
  return `Result<Vec<u8>>` and inflate compressed binary entries;
  `FileDecryptionTag` and resource entries fail loudly; `describe()` reports
  the decryption state.
- `boot.rs`: `preflight_with_key`; messages distinguish "no key supplied"
  from "read with the supplied key but still encrypted/corrupt"
  (`--dkey <32 hex digits or key file>`).
- Binaries/launcher: `ps3-boot <iso> [--dkey]`, `ps3-inspect [--dkey]
  [--extract <path> <out>] [--rpf-extract <rpf> <inner> <out>]`, launcher
  Config `disc_key`, `--launch ... [--dkey]`, `InvalidDiscKey`,
  `launch_game(..., disc_key, ...)`.

**Rejected.** Option 2 contradicts rule 4. Option 3 publishes decrypted game
files or bakes the disc key into the repository; the disc key is supplied by
putting `--dkey` on the command line or in the local `launcher.conf` (the
public GTA IV RAGE key and the published disc key appear in docs/source as
format constants/examples only, and no decrypted game data is stored in the
repository).

**Risks / limits.** **Update (2026-12-19):** superseded by PS3-ADR-013 for
SELF segment decryption: the real `EBOOT.BIN` ELF payload now loads and the
preflight passes with the disc key. RAGE resource entries
(`.cpfl` etc.), `FileDecryptionTag` archives and RPF3 names are not handled.
A wrong disc key is only detected indirectly by the loud parser failures. The
game still needs SPU, PRX/NID, RSX and host services.

**Tests.** `crypto.rs` (4), `inflate.rs` (6), `disc.rs` (key parsing,
encrypted-sector read with synthetic key), `rpf.rs` (RAGE TOC decryption,
raw/zlib inflation, root `/`, wrong sizes, corrupt deflate),
`boot.rs` (encrypted ISO with key, without key, wrong key, encrypted file
payloads and corrupt TOCs), launcher (invalid disc key). `cargo test --release
-p tombox-ps3 --locked`: 133 unit + 4 integration pass; `tombox-launcher`:
11 pass. Real disc: `ps3-boot --dkey ...` exit 1 with 1 blocker (RAGE step Ok,
38 packages); `ps3-inspect --rpf ps3.rpf` exit 0; extracted PNG matches
`ICON0.PNG`. `playbox-launcher --launch <iso> --dkey <key>` →
`PreflightBlocked(1)` exit 1; without the key `PreflightBlocked(2)`; an
invalid key → `InvalidDiscKey` exit 1. MSI rebuilt: exe 13,327,000 bytes
(SHA-256 `4b4c0a45...dccca112`), MSI 4,603,904 bytes (SHA-256
`23837c11...e456f1a5`), both signed and verified (`signtool verify /pa /v`,
0 errors, 0 warnings).

---

## PS3-ADR-013 — Decrypt SELF metadata and segments with the public APP loader key revision 0x0001 and load the ELF payload

**Date:** 2026-12-19

**Problem.** After PS3-ADR-012 the real GTA IV `EBOOT.BIN` was readable as a
SELF v2 wrapper (ELF64 `ET_EXEC`, 8 program headers, 5 encrypted segments),
but `Ppc64::load_self` rejected encrypted/compressed payloads and the boot
preflight left `EBOOT.BIN` as its one blocker. The user asked to decrypt the
real SELF segments, load the ELF payload and update the preflight and docs.

**Evidence.**
- SELF format: psdevwiki "Certified File" / "SELF - SPRX"; scetool `sce.h` /
  `keys.h`; RPCS3 `Crypto/unself.cpp` and `Crypto/key_vault.cpp`. Metadata
  info at `0x20 + metadata_offset` (64 bytes, AES-256-CBC with loader
  ERK/RIV: 16-byte key, 16 zero padding, 16-byte IV, 16 zero padding);
  metadata headers from `0x20 + metadata_offset + 0x40` to `header_len`
  (AES-128-CTR, 128-bit big-endian counter); metadata header (0x20), section
  headers (0x30 each) and key/IV table (16 bytes each), big-endian. Program
  sections `type == 2`; `encrypted == 3` is AES-128-CTR with `key_idx`/`iv_idx`,
  `encrypted == 1` is plaintext; `compressed == 2` is zlib. Published APP
  loader keys for key revision `0x0001` (self type 4 / APP): ERK
  `79481839C406A632BDB4AC093D73D99AE1587F24CE7E69192C1CD0010274A8AB`, RIV
  `6F0F25E1C8C4B7AE70DF968B04521DDA`. These are public loader format
  constants (not per-game keys or decrypted game data), allowed under rule 4
  like the public GTA IV RAGE key.
- Observed real GTA IV EBOOT: app info at `0x70` has self type 4 (APP), auth
  id `0x1010000001000003`, vendor `0x01000002`, version
  `0x0001000000000000`; the SHDR table (32 entries at SELF `0x119c808`)
  parses structurally, but its string table has no valid plaintext section
  names (stripped/obfuscated; decoded lossily). For well-formed SELF files,
  SHDR string-table offsets resolve against `header_len` 0x980. Metadata-info
  padding decrypts to zero with the APP rev 1 ERK/RIV; decrypted metadata has
  7 sections and 52 keys: sections 0-4 are program sections for phdrs 0-4
  (`encrypted=3`, `compressed=1`; sizes `0x1074c48`, `0x11a17c`, 0, 0, 0);
  section 5 type 3 plain (`program_idx=30`, size `0x1bca`); section 6 type 1
  plain (`program_idx=3`, size `0x800`, the section header table). 5 encrypted
  segments decrypt, 0 zlib-compressed. The ELF payload maps 28,459,008 bytes
  (`0x1b24000` including the 1 MiB stack). Entry `0x10e6e20` lies in a
  non-executable `PT_LOAD` and is a PS3 ELFv1 OPD descriptor
  `{u32 code = 0x10230, u32 TOC = 0x113b270}`; the loader resolves it to PC
  `0x10230` and r2 `0x113b270`. Real preflight passes; the launcher then
  executes 38 instructions and stops on an unmapped memory read at
  `0x39800000` (`ps3-run`: PC `0x39800000` after 38 instructions).

**Options.**
1. Implement SELF metadata/segment decryption with the published APP key
   revision `0x0001` built in (other self types/key revisions fail loudly),
   zlib segment decompression, ELF payload loading, full-file preflight and
   matching tools/docs.
2. Require the user to supply SELF loader keys per run.
3. Do not implement SELF decryption.

**Decision.** Option 1. Loader keys are format constants, so the built-in
selection stays small and explicit (`SelfFile::loader_keys`); any other self
type or key revision fails with an unsupported error instead of guessing.
- `crypto.rs`: add AES-128-CTR (`ctr_apply`, big-endian 128-bit counter,
  trailing partial block) and AES-256-CBC; checked with NIST SP 800-38A
  vectors (F.5.1 CTR-AES128, F.2.5 CBC-AES256) in addition to the existing
  FIPS-197 tests.
- `self_file.rs`: parse `AppInfo`; fix section-header parsing to resolve
  string-table offsets against `header_len` and guard the ELF header offset
  with `checked_add`; add `SelfMetadata`,
  `MetadataInfo`, `MetadataHeader`, `MetadataSection`, `SelfPayload`;
  `decrypt_metadata` checks metadata-info padding and all bounds/counts/key
  indices; `load_payload` decrypts/inflates program sections (debug SELF reads
  stored/zlib segments), rejects unknown flags, missing program sections for
  non-empty `PT_LOAD`, duplicate/out-of-range program indices and size
  mismatches. No SELF signature/SHA-1/HMAC verification. SHDR parsing stays
  best-effort (structural parse errors become notes); the retail EBOOT's
  section names are not valid plaintext names and are decoded lossily.
- `ppc.rs`: `load_self` parses SELF, decrypts payload, loads `ET_EXEC`
  segments via `load_self_payload` (pub(crate), reused by boot/exec). When
  `e_entry` is inside a non-executable `PT_LOAD` segment, `load_parsed`
  reads it as a PS3 ELFv1 OPD descriptor (`u32` code, `u32` TOC), validates
  it and sets PC/r2 (direct entries in executable segments are unchanged).
- `exec.rs`: `load_executable` handles SELF and describes decrypted/inflated
  segment counts; new `run_disc_with_key(iso, key, max_steps)` (and `run_disc`
  wrapper) exported from `lib.rs`.
- `boot.rs`: reads the full `EBOOT.BIN` (64 MiB loader limit), decrypts and
  loads SELF payload via `Ppc64::load_self_payload`, reports app/section/
  metadata/segment/mapped-bytes detail, fails loudly with the real error;
  `execution backend` wording updated.
- `ps3-inspect --eboot`: reads full EBOOT (64 MiB limit), prints app info,
  32 section headers, decrypted metadata sections and payload status; exits
  failure on SELF decrypt error. `ps3-run` accepts SELF as well as ELF.
- Launcher: passes its parsed disc key to `run_disc_with_key`; UI and
  `installer/notice.rtf` text updated.
- Tests: synthetic encrypted and encrypted+zlib SELF fixture
  (`test_support::wrap_encrypted_self`) using the public APP rev 1 keys,
  self_file decrypt/corruption/unsupported-revision tests, crypto NIST
  vectors, exec encrypted/compressed SELF and encrypted-disc-with-key tests,
  boot encrypted-SELF OK and unsupported-revision failure tests; additional
  fail-loud tests for malformed SELF ELF offset overflow, invalid metadata
  section fields, zlib size mismatch, debug plaintext/compressed payloads,
  SHDR `header_len` base, and OPD entry resolution. Counts: tombox-ps3 148
  unit + 4 integration (was 133 + 4), tombox-launcher 11.

**Rejected.** Option 2 adds a user key burden although the APP rev 1 key is a
published loader constant needed by retail APP SELF files. Option 3 leaves the
requested decryption and loading undone. Hardcoding the disc key or committing
decrypted game data remains forbidden; no decrypted EBOOT or game data is
stored in the repository.

**Risks / limits.** Only APP key revision `0x0001` is built in; NPDRM and other
self types/revisions fail loudly. No SELF signature, SHA-1 or HMAC check, so a
wrong key or corrupt payload is caught only by padding/structure/inflate/
loader errors. Metadata section types other than program (2) are not loaded;
`PT_TLS` and OS-specific program headers are not mapped. Zlib segment
decompression is covered by synthetic fixtures (0 zlib-compressed segments on
the real EBOOT). The real EBOOT's PS3 ELFv1 OPD entry resolves to PC `0x10230`
/ r2/TOC `0x113b270`; 38 real instructions execute, then execution stops on an
unmapped memory read at `0x39800000`. The branch/import/relocation cause is
not diagnosed yet; imports, relocations and PRX/NID HLE are not implemented.
Section-header parsing is best-effort for inspection, and retail SHDR names
are not valid plaintext names (decoded lossily). SPU, PRX/NID, RSX and host
services remain missing. The MSI/release assets were not rebuilt for this
change.

**Tests.** `cargo test --release --workspace --locked` exit 0 (tombox-ps3 148
unit + 4 integration, tombox-launcher 11). Real disc (local temp extraction
only, deleted afterwards): `ps3-inspect --eboot --dkey ...` exit 0 (SELF/APP
info, 32 section headers, metadata 7 sections/52 keys, payload decrypted 5
encrypted, 0 zlib); `ps3-run <temp EBOOT> --max-steps 0` exit 0 (entry PC
`0x10230`, r2 `0x113b270`, 28,459,008 bytes mapped); `ps3-run <temp EBOOT>`
exit 1 after 38 instructions (PC `0x39800000`, `unmapped memory read at
0x39800000`); `ps3-boot --dkey ...` exit 0 `RESULT: preflight passed` (all 6
steps Ok); without key exit 1, 2 blockers. `playbox-launcher --launch <iso>
--dkey ...` -> preflight passed, then
`ExecutionFailed("execution error: unmapped memory read at 0x39800000")`,
exit 1.

---

## PS3-ADR-014 — Bind ET_EXEC PRX imports to HLE descriptors; minimal startup HLE

**Date:** 2026-12-19

**Problem.** The real GTA IV `EBOOT.BIN` ran 38 instructions from PC `0x10230`,
then fetched from unmapped memory at `0x39800000`. A loader, relocation or
import-handling gap had to be found and fixed minimally to get further.

**Evidence.** Instruction trace of the real EBOOT: `0x10230` calls `0x10350`,
which calls import stub `0xe7736c` (return `0x103a8`). The stub trampoline
loads slot `0x1093c08`; the slot still held the stub's own address
`0xe7736c`. The trampoline loads the slot into r12, stores r2, loads the two
words at `0xe7736c` into r0 (`0x39800000`) and r2 (`0x658c0109`), executes
`mtctr r0; bctr` and fetches from `0x39800000`. `0x39800000` is the first word (`li r12,0`) of the stub
code, not an address. The slot belongs to `sysPrxForUser` NID `0x744680a2`
(`sys_initialize_tls`). The EBOOT has `PT_PROC_PRX_PARAM` (`0x60000002`, magic
`0x1b434cec`) with 15 libstub records and 194 imports, `PT_PROC_PARAM`
(magic `0x13bcc5f6`, primary_prio 0x800), and `PT_TLS` (vaddr `0x1135648`,
filesz 8, memsz `0x898`). The loader never processed PRX imports.

**Options.**
1. Implement full PRX/ET_DYN dynamic linking, module loading and the whole
   cellOS HLE library set at once.
2. Fail loudly on the import table and stop.
3. Parse and validate `PT_PROC_PRX_PARAM`/libstub for `ET_EXEC`, bind each
   stub slot to a synthetic `{code, toc}` HLE descriptor, set PS3
   process-entry registers/priority/TLS, and add only the HLE handlers needed
   to keep running startup code; fail loudly on every other import.

**Decision.** Option 3. `imports.rs` parses `sys_proc_prx_param` -> libstub
records (library name, NID and stub tables), validates magic, sizes, counts,
pointers, mapped slots and the 512-import cap, and produces `PrxImport` /
`HleImport` records; NID names are mapped for diagnostics. `ppc.rs` allocates
HLE pages at `0x3f000000` (descriptors `{HLE_CODE_BASE + 4*i, 0}`, code base
`0x3f010000`), replaces each stub slot and intercepts HLE code PCs in
`Ppc64::step` before fetch. PS3 process entry (OS/ABI 102 or SCE/TLS headers):
frame 0x80, `argv[0]="/dev_bdvd/PS3_GAME/USRDIR/EBOOT.BIN"`, r3=1, r4=argv,
r5=envp, r6=0, r7=1, r8-r10 PT_TLS vaddr/filesz/memsz, r12=0x100000;
`PT_PROC_PARAM` `primary_prio` -> `Lv2::main_thread_priority`. HLE handlers:
`sys_initialize_tls` (TLS block at `0x0e000000`, template copy, zero tail,
r13=`0x0e007000`, no-op if r13 already set); `sys_lwmutex_create/lock/
trylock/unlock/destroy` (single-thread 24-byte struct model; validates
protocol 1/2/4 and recursive 0x10/0x20, owner free `0xffffffff`, recursive
count, and PS3 error codes EINVAL/EDEADLK/EBUSY/EPERM/EKRESOURCE);
`sys_time_get_system_time`; `sys_ppu_thread_get_id`;
`cellSysmoduleLoadModule/UnloadModule/IsLoaded` (loaded-ID set, valid IDs
below `0x100` or `0xf0xx`); `cellVideoOutSetGamma` (primary output, gamma
0.8..1.2 from fpr[1]). LV2 syscalls 48 `sys_ppu_thread_get_priority` and 352
`sys_memory_get_user_memory_size` added. `ProgramHeader::type_name` names
`PT_TLS`, `PT_PROC_PARAM`, `PT_PROC_PRX_PARAM`. Unimplemented imports fail
loudly with library, NID, name, stub and HLE PC.

**Rejected.** Option 1 is a large subsystem (module objects, export/import
linkage, relocations, SPU/SPURS, cellOS HLE) far beyond the smallest fix.
Option 2 leaves the EBOOT stopped at the first import. Fake stubs that return
success without behaviour would hide real failures.

**Risks / limits.** Only `ET_EXEC` import tables are handled; `ET_DYN`/PRX
loading, relocations and module export tables are not. The HLE descriptor
model is synthetic (no real PRX link map). HLE handlers model single-thread
behaviour only; no real threads or scheduling exist. `sys_initialize_tls` uses
a fixed TLS area and sets r13 to `TLS_AREA_BASE + 0x7000` (single thread).
Only the first startup handlers exist; the real EBOOT stops at the next
unimplemented import, `cellSpurs` NID `0x95180230`
(`_cellSpursAttributeInitialize`), which needs SPURS/SPU work.

**Tests.** New `exec.rs` tests: `loads_ps3_process_entry_imports_and_runs_tls_hle`,
`unknown_prx_import_fails_loudly`, `hle_lwmutex_create_lock_unlock_and_destroy`,
`hle_lwmutex_trylock_and_attribute_checks`, `hle_cell_sysmodule_tracks_loaded_modules`,
`hle_cell_sysmodule_rejects_non_u16_ids`, `rejects_malformed_prx_import_table`;
`lv2.rs` tests: `user_memory_size_reports_total_and_available`,
`ppu_thread_get_priority_reports_main_thread`. `test_support::prx_process_elf`
builds a PS3 process ELF with PT_TLS, PT_PROC_PARAM, PT_PROC_PRX_PARAM libstub
records, NID/slot tables and real 0x20-byte import trampolines. Malformed tests
cover bad magic, truncated libstub range, stub crossing unmapped memory,
misaligned NID table pointer, PT_TLS filesz > memsz, short PT_PROC_PARAM and
non-u16 sysmodule ids. `cargo test --release --locked -p tombox-ps3 --lib`
exit 0 with 157 passed (was 148). Real EBOOT
(local temp file only, deleted afterwards): `ps3-run` loads 28,467,200 bytes
and executes 3387 instructions, then stops with `unsupported: PRX import
cellSpurs NID 0x95180230 (stub 0xe76f8c) is not implemented (HLE dispatch at
PC 0x3f01026c)` (exit 1); no unmapped read at `0x39800000`. `ps3-boot --dkey`
exit 0 (`0x1b26000 bytes mapped`); `playbox-launcher --launch --dkey` passes
preflight and reports the same `ExecutionFailed(...)` message, exit 1. MSI and
release assets were not rebuilt in this change.

---

## PS3-ADR-015 — Minimal cellSpurs HLE, PS3-sized LV2 user heap, lwarx/stwcx.

**Date:** 2026-12-19

**Problem.** Real `EBOOT.BIN` execution stopped at the first `cellSpurs`
import (`_cellSpursAttributeInitialize`, NID `0x95180230`, stub `0xe76f8c`,
HLE PC `0x3f01026c`) after 3387 instructions. The task was to implement the
minimal `cellSpurs` HLE needed to get further and fail loudly on the next
unimplemented import.

**Evidence.** The real EBOOT calls `cellSpurs` with two attributes:
`0x1918890` (revision 2, SDK `0x210001`, 5 SPUs, SPU priority 200, PPU
priority 2016, prefix `0xf11200` size 7) with group type `0x18` and
`CellSpurs` `0x1939b80`; and `0x1918690` (revision 2, SDK `0x210001`, 1 SPU,
SPU priority 201, PPU priority 2016, prefix `0xf111f0` size 9) and
`CellSpurs` `0x1938b80`. The first instance calls all four implemented
functions (`_cellSpursAttributeInitialize`,
`cellSpursAttributeSetSpuThreadGroupType`,
`cellSpursAttributeSetNamePrefix`, `cellSpursInitializeWithAttribute`); the
second calls three (no thread-group-type call). After those calls the guest calls
`sys_memory_allocate(size=0xd000000 [208 MiB], flags=0x400, &out)` at PC
`0x10b34`. The old 64 MiB heap returned `CELL_ENOMEM`, left the output address
0, and a later guest write used `r7=0x10`, faulting loudly at PC `0x961084`
(`unmapped memory write at 0x14`). PS3/RPCS3 user memory is 213 MiB total in a
256 MiB virtual 1M-page pool at `0x4000_0000`; flags 0 or `0x400` request
1 MiB alignment and `0x200` requests 64 KiB alignment. The guest also uses
word atomic reservations (`lwarx`/`stwcx.`), which failed loudly as unsupported.

**Options.**
1. Implement SPURS/SPU runtime, SPU threads, semaphores and event queues.
2. Fake `cellSpurs` calls by returning 0 without filling the guest structures.
3. Implement the four observed `cellSpurs` entry points as a minimal HLE model
   that validates and fills the guest `CellSpursAttribute`/`CellSpurs`
   structures, fix the LV2 heap to the PS3/RPCS3 layout, and add word atomic
   reservations so execution continues until the next real gap; map all 34
   EBOOT `cellSpurs` NIDs to names for loud errors.

**Decision.** Option 3. `imports.rs` maps all 34 EBOOT `cellSpurs` NIDs to
names and exposes constants for the four implemented NIDs. `ppc.rs` adds:
`_cellSpursAttributeInitialize` (zeroes the `0x200`-byte attribute and stores
revision, SDK version, nSpus, SPU priority, PPU priority and exitIfNoWork);
`cellSpursAttributeSetNamePrefix` (copies up to 15 bytes and stores
prefixSize); `cellSpursAttributeSetSpuThreadGroupType` (accepts group type 0
or `0x18`; `0x18` sets the exclusive-non-context flag);
`cellSpursInitializeWithAttribute` (validates attribute/spurs pointers,
8-byte attribute alignment, 128-byte spurs alignment, revision <= 2, prefix
size <= 15, mapped ranges; fills the `0x1000`-byte `CellSpurs` structure, or
`0x2000` bytes for SPURS2 when flag bit 4 is set, including the guest flags,
priorities, prefix, system-service workload info and handler/image fields).
Unmapped pointers and out-of-range pointer arguments fail loudly with
`Error::Execution`; null/misaligned/size/revision/group-type errors return the
PS3 `CELL_SPURS_CORE_ERROR_*` codes (0x8041_07xx). No SPU threads, LV2
semaphores, event queues or SPU workload execution are created.

`lv2.rs` sets `HEAP_BASE=0x4000_0000`, `HEAP_SIZE=256 MiB`,
`USER_MEMORY_TOTAL=213 MiB`; `sys_memory_allocate` accepts flags 0/`0x400`
(1 MiB alignment) and `0x200` (64 KiB alignment), other flags `CELL_EINVAL`,
zero or misaligned size `CELL_EALIGN` (`0x8001_0010`), and returns
`CELL_ENOMEM` above the remaining user memory or pool end. It remains a bump
allocator; `sys_memory_free` removes the record only.

`ppc.rs` adds `Ppc64::reservation: Option<u64>` and opcode-31 arms for
`lwarx` and `stwcx.`: `lwarx` reserves the word address (EA word bit 0 = 1
fails loudly); `stwcx.` stores when the reservation matches, sets CR0[EQ] to
the result (+SO), and clears the reservation.

**Rejected.** Option 1 is a large subsystem (SPU interpreter/JIT, SPURS
runtime and LV2 synchronization) far beyond the minimal step. Option 2 would
hide real failures and leave the guest structures uninitialized.

**Risks / limits.** The `cellSpurs` model does not run SPU code or create
threads, semaphores or event queues, so later SPURS API calls fail loudly
when reached. The heap never unmaps or reuses freed ranges. `ldarx`/`stdcx.`
still fail loudly. At this stage the interpreter lacked single-precision
floating-point primary opcode 59, so the real EBOOT stopped on `fmuls
f12,f0,f0` (`0xed800032`) at PC `0xb79818` after 1,979,835 instructions
before reaching the next unimplemented PRX import; PS3-ADR-016 adds that FP
subset and reaches the next import. This change supersedes the 64 MiB heap
layout in PS3-ADR-006/007.

**Tests.** New tests: `ppc::tests::lwarx_and_stwcx_reserve_and_conditionally_store`,
`lv2::tests::memory_allocate_honors_flags_alignment_and_user_memory_limit`,
`exec::tests::hle_cell_spurs_attribute_and_initialize_with_attribute`,
`exec::tests::hle_cell_spurs_initialize_reports_errors_and_unmapped_pointers`;
updated `allocates_and_frees_user_memory` to use `0x200` flags and
`unknown_prx_import_fails_loudly` to use a test NID. `cargo test --release
--locked --workspace` passes (tombox-ps3: 161 unit + 4 integration;
tombox-launcher: 11). Real EBOOT: `ps3-run` loads 28,467,200 bytes, runs
1,979,835 instructions and stops with `unsupported: unsupported instruction
0xed800032 at PC 0xb79818 (primary opcode 59)` (exit 1); `ps3-boot --dkey`
exits 0; `playbox-launcher --launch --dkey` passes preflight and reports the
same `ExecutionFailed(...)`, exit 1. MSI and release assets were not rebuilt.

---

## PS3-ADR-016 — Single-precision FP opcode 59; reach the next unimplemented import

**Date:** 2026-12-19

**Problem.** After `cellSpurs` HLE and the PS3-sized LV2 heap, the real EBOOT
ran 1,979,835 instructions and stopped on unsupported single-precision
floating-point primary opcode 59 (`fmuls f12,f0,f0`, word `0xed800032` at PC
`0xb79818`), before reaching the next unimplemented PRX import. A review also
found the `cellSpurs` handler thread sentinels should be
`0x0000_0000_ffff_ffff` (RPCS3 writes `0xffffffffull`), `nSpus` was truncated
to `u8` without validation, and source module docs were stale.

**Evidence.** The instruction at `0xb79818` decodes as opcode 59, FRT 12,
FRA 0, FRC 0, XO 25 (`fmuls`). RPCS3 `_spurs::initialize` sets `ppu0`/`ppu1 =
0xffffffffull` and checks `join_handler_thread`/`stop_event_helper` against
`0xFFFFFFFF`; `cellSpursAttributeInitialize` accepts any `nSpus` but
initialization creates an SPU thread group, which rejects invalid counts.
The next import reached is `cellSync` NID `0xa9072dee`
(`cellSyncMutexInitialize`, from ps3.xml/RPCS3), stub `0xe7726c`, HLE PC
`0x3f0102cc`, LR `0xb3b1c4`.

**Decision.** `op_fps` in `ppc.rs` implements the opcode-59 arithmetic subset:
`fadds` (XO 21), `fsubs` (20), `fmuls` (25), `fdivs` (18), `fsqrts` (22),
`fmadds` (29), `fmsubs` (28), `fnmadds` (31), `fnmsubs` (30). Operands and
results use f32 rounding. Like double arithmetic, only FPSCR round-to-nearest-
even is implemented; other RN modes fail loudly. `fres`/`frsqrte` and FP
`Rc=1` fail loudly. `imports.rs` adds the `cellSync` library constant and
`cellSyncMutexInitialize` NID/name for the loud error. `ppc.rs` reuses one
attribute validator, stores `0x0000_0000_ffff_ffff` in `ppu0`/`ppu1`, and
validates `nSpus` 1..=8 (`CELL_SPURS_CORE_ERROR_INVAL` otherwise). Module docs
in `ppc.rs`, `exec.rs` and `lv2.rs` were updated.

**Rejected.** Leaving opcode 59 unimplemented would stop on a CPU gap rather
than the next unimplemented import. Implementing estimate instructions
(`fres`/`frsqrte`) or software rounding modes is not needed for the observed
path; they stay loud gaps.

**Risks / limits.** Single-precision source/destination conversions assume
round-to-nearest-even (other RN modes fail loudly before the result is
written); FPSCR exception flags/traps and `Rc=1` remain unmodelled. `fres`,
`frsqrte` and other opcodes fail loudly. The next import (`cellSyncMutexInitialize`)
is not implemented; `cellSpurs` still creates no SPU threads/semaphores/event
queues.

**Tests.** New `ppc::tests::single_precision_arithmetic_uses_f32_rounding`
checks fadds/fmuls/fdivs/fsqrts/fmadds/fmsubs/fnmadds/fnmsubs against f32
results (showing f32 rather than f64 rounding), the observed `fmuls
f12,f0,f0` word, non-default RN failure and `fres` failure. `lwarx` test now
checks EH=1 rejection and reservation clearing on failed `stwcx.`;
`cellSpurs` tests check the `ppu0`/`ppu1` sentinel and `nSpus` 9 rejection
(and set `nSpus=1` for the unmapped-spurs error case).
`cargo test --release --locked --workspace` passes (tombox-ps3: 162 unit + 4
integration; tombox-launcher: 11). Real EBOOT: `ps3-run --max-steps 100000000`
loads 28,467,200 bytes, runs 1,981,052 instructions and stops with
`unsupported: PRX import cellSync NID 0xa9072dee (cellSyncMutexInitialize)
(stub 0xe7726c) is not implemented (HLE dispatch at PC 0x3f0102cc)` (exit 1);
`ps3-boot --dkey` exits 0; `playbox-launcher --launch --dkey` passes
preflight and reports the same `ExecutionFailed(...)`, exit 1. MSI and
release assets were not rebuilt.

---

## PS3-ADR-017 — cellSyncMutexInitialize HLE; next stop is Altivec/VMX `lvx`

**Date:** 2026-12-19

**Problem.** After `cellSpurs` HLE and the single-precision FP opcode 59
subset, the real EBOOT ran 1,981,052 instructions and stopped on the next
unimplemented PRX import: `cellSync` NID `0xa9072dee`
(`cellSyncMutexInitialize`, stub `0xe7726c`, HLE PC `0x3f0102cc`, LR
`0xb3b1c4`).

**Evidence.** The NID `0xa9072dee` maps to `cellSyncMutexInitialize` in the
ps3ida `fnids.idh` / `ps3.xml` export list and the psdevwiki NID list. RPCS3
`cellSync.h` defines `CellSyncMutex` as a 4-byte, 4-byte-aligned `{be_t<u16>
rel; be_t<u16> acq;}` counter (`CHECK_SIZE_ALIGN(CellSyncMutex, 4, 4)`).
RPCS3 `cellSync.cpp` `cellSyncMutexInitialize` returns
`CELL_SYNC_ERROR_NULL_POINTER` (`0x80410111`) for a null pointer,
`CELL_SYNC_ERROR_ALIGN` (`0x80410110`) for a misaligned pointer, exchanges the
control word with `{0, 0}` and returns `CELL_OK`. A trace of the real EBOOT
shows one call at step 1,981,052 (`r3=0x19bcf1c`, stub `0xe7726c`, HLE PC
`0x3f0102cc`; the 4-byte word was already 0).

**Decision.** Implement the minimal `cellSyncMutexInitialize` HLE handler in
`ppc.rs` and dispatch the `cellSync` NID in `step_hle_import`. The handler
truncates the pointer to 32 bits like the other HLE handlers, returns
`CELL_SYNC_ERROR_NULL_POINTER` for 0 and `CELL_SYNC_ERROR_ALIGN` when the
pointer is not 4-byte aligned, fails loudly with the address when the 4-byte
range is unmapped, writes zero to the 4-byte control word and returns
`CELL_OK`. `imports.rs` maps all 38 `cellSync` export NIDs from the ps3ida
`ps3.xml` list to names (including the three EBOOT-imported NIDs
`cellSyncMutexInitialize`, `cellSyncMutexLock` `0x1bb675c2` and
`cellSyncMutexUnlock` `0x91f2b7b0`) for loud diagnostics. Module docs in
`ppc.rs`, `exec.rs` and `imports.rs` were updated.

**Rejected.** Option 1: return `CELL_OK` without touching the guest memory
(would leave a stale counter and fake success). Option 2: implement the
`cellSyncMutexLock`/`TryLock`/`Unlock` API at the same time (not imported or
observed on this path yet; they stay loud unimplemented imports).

**Risks / limits.** Only `cellSyncMutexInitialize` is implemented; it is a
single-threaded counter reset with no blocking, waiter or SPU/SPURS
interaction. `cellSyncMutexLock`, `TryLock`, `Unlock` and all other `cellSync`
exports are not implemented and fail loudly if reached. After the call the
real EBOOT reaches Altivec/VMX instructions: it runs to 1,983,320 instructions
and stops loudly on `unsupported instruction 0x7c0100ce at PC 0xa92244
(primary opcode 31, extended opcode 103)` — `lvx` (a 16-byte vector load
from the stack). No further PRX import is reached before this VMX gap; VMX
support is a separate task. `cellSpurs` still creates no SPU
threads/semaphores/event queues.

**Tests.** New
`exec::tests::hle_cell_sync_mutex_initialize_clears_counter_and_reports_errors`
covers null pointer (`0x80410111`, counter untouched), misaligned pointer
(`0x80410110`, counter untouched), aligned pointer (`CELL_OK`, counter
cleared to 0) and an unmapped aligned pointer (loud `Error::Execution` naming
`cellSyncMutexInitialize` and the unmapped address). `cargo build --release
--locked --workspace` and `cargo test --release --locked --workspace` pass
(tombox-ps3: 163 unit + 4 integration; tombox-launcher: 11). Real EBOOT
trace shows one `cellSyncMutexInitialize` call and the next stop; `ps3-run
--max-steps 100000000` loads 28,467,200 bytes, runs 1,983,320 instructions
and stops with the VMX `lvx` error above (exit 1); `ps3-boot --dkey` exits 0
with the updated execution-backend wording; `playbox-launcher --launch --dkey`
passes preflight and reports the same `ExecutionFailed(...)`, exit 1. MSI and
release assets were not rebuilt.

---

## PS3-ADR-018 — full cellSync HLE family (38 public exports + hidden ...2 NIDs)

**Date:** 2026-12-19

**Problem.** Only `cellSyncMutexInitialize` was implemented. The EBOOT imports
`cellSyncMutexLock` (`0x1bb675c2`) and `cellSyncMutexUnlock` (`0x91f2b7b0`) as
well as `cellSyncMutexInitialize` (`0xa9072dee`), and all other `cellSync`
exports failed loudly as unimplemented imports.

**Evidence.** ps3ida `fnids.idh` lists 42 `cellSync` NIDs: 38 public exports
(`Mutex` 4, `Barrier` 5, `Rwm` 5, `Queue` 9, `LFQueue` 15) and four hidden
ANY2ANY helper NIDs (`_cellSyncLFQueueGetPushPointer2` `0x6bb4ef9d`,
`_cellSyncLFQueueCompletePushPointer2` `0x35bbdad2`,
`_cellSyncLFQueueGetPopPointer2` `0x46356fe0`,
`_cellSyncLFQueueCompletePopPointer2` `0x7a51deee`). RPCS3 `cellSync.h`
properly defines the guest structures (`CellSyncRwm` 16 bytes align 16;
`CellSyncQueue` 32 bytes align 32 with a reserved u64) and `cellSync.cpp`
defines the return codes (`0x80410101` AGAIN, `0x80410102` INVAL,
`0x80410109` PERM, `0x8041010a` BUSY, `0x8041010c` ABORT, `0x8041010f` STAT,
`0x80410110` ALIGN, `0x80410111` NULL), validates Rwm size as a multiple of
128 up to `0x4000` (0 allowed), Queue depth as any nonzero u32 and size as any
multiple of 16 (0 allowed, no upper cap), and implements the single-thread
initialization, lock/trylock, barrier, rwm, queue and LFQueue pointer/body
steps. RPCS3 registers the four hidden `...2` helpers as TODO stubs returning
`CELL_OK`. A real EBOOT trace showed
only `cellSyncMutexInitialize` is reached (step 1,981,052) before the VMX `lvx`
stop at 1,983,320 instructions; the real EBOOT imports the three Mutex
functions (`Initialize`, `Lock`, `Unlock`).

**Decision.** Implement all 38 public `cellSync` functions in `ppc.rs` and
dispatch them from `step_hle_import`, with the 38 public NID constants plus
names for the four hidden `_cellSyncLFQueue...2` NIDs in `imports.rs` (the four
hidden NIDs dispatch to loud `Error::Unsupported`) and the guest SDK version
from `PT_PROC_PARAM` (`0x0c..0x10`) in `Lv2::sdk_version` (default `-1`;
LFQueue 0x460000 fallback; SDK > 0x17ffff threshold). Handlers keep the LP64
guest layouts, validate alignment, NULL, range mapping and RPCS3 error
ordering, and update guest structures:
- `Mutex`: `{rel, acq}` counter; `Lock`/`TryLock`/`Unlock` single-thread.
- `Barrier`: `{value, count}` counter; `TryNotify`/`TryWait`/`Initialize`
  work; blocking `Notify`/`Wait` fail loudly when they would wait.
- `Rwm`: 16-byte 16-byte-aligned structure, reader/writer control word,
  128-byte-aligned buffer, size a multiple of 128 up to 0x4000 including 0;
  non-blocking reads/writes copy and update readers/writers; blocking calls
  that would wait fail loudly; copy failures do not leave readers/writers set.
- `Queue`: 32-byte 32-byte-aligned structure with packed ring control words and
  reserved u64, depth any nonzero u32, size any multiple of 16 including 0;
  Init/Clear/Size/Push/Pop/Peek and try forms; blocking calls that would wait
  fail loudly; invalid cached pointers fail loudly.
- `LFQueue`: 128-byte structure with pop1/push1 fields, size, depth,
  16-byte-aligned buffer (bit 0 ANY2ANY marker), `bs`, direction, `v1`,
  `init`, push2/pop2 packs, handshake arrays and 64-bit signal address;
  Init/Clear/getters, attach/detach with `num == 0`, and single-pass
  `GetPushPointer`/`CompletePushPointer`/`PushBody`/`GetPopPointer`/
  `CompletePopPointer`/`PopBody` for SPU2PPU/PPU2SPU queues.
Blocking waits/notifies that would have to wait, waiter callbacks, LFQueue
ANY2ANY low-level push/pop (including the four hidden `...2` NIDs) and
event-queue attach/detach with `num > 0` fail loudly with `Error::Unsupported`
instead of spinning or faking success. LFQueue completion checks the
handshake-array index (30/31 -> 15/16) and returns `Error::Execution` instead of
panicking, and loud errors do not store partial push2/pop2/push1/pop1 updates.
Unmapped/overflowing ranges fail loudly.

**Rejected.** Option 1: fake `CELL_OK` or spin for blocking calls (would
corrupt state or hang). Option 2: implement the hidden LFQueue `...2` ANY2ANY
helpers (RPCS3 marks them TODO and their ANY2ANY algorithm is not documented;
this port names them and fails loudly instead of faking `CELL_OK`). Option 3:
add threads, SPU execution and LV2 event queues (large separate subsystems;
blocking paths must fail loudly until they exist).

**Risks / limits.** The model is single-threaded: blocking calls, waiter
callbacks and LV2 event queue attach with `num > 0` are unsupported, ANY2ANY
LFQueue `PushBody`/`PopBody` fail loudly, and LFQueue pointer/body completion
is single-pass without a CAS retry loop (no-progress states fail loudly). The
real EBOOT still stops at VMX `lvx` before `cellSyncMutexLock`/`Unlock`, so the
new handlers are verified by synthetic tests and the EBOOT retry only confirms
the same 1,983,320-instruction VMX stop. `cellSyncLFQueueInitialize` uses the
parsed SDK version; if the SDK version is absent the fallback is `0x460000`.

**Tests.** Added seven `exec::tests` cases:
`hle_cell_sync_mutex_lock_trylock_unlock_and_errors`,
`hle_cell_sync_barrier_notify_wait_and_errors`,
`hle_cell_sync_rwm_read_write_and_errors`,
`hle_cell_sync_queue_push_pop_peek_and_errors`,
`hle_cell_sync_lfqueue_initialize_queries_and_errors`,
`hle_cell_sync_lfqueue_low_level_push_pop_and_errors` and
`hle_cell_sync_lfqueue_pointer_wrap_and_handshake_errors` (with the existing
`hle_cell_sync_mutex_initialize_clears_counter_and_reports_errors`). They cover
all 38 public NIDs' success/error paths, the four named hidden `...2` NID
failures, structure mutations, error codes, barrier transitions, Rwm copy
failures without control-word mutation, LFQueue Clear copying push1 to pop1,
pointer wrap/negative s16 pointers, out-of-range handshake indices (loud error,
no panic), waiter hits without partial stores, loud blocking/ANY2ANY/event-queue
failures, invalid ranges and SDK init gates.
`cargo test --release --locked -p tombox-ps3 hle_cell_sync` passes 8/8;
`cargo build --release --locked --workspace` and `cargo test --release --locked
--workspace` pass (tombox-ps3: 170 unit + 4 integration; tombox-launcher: 11).
Real EBOOT retry with `ps3-run --max-steps 100000000` maps 28,467,200 bytes,
loads entry `0x10230`, executes 1,983,320 instructions and stops with the same
`unsupported instruction 0x7c0100ce at PC 0xa92244` (exit 1); `ps3-boot --dkey`
exits 0 with preflight passed and the updated execution-backend wording;
`playbox-launcher --launch --dkey` passes preflight and reports the same
`ExecutionFailed(...)`, exit 1. MSI and release assets were not rebuilt.

---

## PS3-ADR-019 — ANY2ANY LFQueue algorithm, VMX subset and SPURS/startup HLE

**Date:** 2026-12-20

**Problem.** The hidden ANY2ANY `_cellSyncLFQueue...2` NIDs failed loudly and
`PushBody`/`PopBody` rejected ANY2ANY queues; the real EBOOT then stopped on
unsupported VMX `lvx` at PC `0xa92244` before reaching more `cellSpurs`
startup calls.

**Evidence.** RPCS3 `cellSync.h`/`cellSync.cpp` define the LFQueue layout and
single-thread completion steps; ps3ida `fnids.idh` lists the four hidden
ANY2ANY NIDs; libsre/PS3 ANY2ANY queue use is inferred from the 128-byte
LFQueue layout (`pop1`/`push1`, `push2`/`pop2` packs, handshake arrays,
`ea_signal`) and RPCS3's reserve/complete structure. The real EBOOT calls
`lvx`, element vector operations, `mftb`, `fctidz`, `stvewx`, FP estimates,
`sys_spu_initialize`, `cellSpurs` job-chain/taskset/event-flag/task functions
and then blocks at `cellSpursEventFlagWait` waiting for its SPU task.

**Decision.** Implement the ANY2ANY reserve/complete algorithm for the hidden
`...2` NIDs and route ANY2ANY `PushBody`/`PopBody` through it; keep blocking
reserves/wakeups loud. Add the observed VMX subset, `mftb` TB/TBU, VRSAVE,
`fctid`/`fctidz`, FP rounding-to-integer instructions and exact rounded
`fre`/`fres`/`frsqrte`/`frsqrtes` estimates. Add LV2 semaphore syscalls,
`sys_spu_initialize`, atexit/netctl HLE and the observed `cellSpurs`
attribute/job-chain/taskset/event-flag/task HLE handlers. Event-flag waits
that would block fail loudly because no SPU task runs.

**Rejected.** Faking `CELL_OK` for blocking waits or SPU tasks; implementing
only VMX `lvx` (the next VMX instructions are reached immediately); claiming
SPURS tasks execute without an SPU interpreter/LV2 event queues.

**Risks / limits.** The ANY2ANY algorithm is verified only with synthetic
round-trips and reserve/complete tests, not against a real multi-threaded
SPU/PPU producer-consumer run. The SPURS handlers update guest bookkeeping
only; no SPU thread, job or task executes. Blocking event-flag waits, LV2
thread/event-queue syscalls and filesystem remain unsupported and fail loudly.

**Tests.** `cargo test --release --locked -p tombox-ps3` (178+ unit tests
including new VMX/mftb/fctidz and LV2 semaphore/SPU tests, and the eight
ANY2ANY `hle_cell_sync` tests) passes; real EBOOT run reaches
`cellSpursEventFlagWait` after 4,036,871 instructions.

---

## PS3-ADR-020 — SPU interpreter subset and single SPURS task execution

**Date:** 2026-12-20

**Problem.** `cellSpursCreateTask` only updated bookkeeping. The created task
could not run, and `cellSpursEventFlagWait` failed loudly because no SPU
producer could set the event flag.

**Evidence.** The real EBOOT creates one SPURS task (`cellSpursCreateTask`,
ELF at `0xfd8200`, entry `0x3040`, task main `0x7910`) and waits on event flag
`0x195b400`. The task ELF's observed code uses integer SPU instructions,
`GETLLAR`/`PUTLLC` atomic commands, local-store loads/stores and SPURS
syscalls. RPCS3 `SPUInterpreter`/`SPUThread` and the SPU ISA reference define
the instruction encodings, MFC channel layout and `Taskset` context fields.

**Decision.** Add `spu.rs` with a fail-loud SPU interpreter: a 96-mnemonic
integer subset, 256 KiB local store, 128 registers, MFC channels and DMA
including `GETLAR`/`PUTLLC`/`PUTLLUC`, SPURS context setup from the taskset
and SPURS syscalls `EXIT`, `YIELD`, `WAIT_SIGNAL`, `POLL` and `RECV_WKL_FLAG`.
Plant the `SpursTasksetContext` fields at `base+0x8b0..0x8d4`, start a task
with the SPURS task registers and run it synchronously from
`cellSpursCreateTask` until it blocks or exits. Unsupported instructions,
channels, commands and syscalls fail loudly.

**Rejected.** Treating `cellSpursCreateTask` as bookkeeping only; faking a
successful event-flag wait without running the SPU task; implementing unobserved
SPU vector/FP/decimal instructions speculatively.

**Risks / limits.** Only one SPURS task exists and it runs cooperatively inside
`cellSpursCreateTask` until it blocks or exits. There is no SPU scheduler,
workload execution, SPURS wakeup/signalling path (`_cellSpursSendSignal`,
PPU-to-SPU event notification) or LV2 event-queue backend. SPU FP, decimal and
remaining vector instructions and multi-task context switching are not
implemented and fail loudly.

**Tests.** Four new `spu::tests` unit tests and the full `tombox-ps3` suite
(184 unit tests, 4 integration tests) pass. The real EBOOT runs 4,037,066
instructions: the task sets event flag `0x195b400` and blocks in
`WAIT_SIGNAL`, `cellSpursEventFlagWait` passes, and execution stops at
`sysPrxForUser` `sys_ppu_thread_create` (NID `0x24a1ea07`).

---

## PS3-ADR-021 — Cooperative PPU threads and `sys_ppu_thread_create`

**Date:** 2026-12-20

**Problem.** The real EBOOT stops at `sysPrxForUser` `sys_ppu_thread_create`
(NID `0x24a1ea07`, stub `0xe772ec`, HLE PC `0x3f0102d8`) after its SPU task
signals `cellSpursEventFlagWait`. The PPU interpreter had one hard-coded
thread 1, and blocking semaphore/lwmutex waits could not make progress.

**Evidence.** RPCS3 `sys_ppu_thread_.cpp`/`sys_ppu_thread.cpp` and the PS3 LV2
thread API: the entry argument is an OPD descriptor `{code, rtoc}`; validation
covers the output pointer, priority range, flags (joinable+interrupt returns
`CELL_EPERM`) and stack size (rounded to 4 KiB, 0 means 4 KiB); the new
thread gets its own stack and TLS block with r3=arg, r4=0. The real EBOOT
passes r3=`0x7ffefa58` (id out), r4=`0x1128b00` (OPD entry), r5=`0x193ac94`
(arg), r6=`0x7fe` (priority), r7=`0x8000` (stack), r8=1 (joinable), LR
`0x962a1c`; after creation the worker waits on semaphore `0x96000100` and the
main thread posts it.

**Decision.** Add a cooperative round-robin PPU thread scheduler in `ppc.rs`
with saved per-thread register state and a 10,000-instruction time slice.
Implement `sysPrxForUser` `sys_ppu_thread_create`/`sys_ppu_thread_exit`,
per-thread TLS blocks after the main TLS area, a 64 KiB-aligned stack region
at `0x2000_0000`, thread exit via syscall 41/HLE exit/`blr` to synthetic PC
`0x3f020000`, and per-thread `sys_ppu_thread_get_id`/priority lookup.
Blocking `sys_semaphore_wait` (timeout 0) and `sys_lwmutex_lock` mark the
thread blocked and retry the instruction after wakeup; `sys_semaphore_post`
and `sys_lwmutex_unlock` wake matching waiters.

**Rejected.** Treating `sys_ppu_thread_create` as a no-op or bookkeeping-only
call; treating thread exit as process exit; faking blocking waits by
returning `CELL_OK`; adding join/detach/timed-wait/event-queue syscalls that
the real EBOOT has not reached yet.

**Risks / limits.** Threads are cooperative and run on one host thread with
no preemption, priority scheduling or true parallelism. Join/detach/yield,
timed waits, LV2 event queues and filesystem syscalls are not implemented.
Semaphore/lwmutex retries assume the woken waiter can reacquire its object;
spurious wakeups are possible in the cooperative model.

**Tests.** New `exec::tests` unit tests cover thread creation (OPD, stack,
TLS, arg, `blr` exit, ids), semaphore blocking/wakeup with per-thread
`get_id`, cross-thread lwmutex blocking/wakeup with syscall 48 priority and
HLE `sys_ppu_thread_exit`, and loud failure for the interrupt flag; a
`ppc::tests` test checks that a thread switch invalidates `lwarx` reservations.
The full `tombox-ps3` suite passes. The real EBOOT runs 4,041,953
instructions, creates worker thread 2, blocks/wakes it on semaphore
`0x96000100`, and stops at `sys_fs` `cellFsStat` (NID `0x7de6dced`, stub
`0xe76a4c`, HLE PC `0x3f0101c4`).

---

## PS3-ADR-022 — Minimal `sys_fs` `cellFsStat` virtual filesystem

**Date:** 2026-12-20

**Problem.** After worker PPU thread support, the real EBOOT calls `sys_fs`
`cellFsStat` (NID `0x7de6dced`, stub `0xe76a4c`, HLE PC `0x3f0101c4`, LR
`0x981078`) at 4,041,953 instructions with r3=`0x7ffeead4` pointing at
`/dev_bdvd/PS3_GAME/USRDIR/common.rpf` and r4=`0x7ffeeaa0` (stat output).

**Evidence.** RPCS3 `sys_fs.h`/`sys_fs.cpp` and `ErrorCodes.h`: `CellFsStat`
has 52 bytes, 4-byte alignment, big-endian fields `mode` s32 at `0x00`, `uid`
s32 at `0x04`, `gid` s32 at `0x08`, `atime`/`mtime`/`ctime` s64 at
`0x0c`/`0x14`/`0x1c`, `size` u64 at `0x24`, `blksize` u64 at `0x2c`; mode
bits `CELL_FS_S_IFDIR=0040000` and `CELL_FS_S_IFREG=0100000`; errors
`CELL_EFAULT=0x8001000d`, `CELL_ENOENT=0x80010006`,
`CELL_ENAMETOOLONG=0x80010034`, `CELL_ENOTMOUNTED=0x8001003a`. RPCS3 `/` stat
is `IFDIR|0711`, uid/gid/time -1, size 258, block size 512; device mount
roots are directories, read-only mounts lose write bits, `no_uid_gid` mounts
use uid/gid -1, and directory size equals block size.

**Decision.** Add a minimal virtual filesystem in `ppc.rs` for `cellFsStat`:
`/` and mounted device roots `/dev_bdvd`, `/app_home`, `/dev_flash`,
`/dev_flash2`, `/dev_flash3` (read-only, uid/gid -1) and `/dev_hdd0`
(writable, uid/gid 0), times -1, directory size equal to the RPCS3 mount
block size (`/dev_bdvd` 2048, `/app_home` 512, `/dev_flash*` 8192,
`/dev_hdd0` 4096). Validate the 52-byte stat buffer and path pointer, accept
paths up to 1024 bytes before NUL (1025 bytes return `CELL_ENAMETOOLONG`),
reject relative or empty paths with `CELL_ENOENT`, return `CELL_ENOENT` below
device roots (no disc or HDD files are exposed to the PPU yet), and return
`CELL_ENOTMOUNTED` for unknown devices. Error paths do not modify `sb`.

**Rejected.** Treating `cellFsStat` as a no-op returning `CELL_OK` with an
all-zero structure; inventing file sizes or a fake root listing for disc/HDD
paths; mounting a host directory into the PPU before a path VFS and file I/O
imports exist; implementing `cellFsOpen` and later `sys_fs` imports before the
real EBOOT reaches them.

**Risks / limits.** `cellFsStat` knows only synthetic root/device directory
entries. Paths below device roots return `CELL_ENOENT` even when the retail
disc contains the file; `cellFsOpen`, read/close, directory listing and host
mounts remain unimplemented and fail loudly. Dot/double-slash path
normalisation is minimal (trailing slashes are ignored; nested paths return
`CELL_ENOENT`).

**Tests.** Three new `exec::tests` tests cover root/device-root fields and
per-mount block sizes, missing/unmounted/relative paths, the 1024-byte
accepted and 1025-byte rejected boundaries, all 52 stat bytes untouched on
errors, and null/unmapped/cross-page pointers;
`cargo test --release --locked -p tombox-ps3` passes. The real EBOOT now runs
4,043,028 instructions, gets `CELL_ENOENT` for the `common.rpf` stat, and
stops loudly at `cellFsOpen` (NID `0x718bf5f8`, stub `0xe76a2c`, HLE PC
`0x3f0101c0`).

## PS3-ADR-023: Disc-backed `/dev_bdvd` for minimal `cellFsOpen`

**Context.** The real GTA IV EBOOT calls `sys_fs` `cellFsOpen` for
`/dev_bdvd/PS3_GAME/USRDIR/common.rpf` after `cellFsStat`. Returning
`CELL_ENOENT` makes the open wrapper return -1, and the caller writes through
the resulting null pointer at `0x44923c` (`unmapped memory write at 0x0`).
The EBOOT requires the open to succeed. `run_disc_with_key` already opens the
retail disc with its key, so the decrypted file table is available to the CPU.

**Decision.** Attach an optional `DiscImage` to `Ppc64` (`set_disc_image`;
shared with clones through `Rc<RefCell<DiscImage>>`) and attach it in
`run_disc_with_key` and `ps3-run --disc <iso>`. Implement minimal read-only
`cellFsOpen`: accept only `CELL_FS_O_RDONLY = 0` with null `arg`/`size`
(other flags/arguments fail loudly), validate the 4-byte `fd` output and path,
return `CELL_EISDIR` for `/`, device roots and disc directories,
`CELL_ENOTMOUNTED` for unknown devices, and `CELL_ENOENT` for relative paths,
missing files or mounts without a backing store. Existing `/dev_bdvd` files
open read-only from the attached disc and receive sequential descriptors from
3 (0-2 are stdio); `fd` is untouched on errors. Extend `cellFsStat` to report
attached-disc `/dev_bdvd` files (`IFREG|0444`, real size, uid/gid -1, block
size 2048) and directories (`IFDIR|0555`, size 2048). `DiscImage::try_stat`
maps only `path not found:` errors to `Ok(None)` and propagates other disc
errors.

**Rejected.** Returning `CELL_ENOENT` or a fake success without a file
descriptor; mounting a host directory; implementing `cellFsLseek`, read,
close or write before the real EBOOT reaches them; supporting `O_CREAT`,
`O_WRONLY`, `O_RDWR`, `O_TRUNC`, `O_APPEND` or `O_MSELF` without backing
semantics.

**Risks / limits.** `cellFsOpen` supports only read-only opens of existing
`/dev_bdvd` files; no descriptors are tracked for later read/lseek/close, no
other mount has a backing store, and no write/create path exists. The disc
must be attached (with the right key for retail encrypted sectors) or open
returns `CELL_ENOENT`. `try_stat` relies on `DiscImage::stat`'s error text
prefix.

**Tests.** Five new `exec::tests` tests cover open pointer/argument
validation (unsupported flags/arguments fail before path classification),
missing/directory/unmounted paths, attached-disc open/stat fields, sequential
descriptors 3 then 4, and `run_disc` attaching its disc for a synthetic EBOOT
open; one new `disc::tests` test covers `try_stat` for files, directories and
missing paths. Existing stat tests were updated for the disc-backed behavior.
`cargo test --release --locked -p tombox-ps3` passes (198 unit tests and 4
integration tests). The real EBOOT now opens `common.rpf` (fd 3), runs
4,045,103 instructions, and stops loudly at `cellFsLseek` (NID `0xa397d042`,
stub `0xe76a8c`, HLE PC `0x3f0101cc`).

## PS3-ADR-024: Per-descriptor offsets and minimal `cellFsLseek`

**Date:** 2026-12-20

**Context.** The real GTA IV EBOOT opens
`/dev_bdvd/PS3_GAME/USRDIR/common.rpf` (fd 3) and then calls `sys_fs`
`cellFsLseek` (NID `0xa397d042`, stub `0xe76a8c`, HLE PC `0x3f0101cc`) at
4,045,103 instructions with r3=3 (fd), r4=0 (offset), r5=0 (`SEEK_SET`),
r6=`0x7ffeec78` (u64 position output). The open descriptors had no recorded
size or offset.

**Evidence.** RPCS3 `cellFs.cpp`/`sys_fs.cpp` and `ErrorCodes.h`: signature
`int cellFsLseek(int fd, s64 offset, int whence, u64 *pos)`; whence
`CELL_FS_SEEK_SET=0`, `CELL_FS_SEEK_CUR=1`, `CELL_FS_SEEK_END=2`;
`cellFsLseek` returns `CELL_EFAULT` for null `pos`; `sys_fs_lseek` returns
`CELL_EBADF=0x8001002a` for an invalid descriptor, `CELL_EINVAL=0x80010002`
for an unknown whence or negative resulting offset, writes the resulting
absolute u64 offset to `pos` on success and leaves it unchanged on errors.
Seeking past end of file is allowed.

**Decision.** Track each `cellFsOpen` descriptor in an `open_files` map with
the file size captured at open and initial offset 0 (descriptors stay
sequential from 3). Implement `cellFsLseek`: validate `pos` (8 mapped bytes,
`CELL_EFAULT`), descriptor (`CELL_EBADF`), then `whence` and the result range
(`CELL_EINVAL` for an unknown whence or negative/overflowing result); allow
seeking past EOF; write the big-endian u64 new position, update the
descriptor offset and return 0. Leave `pos` and the descriptor offset
unchanged on all errors. Add naming for the next `sys_fs` NID
`0x4d5ff8e2` (`cellFsRead`) only so the next stop names it and still fails
loudly.

**Rejected.** Treating lseek as a no-op returning 0 without tracking offsets
or rejecting non-zero seeks; implementing read/close now; allowing negative
or overflowing positions; changing `cellFsOpen` to allocate descriptors
without state.

**Risks / limits.** Only descriptors opened read-only on `/dev_bdvd` exist;
no read/write/close operations consume or release them. File size is
captured at open (fine for a read-only disc image). `pos` must be 8 mapped
bytes without alignment checks (like other HLE pointer checks). Seek has no
EOF bound (seeking past EOF is allowed; a later read must handle it).
`cellFsRead` is not implemented and fails loudly.

**Tests.** Three new `exec::tests` tests cover SEEK_SET/CUR/END, negative
offsets, past-EOF seeks, initial offset 0, independent offsets and sizes for
two descriptors, pointer/fd/whence/range validation, untouched `pos` and
descriptor offset on errors, and no cross-page partial write.
`cargo test --release --locked -p tombox-ps3` passes (201 unit tests and 4
integration tests). The real EBOOT calls `cellFsLseek(3, 0, SEEK_SET,
0x7ffeec78)`, gets position 0, runs 4,045,120 instructions total and stops
loudly at `sys_fs` `cellFsRead` (NID `0x4d5ff8e2`, stub `0xe769ec`, HLE PC
`0x3f0101b8`).

## PS3-ADR-025: Disc path on descriptors and minimal `cellFsRead`

**Date:** 2026-12-20

**Context.** After `cellFsLseek(3, 0, SEEK_SET, 0x7ffeec78)` sets fd 3 to the
start of `/dev_bdvd/PS3_GAME/USRDIR/common.rpf`, the real GTA IV EBOOT calls
`sys_fs` `cellFsRead` (NID `0x4d5ff8e2`, stub `0xe769ec`, HLE PC `0x3f0101b8`)
at 4,045,120 instructions with r3=3 (fd), r4=`0x7ffef020` (buffer), r5=`0x14`
(20 bytes), r6=`0x7ffeec70` (u64 bytes-read output). The open descriptor
stores only size and offset, and the disc reader only reads prefixes.

**Evidence.** RPCS3 `cellFs.cpp`/`sys_fs.cpp`: signature
`int cellFsRead(int fd, void *buf, u64 nbytes, u64 *nread)`; RPCS3
`cellFsRead` delegates to `sys_fs_read` (with a dummy count pointer when
`nread` is null). `sys_fs_read` returns `CELL_EFAULT = 0x8001000d` for a null
buffer (writing 0 to `nread`), `CELL_EBADF = 0x8001002a` for an invalid
descriptor (writing 0 to `nread`), returns 0 with `nread = 0` for a zero-byte
read, reads at most to EOF, writes the byte count to `nread` on success, and
returns 0 with `nread = 0` at or past EOF. Community NID tables identify
`cellSysutil` NID `0x9d98afa0` as `cellSysutilRegisterCallback`.

**Decision.** Store the disc-relative path in `CellFsOpenFile`. Add
`DiscImage::read_range(path, offset, len)` for ISO9660 and UDF (offset-aware
`read_extents_at` for recorded and sparse UDF extents; fail loudly on missing
paths, directories or an offset past EOF). Implement `cellFsRead`: validate
`nread` (8 mapped bytes, `CELL_EFAULT`, left untouched), null `buf`
(`CELL_EFAULT`), descriptor (`CELL_EBADF`), then the buffer range for
`want = min(nbytes, size - offset)` (`CELL_EFAULT`); write `nread = 0` on the
buffer/descriptor errors and leave `buf` and the offset unchanged. A
zero-byte read (non-null `buf`) and an EOF or past-EOF read set `nread = 0`
without touching `buf` or the offset. Otherwise read `want` bytes from the
shared attached disc at the stored path and offset, copy them to `buf`,
advance the descriptor offset by the bytes read, write the big-endian u64
byte count to `nread` and return 0. Add naming for the next `cellSysutil` NID
`0x9d98afa0` (`cellSysutilRegisterCallback`) only so the next stop names it
and still fails loudly.

**Rejected.** Reading the whole file into memory and slicing at the offset;
storing a host file handle or resolved extent list in the descriptor; treating
null `nread` as a dummy output pointer; advancing the offset past EOF or on
failed reads; implementing `cellFsClose` or `cellSysutil` callbacks now.

**Risks / limits.** Only disc-backed read-only descriptors exist; there is
no close/release operation. File size and path are captured at open and the
disc is resolved at read time; a descriptor whose attached disc is missing
fails execution loudly. Each UDF/ISO extent is assumed contiguous (as in the
existing prefix reader). `nread` must be 8 mapped bytes (unlike RPCS3's dummy
pointer for null `nread`), and the requested range is bounded by guest mapped
memory (256 MiB cap) before allocation. `cellSysutilRegisterCallback` is not
implemented and fails loudly.

**Tests.** Three new `exec::tests` tests cover offset reads and offset
advance, partial/EOF/past-EOF/zero-byte reads, a range crossing a 2048-byte
sector boundary, pointer/fd/nbytes validation, `nread` zeroing, untouched
buffers and offsets on failures, and independent descriptor offsets.
`disc::tests::udf_read_range_uses_file_offset_and_reports_errors` covers UDF
`read_range` at non-zero offsets and its past-EOF/missing/directory errors.
The synthetic `run_disc` EBOOT test now opens, seeks and reads fd 3 and exits
with its first word (`RAGE`). `cargo test --release --locked -p tombox-ps3`
passes (205 unit tests and 4 integration tests). The real EBOOT calls
`cellFsRead(3, 0x7ffef020, 0x14, 0x7ffeec70)` successfully, runs 70,484,554
instructions total and stops loudly at `cellSysutil`
`cellSysutilRegisterCallback` (NID `0x9d98afa0`, stub `0xe7686c`, HLE PC
`0x3f010188`).

## PS3-ADR-026: Minimal `cellSysutil` `cellSysutilRegisterCallback` registry

**Date:** 2026-12-20

**Context.** After `sys_fs` `cellFsRead` reads 20 bytes, the real GTA IV
EBOOT calls `cellSysutil` `cellSysutilRegisterCallback` (NID `0x9d98afa0`,
stub `0xe7686c`, HLE PC `0x3f010188`, LR `0xa27f24`) at 70,484,554
instructions with r3=0 (slot), r4=`0x112ba48` (callback), r5=`0x40003b10`
(userdata). The port has no `cellSysutil` callback state, so the call fails
loudly.

**Evidence.** RPCS3 `cellSysutil.cpp`/`cellSysutil.h`: signature
`int cellSysutilRegisterCallback(u32 slot, CellSysutilCallback func, void *userdata)`;
there are 4 callback slots (0-3), and a slot >= 4 returns
`CELL_SYSUTIL_ERROR_VALUE = 0x8002b102`. RPCS3 stores the callback and
userdata per slot and has a separate check/dispatch path. Community NID
tables identify NID `0x9d98afa0` as `cellSysutilRegisterCallback`; RPCS3
registers `cellGcmSys` NID `0xb70b4ad3` as
`cellGcmInit2_xB70B4AD3(context, cmdSize, ioSize, ioAddress, is_main_memory)`.

**Decision.** Add `Ppc64::sysutil_callbacks: [Option<(u64, u64)>; 4]`. Store
`(func, userdata)` truncated to the low 32 bits of each guest pointer
(`gpr[4] as u32 as u64`, `gpr[5] as u32 as u64`) at the selected slot and
return 0. For slot >= 4 return `CELL_SYSUTIL_ERROR_VALUE` and leave all slots
unchanged. Do not read guest memory, validate the callback pointer, or invoke
callbacks yet. Add the `cellGcmSys` NID `0xb70b4ad3` name mapping only so the
next stop names it and still fails loudly.

**Rejected.** Treating the call as a no-op returning 0 without storing slots
or rejecting slots >= 4; storing only one global callback; reading code at
the callback pointer or validating it now; dispatching callbacks or
implementing `cellGcmSys` in this change.

**Risks / limits.** Callbacks are stored but never invoked; there is no
`cellSysutilCheckCallback` or callback delivery, no guest memory access, and
no validation of `func`/`userdata`. Slot indices are treated as 32-bit
unsigned values; only slots 0-3 are valid. State is per `Ppc64` instance
(per execution) and is not thread-synchronised because PPU threads run
cooperatively on one host thread. `cellGcmSys` is not implemented and fails
loudly.

**Tests.** Two new `exec::tests` tests:
`hle_cell_sysutil_register_callback_stores_and_overwrites_slots` registers
slots 0-3 with distinct callback/userdata pairs, overwrites slot 2, calls
slot 1 with high 32 bits set in r4/r5 and confirms only the low 32 bits are
stored, exits with code 0, and checks all stored pairs in
`sysutil_callbacks`;
`hle_cell_sysutil_register_callback_rejects_slots_above_three` checks slots
4, 5 and `0xffff_ffff` return `0x8002b102` and leave slot 0 unchanged.
`cargo test --release --locked -p tombox-ps3` passes (207 unit tests and 4
integration tests). The real EBOOT calls
`cellSysutilRegisterCallback(0, 0x112ba48, 0x40003b10)` successfully, runs
70,486,573 instructions total and stops loudly at `cellGcmSys`
`cellGcmInit2_xB70B4AD3` (NID `0xb70b4ad3`, stub `0xe7664c`, HLE PC
`0x3f010144`).

---

## PS3-ADR-027: Minimal `cellGcmSys` `cellGcmInit2_xB70B4AD3` local-memory init

**Date:** 2026-12-20

**Context.** After `cellSysutilRegisterCallback` stores slot 0, the real GTA IV
EBOOT calls `cellGcmSys` NID `0xb70b4ad3` at 70,486,573 instructions
(`cellGcmInit2_xB70B4AD3`, stub `0xe7664c`, HLE PC `0x3f010144`, LR
`0xa15f78`) with r3=`0x19f4e30` (pointer to the context variable), r4=`0x300000`
(cmdSize), r5=0 (ioSize), r6=0 (ioAddress), r7=0 (is_main_memory). The port
has no GCM state and fails loudly.

**Evidence.** RPCS3 `cellGcmSys.cpp`/`cellGcmSys.h`: `cellGcmInit2_xB70B4AD3`
calls `cellGcmInitInternal(ppu, context, cmdSize, ioSize, ioAddress,
is_main_memory)`. With `is_main_memory == 0`, `ioAddress` is overridden to the
RSX local-memory base `0xC0000000`; `gcmGetLocalMemorySize(sdk_version)`
returns `0x0F900000` for SDK >= `0x00220000`, `0x0F200000` for >= `0x00200000`,
`0x0EA00000` for >= `0x00190000`, `0x0E800000` for >= `0x00180000`, else
`0x0E000000`. The EBOOT's `PT_PROC_PARAM` SDK version is `0x210001`, so local
size is `0x0F200000` (242 MiB). RPCS3 records `CellGcmConfig` with
`localAddress = ioAddress = 0xC0000000`, `localSize`, `ioSize`,
`memoryFrequency = 650000000` and `coreFrequency = 500000000`;
`CellGcmContextData` is four big-endian u32s (`begin`, `end`, `current`,
`callback`) with `begin = base + 0x1000`, `end = base + 0x8000 - 4`,
`current = begin`, and writes the context address to `*context` (r3 is a
pointer-to-pointer). It returns `CELL_OK`. RPCS3 `cellGcmSys.h` error codes:
`INVALID_VALUE = 0x80210003`, `INVALID_ALIGNMENT = 0x80210004`, `FAILURE =
0x802100ff`; PSL1GHT `gcm_sys.h` and psdevwiki confirm the API/layout.
RPCS3's full path also maps 242 MiB of local memory, allocates an RSX device
context/FIFO and starts `_gcm_intr_thread` with a `cellGcmCallback` overflow
handler, none of which exists in this port.

**Decision.** Add `Ppc64::gcm: Option<CellGcmState>` (`CellGcmConfig` and
context address; the context data lives in guest memory at `context_addr`)
and dispatch `(CELL_GCM_SYS, NID_CELL_GCM_INIT2_X_B70B4AD3)` to
`hle_cell_gcm_init2`.
Implement only the observed `is_main_memory=0` local-memory path: validate the
context pointer (null -> `INVALID_VALUE`, misaligned -> `INVALID_ALIGNMENT`,
unmapped -> loud `Error::Execution`), check that the target pages are unmapped
and that the page-rounded mapping fits the `MAX_MEMORY_BYTES` (256 MiB)
budget before mapping any page (failure -> loud `Error::Execution`/
`Error::Unsupported` with no partial mapping), map `4096 + max(cmdSize,
32768)` bytes at `0xC0000000` (`0x301000` for the real `0x300000` cmdSize) and
one page at synthetic `0x6E000000` (outside the user heap pool
`0x40000000..0x50000000` and local memory), write big-endian
`CellGcmContextData`
`{begin=0xC0001000, end=0xC0007FFC, current=0xC0001000, callback=0}` at
`0x6E000000`, write `0x6E000000` to `*context` using the low 32 bits of r3,
record the RPCS3 `CellGcmConfig`, store `CellGcmState` and return 0.
`is_main_memory != 0` fails loudly with `Error::Unsupported` because
main-memory RSX I/O mapping is not implemented. Keep only the command-buffer
range of local memory mapped and use `callback = 0` because no overflow
callback is implemented. Add `NID_CELL_GCM_MAP_EA_IO_ADDRESS = 0x6344_1cb4`
and the name `cellGcmMapEaIoAddress` in `imports.rs` for the next fail-loud
error only.

**Rejected.** Faking the full 242 MiB local-memory mapping or an RSX
context/FIFO/interrupt thread; setting `callback` to a fake address; accepting
`is_main_memory=1` without an I/O mapping model; making `cellGcmInit2` a
no-op that returns 0 without writing the context/config; implementing
`cellGcmMapEaIoAddress`, `cellGcmGetConfiguration` or
`cellGcmGetControlRegister` in this change.

**Risks / limits.** `CellGcmConfig::local_size` reports the RPCS3 value
`0x0F200000` while only the command-buffer range (`0x301000` bytes on the real
EBOOT) is mapped, so later guest accesses to other local-memory addresses fail
loudly as unmapped. There is no RSX device context, FIFO/control register,
overflow callback or interrupt thread; `callback` is 0 and command-buffer
overflow is not handled. `is_main_memory != 0` is unsupported and fails
loudly; an SDK version below 0 is treated as 0 (`0x0E000000`). The synthetic
context page at `0x6E000000` is an emulator address, not a PS3 firmware
address. The handler rejects already-mapped target pages, so a second init
call fails loudly. State is per `Ppc64` instance and not thread-synchronised.

**Tests.** Three new `exec::tests` tests:
`hle_cell_gcm_init2_writes_context_and_config` (high 32 bits of r3 ignored,
`*context`, big-endian `CellGcmContextData`, mapped/writable command-buffer
boundary at `0xC0300FFF`, next page unmapped, state context address and all
six `CellGcmConfig` fields for SDK `0x210001`),
`hle_cell_gcm_init2_validates_pointer_and_rejects_main_memory` (null ->
`0x80210003`, misaligned -> `0x80210004`, unmapped -> loud `Execution` error,
`is_main_memory=1` -> loud `Unsupported` error with no mapping, no context
pointer write and no state), and
`hle_cell_gcm_init2_handles_edge_cmd_sizes_sdk_io_and_failures` (SDK
thresholds `0x220000`/`0x200000`/`0x190000`/`0x180000`/fallback, small
`cmdSize` 32 KiB fallback, nonzero `ioSize`, local/context page collisions,
and an oversized `cmdSize` exceeding the 256 MiB budget with no partial
mapping). `cargo test --release --locked -p tombox-ps3` passes (210 unit tests
and 4 integration tests). The real EBOOT calls
`cellGcmInit2_xB70B4AD3(0x19f4e30, 0x300000, 0, 0, 0)` at 70,486,573
instructions; it returns 0, execution continues to 70,486,597 instructions
and stops loudly at `cellGcmSys` `cellGcmMapEaIoAddress` (NID `0x63441cb4`,
stub `0xe765ac`, HLE PC `0x3f010130`, LR `0xa15fb4`; r3=`0x40000000`, r4=0,
r5=`0x0d000000`, r6=0, r7=0). A rerun after the collision/budget hardening
reaches the same stop.

---

## PS3-ADR-028 — minimal cellGcmSys cellGcmMapEaIoAddress

**Date:** 2026-12-20

**Problem.** The real GTA IV EBOOT calls
`cellGcmMapEaIoAddress(0x40000000, 0, 0x0d000000)` after
`cellGcmInit2_xB70B4AD3` and stops loudly at NID `0x63441cb4`. The title needs
the 208 MiB main-memory EA range recorded as IO-mapped before it continues.

**Evidence.** RPCS3 `cellGcmSys.cpp` (`cellGcmMapEaIoAddress`) checks that
`size` is nonzero and `ea`, `io` and `size` are 1 MiB aligned (mask `0xFFFFF`)
and that the GCM context is initialized (`ea` and `io` may be zero), otherwise
it returns `CELL_GCM_ERROR_FAILURE`
(`0x802100ff`); it forwards to `sys_rsx_context_iomap` in `sys_rsx.cpp`.
`sys_rsx_context_iomap` returns `CELL_EINVAL` (`0x80010002`) when
`size > 0x20000000`, `io + size > main_mem_size` (the default 256 MiB), or
the EA pages are not mapped, and otherwise fills `offsetTable.eaAddress`
(`0x200` entries, IO page -> EA page) and `offsetTable.ioAddress` (`0xC00`
entries, EA page -> IO page) per 1 MiB page. The real EBOOT calls it at
70,486,597 instructions with `ea=0x40000000`, `io=0`, `size=0x0d000000`
(stub `0xe765ac`, HLE PC `0x3f010130`, LR `0xa15fb4`; r6=0, r7=0); the
208 MiB user heap at `0x40000000` is mapped.

**Decision.** Add a minimal `cellGcmMapEaIoAddress` handler in `ppc.rs` with
NID `0x63441cb4` dispatch. `CellGcmState` gains internal `ea_to_io` (`0xC00`
`u16`) and `io_to_ea` (`0x200` `u16`) tables initialized to `0xFFFF`; the
state no longer derives `Copy` (tests borrow it). The handler mirrors the
RPCS3 checks: nonzero `size`, 1 MiB-aligned `ea`/`io`/`size`, and an
initialized GCM state else `0x802100ff`; 32-bit `ea + size` overflow, `size > 0x20000000`,
`io + size > 0x10000000`, EA range past the `0xC00`-page table, IO range past
the `0x200`-page table, or an EA range not fully passing `hle_range_mapped`
return `CELL_EINVAL` (`0x80010002`). Before mutating state it scans the target
pages; an overlapping/duplicate remap is unsupported and fails loudly with
`Error::Unsupported`. A valid call records each 1 MiB page in both tables and
returns 0. `imports.rs` adds `NID_CELL_GCM_GET_CONFIGURATION = 0xe315a0b2`
named `cellGcmGetConfiguration` for the next fail-loud error.

**Rejected.** Option 1: full RSX I/O space, guest-visible `offsetTable`,
address translation, unmap and FIFO/control-register behavior (separate
device model; not needed for this call). Option 2: treating overlapping or
duplicate remap as an in-place overwrite or returning success (would hide
unsupported guest behavior; loud failure keeps state atomic). Option 3:
accepting unaligned or out-of-range arguments as no-ops (would diverge from
RPCS3 error codes and hide bad guest state).

**Risks / limits.** Only the page tables are recorded: no guest-visible
offset table, address translation, IO space, unmap or RSX device context
exists, and only the EBOOT's 208 MiB call is verified against real guest
code. Overlapping or duplicate remap fails loudly instead of unmapping or
overwriting. The 256 MiB main-memory limit matches RPCS3's default
`main_mem_size`; non-default layouts are not modeled. State is per `Ppc64`
instance and not thread-synchronised.

**Tests.** Two new `exec::tests` tests:
`hle_cell_gcm_map_ea_io_address_records_pages` (GCM init then two mappings:
2 MiB at EA `0x40000000` -> IO 0 and 1 MiB at EA `0x40200000` -> IO 3;
checks `ea_to_io`/`io_to_ea` lengths, entries, gap at EA page `0x403` and
untouched sentinel entries; a second run maps 1 MiB with `ea=0`/`io=0` and
checks page 0; exit 0) and
`hle_cell_gcm_map_ea_io_address_validates_args_and_rejects_overlap` (call
before init -> `0x802100ff` and no GCM state; zero size and misaligned
`ea`/`io`/`size` -> `0x802100ff` with tables unchanged; `io + size > 256 MiB`,
`size > 512 MiB`, unmapped EA, EA page past `0xC00` and 32-bit `ea + size`
overflow -> `0x80010002` with no recorded mapping; EA-only and IO-only
overlapping remap -> `Error::Unsupported` naming `cellGcmMapEaIoAddress` with
tables unchanged). `cargo test --release --locked
-p tombox-ps3` passes (212 unit tests and 4 integration tests). The real
EBOOT call `cellGcmMapEaIoAddress(0x40000000, 0, 0x0d000000)` at 70,486,597
instructions returns 0; execution continues to 70,486,611 instructions and
stops loudly at `cellGcmSys` `cellGcmGetConfiguration` (NID `0xe315a0b2`,
stub `0xe766cc`, HLE PC `0x3f010154`, LR `0xa15fc8`; r3=`0x7ffefa48` output
config pointer, r4=0, r5=`0x0d000000`, r6=0, r7=0).

---

## PS3-ADR-029 — minimal cellGcmSys cellGcmGetConfiguration

**Date:** 2026-12-20

**Problem.** After `cellGcmMapEaIoAddress`, the real GTA IV EBOOT calls
`cellGcmGetConfiguration(0x7ffefa48)` (NID `0xe315a0b2`) and stops loudly at
that unimplemented import at 70,486,611 instructions. The title expects the
configuration recorded by GCM init to be copied to its stack.

**Evidence.** RPCS3 `cellGcmSys.cpp` defines
`void cellGcmGetConfiguration(vm::ptr<CellGcmConfig> config)`: it writes
`current_config` to `config` only when `lv2_context_id != umax`; without GCM
init it writes nothing. `GCM.h` defines `CellGcmConfig` as six big-endian
`u32` fields (`localAddress`, `ioAddress`, `localSize`, `ioSize`,
`memoryFrequency`, `coreFrequency`, 24 bytes). The real EBOOT call at
70,486,611 instructions passes r3=`0x7ffefa48` (mapped stack), r4=0,
r5=`0x0d000000`, r6=0, r7=0 (stub `0xe766cc`, HLE PC `0x3f010154`, LR
`0xa15fc8`). After it returns, execution continues to 70,486,622 instructions
and stops at `cellGcmSys` `cellGcmGetControlRegister` (NID `0xa547adde`,
stub `0xe7662c`, HLE PC `0x3f010140`).

**Decision.** Add a minimal `cellGcmGetConfiguration` handler in `ppc.rs` and
dispatch NID `0xe315a0b2`. The handler returns void (leaves r3 unchanged),
is a no-op before GCM init, and after init copies the six recorded
`CellGcmConfig` fields as 24 big-endian bytes to the guest pointer. Because
the API has no error return, a null, non-4-byte-aligned or unmapped 24-byte
output range (including a range crossing into an unmapped page) fails loudly
with `Error::Execution` and no partial write. `imports.rs` names the next NID
`0xa547adde` as `cellGcmGetControlRegister` for the next fail-loud error.

**Rejected.** Option 1: introduce an RSX control-register/FIFO or device
context just to answer the next call (not needed for this getter; separate
work). Option 2: return silently or return an error code for invalid pointers
(the PS3 function returns void and writes unconditionally after init; loud
`Execution` errors preserve the project's fail-loud rule). Option 3: make the
call a stub no-op or return zeroed config (would hide the recorded init
config from the guest).

**Risks / limits.** Only the config copy is modeled; there is no RSX device
context, FIFO/control register, IO space, address translation or unmap, and
no `cellGcmGetControlRegister` handler yet. The 4-byte alignment check is a
defensive guest-input check (RPCS3 does not check it). State is per `Ppc64`
instance and not thread-synchronised. The real EBOOT next call is verified
to be the next named unimplemented import, not yet implemented.

**Tests.** Two new `exec::tests` tests:
`hle_cell_gcm_get_configuration_writes_config_after_init` (init with SDK
`0x0022_0000` and ioSize `0x0040_0000`, high 32 bits of r3 ignored, exact
24-byte big-endian field layout, 8-byte sentinel after the struct untouched,
exit code equals the low 32 bits of the unchanged r3 `0x11f00`) and
`hle_cell_gcm_get_configuration_handles_uninitialized_and_invalid_pointers`
(mapped and unmapped pointers before init are no-ops that leave memory
untouched; after init null, misaligned and unmapped pointers fail loudly with
`Error::Execution`; a pointer at `0x11ff0` whose 24-byte range crosses into
unmapped `0x12000` fails loudly and writes nothing). `cargo test --release
--locked -p tombox-ps3` passes (214 unit tests and 4 integration tests). The
real EBOOT call `cellGcmGetConfiguration(0x7ffefa48)` at 70,486,611
instructions returns void and writes the recorded config; execution continues
to 70,486,622 instructions and stops loudly at `cellGcmSys`
`cellGcmGetControlRegister` (NID `0xa547adde`, stub `0xe7662c`, HLE PC
`0x3f010140`, LR `0xa15fd0`; r3=`0x7ffefa48`, r4=0, r5=`0x0d000000`, r6=0,
r7=0).

---

## PS3-ADR-030 — minimal cellGcmSys cellGcmGetControlRegister

**Date:** 2026-12-20

**Problem.** After `cellGcmGetConfiguration`, the real GTA IV EBOOT calls
`cellGcmGetControlRegister()` (NID `0xa547adde`) and stops loudly at that
unimplemented import at 70,486,622 instructions. The title expects the guest
address of the FIFO control registers (`put`, `get`, `ref`).

**Evidence.** RPCS3 `cellGcmSys.cpp` defines
`u32 cellGcmGetControlRegister()`: it takes no arguments and returns
`gcm_config.gcm_info.control_addr`; `gcm_config` zero-initializes `gcm_info`,
so the value is 0 before init. RPCS3 `cellGcmInitInternal` sets
`gcm_info.control_addr = _cellGcmGetContext()->fifo.dma_address`, then adds
`0x40` to offset `CellGcmControl` from `RsxDmaControl`. `GCM.h` defines
`CellGcmControl` as three big-endian `u32` fields `put`, `get`, `ref`
(12 bytes). RPCS3 init sends `SYS_RSX_CONTEXT_ATTR_CMD_FIFO_RESET` with
GET/PUT `0x1000` (the command-buffer begin is local base + `0x1000`);
`sys_rsx_context_allocate` zeroes the DMA control and notes that `ref` is set
later to -1 by `cellGcmSys`. The PSL1GHT `gcm_sys.h` header documents
`CellGcmControl.ref` with initial value `0xFFFFFFFF`, and old RPCS3x
initialized `put = 0`, `get = 0`, `ref = -1`. The real EBOOT call has no
arguments (previous stop at 70,486,622 instructions, stub `0xe7662c`, HLE PC
`0x3f010140`, LR `0xa15fd0`; r3=`0x7ffefa48`, r4=0, r5=`0x0d000000`, r6=0,
r7=0 were stale). After it returns, execution continues to 70,486,737
instructions and stops at `cellGcmSys` `cellGcmGetLabelAddress` (NID
`0xf80196c1`, stub `0xe766ec`, HLE PC `0x3f010158`, LR `0xa16080`).

**Decision.** Add a minimal `cellGcmGetControlRegister` handler in `ppc.rs`
and dispatch NID `0xa547adde`. Because this emulator has no RSX DMA-control
allocation, the control register lives at offset `0x40` in the existing
synthetic context page: `CELL_GCM_CONTROL_ADDR = 0x6E000000 + 0x40 =
0x6E000040`. `cellGcmInit2_xB70B4AD3` initializes the three big-endian
words to `put = 0x1000`, `get = 0x1000`, `ref = 0xffffffff` and records
`control_addr` in `CellGcmState`. The handler returns 0 in r3 before init;
after init it returns the recorded `control_addr` in r3 with the high 32
bits cleared. It has no pointer arguments and cannot fail. `imports.rs` names
the next NID `0xf80196c1` as `cellGcmGetLabelAddress` for the next fail-loud
error.

**Rejected.** Option 1: return a real PS3-style RSX allocation address (for
example `0x60100000`); that page is not mapped here and guest loads would
fault. Option 2: return a local-memory address (the control register is not
local memory; the synthetic context page is already the stand-in for the RSX
context area, and old RPCS3x placed `control_addr` at `context_addr + 0x40`).
Option 3: fail loudly before init (RPCS3 returns 0 from the zeroed field).
Option 4: add an RSX FIFO consumer, interrupt thread, flip logic or device
model (out of scope; no rendering yet). Option 5: initialize `ref = 0`
(PSL1GHT documents `0xFFFFFFFF` and old RPCS3x used `-1`).

**Risks / limits.** `0x6E000040` is a synthetic guest address, not the
address real hardware or RPCS3 would return. There is no RSX FIFO consumer,
command processor, interrupt or flip: guest reads/writes to `put`/`get`/`ref`
change memory only and no device reacts. Initial control values follow the
cited evidence but are not hardware-verified in this emulator. State is per
`Ppc64` instance and not thread-synchronised. The next real EBOOT call is the
named unimplemented `cellGcmGetLabelAddress` import; no label handler exists.

**Tests.** Two new `exec::tests` tests:
`hle_cell_gcm_get_control_register_returns_initialized_control_address` (init
with mapped context; guest code saves the initialized control words, writes a
`ref` sentinel `0x11223344`, calls the getter with garbage r3
`0x7abc_def0_ffff_ffff` and stores the full 64-bit r3; exit code equals the
returned `0x6E000040`, the stored r3 equals `0x0000_0000_6E00_0040` so the
high 32 bits are zero, saved initial words are big-endian `put = 0x1000`,
`get = 0x1000`, `ref = 0xffffffff`, the address is mapped and its `ref`
sentinel is unchanged by the getter, and state records `context_addr =
0x6E000000` and `control_addr = 0x6E000040`) and
`hle_cell_gcm_get_control_register_before_init_returns_zero` (garbage r3
before init returns 0, GCM remains `None` and the synthetic page is not
mapped). `cargo test --release --locked -p tombox-ps3` passes (216 unit tests
and 4 integration tests). The real EBOOT call at the earlier stop count
returns `0x6E000040`; execution continues to 70,486,737 instructions and
stops loudly at `cellGcmSys` `cellGcmGetLabelAddress` (NID `0xf80196c1`, stub
`0xe766ec`, HLE PC `0x3f010158`, LR `0xa16080`; r3=0x40, r4=1, r5=1,
r6=`0x19f9db0`, r7=1).

---

## PS3-ADR-031 — minimal cellGcmSys cellGcmGetLabelAddress

**Date:** 2026-12-20

**Problem.** After `cellGcmGetControlRegister` returns `0x6E000040`, the real
GTA IV EBOOT calls `cellGcmGetLabelAddress(0x40)` (NID `0xf80196c1`) and
stops loudly at that unimplemented import after 70,486,737 instructions. The
title expects the guest address of a 16-byte label slot for the low 8-bit
index.

**Evidence.** RPCS3 `cellGcmSys.cpp` defines
`u32 cellGcmGetLabelAddress(u8 index)` and returns
`_cellGcmGetContext()->fw.label_addr + 0x10 * index` with no range check or
static error return. RPCS3 `sys_rsx_context_allocate` allocates a
0x300000-byte DMA area, sets `*lpar_reports = dma_address + 0x200000`, and
sets `ctx->fw.label_addr = *lpar_reports`. RPCS3 `sys_rsx.h` lays out
`RsxReports` as `semaphore[1024]`, `notify[64]`, `report[2048]`; 256 possible
`u8` label indices with 0x10 stride fit in the first 0x1000 bytes of that
reports page. PSL1GHT `gcm_sys.h` declares
`u32* gcmGetLabelAddress(const u8 index)` ("Pointer to the label address").
The index is the low 8 bits of r3. The real EBOOT call has r3=0x40 (previous
stop at 70,486,737 instructions, stub `0xe766ec`, HLE PC `0x3f010158`, LR
`0xa16080`; r3=0x40, r4=1, r5=1, r6=`0x19f9db0`, r7=1). After it returns,
execution continues to 70,487,361 instructions and stops at `cellSysutil`
`cellVideoOutGetState` (NID `0x887572d5`, stub `0xe7680c`, HLE PC
`0x3f01017c`, LR `0xa16278`).

**Decision.** Add a minimal `cellGcmGetLabelAddress` handler in `ppc.rs` and
dispatch NID `0xf80196c1`. Because there is no RSX reports allocation, the
synthetic layout adds a zeroed reports/label page at
`CELL_GCM_LABEL_ADDR = 0x6E001000` (`CELL_GCM_CONTEXT_ADDR + PAGE_SIZE`) with
`CELL_GCM_LABEL_STRIDE = 0x10` and `CellGcmState.label_addr`.
`cellGcmInit2_xB70B4AD3` maps this page in addition to local memory and the
context page, includes both synthetic pages in the 256 MiB memory-limit
accounting, and fails loudly before any mapping if the label page is already
mapped. The handler reads `index = self.gpr[3] as u8`, returns
`label_addr + 0x10 * index` in r3 with the high 32 bits cleared, and every
`u8` index resolves to a mapped 16-byte slot in
`0x6E001000..=0x6E001FF0`. RPCS3 has no init guard; this emulator fails loudly
with `Error::Execution` before init because no label page is mapped. Labels
are plain writable guest memory with no RSX consumer. `imports.rs` marks the
NID implemented and names the next NID `0x887572d5` as `cellSysutil`
`cellVideoOutGetState` for the next fail-loud error.

**Rejected.** Option 1: place the label slots inside the existing context
page (256 x 16 bytes = 0x1000 bytes does not fit beside the context data and
control register; a separate page parallels the reports page). Option 2:
lazily map the label page on the first getter call (RPCS3 allocates the
reports area during context setup, and init already performs mapping, limit
and overlap checks). Option 3: return 0 or an unmapped address before init
(no valid mapped slot exists; a loud error avoids a fake pointer). Option 4:
fill the page with RPCS3's debug semaphore pattern
(`0x1337C0D3`/`0x1337BABE`/`0x1337BEEF`/`0x1337F001`); those are emulator
debug values, not hardware evidence, so the zeroed page is more honest.
Option 5: add an RSX consumer or label event implementation (out of scope;
no RSX command or flip processing exists yet).

**Risks / limits.** `0x6E001000..=0x6E001FF0` are synthetic guest addresses,
not hardware or RPCS3 addresses. Initial zeroed label contents are not
hardware-verified. There is no RSX FIFO consumer, command processor or flip,
so guest reads/writes to labels change memory only and no label event fires.
RPCS3 does not guard calls before init; this emulator fails loudly instead.
State is per `Ppc64` instance and not thread-synchronised. The next real
EBOOT call is the named unimplemented `cellSysutil` `cellVideoOutGetState`
import; no video-out handler exists.

**Tests.** Two new `exec::tests` tests:
`hle_cell_gcm_get_label_address_returns_mapped_u8_slots_after_init` (init then
guest calls with garbage high r3 bits for indices 0, 0x40 and 0xff; stored
full 64-bit r3 values are zero-extended `0x6E001000`, `0x6E001400` and
`0x6E001FF0`; exit code equals low 32 bits `0x6E001FF0`; label slot 0 and the
last slot are mapped and read back zeroed; guest `stw` writes `0xcafebabe` to
slot 0x40 and reads it back; state records
`context_addr`/`control_addr`/`label_addr`) and
`hle_cell_gcm_get_label_address_before_init_fails_loudly` (call before init ->
`Error::Execution` naming `cellGcmGetLabelAddress` and "GCM is not
initialized"; GCM stays `None` and `0x6E001000` stays unmapped).
`hle_cell_gcm_init2_writes_context_and_config` now also checks the label page
is mapped/zeroed with the next page unmapped and records `label_addr`;
`hle_cell_gcm_init2_handles_edge_cmd_sizes_sdk_io_and_failures` checks an
already-mapped label page fails loudly before any mapping and a near-limit
`cmdSize` where local memory plus the context page fit but the label page
pushes the total past the 256 MiB limit fails with `Error::Unsupported`
before any mapping. `cargo test
--release --locked -p tombox-ps3` passes (218 unit tests and 4 integration
tests). The real EBOOT call `cellGcmGetLabelAddress(0x40)` at 70,486,737
instructions returns `0x6E001400`; execution continues to 70,487,361
instructions and stops loudly at `cellSysutil` `cellVideoOutGetState` (NID
`0x887572d5`, stub `0xe7680c`, HLE PC `0x3f01017c`, LR `0xa16278`; r3=0,
r4=0, r5=`0x7ffefa18`, r6=`0x11d6040`, r7=0).

---

## PS3-ADR-032 — minimal cellSysutil cellVideoOutGetState

**Date:** 2026-12-20

**Problem.** After `cellGcmGetLabelAddress(0x40)` returns `0x6E001400`, the
real GTA IV EBOOT calls `cellSysutil` `cellVideoOutGetState(0, 0, 0x7ffefa18)`
(NID `0x887572d5`) and stops loudly at that unimplemented import after
70,487,361 instructions. The title expects the 16-byte `CellVideoOutState` at
the pointer, including the display mode used by the next call.

**Evidence.** RPCS3 `cellVideoOut.cpp` `cellSysutil_VideoOut_init` registers
`REG_FUNC(cellSysutil, cellVideoOutGetState)`; psdevwiki `Nids.txt` and ps3ida
`fnids.idh` map NID `0x887572d5` to `cellVideoOutGetState`. PSL1GHT `video.h`
declares `s32 videoGetState(s32 videoOut, s32 deviceIndex, videoState *state)`
and agrees with RPCS3 `cellVideoOut.h` on the 16-byte layout: `u8 state`,
`u8 colorSpace`, `u8 reserved[6]`, display mode `u8 resolutionId`, `u8
scanMode`, `u8 conversion`, `u8 aspect`, `u8 reserved[2]`, big-endian `u16
refreshRates`. RPCS3: null state -> `CELL_VIDEO_OUT_ERROR_ILLEGAL_PARAMETER`
`0x8002b222` before other checks; `cellVideoOutGetNumberOfDevice(PRIMARY)=1`,
`SECONDARY=0`, invalid output returns a negative error code; a negative count
or `deviceIndex >= count` -> `CELL_VIDEO_OUT_ERROR_DEVICE_NOT_FOUND`
`0x8002b224`; primary device 0 writes enabled state (`ENABLED=0`, `RGB=1`,
720p `resolutionId=2`, progressive `scanMode=1`, conversion none 0, 16:9
aspect 2, 59.94 Hz refresh 1) and returns 0. PSL1GHT `video.h` has a
conflicting `VIDEO_STATE_ENABLED 1` macro, but its `videoTest` sample checks
`state.state != 0` as the enabled test, agreeing with RPCS3. The real EBOOT
call at 70,487,361 instructions has r3=0, r4=0, r5=`0x7ffefa18`, r6=`0x11d6040`,
r7=0 (stub `0xe7680c`, HLE PC `0x3f01017c`, LR `0xa16278`). After it returns,
execution continues 13 instructions to 70,487,374 and stops at `cellSysutil`
`cellVideoOutGetResolution` (NID `0xe558748d`, stub `0xe768ec`, HLE PC
`0x3f010198`, LR `0xa16288`; r3=2, r4=`0x7ffefa10`, r5=`0x7ffefa18`,
r6=`0x11d6040`, r7=0).

**Decision.** Add a minimal `cellVideoOutGetState` handler in `ppc.rs` and
dispatch NID `0x887572d5` (`cellSysutil`). Low 32 bits of r3/r4/r5 are
`videoOut`, `deviceIndex`, state pointer; high 32 bits are ignored. Null state
returns `ILLEGAL_PARAMETER` before checking the other arguments. `videoOut=0`
has one device and `videoOut=1` secondary has zero; out-of-range deviceIndex or
secondary returns `DEVICE_NOT_FOUND`. Other `videoOut` values return
`UNSUPPORTED_VIDEO_OUT` `0x8002b225` (RPCS3's count check turns an invalid
output's negative count into `DEVICE_NOT_FOUND`; this model returns the
dedicated unsupported-output error like the switch default and existing
`cellVideoOutSetGamma`). Primary device 0 writes a fixed 16-byte big-endian
modeled state to the guest pointer and returns 0: state 0 (enabled), colorSpace
1 (RGB), six zero reserved bytes, resolutionId 2 (720p), scanMode 1
(progressive), conversion 0 (none), aspect 2 (16:9), two zero reserved bytes,
refreshRates `0x0001` (59.94 Hz). An unmapped 16-byte output range fails loudly
with `Error::Execution`. There is no video output backend or stored display
configuration; the state is a constant primary model. `imports.rs` marks NID
`0x887572d5` implemented and names next NID `0xe558748d` as `cellSysutil`
`cellVideoOutGetResolution` for the next fail-loud error.

**Rejected.** Option 1: introduce a configurable video output state and
configuration/display backend (no display backend exists; a fixed primary
state is enough to pass this call, and configure/resolution calls are not
implemented). Option 2: return a disabled or secondary state for all outputs
(RPCS3 reports the primary output enabled; the EBOOT calls primary device 0
and then uses the returned resolution ID). Option 3: zero the whole state
struct (resolutionId 0 is undefined; the EBOOT passes the returned
resolutionId to the next call). Option 4: use PSL1GHT's conflicting
`VIDEO_STATE_ENABLED=1` macro (RPCS3 and PSL1GHT's own sample use state 0 for
enabled). Option 5: silently ignore unmapped output pointers or return an error
code (the API returns error codes for argument values, but an unmapped guest
output is an unsupported guest state that fails loudly elsewhere in this
project).

**Risks / limits.** The state is a fixed model (720p progressive 16:9 at 59.94
Hz, RGB), not an observed hardware/display configuration. Reserved bytes are
written as zero. RPCS3's invalid-videoOut result differs
(`DEVICE_NOT_FOUND`); this model returns `UNSUPPORTED_VIDEO_OUT`. No video
backend, configure, device info, resolution query or callback exists, and the
next real EBOOT call is the named unimplemented `cellVideoOutGetResolution`.
State is per `Ppc64` instance and no lock is needed because the handler has no
stored state.

**Tests.** Three new `exec::tests` tests:
`hle_cell_video_out_get_state_writes_modeled_primary_state` (primary
videoOut=0/deviceIndex=0 with garbage high r3-r5 bits; exit 0; 16 bytes equal
the modeled layout; trailing 8 sentinel bytes stay `0xaa`),
`hle_cell_video_out_get_state_validates_parameters` (null state ->
`ILLEGAL_PARAMETER` even with bad videoOut; primary deviceIndex 1/0xffffffff
and secondary -> `DEVICE_NOT_FOUND`; videoOut 2/0xffffffff ->
`UNSUPPORTED_VIDEO_OUT`; 24 sentinel bytes stay `0x5a`), and
`hle_cell_video_out_get_state_unmapped_state_fails_loudly` (primary at
`0x20000000` -> `Error::Execution` naming `cellVideoOutGetState` and "is not
mapped"; and at `0x11ff8`, where the first 8 bytes are mapped and the last 8
cross into unmapped page `0x12000`, -> the same error with the mapped bytes
untouched; exit code unset). `cargo test --release --locked -p tombox-ps3`
passes (221 unit tests and 4 integration tests). The real EBOOT call at
70,487,361 instructions returns 0 and writes the state; execution continues to
70,487,374 instructions and stops loudly at `cellSysutil`
`cellVideoOutGetResolution` (NID `0xe558748d`, stub `0xe768ec`, HLE PC
`0x3f010198`, LR `0xa16288`; r3=2, r4=`0x7ffefa10`, r5=`0x7ffefa18`,
r6=`0x11d6040`, r7=0). Docs updated: `README.md`, `CLAUDE.md`,
`docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
`docs/GTA_IV_ANALYSIS.md`, `docs/PS3_RESEARCH.md` (section 8m),
`crates/tombox-ps3/src/boot.rs` preflight wording, `installer/notice.rtf` and
`docs/DEVELOPMENT_LOG.md`.

---

## PS3-ADR-033 — minimal cellSysutil cellVideoOutGetResolution

**Date:** 2026-12-20

**Problem.** After `cellVideoOutGetState(0, 0, 0x7ffefa18)` returns 0 and
writes the modeled 720p state, the real GTA IV EBOOT calls `cellSysutil`
`cellVideoOutGetResolution(2, 0x7ffefa10)` (NID `0xe558748d`) at 70,487,374
instructions. The title expects a 4-byte `CellVideoOutResolution` at the
pointer. A fixed primary state is modeled, but no resolution query exists.

**Evidence.** RPCS3 `cellVideoOut.cpp` `cellSysutil_VideoOut_init` registers
`REG_FUNC(cellSysutil, cellVideoOutGetResolution).flag(MFF_PERFECT)`;
psdevwiki `Nids.txt` / the psdevwiki VSH export list and ps3ida `fnids.idh`
map NID `0xe558748d` to `cellVideoOutGetResolution`. PSL1GHT `video.h`
declares `s32 videoGetResolution(s32 resolutionId, videoResolution
*resolution)`. RPCS3 `cellVideoOutGetResolution(u32 resolutionId,
vm::ptr<CellVideoOutResolution> resolution)` returns
`CELL_VIDEO_OUT_ERROR_ILLEGAL_PARAMETER` `0x8002b222` for a null resolution
pointer first, then calls `_IntGetResolutionInfo`; a known ID returns 0 and
writes the resolution, and any other ID returns `0x8002b222` without writing.
RPCS3 `cellVideoOut.h` defines `struct CellVideoOutResolution { be_t<u16>
width; be_t<u16> height; }`; PSL1GHT `video.h` defines the same 4-byte
`videoResolution { u16 width; u16 height; }`. RPCS3 `_IntGetResolutionInfo`
maps 0x01 -> 1920x1080, 0x02 -> 1280x720, 0x04 -> 720x480, 0x05 -> 720x576,
0x0a -> 1600x1080, 0x0b -> 1440x1080, 0x0c -> 1280x1080, 0x0d -> 960x1080,
0x64 -> 1360x768, 0x81 -> 1280x1470, 0x82 -> 1920x1080, 0x83 -> 1920x2205,
0x88 -> 1024x1470, 0x89 -> 960x1470, 0x8a -> 800x1470, 0x8b -> 640x1470,
0x91 -> 1280x1470, 0x92 -> 1920x1080, 0x98 -> 1024x1470, 0x99 -> 960x1470,
0x9a -> 800x1470, 0x9b -> 640x1470 and 0xa1 -> 1920x1080; raw IDs 0x64, 0x82,
0x83, 0x92 and 0xa1 have no enum name in RPCS3. The real EBOOT call at
70,487,374 instructions has r3=2 (720p, matching the modeled state ID), r4=
`0x7ffefa10`, r5=`0x7ffefa18`, r6=`0x11d6040`, r7=0 (stub `0xe768ec`, HLE PC
`0x3f010198`, LR `0xa16288`). After it returns, execution continues 69
instructions to 70,487,443 and stops at `cellSysutil`
`cellVideoOutGetResolutionAvailability` (NID `0xa322db75`, stub `0xe7688c`,
HLE PC `0x3f01018c`, LR `0xa16300`; r3=0, r4=2, r5=2, r6=0, r7=0).

**Decision.** Add a minimal `cellVideoOutGetResolution` handler in `ppc.rs`
and dispatch NID `0xe558748d` (`cellSysutil`). Low 32 bits of r3/r4 are
`resolutionId` and the output pointer; high 32 bits and r5-r7 are ignored. A
null pointer returns `ILLEGAL_PARAMETER` `0x8002b222` before any lookup. A
pure lookup table reproduces all 23 RPCS3 `_IntGetResolutionInfo` entries;
on a known ID, if the 4-byte output range is mapped, the handler writes
big-endian `u16 width` then `u16 height` and returns 0. An unknown ID returns
`ILLEGAL_PARAMETER` `0x8002b222` without dereferencing the pointer or writing
guest memory. An unmapped 4-byte output for a known ID fails loudly with
`Error::Execution`. There is no video backend or stored display configuration;
the table is a constant RPCS3-compatible lookup. `imports.rs` marks NID
`0xe558748d` implemented and names next NID `0xa322db75` as `cellSysutil`
`cellVideoOutGetResolutionAvailability` for the next fail-loud error.

**Rejected.** Option 1: implement only ID 2 (720p) and reject other IDs (the
RPCS3 table is a small pure switch; matching it avoids wrong errors for other
documented or hardware-accepted IDs and costs no backend work). Option 2:
fail loudly for an unknown resolution ID (the PS3 API returns
`CELL_VIDEO_OUT_ERROR_ILLEGAL_PARAMETER`, and RPCS3 returns it without
dereferencing the output; an invalid argument value is an API error, not an
unsupported feature). Option 3: return `UNSUPPORTED_DISPLAY_MODE` or another
error for unknown IDs (RPCS3 `_IntGetResolutionInfo` uses
`ILLEGAL_PARAMETER`). Option 4: use host-endian `u16` writes or write fields
separately without a range check (the struct is big-endian and the whole
4-byte range is validated before writing so a cross-page unmapped range fails
loudly without partial writes). Option 5: read a configured resolution ID
from a video backend (no configure handler or backend exists; the modeled
state is fixed at 720p). Option 6: check the pointer mapping before the ID
lookup (RPCS3 does not dereference on lookup failure, so an unknown ID with
an unmapped pointer returns `ILLEGAL_PARAMETER`).

**Risks / limits.** The table is a fixed lookup with no video backend,
configured display mode or availability query. Raw IDs 0x64/0x82/0x83/0x92/
0xa1 are accepted because RPCS3 accepts them even though RPCS3's header has
no enumerant names. `option`/resolution availability and stereo rules are not
modeled; the next real EBOOT import is `cellVideoOutGetResolutionAvailability`
and is only named, not implemented.

**Tests.** Four new `exec::tests` tests:
`hle_cell_video_out_get_resolution_writes_modeled_resolution` (ID 2 with
garbage high r3/r4 bits and ignored r5-r7; exit 0; 4 bytes
`[0x05,0x00,0x02,0xd0]`; trailing 4 sentinel bytes stay `0xaa`),
`hle_cell_video_out_get_resolution_maps_supported_ids` (all 23 RPCS3 table
IDs), `hle_cell_video_out_get_resolution_validates_parameters` (null pointer
-> `ILLEGAL_PARAMETER` even with undefined ID; unknown IDs 0, 3, 0x63, 0x80,
0x9c, 0xffffffff -> `ILLEGAL_PARAMETER`; an unknown ID with unmapped pointer
still returns `ILLEGAL_PARAMETER`; 24 sentinel bytes stay `0x5a`), and
`hle_cell_video_out_get_resolution_unmapped_resolution_fails_loudly` (ID 2
at `0x20000000` and at `0x11ffe`, where 2 bytes are mapped and 2 cross into
unmapped page `0x12000` -> `Error::Execution` naming
`cellVideoOutGetResolution` and "is not mapped"; mapped bytes untouched; exit
code unset). `cargo test --release --locked -p tombox-ps3` passes (225 unit
tests and 4 integration tests). The real EBOOT call at 70,487,374 instructions
returns 0 and writes the resolution; execution continues to 70,487,443
instructions and stops loudly at `cellSysutil`
`cellVideoOutGetResolutionAvailability` (NID `0xa322db75`, stub `0xe7688c`,
HLE PC `0x3f01018c`, LR `0xa16300`; r3=0, r4=2, r5=2, r6=0, r7=0). Docs
updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
`docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/GTA_IV_ANALYSIS.md`,
`docs/PS3_RESEARCH.md` (section 8n), `crates/tombox-ps3/src/boot.rs`
preflight wording, `installer/notice.rtf` and `docs/DEVELOPMENT_LOG.md`.

---

## PS3-ADR-034 — minimal cellSysutil cellVideoOutGetResolutionAvailability

**Date:** 2026-12-20

**Problem.** After `cellVideoOutGetResolution(2, 0x7ffefa10)` returns 0 and
writes the modeled 720p resolution, the real GTA IV EBOOT calls `cellSysutil`
`cellVideoOutGetResolutionAvailability(0, 2, 2, 0)` (NID `0xa322db75`) at
70,487,443 instructions. The title expects a boolean result (0 or 1), not an
error, for a valid output.

**Evidence.** RPCS3 `cellVideoOut.cpp` registers it in
`cellSysutil_VideoOut_init` (`REG_FUNC(cellSysutil,
cellVideoOutGetResolutionAvailability)`) and implements
`cellVideoOutGetResolutionAvailability(u32 videoOut, u32 resolutionId, u32
aspect, u32 option)`. For `CELL_VIDEO_OUT_PRIMARY` it returns 0 when `aspect`
is neither `CELL_VIDEO_OUT_ASPECT_AUTO` (0) nor the configured aspect (modeled
16:9, 2); it returns 1 when `resolutionId` equals the configured resolution
(modeled 720p, 2); if stereo is enabled for 720p it accepts the 3D
frame-packing IDs, otherwise it returns 0. `CELL_VIDEO_OUT_SECONDARY` returns
0 and any other `videoOut` returns `CELL_VIDEO_OUT_ERROR_UNSUPPORTED_VIDEO_OUT`
`0x8002b225`. `option` is unused. ps3ida `fnids.idh` and the psdevwiki VSH
export list map `0xa322db75` to `cellVideoOutGetResolutionAvailability`. The
real EBOOT call has r3=0 (primary), r4=2 (resolutionId 720), r5=2 (aspect
16:9), r6=0 (option), r7=0 (stub `0xe7688c`, HLE PC `0x3f01018c`, LR
`0xa16300`). After it returns 1, execution continues 92 instructions to
70,487,535 and stops at `cellGcmSys` `cellGcmSetFlipMode` (NID `0x4ae8d215`,
stub `0xe7658c`, HLE PC `0x3f01012c`, LR `0xa16464`; r3=2 (VSYNC),
r4=`0x500`, r5=`0x2d0`, r6=`0x19f4ebc`, r7=`0x19f4ec0`).

**Decision.** Add a minimal `cellVideoOutGetResolutionAvailability` handler in
`ppc.rs` and dispatch NID `0xa322db75` (`cellSysutil`). Low 32 bits of r3-r6
are `videoOut`, `resolutionId`, `aspect` and `option`; high 32 bits and r7 are
ignored. For primary `videoOut=0`, r3 is 1 only when `resolutionId == 2` and
`aspect` is 0 (AUTO) or 2 (16:9); all other IDs/aspects give 0. Secondary
`videoOut=1` gives 0. Other `videoOut` returns `UNSUPPORTED_VIDEO_OUT`
`0x8002b225`. `option` is ignored and no guest memory is accessed. The modeled
primary mode stays 720p 16:9 with stereo disabled, so 3D/dualview IDs stay 0.
`imports.rs` marks the NID implemented and names NID `0x4ae8d215` as
`cellGcmSetFlipMode` (`cellGcmSys`) for the next fail-loud error.

**Rejected.** Option 1: return the availability as an error code (RPCS3
returns a boolean through r3 for valid outputs; the EBOOT tests it as a
value). Option 2: return 1 for every 720p aspect (RPCS3 rejects non-AUTO
aspects that differ from the modeled 16:9 aspect). Option 3: enable the 3D
frame-packing IDs (no stereo backend exists; RPCS3 gates them on
`stereo_enabled`). Option 4: return an error for secondary `videoOut=1`
(RPCS3 returns 0: no mode is available). Option 5: validate option or access
guest memory (the API has four scalar arguments and no output pointer; RPCS3
ignores option).

**Risks / limits.** There is no video backend, configured display mode,
stereo output or `cellVideoOutConfigure`; availability is a fixed model of
the primary 720p 16:9 mode. 3D/dualview IDs are never available. The next
real EBOOT import is `cellGcmSetFlipMode` and is only named, not implemented.

**Tests.** Three new `exec::tests` tests:
`hle_cell_video_out_get_resolution_availability_accepts_modeled_primary_mode`
(real EBOOT shape with garbage high r3-r7 bits; option ignored; AUTO aspect
accepted; exit code 1 (r3=1)),
`hle_cell_video_out_get_resolution_availability_rejects_unavailable_modes`
(all 22 other RPCS3 table IDs, undefined IDs 0/3/0xffffffff, bad aspects
1/3/0xffffffff, and secondary output with 720p/1080p/0xffffffff all return 0
through r3), and
`hle_cell_video_out_get_resolution_availability_rejects_unsupported_video_out`
(videoOut 2 and 0xffffffff with unavailable and valid 720p 16:9 arguments
return `0x8002b225`; the test also asserts `imports::nid_name` returns
`cellVideoOutGetResolutionAvailability` and `cellGcmSetFlipMode` for NIDs
`0xa322db75` and `0x4ae8d215`). `cargo test --release --locked -p tombox-ps3`
passes (228 unit
tests and 4 integration tests). The real EBOOT call at 70,487,443 instructions
returns 1; execution continues to 70,487,535 instructions and stops loudly at
`cellGcmSys` `cellGcmSetFlipMode` (NID `0x4ae8d215`, stub `0xe7658c`, HLE PC
`0x3f01012c`, LR `0xa16464`; r3=2, r4=`0x500`, r5=`0x2d0`, r6=`0x19f4ebc`,
r7=`0x19f4ec0`). Docs updated: `README.md`, `CLAUDE.md`,
`docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
`docs/GTA_IV_ANALYSIS.md`, `docs/PS3_RESEARCH.md` (section 8o),
`crates/tombox-ps3/src/boot.rs` preflight wording, `installer/notice.rtf` and
`docs/DEVELOPMENT_LOG.md`.

---

## PS3-ADR-035 — minimal cellGcmSys cellGcmSetFlipMode

**Date:** 2026-12-20

**Problem.** After `cellVideoOutGetResolutionAvailability(0, 2, 2, 0)` returns
1 at 70,487,443 instructions, the real GTA IV EBOOT calls `cellGcmSys`
`cellGcmSetFlipMode(2)` (NID `0x4ae8d215`) at 70,487,535 instructions. The
call must succeed without a full RSX renderer.

**Evidence.** RPCS3 `cellGcmSys.cpp` registers
`REG_FUNC(cellGcmSys, cellGcmSetFlipMode)` and implements `void
cellGcmSetFlipMode(u32 mode)`; ps3ida `fnids.idh` and the psdevwiki export
list map NID `0x4ae8d215` to `cellGcmSetFlipMode`. RPCS3 stores
`requested_vsync = (mode == CELL_GCM_DISPLAY_VSYNC)` on the current RSX
renderer; `gcm_enums.h` defines `CELL_GCM_DISPLAY_VSYNC = 2`. There is no GCM
init check, error return or guest memory access. The real EBOOT call has
r3=2 (VSYNC), r4=`0x500`, r5=`0x2d0`, r6=`0x19f4ebc`, r7=`0x19f4ec0` (stub
`0xe7658c`, HLE PC `0x3f01012c`, LR `0xa16464`). After the call returns
void, execution continues 28,889 instructions to 70,516,424 and stops at
`cellGcmSys` `cellGcmSetDisplayBuffer` (NID `0xa53d12ae`, stub `0xe7660c`,
HLE PC `0x3f01013c`, LR `0xa1667c`; r3=0 id, r4=`0x400000` offset,
r5=`0x1400` pitch, r6=`0x500` width, r7=`0x2d0` height). ps3ida `fnids.idh`
maps NID `0xa53d12ae` to `cellGcmSetDisplayBuffer`, and RPCS3 registers
`REG_FUNC(cellGcmSys, cellGcmSetDisplayBuffer)` with signature `error_code
cellGcmSetDisplayBuffer(u8 id, u32 offset, u32 pitch, u32 width, u32
height)`; the register values match those arguments.

**Decision.** Add `hle_cell_gcm_set_flip_mode` in `ppc.rs`, a dispatch arm for
NID `0x4ae8d215`, and a `Ppc64::requested_vsync` boolean, initialized false
and independent of GCM initialization. Only the low 32 bits of r3 are mode;
the high 32 bits are ignored. The handler stores `requested_vsync = (mode ==
2)`, clearing it for every other mode. It leaves all 64 bits of r3 unchanged,
checks no GCM init, returns no error, accesses no guest memory, and no RSX
backend consumes the boolean yet. `imports.rs` marks the NID implemented and
names NID `0xa53d12ae` as `cellGcmSetDisplayBuffer` for the next fail-loud
error (not implemented).

**Rejected.** Option 1: reject non-VSYNC modes with an error (RPCS3 returns
void and simply clears `requested_vsync` for other modes). Option 2: require
GCM init or read/write GCM state (RPCS3 updates the renderer global, which
exists before GCM init, and the call takes only a scalar mode). Option 3:
treat any nonzero mode as VSYNC (RPCS3 accepts only mode 2; modes 1 and 3
clear `requested_vsync`). Option 4: implement an RSX flip or vblank backend
(no RSX backend exists; the minimal model records only the boolean). Option
5: implement `cellGcmSetDisplayBuffer` in this change (out of scope; only
name the next blocker).

**Risks / limits.** `requested_vsync` is stored but not consumed; there is no
RSX renderer, flip, display buffer or vsync backend. Next real EBOOT import
is `cellGcmSetDisplayBuffer`, only named, not implemented.

**Tests.** New `exec::tests` test
`hle_cell_gcm_set_flip_mode_tracks_requested_vsync`: asserts
`imports::nid_name` returns `cellGcmSetFlipMode` for NID `0x4ae8d215` and
`cellGcmSetDisplayBuffer` for NID `0xa53d12ae`; mode 2 in the low 32 bits with
garbage high bits sets `requested_vsync` before GCM init, leaves all 64 bits
of r3 unchanged (saved to guest memory before exit), and creates no GCM or
synthetic GCM memory state; modes 0, 1, 3 and 0xffffffff each clear a prior
VSYNC request in the same run; and mode 2 after `cellGcmInit2_xB70B4AD3`
leaves `CellGcmState` equal to an init-only run. `cargo test --release
--locked -p tombox-ps3` passes (229 unit tests and 4 integration tests). The
real EBOOT call at 70,487,535 instructions returns void and records
`requested_vsync=true`; execution continues to 70,516,424 instructions and
stops loudly at `cellGcmSys` `cellGcmSetDisplayBuffer` (NID `0xa53d12ae`,
stub `0xe7660c`, HLE PC `0x3f01013c`, LR `0xa1667c`; r3=0, r4=`0x400000`,
r5=`0x1400`, r6=`0x500`, r7=`0x2d0`). Docs updated: `README.md`, `CLAUDE.md`,
`docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
`docs/GTA_IV_ANALYSIS.md`, `docs/PS3_RESEARCH.md` (section 8p),
`crates/tombox-ps3/src/boot.rs` preflight wording, `installer/notice.rtf` and
`docs/DEVELOPMENT_LOG.md`.

---

## PS3-ADR-036 — minimal cellGcmSys cellGcmSetDisplayBuffer

**Date:** 2026-12-20

**Problem.** After `cellGcmSetFlipMode(2)` records `requested_vsync=true` at
70,487,535 instructions, the real GTA IV EBOOT calls `cellGcmSys`
`cellGcmSetDisplayBuffer(0, 0x400000, 0x1400, 0x500, 0x2d0)` (NID `0xa53d12ae`)
at 70,516,424 instructions. The call must succeed without an RSX display array
or renderer.

**Evidence.** RPCS3 `cellGcmSys.cpp` registers
`REG_FUNC(cellGcmSys, cellGcmSetDisplayBuffer)` and implements `error_code
cellGcmSetDisplayBuffer(u8 id, u32 offset, u32 pitch, u32 width, u32 height)`;
ps3ida `fnids.idh` maps NID `0xa53d12ae` to `cellGcmSetDisplayBuffer`. RPCS3
checks `id > 7` first and returns `CELL_GCM_ERROR_FAILURE` `0x802100ff`;
otherwise it stores offset/pitch/width/height in display buffer `id`, sets
`display_buffers_count = max(display_buffers_count, id + 1)`, and returns 0.
It does not validate the fields, and only the low 8 bits of r3 and low 32 bits
of r4-r7 are used. The real EBOOT call has stub `0xe7660c`, HLE PC
`0x3f01013c`, LR `0xa1667c`; r3=0 id, r4=`0x400000` offset, r5=`0x1400`
pitch, r6=`0x500` width, r7=`0x2d0` height. Execution continues 87
instructions to 70,516,511 and stops at `cellSysutil` `cellVideoOutConfigure`
(NID `0x0bae8772`, stub `0xe7676c`, HLE PC `0x3f010168`, LR `0xa16718`; r3=0
videoOut, r4=`0x7ffefa28` configuration pointer, r5=0 option, r6=1
waitForEvent, r7=`0x2d0`). ps3ida `fnids.idh` maps NID `0x0bae8772` to
`cellVideoOutConfigure`, and RPCS3 `cellVideoOut.cpp` implements `error_code
cellVideoOutConfigure(u32 videoOut, vm::ptr<CellVideoOutConfiguration> config,
vm::ptr<CellVideoOutOption> option, u32 waitForEvent)`.

**Decision.** Add `CELL_GCM_MAX_DISPLAY_BUFFERS = 8`,
`CellGcmDisplayInfo { offset, pitch, width, height }`, and
`CellGcmState.display_buffers` (eight zeroed slots) /
`display_buffers_count` (0 at init) in `ppc.rs`; add
`hle_cell_gcm_set_display_buffer` and a dispatch arm for NID `0xa53d12ae`.
The handler takes the low 8 bits of r3 as `id` and the low 32 bits of r4-r7
as offset/pitch/width/height, ignoring high bits. It checks `id > 7` first and
returns `0x802100ff` in r3, even before init, without changing state; a valid
call before init fails loudly with `Error::Execution` ("GCM is not
initialized") because RPCS3 writes an eight-entry `gcm_buffers` guest array
allocated by init. After init it overwrites slot `id`, raises
`display_buffers_count` to at least `id + 1` (never lowers it), and returns 0
in r3. `imports.rs` marks the NID implemented and names NID `0x0bae8772` as
`cellVideoOutConfigure` for the next fail-loud error (not implemented).

**Rejected.** Option 1: validate offset/pitch/width/height or reject zero
values (RPCS3 does not validate these fields). Option 2: allocate or write a
guest display-info array (no RSX consumer or guest array layout exists yet;
the minimal model keeps internal state only). Option 3: make a valid call
before init succeed (RPCS3 writes the init-allocated guest array; fail loud
instead of inventing a guest address). Option 4: check init before `id > 7`
(RPCS3 returns `0x802100ff` for an invalid id in all states). Option 5:
implement an RSX display buffer consumer or `cellVideoOutConfigure` in this
change (out of scope; only name the next blocker).

**Risks / limits.** Display buffers are stored in internal state and not
visible to the guest or any RSX backend; no flip, display, pitch/offset
validation or renderer exists. The next real EBOOT import is
`cellVideoOutConfigure`, only named, not implemented.

**Tests.** Two new `exec::tests` tests:
`hle_cell_gcm_set_display_buffer_records_slots_and_count` (asserts NID names
for `cellGcmSetDisplayBuffer` and `cellVideoOutConfigure`; after init records
ids 0, 3, 7, 1 and overwrites 3 with garbage high r3-r7 bits; all calls return
0; count reaches 8 and stays 8 after the later id 1 and overwritten id 3
calls; untouched slots 2, 4, 5 and 6 stay zero) and
`hle_cell_gcm_set_display_buffer_validates_id_and_requires_init` (`id > 7`
returns `0x802100ff` before init without creating GCM or synthetic memory; a
valid call before init fails loudly with "GCM is not initialized"; after init
ids 8 and 0xff return `0x802100ff` without changing slots or count; a later
invalid call leaves an earlier valid slot 0 and count 1 intact). `cargo test
--release --locked -p tombox-ps3` passes (231 unit tests and 4 integration
tests). Real EBOOT: the call at 70,516,424 instructions returns 0 and records
display buffer 0; execution continues 87 instructions to 70,516,511 and stops
loudly at `cellSysutil` `cellVideoOutConfigure` (NID `0x0bae8772`, stub
`0xe7676c`, HLE PC `0x3f010168`, LR `0xa16718`; r3=0, r4=`0x7ffefa28`, r5=0,
r6=1, r7=`0x2d0`). Docs updated: `README.md`, `CLAUDE.md`,
`docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
`docs/GTA_IV_ANALYSIS.md`, `docs/PS3_RESEARCH.md` (section 8q),
`crates/tombox-ps3/src/boot.rs` preflight wording, `installer/notice.rtf` and
`docs/DEVELOPMENT_LOG.md`.

---

## PS3-ADR-037 — minimal cellSysutil cellVideoOutConfigure

**Date:** 2026-12-20

**Problem.** After `cellGcmSetDisplayBuffer` records display buffer 0 at
70,516,424 instructions, the real GTA IV EBOOT calls `cellSysutil`
`cellVideoOutConfigure(0, 0x7ffefa28, 0, 1)` (NID `0x0bae8772`) at 70,516,511
instructions. The call must succeed without a video backend or event queue.

**Evidence.** ps3ida `fnids.idh` maps NID `0x0bae8772` to
`cellVideoOutConfigure`; RPCS3 `cellVideoOut.cpp` implements `error_code
cellVideoOutConfigure(u32 videoOut, vm::ptr<CellVideoOutConfiguration> config,
vm::ptr<CellVideoOutOption> option, u32 waitForEvent)`. The 16-byte big-endian
config has resolutionId at byte 0, format at byte 1, aspect at byte 2 and
pitch (u32) at bytes 12..16. RPCS3 uses the low 32 bits of r3-r6, checks null
config -> `ILLEGAL_PARAMETER` `0x8002b222`, `pitch == 0` ->
`PARAMETER_OUT_OF_RANGE` `0x8002b223`, resolutionId `0x92`/`0xa1` ->
`ILLEGAL_CONFIGURATION` `0x8002b221`, and unknown or >= `0x81` with stereo
disabled -> `UNSUPPORTED_DISPLAY_MODE` `0x8002b226`. It does not validate
`videoOut`, `option`, `waitForEvent`, format or aspect and never dereferences
`option`. On success it records resolutionId/format/pitch, resolves aspect
(4:3 stays 4:3; AUTO 0 or unknown becomes modeled 16:9 2), sets
`requested_vsync = true` and returns 0. The real EBOOT call has stub
`0xe7676c`, HLE PC `0x3f010168`, LR `0xa16718`; r3=0 videoOut, r4=`0x7ffefa28`
config pointer, r5=0 option, r6=1 waitForEvent, r7=`0x2d0`. After this change
execution continues 59,471 instructions to 70,575,982 and stops at
`cellGcmSys` `cellGcmAddressToOffset` (NID `0x21ac3697`, stub `0xe7652c`, HLE
PC `0x3f010120`, LR `0xa0a358`; r3=`0xc0b08000`, r4=`0x40087604`,
r5=`0x40087980`, r6=`0x40087980`, r7=`0x40087940`). ps3ida `fnids.idh`, sp00nznet
flow `imports.json` and RPCS3 `REG_FUNC(cellGcmSys, cellGcmAddressToOffset)` map
that NID to `cellGcmAddressToOffset`, which resolves RSX local offsets and
EA/IO page offsets and returns 0 or `CELL_GCM_ERROR_FAILURE` `0x802100ff`.

**Decision.** Add `CELL_VIDEO_OUT_CONFIGURATION_SIZE = 16`,
`CELL_VIDEO_OUT_ASPECT_4_3 = 1`, `ILLEGAL_CONFIGURATION`,
`UNSUPPORTED_DISPLAY_MODE`, `CellVideoOutConfig { resolution_id, format,
aspect, pitch }`, `Ppc64.video_out_config: Option<CellVideoOutConfig>`,
`hle_cell_video_out_configure` and a dispatch arm for NID `0x0bae8772`.
The handler checks in the RPCS3 order, records the config and sets
`requested_vsync = true` on success, and returns 0. A non-null 16-byte config
range that is not mapped fails loudly with `Error::Execution`; a null config
returns `ILLEGAL_PARAMETER` without touching guest memory.
`cellVideoOutGetState` reports the recorded resolutionId and resolved aspect
for primary device 0, defaulting to 720p (2)/16:9 (2) before the first
successful configure. `imports.rs` marks the NID implemented and names the
next fail-loud blocker `cellGcmSys` NID `0x21ac3697` as `cellGcmAddressToOffset`
(not implemented).

**Rejected.** Option 1: implement an actual video mode change or output
backend (no RSX backend exists; the minimal model records state only). Option
2: validate `videoOut`, format, aspect, option or waitForEvent (RPCS3 does not
validate them and `option` is never dereferenced). Option 3: return
`ILLEGAL_PARAMETER` for an unmapped config (RPCS3 dereferences the pointer;
this project fails loud instead). Option 4: implement `cellGcmAddressToOffset`
in this change (out of scope; only name the next blocker). Option 5: keep the
fixed 720p/16:9 state in `cellVideoOutGetState` (RPCS3 exposes the configured
mode; the model now reports the recorded resolutionId/aspect).

**Risks / limits.** `video_out_config` is internal state only; no guest sees
the raw config and no RSX device consumes it. Resolution validation covers the
RPCS3 table subset and treats stereo as disabled; all >= 0x81 resolution IDs
with stereo disabled fail. `requested_vsync` is still an unconsumed boolean.
`cellGcmAddressToOffset` is only named; its translation is not implemented.

**Tests.** Four new `exec::tests` tests:
`hle_cell_video_out_configure_records_config_and_updates_state` (asserts NID
names for `cellVideoOutConfigure` and `cellGcmAddressToOffset`, low-32-bit arg
handling with garbage high bits, ignored videoOut/option/waitForEvent,
recording + resolved aspect + requested_vsync + updated `cellVideoOutGetState`
state), `hle_cell_video_out_configure_accepts_normal_modes_and_resolves_aspects`
(RPCS3 normal resolution IDs and 4:3/AUTO/16:9/unknown aspect resolution),
`hle_cell_video_out_configure_validates_config_order_and_state` (null config,
pitch-before-other-checks order, 0x92/0xa1, unknown IDs, >= 0x81 IDs and state
unchanged on errors) and
`hle_cell_video_out_configure_unmapped_config_fails_loudly` (unmapped and
cross-page 16-byte config pointers fail loudly without changing mapped bytes
or state). `cargo test --release --locked -p tombox-ps3` passes (235 unit
tests and 4 integration tests). Real EBOOT: the call at 70,516,511
instructions no longer blocks; execution continues 59,471 instructions to
70,575,982 and stops loudly at `cellGcmSys` `cellGcmAddressToOffset` (NID
`0x21ac3697`, stub `0xe7652c`, HLE PC `0x3f010120`, LR `0xa0a358`;
r3=`0xc0b08000` address, r4=`0x40087604` offset pointer, r5=`0x40087980`,
r6=`0x40087980`, r7=`0x40087940`, r8=`0x40087940`, r9=`0x40087600`,
r10=`0x40087980`, r11=`0x40087600`, r12=`0x3f000240`, r29=`0x400000`). Docs
updated: `README.md`, `CLAUDE.md`, `docs/COMPATIBILITY.md`,
`docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`, `docs/GTA_IV_ANALYSIS.md`,
`docs/PS3_RESEARCH.md` (section 8r), `crates/tombox-ps3/src/boot.rs` preflight
wording, `installer/notice.rtf` and `docs/DEVELOPMENT_LOG.md`.

---

## PS3-ADR-038 - minimal cellGcmSys cellGcmAddressToOffset

**Date:** 2026-12-20

**Problem.** After `cellSysutil` `cellVideoOutConfigure` is accepted at
70,516,511 instructions, the real GTA IV EBOOT calls `cellGcmSys`
`cellGcmAddressToOffset(0xc0b08000, 0x40087604)` (NID `0x21ac3697`) at
70,575,982 instructions. The call must translate the local-memory address to
RSX offset `0x00b08000` and return 0 without an RSX backend or IO space.

**Evidence.** ps3ida `fnids.idh`, sp00nznet flow `imports.json` and RPCS3
`REG_FUNC(cellGcmSys, cellGcmAddressToOffset)` name NID `0x21ac3697`.
RPCS3 `cellGcmSys.cpp` implements `error_code cellGcmAddressToOffset(u32
address, vm::ptr<u32> offset)`. Its local test is `address - local_addr <
local_size` with 32-bit wrapping arithmetic; otherwise it reads the 1 MiB EA
page `address >> 20` from the `offsetTable.ioAddress` table (0xC00 entries,
`0xffff` = unmapped), takes `io_page << 20`, and accepts `(io_page << 20) |
(address & 0xfffff)` only when that IO offset is below `main_mem_size`
(modeled here as 256 MiB `0x10000000`). Any other case returns
`CELL_GCM_ERROR_FAILURE` `0x802100ff` before touching `*offset`. On success it
writes the big-endian u32 result to `*offset` and returns 0. In RPCS3 the
offset table is null before GCM init, so this project fails loudly instead of
dereferencing it. The real EBOOT call has stub `0xe7652c`, HLE PC `0x3f010120`,
LR `0xa0a358`; r3=`0xc0b08000` address, r4=`0x40087604` offset pointer,
r5=`0x40087980`, r6=`0x40087980`, r7=`0x40087940`, r8=`0x40087940`,
r9=`0x40087600`, r10=`0x40087980`, r11=`0x40087600`, r12=`0x3f000240`,
r29=`0x400000`. `0xc0b08000 - 0xc0000000 = 0x00b08000`, below local size
`0x0f200000`, so it resolves in local memory. After this change execution
continues 63,534 instructions to 70,639,516 and stops at `cellSpurs` NID
`0x68aaeba9` (`cellSpursJobGuardInitialize`, stub `0xe76e8c`, HLE PC
`0x3f01024c`, LR `0xa0a774`; r3=`0x40087a00`, r4=`0x4008c080`, r5=1, r6=0,
r7=1, r8=4, r9=`0x7ffef950`, r10=5, r11=5, r12=`0x3f000498`, r29=0).
ps3ida and RPCS3 `cellSpurs.cpp` map that NID to `cellSpursJobGuardInitialize`.

**Decision.** Add `hle_cell_gcm_address_to_offset` and a dispatch arm for
`cellGcmSys` NID `0x21ac3697`. Use the low 32 bits of r3 and r4 as address and
output pointer and ignore high bits. Before init fail loudly with
`Error::Execution("HLE cellGcmSys cellGcmAddressToOffset: GCM is not
initialized")`. Compute `address.wrapping_sub(local_address)` and use it when
it is below `local_size`; otherwise index `ea_to_io` by `address >> 20` (an
index >= 0xC00, an unmapped `0xffff` sentinel, or `io_page << 20 >=
0x10000000` yields `CELL_GCM_ERROR_FAILURE`). Failures write
`CELL_GCM_ERROR_FAILURE` to r3 and return before any output-pointer check,
leaving `*offset` untouched. On success reject a null or unmapped 4-byte
output range loudly with `Error::Execution`, write the big-endian u32 offset
with `write_u32`, return 0 in r3, and leave an unconsumed synthetic offset
table because no RSX IO space exists. `imports.rs` marks NID `0x21ac3697`
implemented and promotes the next blocker to
`pub const NID_CELL_SPURS_JOB_GUARD_INITIALIZE: u32 = 0x68aa_eba9`, naming it
`cellSpursJobGuardInitialize` in `nid_name` (no handler).

**Rejected.** Option 1: model an RSX IO space or command stream (no RSX
backend exists; only the recorded EA/IO table is read). Option 2: validate the
output pointer before address translation (RPCS3 writes `*offset` only after
translation succeeds; failures must return `0x802100ff` even for a null or
unmapped pointer). Option 3: require 4-byte alignment of `offset` (RPCS3 does
not check alignment; this model adds only null and 4-byte mapped-range checks
on success). Option 4: return 0 or a zero offset before GCM init (no offset
table exists; every other GCM getter fails loudly before init here). Option 5:
implement `cellSpursJobGuardInitialize` in this change (out of scope; only name
the next blocker).

**Risks / limits.** The offset table is synthetic and driven only by the
recorded `cellGcmMapEaIoAddress` page entries; no guest-visible offset table,
RSX IO space, reverse translation (`cellGcmIoOffsetToAddress`) or unmap exists.
The main-memory bound is the modeled 256 MiB constant, not a queried device
size. The output-pointer check happens only on the success path. The real
EBOOT now stops at `cellSpursJobGuardInitialize`; it does not proceed past
that import.

**Tests.** Five new `exec::tests` tests:
`hle_cell_gcm_address_to_offset_maps_local_and_main_memory` (NID names for
`cellGcmAddressToOffset` and next blocker `cellSpursJobGuardInitialize`,
high-bit masking, local wrapping translation, EA-to-IO lookup including the
recorded 208 MiB mapping), `hle_cell_gcm_address_to_offset_rejects_unmapped_addresses_before_output_checks`
(unmapped sentinel and EA pages outside the table return
`CELL_GCM_ERROR_FAILURE` before null/unmapped output-pointer checks and leave
`*offset` untouched), `hle_cell_gcm_address_to_offset_success_validates_output_pointer`
(null and unmapped output ranges fail loudly on the success path),
`hle_cell_gcm_address_to_offset_before_init_fails_loudly` and
`hle_cell_gcm_address_to_offset_enforces_io_page_limit` (`io_page` `0xff`
succeeds, `0x100` fails). `cargo test --release --locked -p tombox-ps3` passes
(240 unit tests and 4 integration tests). Real EBOOT: the call at 70,575,982
instructions is accepted (writes `0x00b08000` to `0x40087604`, returns 0);
execution continues 63,534 instructions to 70,639,516 and stops loudly at
`cellSpurs` `cellSpursJobGuardInitialize` (NID `0x68aaeba9`, stub `0xe76e8c`,
HLE PC `0x3f01024c`, LR `0xa0a774`). Docs updated: `README.md`, `CLAUDE.md`,
`docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
`docs/GTA_IV_ANALYSIS.md`, `docs/PS3_RESEARCH.md` (section 8s),
`crates/tombox-ps3/src/boot.rs` preflight wording, `installer/notice.rtf` and
`docs/DEVELOPMENT_LOG.md`.

---

## PS3-ADR-039 - minimal cellSpurs cellSpursJobGuardInitialize

**Date:** 2026-12-20

**Problem.** After `cellGcmSys` `cellGcmAddressToOffset` is accepted at
70,575,982 instructions, the real GTA IV EBOOT continues 63,534 instructions to
70,639,516 and calls `cellSpursJobGuardInitialize(0x40087a00, 0x4008c080, 1, 0,
1)` (NID `0x68aaeba9`, stub `0xe76e8c`, HLE PC `0x3f01024c`, LR `0xa0a774`;
r3=`0x40087a00` job chain pointer, r4=`0x4008c080` job guard pointer, r5=1
notifyCount, r6=0 requestSpuCount, r7=1 autoReset, r8=4, r9=`0x7ffef950`,
r10=5, r11=5, r12=`0x3f000498`, r29=0). The call must validate the job chain
and initialize the 0x80-byte job guard and return 0 without running job chains
or guards.

**Evidence.** ps3ida `fnids.idh` and RPCS3 `cellSpurs.cpp` map NID `0x68aaeba9`
to `cellSpurs` `cellSpursJobGuardInitialize`. RPCS3 implements `error_code
cellSpursJobGuardInitialize(vm::ptr<CellSpursJobChain> jobChain,
vm::ptr<CellSpursJobGuard> jobGuard, u32 notifyCount, u8 requestSpuCount, u8
autoReset)`: null jobChain or jobGuard returns
`CELL_SPURS_JOB_ERROR_NULL_POINTER` `0x80410a11`; either pointer not 128-byte
aligned (both structs are `alignas(128)` in `cellSpurs.h`) returns
`CELL_SPURS_JOB_ERROR_ALIGN` `0x80410a10`; `jobChain->workloadId >=
CELL_SPURS_MAX_WORKLOAD2` (32) returns `CELL_SPURS_JOB_ERROR_INVAL`
`0x80410a02`; otherwise it zeroes the job guard and writes `ncount0` at +0x00
and `ncount1` at +0x04 = notifyCount, `jobChain` at +0x08,
`requestSpuCount` at +0x10, `autoReset` at +0x20 and `zero` at +0x30 = 0.
The `cellSpurs.h` comment places `jobChain` at 0x0C, but the field order puts
it at +0x08 after the two counters and before `unk0` at +0x0C. `workloadId`
is at +0x74 in the 0x110-byte job chain. The real EBOOT call at 70,639,516
succeeds and execution continues 17 instructions to 70,639,533 where it stops
at `cellSpurs` NID `0x00af2519` (`cellSpursJobGuardReset`, stub `0xe76d2c`,
HLE PC `0x3f010220`, LR `0xa0a72c`; r3=`0x4008c080` job guard pointer,
r4=`0x4008c080`, r5=0, r6=0, r7=1, r8=4, r9=`0x7ffef950`, r10=5, r11=5,
r12=`0x3f000440`, r29=0; exit 1).

**Decision.** Add `hle_cell_spurs_job_guard_initialize`, constants
`CELL_SPURS_JOB_GUARD_SIZE = 0x80` and `CELL_SPURS_MAX_WORKLOAD2 = 32`, and a
dispatch arm for `cellSpurs` NID `0x68aaeba9`. Use the low 32 bits of r3-r5 as
jobChain, jobGuard and notifyCount and the low 8 bits of r6/r7 as
requestSpuCount and autoReset, ignoring high bits. Validate in this order:
null jobChain or jobGuard -> `CELL_SPURS_JOB_ERROR_NULL_POINTER`; either
pointer not 128-byte aligned -> `CELL_SPURS_JOB_ERROR_ALIGN`; require a mapped
0x110-byte job chain (else loud `Error::Execution` naming the job chain), read
`workloadId` at +0x74 and return `CELL_SPURS_JOB_ERROR_INVAL` when `>= 32`
before touching the guard; require a mapped 0x80-byte job guard (else loud
`Error::Execution` naming the job guard). On success zero the 0x80-byte guard,
write the six fields at +0x00/+0x04/+0x08/+0x10/+0x20/+0x30 and return 0 in
r3. Leave the guard untouched on every error. Do not model job execution.
`imports.rs` marks NID `0x68aaeba9` implemented and promotes the next blocker
to `pub const NID_CELL_SPURS_JOB_GUARD_RESET: u32 = 0x00af_2519`, naming it
`cellSpursJobGuardReset` in `nid_name` (no handler).

**Rejected.** Option 1: model job-chain execution, SPU job scheduling or guard
notifications (no job runtime exists and the real call only initializes the
structure). Option 2: write `jobChain` at +0x0C from the header comment
(RPCS3's actual field layout and the real call use +0x08). Option 3: validate
alignment before null (RPCS3 returns `NULL_POINTER` for a null pointer first).
Option 4: check the guard mapping before reading `workloadId` (RPCS3 checks
`workloadId` before touching the guard, so an invalid workloadId with an
unmapped guard returns `INVAL`; this model keeps that order). Option 5:
validate and write the guard field-by-field before mapping checks (would leak
partial writes on errors; all validation happens first). Option 6: implement
`cellSpursJobGuardReset` in this change (out of scope; only name the next
blocker).

**Risks / limits.** The job guard is plain guest memory with no consumer; no
SPU job runs are scheduled and no guard notification/reset behavior exists.
The 0x110-byte job chain and 0x80-byte job guard sizes and field offsets are
modeled from RPCS3, not from runtime type information. The guard is not
validated for pre-existing contents beyond being mapped. The real EBOOT now
stops at `cellSpursJobGuardReset`; it does not proceed past that import.

**Tests.** Three new `exec::tests` tests:
`hle_cell_spurs_job_guard_initialize_records_guard_fields` (asserts NID names
for `cellSpursJobGuardInitialize` and next blocker `cellSpursJobGuardReset`,
high-bit masking of r3-r7, u8 truncation of r6/r7, full 0x80-byte guard
zeroing and field values, canary after the guard, workloadId 0x1f accepted),
`hle_cell_spurs_job_guard_initialize_validates_order_and_state` (null
jobChain/jobGuard, null before alignment, misaligned chain/guard, workloadId
32 and 0xffffffff, unmapped guard with workloadId 32 still returns INVAL, and
the guard stays unchanged on every error) and
`hle_cell_spurs_job_guard_initialize_unmapped_pointers_fail_loudly` (unmapped
and cross-page job chain, and unmapped job guard with mapped chain and valid
workloadId fail loudly without changing mapped state). `cargo test --release
--locked -p tombox-ps3` passes (243 unit tests and 4 integration tests). Real
EBOOT: `cellSpursJobGuardInitialize(0x40087a00, 0x4008c080, 1, 0, 1)` at
70,639,516 instructions is accepted (returns 0); execution continues 17
instructions to 70,639,533 and stops loudly at `cellSpurs`
`cellSpursJobGuardReset` (NID `0x00af2519`, stub `0xe76d2c`, HLE PC
`0x3f010220`, LR `0xa0a72c`). Docs updated: `README.md`, `CLAUDE.md`,
`docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
`docs/GTA_IV_ANALYSIS.md`, `docs/PS3_RESEARCH.md` (section 8t),
`crates/tombox-ps3/src/boot.rs` preflight wording, `installer/notice.rtf`,
`docs/DEVELOPMENT_LOG.md` and `AI_README.md`.

## PS3-ADR-040 - minimal cellSpurs cellSpursJobGuardReset

**Date:** 2026-12-20

**Problem.** After `cellSpursJobGuardInitialize` is accepted at 70,639,516
instructions, the real GTA IV EBOOT continues 17 instructions to 70,639,533
and calls `cellSpursJobGuardReset(0x4008c080)` (NID `0x00af2519`, stub
`0xe76d2c`, HLE PC `0x3f010220`, LR `0xa0a72c`; r3=`0x4008c080` job guard
pointer, r4=`0x4008c080`, r5=0, r6=0, r7=1, r8=4, r9=`0x7ffef950`, r10=5,
r11=5, r12=`0x3f000440`, r29=0). The call must validate the 128-byte-aligned
0x80-byte job guard, restore `ncount0` from `ncount1` and return 0 without
running a job chain or waking SPUs.

**Evidence.** RPCS3 `cellSpurs.cpp` implements
`error_code cellSpursJobGuardReset(vm::ptr<CellSpursJobGuard> jobGuard)`:
`CellSpursJobGuard` is `alignas(128)` and 0x80 bytes; null returns
`CELL_SPURS_JOB_ERROR_NULL_POINTER` `0x80410a11` first; a pointer not 128-byte
aligned returns `CELL_SPURS_JOB_ERROR_ALIGN` `0x80410a10`; otherwise
`vm::light_op` sets `ncount0` (`atomic_be_t<u32>` at +0x00) from `ncount1`
(`be_t<u32>` at +0x04) and returns `CELL_OK` (0). All other guard bytes stay
unchanged.

**Decision.** Add `hle_cell_spurs_job_guard_reset`, a dispatch arm for
`cellSpurs` NID `0x00af2519` after the Initialize arm, using the existing
`CELL_SPURS_JOB_GUARD_SIZE = 0x80`. Use the low 32 bits of r3 as jobGuard,
ignoring high bits. Validate in order: null ->
`CELL_SPURS_JOB_ERROR_NULL_POINTER`; not 128-byte aligned ->
`CELL_SPURS_JOB_ERROR_ALIGN`; require the mapped 0x80-byte job guard (else
loud `Error::Execution` naming `cellSpursJobGuardReset` and the pointer); copy
the big-endian `ncount1` u32 to `ncount0` and return 0 in r3. Leave every
other byte and all error paths untouched. Promote the next blocker to
`pub const NID_CELL_SPURS_RUN_JOB_CHAIN: u32 = 0xf317_31bb`, replacing the
hardcoded name in `nid_name` (named only, no handler). `imports.rs` marks
`0x00af2519` implemented.

**Rejected.** Option 1: implement `cellSpursRunJobChain` or a job
scheduler/wakeup path (out of scope; name next blocker only). Option 2:
validate alignment before null (RPCS3 checks null first). Option 3: clear/zero
the whole guard or reset `ncount1` (RPCS3 updates only `ncount0`). Option 4:
validate mapping before alignment (RPCS3 returns ALIGN for a misaligned
pointer without dereferencing it). Option 5: model a lock or atomic
reservation (`vm::light_op` is a single big-endian store; no concurrency
exists).

**Risks / limits.** The job guard and job chain are plain guest memory with no
consumer; no SPU job runs, job-chain execution, workload signaling or wakeup
exists. The 0x80-byte guard layout and offsets are modeled from RPCS3, not
runtime type information. The current real EBOOT now stops at
`cellSpursRunJobChain`; it does not proceed past that import.

**Tests.** Three new `exec::tests` tests:
`hle_cell_spurs_job_guard_reset_copies_ncount1_to_ncount0` (NID names for
Reset and next blocker `cellSpursRunJobChain`, high-bit masking, 64-bit r3
return 0, pattern-filled guard proving only `ncount0` changes to `ncount1`,
canary preserved and zero-copy case),
`hle_cell_spurs_job_guard_reset_validates_order_and_state` (null, high-bit
zero treated as null, misaligned +4/+0x40, misaligned unmapped pointer
`0x3000_0004` returns ALIGN before mapping, success, guard contents unchanged
on every error) and
`hle_cell_spurs_job_guard_reset_unmapped_pointer_fails_loudly` (`0x3000_0000`
and `0xffff_ff80` fail loudly with `Error::Execution` containing the import
and pointer, mapped guard unchanged).
`cargo test --release --locked -p tombox-ps3` passes (246 unit tests and 4
integration tests). Real EBOOT: `cellSpursJobGuardReset(0x4008c080)` at
70,639,533 instructions is accepted (returns 0); execution continues 680
instructions to 70,640,213 and stops loudly at `cellSpurs`
`cellSpursRunJobChain` (NID `0xf31731bb`, stub `0xe7710c`, HLE PC
`0x3f01029c`, LR `0xa0a6b0`; r3=`0x40087a00` job chain pointer,
r4=`0x4008c800`, r5=0, r6=0, r7=1, r8=4, r9=`0x10`, r10=5, r11=5,
r12=`0x3f000538`, r29=`0x780`). Docs updated: `README.md`, `CLAUDE.md`,
`docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
`docs/GTA_IV_ANALYSIS.md`, `docs/PS3_RESEARCH.md` (section 8u),
`crates/tombox-ps3/src/boot.rs` preflight wording, `installer/notice.rtf`,
`docs/DEVELOPMENT_LOG.md` and `AI_README.md`.

## PS3-ADR-041 - minimal cellSpurs cellSpursRunJobChain

**Date:** 2026-12-20

**Problem.** After `cellSpursJobGuardReset` is accepted at 70,639,533
instructions, the real GTA IV EBOOT continues 680 instructions to 70,640,213
and calls `cellSpursRunJobChain(0x40087a00)` (NID `0xf31731bb`, stub
`0xe7710c`, HLE PC `0x3f01029c`, LR `0xa0a6b0`; r3=`0x40087a00` job chain
pointer, r4=`0x4008c800`, r5=0, r6=0, r7=1, r8=4, r9=`0x10`, r10=5, r11=5,
r12=`0x3f000538`, r29=`0x780`). The call must validate the job chain, send
the workload signal and wake up the SPURS, returning 0 without scheduling an
SPU job or handler thread.

**Evidence.** RPCS3 `cellSpurs.cpp` `error_code
cellSpursRunJobChain(vm::ptr<CellSpursJobChain> jobChain)`: null returns
`CELL_SPURS_JOB_ERROR_NULL_POINTER` `0x80410a11`; not 128-byte aligned
returns `CELL_SPURS_JOB_ERROR_ALIGN` `0x80410a10`; `workloadId` (big-endian
u32 +0x74) >= 32 returns `CELL_SPURS_JOB_ERROR_INVAL` `0x80410a02`; `jmVer`
(u8 +0x2d) <= `CELL_SPURS_JOB_REVISION_1` (1) returns
`CELL_SPURS_JOB_ERROR_PERM` `0x80410a09`. It then reads the big-endian u64
`spurs` pointer at +0x78 (low 32 bits used), calls
`cellSpursSendWorkloadSignal(spurs, workloadId)` ignoring its result, calls
`cellSpursWakeUp(spurs)`, maps WakeUp `POLICY STAT` to
`CELL_SPURS_JOB_ERROR_STAT` `0x80410a0f` and returns other WakeUp errors
unchanged. RPCS3 `cellSpursSendWorkloadSignal` uses `flags1` (+0x74 bit
`0x40` for 32 workloads), `wklEnabled` (+0xb0), exception (+0xd6c),
`wklState1`/`wklState2` (+0x80/+0xd0, `RUNNABLE = 2`) and sets bit
`0x8000 >> (wid % 16)` in `wklSignal1` (+0x70) or `wklSignal2` (+0x78);
`cellSpursWakeUp` sets `handlerDirty` (+0xd64) = 1 on success and returns
`STAT` on a set exception.

**Decision.** Add `hle_cell_spurs_run_job_chain`, a dispatch arm for
`cellSpurs` NID `0xf31731bb` after JobGuardReset, using the low 32 bits of
r3 as the job chain pointer and ignoring high bits. Validate in RPCS3 order:
null -> NULL_POINTER, unaligned -> ALIGN, mapped 0x110-byte job chain (else
loud `Error::Execution` naming `cellSpursRunJobChain` and the pointer),
`workloadId >= 32` -> INVAL, `jmVer <= 1` -> PERM. Read the u64 spurs pointer
at +0x78 and keep its low 32 bits: null/misaligned returns the WakeUp
policy errors `0x80410811`/`0x80410810` unchanged without dereferencing; an
aligned pointer requires the mapped prefix through +0xd70 (else loud
`Error::Execution`). Model `SendWorkloadSignal`'s ignored return by setting
the signal bit only for a valid workload under `flags1`, enabled in
`wklEnabled`, with a clear exception and state `RUNNABLE`; model `WakeUp`
as `CELL_SPURS_JOB_ERROR_STAT` for a nonzero exception, otherwise
`handlerDirty = 1` and return 0. Leave `handlerWaiting` untouched because no
handler thread, PPU mutex/cond or thread wakeup exists. Mark
`NID_CELL_SPURS_RUN_JOB_CHAIN` implemented and add no next NID: the next
stop is not an import.

**Rejected.** Option 1: a job/SPURS scheduler, handler thread or PPU
mutex/cond model (out of scope and no consumers exist). Option 2: using the
job-chain writer to synthesize workload state/enable bits (the state model
does not own SPURS workload registration and the real EBOOT has state 0).
Option 3: failing loudly for a null/misaligned spurs pointer (RPCS3 returns
the WakeUp policy error without dereferencing). Option 4: returning
SendWorkloadSignal's error before WakeUp (RPCS3 ignores it and WakeUp still
runs and returns 0). Option 5: touching `handlerWaiting` or signalling a
nonexistent handler thread. Option 6: widening the RSX local-memory mapping
in this change (separate blocker outside the `cellSpurs` handler scope).

**Risks / limits.** `CellSpurs` workload/state entries are not registered by
`cellSpursCreateJobChainWithAttribute` and `cellSpursInitializeWithAttribute`
zeroes them, so on the real EBOOT `wklState1[6] = 0` means no signal bit is
set even though `SendWorkloadSignal` is modeled. The job chain and SPURS are
plain guest memory with no job runtime or handler thread; the `SendWorkloadSignal`
and `WakeUp` error codes are modeled only to the extent RPCS3 exposes them
through `cellSpursRunJobChain` (SendWorkloadSignal's error is ignored).
`handlerDirty` is visible only as guest memory. The real EBOOT now proceeds
past all observed `cellSpurs` imports and stops after 70,839,954 instructions
at a non-import unmapped RSX local-memory write (`0xc0f08080`), because
`cellGcmInit2_xB70B4AD3` maps only `0x301000` bytes at `0xC0000000` (the full
local size `0x0F200000` would exceed the modeled 256 MiB memory limit); it
does not proceed past that write.

**Tests.** Three new `exec::tests` tests:
`hle_cell_spurs_run_job_chain_signals_workload_and_marks_handler_dirty`
(NID name for RunJobChain; high 32
bits of r3 and the u64 spurs field ignored; wid 0 signals `wklSignal1`;
wid 19 with `SF1_32_WORKLOADS` signals `wklSignal2` leaving `wklSignal1`
alone; `handlerDirty=1`, `handlerWaiting` unchanged, job chain unchanged),
`hle_cell_spurs_run_job_chain_validates_order_and_state` (null before
alignment, high bits zero as null, misaligned pointers, workloadId 32 and
0xffffffff, jmVer 0/1, unmapped spurs not dereferenced when job chain
fields fail, null/misaligned spurs return policy `0x80410811`/`0x80410810`
unchanged, wid 19 without `SF1_32_WORKLOADS`/disabled workload/non-runnable
state ignored without signal, wid 15/16/5 boundaries, nonzero exception
returns `CELL_SPURS_JOB_ERROR_STAT` without changing `handlerDirty`, memory
unchanged on errors) and
`hle_cell_spurs_run_job_chain_unmapped_pointers_fail_loudly` (unmapped and
cross-page job chain, unmapped aligned spurs, and a mapped spurs prefix
ending before the exception word fail loudly with `Error::Execution` naming
the call and pointer, leaving mapped memory unchanged). `cargo test
--release --locked -p tombox-ps3` passes (249 unit tests and 4 integration
tests). `cargo build --release --locked -p tombox-ps3 --bin ps3-inspect
--bin ps3-run --bin ps3-boot`, `cargo build --release --locked -p
tombox-launcher`, `cargo test --release --locked -p tombox-launcher` (11
tests) and `git diff --check` exit 0. Real EBOOT:
`cellSpursRunJobChain(0x40087a00)` succeeds at 70,640,213 instructions
(returns 0 at 70,640,214; job chain +0x2d=`2`, +0x74=`6`, +0x78=`0x1939b80`;
`handlerDirty` becomes 1; no signal bit); execution continues 199,740
instructions and stops at 70,839,954 instructions, PC `0x6fa398`, LR
`0xa20174`, word `0xf8e60000` (`std r7,0(r6)`), with
`execution error: unmapped memory write at 0xc0f08080`, exit 1. Docs
updated: `README.md`, `CLAUDE.md`, `AI_README.md`,
`docs/COMPATIBILITY.md`, `docs/ARCHITECTURE.md`, `docs/TECHNICAL_DEBT.md`,
`docs/GTA_IV_ANALYSIS.md`, `docs/PS3_RESEARCH.md` (section 8v),
`crates/tombox-ps3/src/boot.rs` preflight wording, `installer/notice.rtf` and
`docs/DEVELOPMENT_LOG.md`.