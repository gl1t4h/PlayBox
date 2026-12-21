# AI handoff README — PlayBox PlayStation 3 port

This file is for the next AI model that works on this repository. Read
`CLAUDE.md` as well: it has the project rules and the full current state. This
file tells you where the project lives, what the work is, how the work is done,
and how to commit changes and publish releases.

## Paths and links

- Git repository folder (Windows):
  `C:\Users\shyew\OneDrive\Documents\GitHub\PlayBox`
- Same folder in Git Bash:
  `/c/Users/shyew/OneDrive/Documents/GitHub/PlayBox`
- GitHub repository: <https://github.com/gl1t4h/PlayBox>
- Releases page: <https://github.com/gl1t4h/PlayBox/releases>
- Existing release: `v0.1.0` —
  <https://github.com/gl1t4h/PlayBox/releases/tag/v0.1.0>
- Branch: `master` (tracks `origin/master`)
- Remote `origin`: `https://github.com/gl1t4h/PlayBox.git` (push here)
- Remote `upstream`: `https://github.com/drycheetah84/TomBox.git` (original
  TomBox project; do not push there)
- Git author in this clone: `gl1t4h <shyewilliams29@gmail.com>`
- Test disc folder (not a git repository):
  `C:\Users\shyew\Downloads\PlayBox`
- GTA IV test ISO:
  `C:\Users\shyew\Downloads\PlayBox\GTAIV\Grand Theft Auto IV (USA) (En,Fr,De,Es,It).iso`
- Public BLUS30127 disc key for local tests:
  `80004375BD894862186281CA9305C377`
- GitHub CLI: `gh` is installed and logged in as `gl1t4h` with `repo` scope.

**The two folders are different.** The Git repository is in OneDrive
`Documents\GitHub\PlayBox`. The ISO, the local launcher copy and other inputs
are in `Downloads\PlayBox`, which is not a Git repository. Run `git`, `cargo`
and release scripts from the Git repository folder.

## What we are doing

TomBox is being ported from an Xbox Series X|S compatibility runtime to the
**PlayStation 3**. The first test target is the retail disc
`Grand Theft Auto IV (USA)` (`BLUS30127`).

The work builds a PlayStation 3 runtime from the bottom up:

- a Cell PPE (PowerPC 64-bit big-endian) interpreter and a Cell SPU interpreter;
- a PS3 `ET_EXEC`/SELF loader, PRX import binding and an HLE (high-level
  emulation) layer for PS3 system libraries;
- LV2 syscalls, thread scheduling and a minimal filesystem.

Main folders:

- `crates/tombox-ps3`: disc/SFO/ELF/SELF/RPF parsers, crypto, PPE interpreter
  (`ppc.rs`), SPU interpreter (`spu.rs`), LV2 syscalls (`lv2.rs`), PRX import
  binding (`imports.rs`), game execution (`exec.rs`), RSX shader translation
  (`rsx.rs`, `shaders.rs`) and boot preflight (`boot.rs`).
- `crates/tombox-launcher`: Windows launcher GUI, headless CLI and MSI
  installer.
- `docs/`: architecture, PS3 research, compatibility, technical debt, decision
  records, development log and GTA IV analysis.
- The Xbox-era crates and folders stay in the tree as legacy reference. Do not
  use them for the PS3 port and do not delete them.

### Current state (2026-12-20)

- The 2026-12-19 and 2026-12-20 PS3 work (source, tests, docs and this
  `AI_README.md`) is committed on `master`. Never run `git checkout`,
  `git reset`, `git clean` or any command that discards uncommitted changes.
- With the disc attached, the real GTA IV EBOOT runs to **70,640,213
  instructions** and stops loudly at the next unimplemented import:
  - Library: `cellSpurs`
  - NID: `0xf31731bb` (`cellSpursRunJobChain`)
  - Stub: `0xe7710c`, HLE PC: `0x3f01029c`, LR: `0xa0a6b0`
  - r3 = `0x40087a00` (job chain pointer), r4 = `0x4008c800`, r5 = 0, r6 = 0,
    r7 = 1, r8 = 4, r9 = `0x10`, r10 = 5, r11 = 5, r12 = `0x3f000538`,
    r29 = `0x780`.
- The next task is to implement minimal `cellSpursRunJobChain` support, add
  tests and docs, then rerun the real EBOOT to find the next blocker. The NID
  is only promoted in `imports.rs` (`NID_CELL_SPURS_RUN_JOB_CHAIN =
  0xf317_31bb`, named `cellSpursRunJobChain` in `nid_name`), with no handler
  and no dispatch arm.
- Everything before that stop is implemented and tested, up to and including
  `cellSpursJobGuardReset` (NID `0x00af2519`): low 32 bits of r3 are the job
  guard pointer (high bits ignored); a null pointer returns
  `CELL_SPURS_JOB_ERROR_NULL_POINTER` `0x80410a11` first, a pointer not
  128-byte aligned returns `CELL_SPURS_JOB_ERROR_ALIGN` `0x80410a10`, then the
  mapped 0x80-byte job guard is required (unmapped fails loudly with
  `Error::Execution`); on success `ncount0` at +0x00 is restored from big-endian
  `ncount1` at +0x04, every other guard byte is untouched, and r3 returns 0.
  The real EBOOT called it at 70,639,533 instructions with job guard pointer
  `0x4008c080` (stub `0xe76d2c`, HLE PC `0x3f010220`, LR `0xa0a72c`); it
  returned 0 and execution continued 680 instructions to the
  `cellSpursRunJobChain` stop. Before that, `cellSpursJobGuardInitialize` (NID
  `0x68aaeba9`) succeeded at 70,639,516 instructions with job chain pointer
  `0x40087a00`, job guard pointer `0x4008c080`, notifyCount 1, requestSpuCount
  0 and autoReset 1, and `cellGcmSys` `cellGcmAddressToOffset` (NID
  `0x21ac3697`) succeeded at 70,575,982 instructions. The README, `CLAUDE.md`,
  `docs/ARCHITECTURE.md`, `docs/COMPATIBILITY.md` and
  `docs/GTA_IV_ANALYSIS.md` describe the full list.

### Research notes for the next blocker

These notes are a starting point for `cellSpursRunJobChain`; check RPCS3
`cellSpurs.cpp`/`cellSpurs.h` and ps3ida `fnids.idh` before coding.

- NID `0xf31731bb` maps to `cellSpurs` `cellSpursRunJobChain` (named in
  `imports.rs` as `NID_CELL_SPURS_RUN_JOB_CHAIN`; no handler yet).
- Observed call: stub `0xe7710c`, HLE PC `0x3f01029c`, LR `0xa0a6b0`;
  r3 = `0x40087a00` (job chain pointer), r4 = `0x4008c800`, r5 = 0, r6 = 0,
  r7 = 1, r8 = 4, r9 = `0x10`, r10 = 5, r11 = 5, r12 = `0x3f000538`,
  r29 = `0x780`.
- Preliminary RPCS3 `cellSpurs.cpp` behavior (verify before coding): null job
  chain -> `CELL_SPURS_JOB_ERROR_NULL_POINTER`; unaligned ->
  `CELL_SPURS_JOB_ERROR_ALIGN`; mapped `workloadId` at +0x74 >= 32 ->
  `CELL_SPURS_JOB_ERROR_INVAL`; `jmVer` at +0x2d <= `CELL_SPURS_JOB_REVISION_1`
  (1) -> `CELL_SPURS_JOB_ERROR_PERM` `0x80410a09`; otherwise reads `spurs` at
  +0x78, sends a workload signal and wakes up. The next blocker after
  `cellSpursRunJobChain` is unknown until the rerun.
- Follow the project rules: low 32 bits of r3-r argument registers are the
  parameters and high bits are ignored; a null or unmapped pointer where the
  API has no error code should fail loudly with `Error::Execution`; add the
  next blocker NID and name only, with no handler.

## How we do the work

We work one fail-loud blocker at a time, driven by the real EBOOT:

1. **Read the rules and state.** Read `CLAUDE.md`, then the relevant parts of
   `docs/ARCHITECTURE.md`, `docs/COMPATIBILITY.md`, `docs/DECISIONS.md` and
   `docs/DEVELOPMENT_LOG.md`.
2. **Reproduce the blocker.** Run the real EBOOT with the disc attached (see
   commands below). Record the instruction count, library, NID, stub, HLE PC,
   LR and the argument registers.
3. **Research the API.** Find its exact behavior in RPCS3 (for example
   `rpcs3/Emu/Cell/Modules/cellGcmSys.cpp` and `cellGcmSys.h`, or
   `cellSysutil`/`cellVideoOut.cpp` for video calls) and cross-check the NID
   with ps3ida `fnids.idh` or PSL1GHT headers. Record claims with the project
   evidence tags: observed, documented, inferred, implemented, unit-tested.
4. **Implement the smallest complete handler.** Put the handler in
   `crates/tombox-ps3/src/ppc.rs`, add the NID and name in
   `crates/tombox-ps3/src/imports.rs`, and add the dispatch arm in
   `Ppc64::step`. Do not implement extra imports. Add the next blocker NID and
   name only (no handler) so the next run names it.
5. **Add focused tests.** Add tests in `crates/tombox-ps3/src/exec.rs` using the
   existing helpers (`prx_process_elf`, `load_args`, `call_import`,
   `push_load_i64`, `load_imm`, `exit_r3`). Cover the normal path, edge cases,
   error-code order, high 32-bit garbage in registers, state unchanged on
   errors, and loud failure for null/unmapped pointers. Assert the new NID name
   mapping.
6. **Keep docs in sync.** Update every document that states the current
   behavior or blocker:
   - `README.md`
   - `CLAUDE.md`
   - `docs/COMPATIBILITY.md`
   - `docs/ARCHITECTURE.md`
   - `docs/TECHNICAL_DEBT.md`
   - `docs/GTA_IV_ANALYSIS.md`
   - `docs/PS3_RESEARCH.md`: add a new numbered section before
     `## 9. References`; keep older sections as history
   - `docs/DECISIONS.md`: append a new `PS3-ADR-###` entry; do not edit older
     ADRs
   - `docs/DEVELOPMENT_LOG.md`: append a new dated entry at the end
   - `crates/tombox-ps3/src/boot.rs`: preflight capability/trace wording and its
     tests
   - `installer/notice.rtf` when the launcher description changes
   - Update test counts where the docs state them.
7. **Run the checks** (exact commands below). Fix failures; do not skip or
   weaken checks.
8. **Rerun the real EBOOT** and record the next blocker. Delete temporary files
   from `/tmp` before the final answer.
9. **Commit and push** the completed task (see below).
10. **Final answer:** start with what changed, list what you observed and what
    you could not check, and do not claim behavior you did not run.

## Project rules (short version)

Full rules are in `CLAUDE.md`. The important ones:

- **Evidence over confidence.** Tag claims as observed, documented, inferred,
  hypothesis, implemented, compiles, unit-tested, integration-tested or
  verified.
- **No fake progress.** No stubs reported as done, no hardcoded success, no
  silent failure handling.
- **Fail loud.** Unsupported input must produce an explicit error that names
  the feature.
- **Decryption is allowed for local use only.** Never commit or publish
  decrypted game files, disc images, `.rpf` files or disc keys. `.gitignore`
  blocks `*.iso`, `*.dkey`, `*.rpf`, `decrypted/` and `extracted/`; still check
  `git status` before every commit.
- **Preserve the user's work.** Do not delete legacy code or data without need.
- **Keep scope tight.** Implement only the requested handler; name the next
  blocker but do not implement it yet.
- **No new dependencies** unless the project already uses them (zero external
  dependencies is the default for the PS3 crate).
- `cargo fmt` is not available in this environment; use `git diff --check` and
  match the surrounding formatting.

## Build and check commands

Run these from the Git repository folder in Git Bash:

```bash
cd "C:/Users/shyew/OneDrive/Documents/GitHub/PlayBox"

cargo test --release --locked -p tombox-ps3
cargo build --release --locked -p tombox-ps3 \
  --bin ps3-inspect --bin ps3-run --bin ps3-boot
cargo build --release --locked -p tombox-launcher
cargo test --release --locked -p tombox-launcher   # when the launcher changes
git diff --check
```

The workspace CI (`.github/workflows/windows-ci.yml`) runs
`cargo test --locked --release --workspace` on pushes to `master` and on pull
requests with Rust `1.100.0`, and builds the legacy compatibility DLLs. Keep
the workspace tests passing.

### Real EBOOT run (with the disc attached)

Extract `EBOOT.BIN` to a temporary folder, then run it with the disc and key:

```bash
cd "C:/Users/shyew/OneDrive/Documents/GitHub/PlayBox"

ISO="C:/Users/shyew/Downloads/PlayBox/GTAIV/Grand Theft Auto IV (USA) (En,Fr,De,Es,It).iso"
DKEY="80004375BD894862186281CA9305C377"

target/release/ps3-inspect.exe "$ISO" --dkey "$DKEY" \
  --extract PS3_GAME/USRDIR/EBOOT.BIN /tmp/playbox-eboot.bin

target/release/ps3-run.exe /tmp/playbox-eboot.bin \
  --disc "$ISO" --dkey "$DKEY" --max-steps 100000000

rm -f /tmp/playbox-eboot.bin /tmp/playbox-*.log
```

The run currently stops with exit code 1 at `cellSpurs` `cellSpursRunJobChain` after 70,640,213 instructions. The preflight check is:

```bash
target/release/ps3-boot.exe "$ISO" --dkey "$DKEY"
```

The launcher's default instruction limit is 50,000,000, so headless
`playbox-launcher --launch` stops earlier with `RunLimitReached`. Use
`ps3-run --max-steps 100000000` when following the real EBOOT trace.

## How to commit changes

Commit each completed task after its checks pass and the temporary files are
removed. Do not commit broken or unfinished work. The user expects source,
test and doc changes to be committed and pushed.

```bash
cd "C:/Users/shyew/OneDrive/Documents/GitHub/PlayBox"

git status --short
git diff --check
git add <only the files for this task>
git commit -m "Short imperative subject" \
  -m "What changed and why. List the check commands and their observed results."
git push origin master
```

Rules for commits:

- **Use explicit paths with `git add`.** Never run `git add -A` or `git add .`
  without checking `git status` first.
- **Include new source files.** Always stage new PS3 source files such as
  `crates/tombox-ps3/src/imports.rs` and `crates/tombox-ps3/src/spu.rs` with
  explicit paths; they are part of the PS3 port, not temporary files.
- **Do not stage** `target/`, ISO images, keys, `.rpf` files, decrypted data or
  temporary logs.
- **Commit message style:** a short imperative subject (for example
  `Decrypt PS3 disc sectors and GTA IV RAGE tables with supplied keys`), then a
  body that says what changed and why and lists the check results.
- **Attribution footer:** add the footer required by your own tool. Recent
  commits in this repository use:

  ```
  🤖 Generated with Freebuff
  Co-Authored-By: Freebuff <noreply@freebuff.com>
  ```

  For example:

  ```bash
  git commit -m "Implement minimal cellGcmSys cellGcmAddressToOffset" \
    -m "Add the handler, tests and doc updates. Checks: ..." \
    -m "🤖 Generated with Freebuff
  Co-Authored-By: Freebuff <noreply@freebuff.com>"
  ```

- **If `git push origin master` is rejected**, run
  `git pull --rebase origin master`, resolve conflicts, rerun the checks and
  push again. Never force-push `master` and never push to `upstream`.
- **The 2026-12-19/2026-12-20 PS3 work** (`imports.rs`, `spu.rs`, modified
  source and docs) is committed on `master` together with the
  `cellGcmAddressToOffset`, `cellSpursJobGuardInitialize` and `cellSpursJobGuardReset` tasks and this
  `AI_README.md`. Keep the working tree clean before starting the next task
  and never discard uncommitted changes.

## How to publish a release

The launcher release is a per-user Windows MSI. The current version is `0.1.0`
in `crates/tombox-launcher/Cargo.toml` and `crates/tombox-ps3/Cargo.toml`, and
release `v0.1.0` already exists with asset
`PlayBoxLauncher-0.1.0-x64.msi`.

### Build the signed MSI

Requirements: Rust, WiX Toolset v6 (`wix`), the WiX UI extension
(`wix extension add -g WixToolset.UI.wixext/6.0.2`), `signtool.exe` from the
Windows SDK and the self-signed `CN=PlayBox` certificate in the current user's
store.

```bash
cd "C:/Users/shyew/OneDrive/Documents/GitHub/PlayBox"

./tools/create-self-signed-cert.sh status   # check the certificate
# If it is not installed: ./tools/create-self-signed-cert.sh
# (Windows shows a Root store confirmation dialog; the user must approve it.)

./tools/build-launcher-msi.sh
sha256sum target/msi/PlayBoxLauncher-0.1.0-x64.msi
```

The script builds the release launcher, signs the exe, builds the MSI with WiX,
signs the MSI and verifies both signatures. The output is
`target/msi/PlayBoxLauncher-0.1.0-x64.msi`. Set `PLAYBOX_SKIP_SIGN=1` only if
you must build unsigned artifacts. For a new version, first bump the version in
`crates/tombox-launcher/Cargo.toml` and `crates/tombox-ps3/Cargo.toml`, then
update `Cargo.lock` before the MSI build (the build script uses `--locked`):
run `cargo check --release -p tombox-launcher` without `--locked`, check that
`Cargo.lock` now lists the new versions of `tombox-ps3` and `tombox-launcher`,
and commit the two manifests plus `Cargo.lock`. Push, then run
`./tools/build-launcher-msi.sh 0.2.0` (this produces
`target/msi/PlayBoxLauncher-0.2.0-x64.msi`).

If the local launcher copy folder exists, update it too (this folder is outside
the repository):

```bash
cp target/release/playbox-launcher.exe \
  "C:/Users/shyew/Downloads/PlayBox/launcher/playbox-launcher.exe"
```

### Publish or update the GitHub release

Write release notes to a temporary file. Match the existing release notes
style: title `PlayBox Launcher v<version>`, what it does, current limits,
install steps and the MSI SHA-256. The current `v0.1.0` notes are older than
the code; update them when you replace the asset.

**Option A: update the existing `v0.1.0` release asset** (what earlier sessions
did after rebuilding the launcher):

```bash
cd "C:/Users/shyew/OneDrive/Documents/GitHub/PlayBox"

gh release upload v0.1.0 target/msi/PlayBoxLauncher-0.1.0-x64.msi \
  --repo gl1t4h/PlayBox --clobber
gh release edit v0.1.0 --repo gl1t4h/PlayBox --notes-file /tmp/playbox-release-notes.md
gh release view v0.1.0 --repo gl1t4h/PlayBox
rm -f /tmp/playbox-release-notes.md
```

**Option B: publish a new version release** (for example `v0.2.0`):

```bash
cd "C:/Users/shyew/OneDrive/Documents/GitHub/PlayBox"

git tag v0.2.0
git push origin v0.2.0
gh release create v0.2.0 target/msi/PlayBoxLauncher-0.2.0-x64.msi \
  --repo gl1t4h/PlayBox --target master \
  --title "PlayBox Launcher v0.2.0" \
  --notes-file /tmp/playbox-release-notes.md
gh release view v0.2.0 --repo gl1t4h/PlayBox
rm -f /tmp/playbox-release-notes.md
```

Release rules:

- Commit and push the matching source, test and doc changes before publishing.
- Upload only the MSI (and release notes). Never upload ISO images, disc keys,
  decrypted game files or any game data.
- Check `gh release view <tag> --repo gl1t4h/PlayBox` after publishing to
  confirm the asset uploaded.
- Publish a release when the user asks for a release or approves it. Do not
  publish new releases without that.
