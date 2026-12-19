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

**Risks / limits.** SELF segment decryption (AES-CTR/key table, loader ERK
keys) is not implemented, so the real `EBOOT.BIN` ELF payload still cannot be
loaded and the disc preflight still has 1 blocker. RAGE resource entries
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
