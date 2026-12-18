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
filler, which the runtime must report instead of crashing or pretending.

**Options.**
1. Start with the CPU interpreter.
2. Start with disc/executable parsers and a fail-loud boot preflight.
3. Start with the RSX GPU backend.

**Decision.** Option 2: `crates/tombox-ps3` with zero-dependency parsers
(`disc`, `sfo`, `elf`, `self_file`, `boot`) and the `ps3-inspect` / `ps3-boot`
binaries.

**Rejected.** Option 1 and 3 need a way to load a disc and executable first.

**Risks.** The parsers are validated on synthetic fixtures and one disc with
filler payloads; real SELF/RPF payloads still need validation.

**Tests.** 12 unit tests (synthetic ISO9660 image, synthetic UDF metadata
partition image, SFO, ELF, SELF, boot). `ps3-boot` run on the GTA IV disc.

---

## PS3-ADR-004 — No decryption or console-security circumvention

**Date:** 2026-12-18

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
disc's `EBOOT.BIN` is filler, so a hand-built test ELF is needed to validate
the interpreter. The Power ISA documents the instruction encodings and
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
the GUI controls have no automated interaction test.
