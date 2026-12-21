//! Fail-loud boot preflight for a PS3 disc image.
//!
//! This is the PS3 port's equivalent of TomBox's "run the title" path. It
//! walks the boot chain that can be verified without emulation:
//! disc image -> PS3_DISC.SFB -> PARAM.SFO -> disc encryption -> RAGE
//! packages -> EBOOT.BIN -> execution backend. Every step reports what was
//! observed; each missing platform layer is named explicitly. It never claims
//! a game can run when the required CPU/GPU layer does not exist.

use crate::disc::{DiscImage, DiscKey, DiscRegions, SECTOR};
use crate::elf::{ElfFile, ET_DYN};
use crate::exec::MAX_EXECUTABLE_BYTES;
use crate::ppc::Ppc64;
use crate::rpf::{RpfArchive, RpfEntryKind};
use crate::self_file::{AppInfo, SelfFile};
use crate::sfo::ParamSfo;
use crate::{entropy, Error};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepStatus {
    Ok,
    Failed,
    Skipped,
}

#[derive(Debug, Clone)]
pub struct Step {
    pub name: String,
    pub status: StepStatus,
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct BootReport {
    pub steps: Vec<Step>,
    pub failures: Vec<String>,
}

impl BootReport {
    pub fn ok(&self) -> bool {
        self.failures.is_empty()
    }

    fn push(&mut self, name: &str, status: StepStatus, detail: impl Into<String>) {
        let detail = detail.into();
        if status == StepStatus::Failed {
            self.failures.push(format!("{name}: {detail}"));
        }
        self.steps.push(Step {
            name: name.to_string(),
            status,
            detail,
        });
    }
}

fn hex_prefix(b: &[u8], n: usize) -> String {
    b.iter()
        .take(n)
        .map(|x| format!("{x:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn sector_ranges(ranges: &[(u64, u64)]) -> String {
    ranges
        .iter()
        .map(|&(start, end)| format!("{start:#x}..{end:#x}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn file_first_sector(disc: &mut DiscImage, path: &str) -> Option<u64> {
    disc.stat(path)
        .ok()
        .and_then(|info| info.extents.first().map(|e| e.sector))
}

/// Shared explanation for messages about encrypted retail disc payloads when
/// no disc key was supplied. The key is not in the image; it comes from a
/// `.dkey` / key file or a 32-hex-digit key string (CLAUDE.md rule 4 allows
/// decryption for local use; decrypted game data is not published).
const NO_KEY: &str =
    "no disc key supplied (pass --dkey <32 hex digits or key file>): encrypted sectors are read as stored";

/// Explain an unreadable file whose first sector is in an encrypted region
/// listed in sector 0 of the image. With `key_used`, the sectors were already
/// decrypted, so a still-unreadable header means a wrong key or another
/// encryption layer.
fn encrypted_file_note(
    regions: Option<&DiscRegions>,
    sector: u64,
    key_used: bool,
) -> Option<String> {
    let regions = regions?;
    if !regions.is_encrypted(sector) {
        return None;
    }
    if key_used {
        Some(format!(
            "the file starts at sector {sector:#x}, inside the encrypted sector range(s) [{}] listed in sector 0: the sectors were read with the supplied disc key, but the payload is still not a plaintext header (wrong disc key or an additional encryption layer)",
            sector_ranges(&regions.encrypted_ranges())
        ))
    } else {
        Some(format!(
            "the file starts at sector {sector:#x}, inside the encrypted sector range(s) [{}] listed in sector 0: this is encrypted retail disc data, not a plaintext header; {NO_KEY}",
            sector_ranges(&regions.encrypted_ranges())
        ))
    }
}

/// Note for the RAGE package failure when every package starts in an encrypted
/// sector range; empty otherwise.
fn encrypted_rpfs_note(
    disc: &mut DiscImage,
    rpfs: &[(String, bool, u64)],
    regions: Option<&DiscRegions>,
    key_used: bool,
) -> String {
    let Some(r) = regions else {
        return String::new();
    };
    let all_encrypted = rpfs.iter().all(|(p, _, _)| {
        file_first_sector(disc, p)
            .map(|s| r.is_encrypted(s))
            .unwrap_or(false)
    });
    if !all_encrypted {
        return String::new();
    }
    if key_used {
        format!(
            "; all {} package(s) start in the encrypted sector range(s) [{}] listed in sector 0: the sectors were read with the supplied disc key, but the packages still have no plaintext RPF header (wrong disc key or an additional encryption layer)",
            rpfs.len(),
            sector_ranges(&r.encrypted_ranges())
        )
    } else {
        format!(
            "; all {} package(s) start in the encrypted sector range(s) [{}] listed in sector 0: their contents are encrypted retail disc data, so no plaintext RPF header can exist without the disc key; {NO_KEY}",
            rpfs.len(),
            sector_ranges(&r.encrypted_ranges())
        )
    }
}

/// Error text for the preflight without the generic `unsupported: ` prefix
/// (the message itself says what is unsupported and why).
fn rpf_message(e: Error) -> String {
    match e {
        Error::Unsupported(m) => m,
        other => other.to_string(),
    }
}

/// Parse one RAGE package for the preflight with `RpfArchive::from_disc`
/// (header, table of contents, tree, extent check). Returns a one-line
/// summary on success or the reason it failed.
fn inspect_rpf(disc: &mut DiscImage, path: &str) -> std::result::Result<String, String> {
    let archive = RpfArchive::from_disc(disc, path).map_err(rpf_message)?;
    let files = archive.files();
    let (mut binaries, mut resources, mut compressed) = (0usize, 0usize, 0usize);
    for f in &files {
        match f.entry.kind {
            RpfEntryKind::Binary { compressed: c, .. } => {
                binaries += 1;
                if c {
                    compressed += 1;
                }
            }
            RpfEntryKind::Resource { .. } => resources += 1,
            RpfEntryKind::Directory { .. } => {}
        }
    }
    Ok(format!(
        "{}; {} file(s) ({} binary, {} resource, {} compressed)",
        archive.describe(),
        files.len(),
        binaries,
        resources,
        compressed
    ))
}

/// Run the boot preflight without a disc key (encrypted sectors are read as
/// stored).
pub fn preflight(path: &Path) -> BootReport {
    preflight_with_key(path, None)
}

/// Run the boot preflight. With a disc key, encrypted disc sectors (EBOOT.BIN,
/// `.rpf` packages, ...) are decrypted while reading.
pub fn preflight_with_key(path: &Path, key: Option<&DiscKey>) -> BootReport {
    let key_used = key.is_some();
    let mut report = BootReport {
        steps: Vec::new(),
        failures: Vec::new(),
    };
    let mut disc = match DiscImage::open_with_key(path, key) {
        Ok(d) => d,
        Err(e) => {
            report.push(
                "disc image",
                StepStatus::Failed,
                format!("cannot open {}: {e}", path.display()),
            );
            return report;
        }
    };
    report.push(
        "disc image",
        StepStatus::Ok,
        format!(
            "{} filesystem, volume \"{}\", {} bytes",
            disc.fs_kind().name(),
            disc.volume_id(),
            disc.image_size()
        ),
    );

    // PS3_DISC.SFB
    match disc.read_file("PS3_DISC.SFB", 4096) {
        Ok(sfb) if sfb.len() >= 8 && &sfb[0..4] == b".SFB" => {
            let ver = u32::from_be_bytes([sfb[4], sfb[5], sfb[6], sfb[7]]);
            report.push(
                "PS3_DISC.SFB",
                StepStatus::Ok,
                format!("magic .SFB, version {ver:#010x}"),
            );
        }
        Ok(sfb) => report.push(
            "PS3_DISC.SFB",
            StepStatus::Failed,
            format!(
                "unexpected header: {} bytes, first bytes [{}]",
                sfb.len(),
                hex_prefix(&sfb, 8)
            ),
        ),
        Err(e) => report.push(
            "PS3_DISC.SFB",
            StepStatus::Failed,
            format!("missing or unreadable: {e}"),
        ),
    }

    // PARAM.SFO
    match disc.read_file("PS3_GAME/PARAM.SFO", 1 << 20) {
        Ok(bytes) => match ParamSfo::parse(&bytes) {
            Ok(sfo) => {
                let title = sfo.get_str("TITLE").unwrap_or("(none)");
                let id = sfo.get_str("TITLE_ID").unwrap_or("(none)");
                let version = sfo.get_str("VERSION").unwrap_or("(none)");
                let app_ver = sfo.get_str("APP_VER").unwrap_or("(none)");
                let sys_ver = sfo.get_str("PS3_SYSTEM_VER").unwrap_or("(none)");
                let bootable = sfo
                    .get_u32("BOOTABLE")
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "(absent)".into());
                report.push(
                    "PARAM.SFO",
                    StepStatus::Ok,
                    format!(
                        "TITLE \"{title}\", TITLE_ID {id}, VERSION {version}, APP_VER {app_ver}, PS3_SYSTEM_VER {sys_ver}, BOOTABLE {bootable}"
                    ),
                );
            }
            Err(e) => report.push("PARAM.SFO", StepStatus::Failed, format!("parse error: {e}")),
        },
        Err(e) => report.push(
            "PARAM.SFO",
            StepStatus::Failed,
            format!("missing or unreadable: {e}"),
        ),
    }

    // PS3 disc encryption region table (sector 0). A zero count means a
    // plain/decrypted/synthetic image; a non-zero malformed table is a failure
    // and shows the parse error. With a supplied disc key the encrypted ranges
    // are decrypted while reading; without one they are read as stored.
    let total_sectors = disc.image_size() / SECTOR;
    let regions = match disc.read_raw_sector(0) {
        Ok(sector0) => match DiscRegions::parse_opt(&sector0, total_sectors) {
            Ok(Some(r)) => {
                let key_note = if key_used && disc.has_disc_key() {
                    "disc key supplied: encrypted sectors are decrypted (AES-128-CBC per sector)".to_string()
                } else if key_used {
                    "disc key supplied, but no encrypted sector range applies: nothing to decrypt".to_string()
                } else {
                    NO_KEY.to_string()
                };
                report.push(
                    "disc encryption",
                    StepStatus::Ok,
                    format!("sector 0 region table: {}; {key_note}", r.describe()),
                );
                Some(r)
            }
            Ok(None) => {
                report.push(
                    "disc encryption",
                    StepStatus::Skipped,
                    if key_used {
                        "sector 0 has no PS3 disc region table (plain, decrypted or synthetic image); the supplied disc key was not applied"
                    } else {
                        "sector 0 has no PS3 disc region table (plain, decrypted or synthetic image)"
                    },
                );
                None
            }
            Err(e) => {
                report.push(
                    "disc encryption",
                    StepStatus::Failed,
                    format!("sector 0 PS3 disc region table is invalid: {e}"),
                );
                None
            }
        },
        Err(e) => {
            report.push(
                "disc encryption",
                StepStatus::Failed,
                format!("cannot read sector 0: {e}"),
            );
            None
        }
    };

    // RAGE packages anywhere under PS3_GAME/USRDIR (top-level and nested).
    const USRDIR_PREFIX: &str = "PS3_GAME/USRDIR/";
    match disc.walk(32) {
        Ok(entries) => {
            let rpfs: Vec<_> = entries
                .into_iter()
                .filter(|(p, is_dir, _)| {
                    !*is_dir
                        && p.starts_with(USRDIR_PREFIX)
                        && p.to_ascii_lowercase().ends_with(".rpf")
                })
                .collect();
            if rpfs.is_empty() {
                report.push(
                    "RAGE packages",
                    StepStatus::Skipped,
                    "no .rpf files under PS3_GAME/USRDIR",
                );
            } else {
                let mut good = 0usize;
                let mut parsed = Vec::new();
                let mut bad = Vec::new();
                for (p, _, _) in &rpfs {
                    let name = p.strip_prefix(USRDIR_PREFIX).unwrap_or(p);
                    match inspect_rpf(&mut disc, p) {
                        Ok(summary) => {
                            good += 1;
                            parsed.push(format!("{name}: {summary}"));
                        }
                        Err(msg) => bad.push(format!("{name}: {msg}")),
                    }
                }
                if bad.is_empty() {
                    report.push(
                        "RAGE packages",
                        StepStatus::Ok,
                        format!(
                            "{} package(s), all with a valid RPF2/RPF3 table: {}",
                            rpfs.len(),
                            parsed.join("; ")
                        ),
                    );
                } else {
                    let note = encrypted_rpfs_note(&mut disc, &rpfs, regions.as_ref(), key_used);
                    report.push(
                        "RAGE packages",
                        StepStatus::Failed,
                        format!(
                            "{} package(s) under PS3_GAME/USRDIR; {good} with a valid RPF table; {} without: {}{}",
                            rpfs.len(),
                            bad.len(),
                            bad.join("; "),
                            note
                        ),
                    );
                }
            }
        }
        Err(e) => report.push(
            "RAGE packages",
            StepStatus::Failed,
            format!("cannot walk PS3_GAME/USRDIR: {e}"),
        ),
    }

    // EBOOT.BIN
    let eboot_path = "PS3_GAME/USRDIR/EBOOT.BIN";
    let mut executable_parsed = false;
    let mut executable_et_dyn = false;
    match disc.stat(eboot_path) {
        Ok(info) if info.is_dir => report.push(
            "EBOOT.BIN",
            StepStatus::Failed,
            "PS3_GAME/USRDIR/EBOOT.BIN is a directory",
        ),
        Ok(_) => match disc.read_prefix(eboot_path, MAX_EXECUTABLE_BYTES + 1) {
            Ok((bytes, size)) => {
                if bytes.len() > MAX_EXECUTABLE_BYTES {
                    report.push(
                        "EBOOT.BIN",
                        StepStatus::Failed,
                        format!(
                            "{eboot_path} is {size} bytes; the loader limit is {MAX_EXECUTABLE_BYTES} bytes"
                        ),
                    );
                } else if bytes.len() >= 4 && &bytes[0..4] == b"\x7fELF" {
                    match ElfFile::parse(&bytes) {
                        Ok(elf) => {
                            executable_et_dyn = elf.header.e_type == ET_DYN;
                            report.push(
                                "EBOOT.BIN",
                                StepStatus::Ok,
                                format!(
                                    "plain ELF64 {} big-endian PowerPC64 (entry {:#x}, {} program headers, {} sections), {} bytes",
                                    elf.header.type_name(),
                                    elf.header.e_entry,
                                    elf.phdrs.len(),
                                    elf.shdrs.len(),
                                    size
                                ),
                            );
                            executable_parsed = true;
                        }
                        Err(e) => report.push(
                            "EBOOT.BIN",
                            StepStatus::Failed,
                            format!("ELF parse error: {e}"),
                        ),
                    }
                } else if bytes.len() >= 4 && &bytes[0..4] == b"SCE\0" {
                    match SelfFile::parse(&bytes) {
                        Ok(s) => {
                            let eh = s.elf.as_ref().unwrap();
                            let seg_summary = if s.segments.is_empty() {
                                "no segment-info entries".to_string()
                            } else {
                                let enc = s.segments.iter().filter(|x| x.encryption != 0).count();
                                let comp = s.segments.iter().filter(|x| x.compression == 2).count();
                                format!(
                                    "{} segments ({} encrypted, {} zlib-compressed)",
                                    s.segments.len(),
                                    enc,
                                    comp
                                )
                            };
                            let app = match &s.app_info {
                                Some(a) if a.self_type != 0 => format!(
                                    ", type {} ({})",
                                    AppInfo::type_name(a.self_type),
                                    a.self_type
                                ),
                                _ => String::new(),
                            };
                            let detail = format!(
                                "SELF v{}, key revision {:#06x}{}, ELF64 {} big-endian PowerPC64 (entry {:#x}, {} program headers, {} sections), {}",
                                s.sce.version,
                                s.sce.key_revision,
                                app,
                                eh.type_name(),
                                eh.e_entry,
                                s.phdrs.len(),
                                s.shdrs.len(),
                                seg_summary
                            );
                            match s.load_payload(&bytes) {
                                Ok(payload) => {
                                    let crypto_note = match &payload.metadata {
                                        Some(meta) => format!(
                                            "SELF metadata decrypted ({} section(s), {} key(s)); {} encrypted segment(s) decrypted with the built-in APP key revision 0x0001; {} zlib-compressed segment(s) inflated",
                                            meta.sections.len(),
                                            meta.keys.len(),
                                            payload.encrypted_segments_decrypted,
                                            payload.compressed_segments_inflated
                                        ),
                                        None => format!(
                                            "payload is plaintext; {} zlib-compressed segment(s) inflated",
                                            payload.compressed_segments_inflated
                                        ),
                                    };
                                    if eh.e_type == ET_DYN {
                                        executable_et_dyn = true;
                                        executable_parsed = true;
                                        report.push(
                                            "EBOOT.BIN",
                                            StepStatus::Ok,
                                            format!("{detail}; {crypto_note}; ET_DYN/PRX payload decrypted but not loaded"),
                                        );
                                    } else {
                                        match Ppc64::load_self_payload(&s, &payload) {
                                            Ok(cpu) => {
                                                report.push(
                                                    "EBOOT.BIN",
                                                    StepStatus::Ok,
                                                    format!(
                                                        "{detail}; {crypto_note}; ELF payload loaded ({:#x} bytes mapped)",
                                                        cpu.memory.mapped_bytes()
                                                    ),
                                                );
                                                executable_parsed = true;
                                            }
                                            Err(e) => report.push(
                                                "EBOOT.BIN",
                                                StepStatus::Failed,
                                                format!("{detail}; payload decrypted but ELF load failed: {e}"),
                                            ),
                                        }
                                    }
                                }
                                Err(e) => report.push(
                                    "EBOOT.BIN",
                                    StepStatus::Failed,
                                    format!("{detail}; SELF payload decryption failed: {e}"),
                                ),
                            }
                        }
                        Err(e) => report.push(
                            "EBOOT.BIN",
                            StepStatus::Failed,
                            format!("SELF parse error: {e}"),
                        ),
                    }
                } else {
                    let ent = entropy(&bytes);
                    let sector = file_first_sector(&mut disc, eboot_path);
                    let note = match sector.and_then(|s| encrypted_file_note(regions.as_ref(), s, key_used)) {
                        Some(n) => format!("; {n}"),
                        None => "; no plaintext SELF/ELF header: the data is encrypted or not a PS3 executable".to_string(),
                    };
                    report.push(
                        "EBOOT.BIN",
                        StepStatus::Failed,
                        format!(
                            "not a PS3 SELF or ELF executable: {} bytes, first bytes [{}], entropy {:.4} bits/byte{}",
                            size,
                            hex_prefix(&bytes, 16),
                            ent,
                            note
                        ),
                    );
                }
            }
            Err(e) => report.push("EBOOT.BIN", StepStatus::Failed, format!("cannot read: {e}")),
        },
        Err(e) => report.push("EBOOT.BIN", StepStatus::Failed, format!("missing: {e}")),
    }

    // Execution backend
    if executable_parsed {
        if executable_et_dyn {
            report.push(
                "execution backend",
                StepStatus::Failed,
                "EBOOT.BIN is an ET_DYN/PRX module: PRX relocation, NID import resolution and module linking are not implemented; only ET_EXEC executables can run",
            );
        } else {
            report.push(
                "execution backend",
                StepStatus::Ok,
                "ET_EXEC executable: the Cell PPE interpreter (ppc.rs, with integer/FP, word atomics, an AltiVec/VMX vector subset, time base, FP estimates and FP convert/round instructions), cooperative round-robin PPU threads (sysPrxForUser sys_ppu_thread_create/exit, per-thread stack/TLS, blocking semaphore waits and lwmutex waits), the SPU interpreter subset (spu.rs, 96 integer SPU mnemonics, 256 KiB local store, MFC channels and SPURS syscalls; one SPURS task runs at a time), LV2 syscall subset (lv2.rs, including semaphores, sys_spu_initialize, time base and system time) and ELF/SELF loader (exec.rs: plain ELF, plaintext SELF and encrypted SELF segments with the built-in APP key revision 0x0001) are implemented; PS3 ET_EXEC import tables (PT_PROC_PRX_PARAM/libstub), process-entry registers, TLS via sys_initialize_tls and a PRX import HLE subset are implemented (sysPrxForUser lwmutex/time/thread-id/thread-create/thread-exit/atexit handlers, sys_fs cellFsStat, cellFsOpen, cellFsLseek and cellFsRead (minimal VFS: root and mounted device roots, 52-byte CellFsStat; paths below device roots return CELL_ENOENT when no backing file exists; an attached disc image backs /dev_bdvd file stat/open/read and cellFsOpen returns read-only descriptors from 3 with per-descriptor path, size and offset; flags other than CELL_FS_O_RDONLY or non-null arg/size fail loudly; cellFsLseek supports SEEK_SET/SEEK_CUR/SEEK_END and writes the new u64 position, with EFAULT/EBADF/EINVAL errors; cellFsRead reads at the descriptor offset from the attached disc, advances the offset by the bytes read, stops at EOF, validates nread/buf/fd with EFAULT/EBADF errors (invalid nread is left untouched; null buf, bad fd and bad buffer range zero nread) and leaves the offset unchanged), sys_net_initialize_network_ex, cellNetCtlInit/Term/GetState, cellSysmodule load/unload/is-loaded, cellSysutilRegisterCallback (4 callback slots; slot >= 4 returns CELL_SYSUTIL_ERROR_VALUE 0x8002b102; callbacks are stored, not invoked), cellSysutil cellVideoOutGetState (videoOut=0 primary, deviceIndex=0: writes a modeled 16-byte big-endian CellVideoOutState to the guest pointer: enabled=0, RGB colorSpace=1, 6 reserved bytes zero, default resolutionId=2 (720), scanMode=1 (progressive), conversion=0, default aspect=2 (16:9), 2 reserved bytes zero, refreshRates=1 (59.94 Hz); reports the resolutionId and resolved aspect recorded by a successful cellVideoOutConfigure for primary device 0 (default 720p 16:9 before configure); returns 0; null state returns ILLEGAL_PARAMETER 0x8002b222 before other checks; primary deviceIndex >= 1 or secondary returns DEVICE_NOT_FOUND 0x8002b224; videoOut other than 0/1 returns UNSUPPORTED_VIDEO_OUT 0x8002b225; unmapped 16-byte output fails loudly; high 32 bits ignored; no video backend), cellSysutil cellVideoOutGetResolution (resolutionId and 4-byte CellVideoOutResolution pointer in the low 32 bits of r3/r4, high 32 bits ignored: null pointer returns ILLEGAL_PARAMETER 0x8002b222; known RPCS3 _IntGetResolutionInfo IDs write big-endian u16 width/height and return 0 (720=2 -> 1280x720, 1080=1 -> 1920x1080, 480=4 -> 720x480, 576=5 -> 720x576, 1600x1080=0x0a, 1440x1080=0x0b, 1280x1080=0x0c, 960x1080=0x0d, raw 0x64/0x82/0x83/0x92/0xa1, 3D/dualview 0x81/0x88-0x8b/0x91/0x98-0x9b); unknown IDs return ILLEGAL_PARAMETER 0x8002b222 without writing; unmapped 4-byte output for a known ID fails loudly; no video backend), cellSysutil cellVideoOutGetResolutionAvailability (u32 videoOut/resolutionId/aspect/option in the low 32 bits of r3-r6, high 32 bits and r7 ignored: valid videoOut returns a boolean result in r3 (0 or 1), not an error; primary output=0 returns 1 only for resolutionId=720 (2) with aspect AUTO (0) or the modeled 16:9 (2), and returns 0 for all other resolution IDs/aspects; secondary output=1 returns 0; other videoOut returns UNSUPPORTED_VIDEO_OUT 0x8002b225; option ignored; stereo disabled so 3D/dualview modes stay 0; no guest memory access; no video backend), cellSysutil cellVideoOutConfigure (u32 videoOut, a 16-byte CellVideoOutConfiguration pointer, option and waitForEvent in the low 32 bits of r3-r6, high bits ignored: a null config returns ILLEGAL_PARAMETER 0x8002b222 first, zero pitch returns PARAMETER_OUT_OF_RANGE 0x8002b223, resolutionId 0x92 or 0xa1 returns ILLEGAL_CONFIGURATION 0x8002b221, and an unknown resolutionId or any resolutionId >= 0x81 with stereo disabled returns UNSUPPORTED_DISPLAY_MODE 0x8002b226; success records resolutionId/format/pitch and the resolved aspect (4:3 stays 4:3, AUTO or unknown becomes modeled 16:9), sets requested_vsync=true and returns 0, and updates the modeled resolutionId/aspect reported by cellVideoOutGetState for primary device 0 (default 720p 16:9 before a successful configure); videoOut, option, waitForEvent, format and aspect are not validated and option is never dereferenced; an unmapped 16-byte config fails loudly; no video backend), cellGcmSys cellGcmInit2_xB70B4AD3 (minimal RSX local-memory init for is_main_memory=0: maps 4096 + max(cmdSize, 32768) bytes at 0xC0000000, writes CellGcmContextData {begin=0xC0001000, end=0xC0007FFC, current=begin, callback=0} at synthetic 0x6E000000, big-endian CellGcmControl {put=0x1000, get=0x1000, ref=0xFFFFFFFF} at synthetic 0x6E000040 and a zeroed synthetic label page at 0x6E001000, and stores the context pointer at *context, records CellGcmConfig with 650/500 MHz frequencies; is_main_memory nonzero and unmapped context pointers fail loudly, null/misaligned context pointers return INVALID_VALUE/INVALID_ALIGNMENT; no RSX device context, FIFO consumer, overflow callback or full local-memory mapping), cellGcmMapEaIoAddress (validates nonzero size and 1 MiB-aligned ea/io/size and that the 208 MiB EA range at 0x40000000 is mapped, else returns CELL_EINVAL; records 1 MiB EA/IO page entries in 0xC00/0x200 offset tables and returns 0; overlapping/duplicate remap fails loudly before changing state), cellGcmGetConfiguration (void getter: after init writes the 24-byte big-endian CellGcmConfig to the guest pointer and leaves r3 unchanged; no-op before init even for null/unmapped pointers; null, non-4-byte-aligned or unmapped 24-byte output ranges fail loudly), cellGcmGetControlRegister (no arguments; returns 0 before init, and after init returns the synthetic control-register address 0x6E000040 in r3 where big-endian CellGcmControl put/get/ref are initialized to 0x1000/0x1000/0xFFFFFFFF; no RSX FIFO consumer exists), cellGcmGetLabelAddress (u8 index: after init returns the synthetic label slot 0x6E001000 + 0x10*index in r3, 256 mapped 16-byte slots of plain writable guest memory, high 32 bits cleared; fails loudly before init; no RSX consumer), cellGcmSetFlipMode (void setter: low 32 bits of r3 are mode; stores requested_vsync = (mode == 2) in RSX renderer state independent of GCM init, other modes clear it; high 32 bits ignored; leaves r3 unchanged; no GCM init check, error return or guest memory access; no RSX backend consumes it), cellGcmSetDisplayBuffer (id in the low 8 bits of r3 and offset/pitch/width/height in the low 32 bits of r4-r7, high bits ignored; id > 7 returns CELL_GCM_ERROR_FAILURE; after init records the four fields in one of eight internal CellGcmDisplayInfo slots, raises the display-buffer count to at least id + 1 and returns 0; a valid call before init fails loudly; no guest-visible display-info array or RSX consumer exists), cellGcmAddressToOffset (address in the low 32 bits of r3 and output pointer in the low 32 bits of r4, high bits ignored; before init fails loudly because no offset table exists; maps address - local_address when that 32-bit wrapping subtraction is below local_size; otherwise looks up the 1 MiB EA page address >> 20 in the 0xC00-entry ea_to_io table and accepts (io_page << 20) | (address & 0xFFFFF) only when io_page << 20 is below the modeled 256 MiB main-memory size; an unmapped 0xffff sentinel, an IO page at or above 256 MiB or an EA page outside the table returns CELL_GCM_ERROR_FAILURE 0x802100ff without writing *offset and before output-pointer checks; on success writes the big-endian u32 offset and returns 0; a null or unmapped 4-byte output range on the success path fails loudly; no RSX IO space or consumer exists), cellSpurs cellSpursJobGuardInitialize (low 32 bits of r3-r5 are jobChain, jobGuard and notifyCount and low 8 bits of r6/r7 are requestSpuCount and autoReset, high bits ignored; null jobChain or jobGuard returns CELL_SPURS_JOB_ERROR_NULL_POINTER 0x80410a11 first, either pointer not 128-byte aligned returns CELL_SPURS_JOB_ERROR_ALIGN 0x80410a10, then a mapped 0x110-byte job chain is checked and workloadId at +0x74 >= 32 returns CELL_SPURS_JOB_ERROR_INVAL 0x80410a02; success zeroes the mapped 0x80-byte job guard and writes ncount0 +0x00 and ncount1 +0x04 = notifyCount, jobChain +0x08, requestSpuCount +0x10 and autoReset +0x20 as u32, zero +0x30 = 0 and returns 0; errors leave the guard untouched; unmapped or partially mapped job chain or job guard fails loudly), cellSpurs cellSpursJobGuardReset (low 32 bits of r3 are the job guard pointer, high bits ignored; null jobGuard returns CELL_SPURS_JOB_ERROR_NULL_POINTER 0x80410a11 first, a pointer not 128-byte aligned returns CELL_SPURS_JOB_ERROR_ALIGN 0x80410a10, then the mapped 0x80-byte job guard is required (unmapped fails loudly); success copies the big-endian u32 ncount1 at +0x04 to ncount0 at +0x00, leaves all other guard bytes untouched and returns 0), cellSpurs cellSpursRunJobChain (low 32 bits of r3 are the job chain pointer, high bits ignored; null jobChain returns CELL_SPURS_JOB_ERROR_NULL_POINTER 0x80410a11 first, a pointer not 128-byte aligned returns CELL_SPURS_JOB_ERROR_ALIGN 0x80410a10, then the mapped 0x110-byte job chain is required (unmapped fails loudly) and workloadId at +0x74 >= 32 returns CELL_SPURS_JOB_ERROR_INVAL 0x80410a02 and jmVer at +0x2d <= 1 returns CELL_SPURS_JOB_ERROR_PERM 0x80410a09; the big-endian u64 spurs pointer at +0x78 uses its low 32 bits: null returns policy CELL_SPURS_POLICY_MODULE_ERROR_NULL_POINTER 0x80410811 and a misaligned pointer returns policy CELL_SPURS_POLICY_MODULE_ERROR_ALIGN 0x80410810 without dereferencing, an aligned pointer requires the mapped prefix through +0xd70 (unmapped fails loudly), the ignored cellSpursSendWorkloadSignal result is modeled by setting bit 0x8000 >> (wid % 16) in wklSignal1 +0x70 or wklSignal2 +0x78 only for a valid enabled runnable workload with no exception, and cellSpursWakeUp returns CELL_SPURS_JOB_ERROR_STAT 0x80410a0f on a nonzero exception or else sets handlerDirty +0xd64 = 1 and returns 0; handlerWaiting is untouched and no workload state is registered), cellVideoOutSetGamma, cellSpurs attribute/initialize, job-chain attribute/create, job-guard initialize/reset/run-chain, taskset create, event-flag initialize/attach/set/wait/try-wait, task LS-pattern, context-size and create-task execution on the SPU interpreter, and all 38 public cellSync exports plus the four hidden _cellSyncLFQueue...2 NIDs with single-thread LFQueue ANY2ANY low-level push/pop; blocking waits and waiter callbacks fail loudly). Not implemented: most sys_fs/filesystem imports, the remaining cellGcmSys path (report addresses, main-memory RSX I/O space/address translation/unmap, overflow callback) and most cellSysutil/other PRX/NID libraries (next cellSpurs cellSpursRunJobChain NID 0xf31731bb), remaining PPU thread syscalls (join/detach), remaining SPU instructions (FP/vector/decimal), the full SPURS job/scheduling runtime and LV2 event queues, LV2 mutexes, most other cellSpurs and PRX/NID libraries, remaining VMX/PPE instructions, doubleword atomics, RSX GPU rendering, input/audio/storage. With ps3-run --max-steps 100000000, the real EBOOT runs the created SPU task, passes cellSpursEventFlagWait, creates a worker PPU thread, stats, opens, seeks and reads /dev_bdvd/PS3_GAME/USRDIR/common.rpf from the attached disc via sys_fs cellFsStat/cellFsOpen/cellFsLseek/cellFsRead (fd 3), cellSysutilRegisterCallback succeeds, cellGcmSys cellGcmInit2_xB70B4AD3 returns 0 (maps 0x301000 bytes at 0xC0000000, writes CellGcmContextData at 0x6E000000 and stores it at *context, records CellGcmConfig), cellGcmMapEaIoAddress returns 0 (records the 0x40000000/IO 0/0x0d000000 1 MiB page mapping), cellGcmGetConfiguration returns void (writes the 24-byte CellGcmConfig to the guest pointer), cellGcmGetControlRegister returns 0x6E000040 (the modeled control-register address), cellGcmGetLabelAddress returns 0x6E001400 (index 0x40 label slot), cellVideoOutGetState returns 0 (writes the modeled 16-byte CellVideoOutState to 0x7ffefa18), cellVideoOutGetResolution returns 0 (writes the modeled 4-byte CellVideoOutResolution 1280x720 to 0x7ffefa10), cellVideoOutGetResolutionAvailability returns 1 (boolean availability for the modeled primary 720p 16:9 mode), cellGcmSys cellGcmSetFlipMode(2) records requested_vsync=true at 70,487,535 instructions, cellGcmSys cellGcmSetDisplayBuffer(0, 0x400000, 0x1400, 0x500, 0x2d0) records display buffer 0 at 70,516,424 instructions, cellSysutil cellVideoOutConfigure no longer blocks at 70,516,511 instructions, cellGcmSys cellGcmAddressToOffset succeeds at 70,575,982 instructions, cellSpurs cellSpursJobGuardInitialize succeeds at 70,639,516 instructions (clears/fills the 0x80-byte job guard and returns 0), cellSpurs cellSpursJobGuardReset succeeds at 70,639,533 instructions (restores ncount0 from ncount1 and returns 0), cellSpurs cellSpursRunJobChain succeeds at 70,640,213 instructions (validates the job chain and SPURS pointer, sets handlerDirty=1 and returns 0 at 70,640,214; no workload signal bit is set), and execution currently stops after 70,839,954 instructions at PC 0x6fa398 (std r7,0(r6)) with unmapped memory write at 0xc0f08080 (RSX local memory beyond the mapped 0x301000-byte command buffer at 0xC0000000; not a missing import). Shaders can be translated to GLSL offline (shaders.rs) but nothing draws them yet",
            );
        }
    } else {
        report.push(
            "execution backend",
            StepStatus::Skipped,
            "not reached: no readable PS3 executable was loaded",
        );
    }

    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        build_iso, encrypt_disc_range, gta_iv_disc_sector0, hello_elf, minimal_sfb, minimal_sfo,
        rpf2_archive, rpf2_archive_le_encrypted_toc, rpf3_archive, temp_file, wrap_encrypted_self,
    };

    fn sector0(count: u32, bounds: &[u32]) -> Vec<u8> {
        let mut sec0 = vec![0u8; 2048];
        sec0[0..4].copy_from_slice(&count.to_be_bytes());
        for (i, b) in bounds.iter().enumerate() {
            sec0[12 + i * 4..16 + i * 4].copy_from_slice(&b.to_be_bytes());
        }
        sec0
    }

    #[test]
    fn missing_image_fails_loudly() {
        let p = std::env::temp_dir().join("tombox-ps3-does-not-exist.img");
        let r = preflight(&p);
        assert!(!r.ok());
        assert_eq!(r.steps.len(), 1);
        assert_eq!(r.steps[0].status, StepStatus::Failed);
    }

    #[test]
    fn encrypted_file_note_names_the_range_for_game_payload_sectors() {
        let r = DiscRegions::parse(&gta_iv_disc_sector0(), 5_511_264).unwrap();
        let note = encrypted_file_note(Some(&r), 0x517cba, false).unwrap();
        assert!(note.contains("sector 0x517cba"), "{note}");
        assert!(note.contains("0x69f..0x521840"), "{note}");
        assert!(note.contains("encrypted retail disc data"), "{note}");
        assert!(note.contains("no disc key supplied"), "{note}");
        assert!(note.contains("encrypted sectors are read as stored"), "{note}");

        // With a disc key the note says the sectors were decrypted but the
        // header is still unreadable (wrong key or another layer).
        let with_key = encrypted_file_note(Some(&r), 0x517cba, true).unwrap();
        assert!(with_key.contains("read with the supplied disc key"), "{with_key}");
        assert!(!with_key.contains("no disc key supplied"), "{with_key}");

        // The update region and a missing table give no encryption note.
        assert!(encrypted_file_note(Some(&r), 0x521840, false).is_none());
        assert!(encrypted_file_note(None, 0x517cba, false).is_none());
    }

    #[test]
    fn preflight_names_the_encrypted_range_for_rpf_and_eboot() {
        let sfb = minimal_sfb();
        let sfo = minimal_sfo();
        let eboot = vec![0xAAu8; 3 * 2048];
        let rpf = vec![0xBBu8; 4 * 2048];
        let mut img = build_iso(&[
            ("PS3_DISC.SFB", &sfb),
            ("PS3_GAME/PARAM.SFO", &sfo),
            ("PS3_GAME/USRDIR/EBOOT.BIN", &eboot),
            ("PS3_GAME/USRDIR/audio.rpf", &rpf),
        ]);
        let total = (img.len() / 2048) as u32;
        assert_eq!(total, 32, "test image layout changed");
        // [0, 20) and [30, 32) unencrypted; [20, 30) encrypted. EBOOT.BIN
        // starts at sector 25 and audio.rpf at 28.
        img[..2048].copy_from_slice(&sector0(2, &[20, total - 2, total - 1]));
        let p = temp_file("encrypted-iso", &img);
        let r = preflight(&p);
        let _ = std::fs::remove_file(&p);

        let step = |name: &str| {
            r.steps
                .iter()
                .find(|s| s.name == name)
                .unwrap_or_else(|| panic!("missing step {name}: {:?}", r.steps))
        };
        assert_eq!(step("disc image").status, StepStatus::Ok);
        assert_eq!(step("PS3_DISC.SFB").status, StepStatus::Ok);
        assert_eq!(step("PARAM.SFO").status, StepStatus::Ok);
        let enc = step("disc encryption");
        assert_eq!(enc.status, StepStatus::Ok, "{}", enc.detail);
        assert_eq!(
            enc.detail,
            "sector 0 region table: encrypted sectors [0x14..0x1e], unencrypted sectors [0x0..0x14, 0x1e..0x20]; no disc key supplied (pass --dkey <32 hex digits or key file>): encrypted sectors are read as stored"
        );
        let rpf_step = step("RAGE packages");
        assert_eq!(rpf_step.status, StepStatus::Failed);
        assert!(
            rpf_step.detail.contains(
                "all 1 package(s) start in the encrypted sector range(s) [0x14..0x1e]"
            ),
            "{}",
            rpf_step.detail
        );
        assert!(rpf_step.detail.contains(NO_KEY), "{}", rpf_step.detail);
        let eboot_step = step("EBOOT.BIN");
        assert_eq!(eboot_step.status, StepStatus::Failed);
        assert!(
            eboot_step
                .detail
                .contains("the file starts at sector 0x19, inside the encrypted sector range(s) [0x14..0x1e]"),
            "{}",
            eboot_step.detail
        );
        assert!(eboot_step.detail.contains(NO_KEY), "{}", eboot_step.detail);
        assert!(!eboot_step.detail.contains("filler"), "{}", eboot_step.detail);
        assert_eq!(r.failures.len(), 2, "{:?}", r.failures);
        assert!(!r.ok());
    }

    #[test]
    fn preflight_fails_loudly_on_a_malformed_region_table() {
        let sfb = minimal_sfb();
        let sfo = minimal_sfo();
        let eboot = vec![0xAAu8; 2048];
        let mut img = build_iso(&[
            ("PS3_DISC.SFB", &sfb),
            ("PS3_GAME/PARAM.SFO", &sfo),
            ("PS3_GAME/USRDIR/EBOOT.BIN", &eboot),
        ]);
        let total = (img.len() / 2048) as u32;
        // Boundaries out of order: 20 then 10.
        img[..2048].copy_from_slice(&sector0(2, &[20, 10, total - 1]));
        let p = temp_file("bad-regions-iso", &img);
        let r = preflight(&p);
        let _ = std::fs::remove_file(&p);

        let enc = r
            .steps
            .iter()
            .find(|s| s.name == "disc encryption")
            .unwrap();
        assert_eq!(enc.status, StepStatus::Failed);
        assert!(
            enc.detail.contains("sector 0 PS3 disc region table is invalid"),
            "{}",
            enc.detail
        );
        assert!(
            enc.detail.contains("not after the previous boundary"),
            "{}",
            enc.detail
        );
        assert!(
            r.failures.iter().any(|f| f.starts_with("disc encryption:")),
            "{:?}",
            r.failures
        );
        // Without a usable table the EBOOT failure uses the neutral wording.
        let eboot_step = r.steps.iter().find(|s| s.name == "EBOOT.BIN").unwrap();
        assert!(
            eboot_step.detail.contains("no plaintext SELF/ELF header"),
            "{}",
            eboot_step.detail
        );
        assert!(
            !eboot_step.detail.contains("encrypted sector range"),
            "{}",
            eboot_step.detail
        );
    }

    #[test]
    fn preflight_parses_plaintext_rpf_packages() {
        let sfb = minimal_sfb();
        let sfo = minimal_sfo();
        let eboot = vec![0xAAu8; 2048];
        let rpf = rpf2_archive(&[("shader.cgb", b"vp"), ("data/x.bin", &[1, 2, 3])]);
        let img = build_iso(&[
            ("PS3_DISC.SFB", &sfb),
            ("PS3_GAME/PARAM.SFO", &sfo),
            ("PS3_GAME/USRDIR/EBOOT.BIN", &eboot),
            ("PS3_GAME/USRDIR/test.rpf", &rpf),
        ]);
        let p = temp_file("plaintext-rpf-iso", &img);
        let r = preflight(&p);
        let _ = std::fs::remove_file(&p);

        let step = |name: &str| {
            r.steps
                .iter()
                .find(|s| s.name == name)
                .unwrap_or_else(|| panic!("missing step {name}: {:?}", r.steps))
        };
        assert_eq!(step("disc encryption").status, StepStatus::Skipped);
        let rpf_step = step("RAGE packages");
        assert_eq!(rpf_step.status, StepStatus::Ok, "{}", rpf_step.detail);
        assert_eq!(
            rpf_step.detail,
            "1 package(s), all with a valid RPF2/RPF3 table: TEST.RPF: RPF2, 4 entries, 2048-byte TOC at 0x800; plaintext TOC; 2 file(s) (2 binary, 0 resource, 0 compressed)"
        );
        // EBOOT.BIN is still a blocker, with the neutral note because the
        // synthetic image has no sector 0 region table.
        let eboot_step = step("EBOOT.BIN");
        assert_eq!(eboot_step.status, StepStatus::Failed);
        assert!(
            eboot_step.detail.contains("no plaintext SELF/ELF header"),
            "{}",
            eboot_step.detail
        );
        assert_eq!(r.failures.len(), 1, "{:?}", r.failures);
    }

    #[test]
    fn preflight_fails_loudly_on_encrypted_file_payloads_and_corrupt_tocs() {
        let sfb = minimal_sfb();
        let sfo = minimal_sfo();
        let eboot = vec![0xAAu8; 2048];
        // Tagged TOC that is not valid GTA IV RAGE ciphertext.
        let mut corrupt_toc = rpf2_archive(&[("a.bin", b"abc")]);
        corrupt_toc[16..20].copy_from_slice(&0x0FFF_FFF9u32.to_be_bytes());
        let mut enc_files = rpf3_archive(&[("b.bin", b"def")]);
        enc_files[20..24].copy_from_slice(&0xDEAD_BEEFu32.to_be_bytes());
        let img = build_iso(&[
            ("PS3_DISC.SFB", &sfb),
            ("PS3_GAME/PARAM.SFO", &sfo),
            ("PS3_GAME/USRDIR/EBOOT.BIN", &eboot),
            ("PS3_GAME/USRDIR/enc.rpf", &corrupt_toc),
            ("PS3_GAME/USRDIR/files.rpf", &enc_files),
        ]);
        let p = temp_file("encrypted-rpf-iso", &img);
        let r = preflight(&p);
        let _ = std::fs::remove_file(&p);

        let rpf_step = r
            .steps
            .iter()
            .find(|s| s.name == "RAGE packages")
            .unwrap();
        assert_eq!(rpf_step.status, StepStatus::Failed);
        let d = &rpf_step.detail;
        assert!(
            d.contains("2 package(s) under PS3_GAME/USRDIR; 0 with a valid RPF table; 2 without"),
            "{d}"
        );
        assert!(d.contains("ENC.RPF: RPF2 "), "{d}");
        assert!(
            d.contains("FILES.RPF: RPF3: file contents are encrypted (FileDecryptionTag 0xdeadbeef): RPF file payload decryption is not implemented"),
            "{d}"
        );
        assert!(!d.contains("out of scope"), "{d}");
        // The image has no region table, so no encrypted-sector note is added.
        assert!(!d.contains("encrypted sector range"), "{d}");
        assert!(!d.contains(NO_KEY), "{d}");
        assert_eq!(r.failures.len(), 2, "{:?}", r.failures);
    }

    #[test]
    fn preflight_with_disc_key_decrypts_encrypted_iso_and_rpf() {
        let sfb = minimal_sfb();
        let sfo = minimal_sfo();
        let eboot = vec![0xAAu8; 2048];
        let rpf = rpf2_archive_le_encrypted_toc(
            0xFFFF_FFFF,
            &[("readme.txt", b"hello"), ("dir/a.bin", &[1, 2, 3])],
        );
        assert_eq!(rpf.len(), 4 * 2048);
        let pad = vec![0u8; 3 * 2048];
        let mut img = build_iso(&[
            ("PS3_DISC.SFB", &sfb),
            ("PS3_GAME/PARAM.SFO", &sfo),
            ("PS3_GAME/USRDIR/EBOOT.BIN", &eboot),
            ("PS3_GAME/USRDIR/audio.rpf", &rpf),
            ("PS3_GAME/USRDIR/PAD.BIN", &pad),
        ]);
        let total = (img.len() / 2048) as u32;
        assert_eq!(total, 33, "test image layout changed");
        // Layout: dirs 20..23; SFB 23, SFO 24, EBOOT 25, audio.rpf 26..30,
        // PAD 30..33. Encrypted region [25, 31); clear [0, 25) and [31, 33).
        let key_bytes = [0x11u8; 16];
        encrypt_disc_range(&mut img, &key_bytes, 25, 31);
        img[..2048].copy_from_slice(&sector0(2, &[25, 31, total - 1]));
        let p = temp_file("disc-key-iso", &img);
        let key = DiscKey::from_bytes(key_bytes);
        let r = preflight_with_key(&p, Some(&key));
        // Without a key the same image is unreadable: RPF + EBOOT fail.
        let no_key = preflight(&p);

        let step = |r: &BootReport, name: &str| {
            r.steps
                .iter()
                .find(|s| s.name == name)
                .unwrap_or_else(|| panic!("missing step {name}: {:?}", r.steps))
                .clone()
        };
        let enc = step(&r, "disc encryption");
        assert_eq!(enc.status, StepStatus::Ok, "{}", enc.detail);
        assert_eq!(
            enc.detail,
            "sector 0 region table: encrypted sectors [0x19..0x1f], unencrypted sectors [0x0..0x19, 0x1f..0x21]; disc key supplied: encrypted sectors are decrypted (AES-128-CBC per sector)"
        );
        let rpf_step = step(&r, "RAGE packages");
        assert_eq!(rpf_step.status, StepStatus::Ok, "{}", rpf_step.detail);
        assert_eq!(
            rpf_step.detail,
            "1 package(s), all with a valid RPF2/RPF3 table: AUDIO.RPF: RPF2, 4 entries, 2048-byte TOC at 0x800; TOC decrypted (GTA IV RAGE cipher, tag 0xffffffff); 2 file(s) (2 binary, 0 resource, 0 compressed)"
        );
        let eboot_step = step(&r, "EBOOT.BIN");
        assert_eq!(eboot_step.status, StepStatus::Failed);
        assert!(
            eboot_step.detail.contains("not a PS3 SELF or ELF executable: 2048 bytes"),
            "{}",
            eboot_step.detail
        );
        assert!(
            eboot_step.detail.contains("the sectors were read with the supplied disc key, but the payload is still not a plaintext header (wrong disc key or an additional encryption layer)"),
            "{}",
            eboot_step.detail
        );
        assert_eq!(r.failures.len(), 1, "{:?}", r.failures);

        // Without a key: the disc encryption step explains how to pass one.
        let enc0 = step(&no_key, "disc encryption");
        assert!(enc0.detail.ends_with(NO_KEY), "{}", enc0.detail);
        assert_eq!(step(&no_key, "RAGE packages").status, StepStatus::Failed);
        assert_eq!(no_key.failures.len(), 2, "{:?}", no_key.failures);

        // With a wrong key the packages still fail, and the message says the
        // sectors were read with the supplied key.
        let wrong = DiscKey::from_bytes([0x22u8; 16]);
        let rw = preflight_with_key(&p, Some(&wrong));
        let rpf_w = step(&rw, "RAGE packages");
        assert_eq!(rpf_w.status, StepStatus::Failed);
        assert!(rpf_w.detail.contains("no RPF2/RPF3 header"), "{}", rpf_w.detail);
        assert!(
            rpf_w.detail.contains("read with the supplied disc key"),
            "{}",
            rpf_w.detail
        );
        assert_eq!(rw.failures.len(), 2, "{:?}", rw.failures);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn preflight_decrypts_encrypted_self_eboot_and_reports_loaded_payload() {
        let sfb = minimal_sfb();
        let sfo = minimal_sfo();
        let elf = hello_elf(b"boot self\n", 0);
        let eboot = wrap_encrypted_self(&elf, true);
        let img = build_iso(&[
            ("PS3_DISC.SFB", &sfb),
            ("PS3_GAME/PARAM.SFO", &sfo),
            ("PS3_GAME/USRDIR/EBOOT.BIN", &eboot),
        ]);
        let p = temp_file("encrypted-self-eboot-iso", &img);
        let r = preflight(&p);
        let _ = std::fs::remove_file(&p);

        let step = |name: &str| {
            r.steps
                .iter()
                .find(|s| s.name == name)
                .unwrap_or_else(|| panic!("missing step {name}: {:?}", r.steps))
        };
        let eboot_step = step("EBOOT.BIN");
        assert_eq!(eboot_step.status, StepStatus::Ok, "{}", eboot_step.detail);
        let d = &eboot_step.detail;
        assert!(d.contains("type APP (4)"), "{d}");
        assert!(d.contains("1 program headers, 0 sections"), "{d}");
        assert!(d.contains("SELF metadata decrypted (1 section(s), 2 key(s))"), "{d}");
        assert!(
            d.contains("1 encrypted segment(s) decrypted with the built-in APP key revision 0x0001"),
            "{d}"
        );
        assert!(d.contains("1 zlib-compressed segment(s) inflated"), "{d}");
        assert!(d.contains("ELF payload loaded"), "{d}");
        let backend = step("execution backend");
        assert_eq!(backend.status, StepStatus::Ok, "{}", backend.detail);
        assert!(
            backend.detail.contains("cellGcmInit2_xB70B4AD3 returns 0"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("CellGcmControl {put=0x1000, get=0x1000, ref=0xFFFFFFFF} at synthetic 0x6E000040"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("cellGcmMapEaIoAddress returns 0"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("cellGcmGetConfiguration returns void"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("cellGcmGetControlRegister returns 0x6E000040"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("cellGcmGetLabelAddress returns 0x6E001400"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("cellVideoOutGetState returns 0 (writes the modeled 16-byte CellVideoOutState to 0x7ffefa18)"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("cellSysutil cellVideoOutGetState (videoOut=0 primary, deviceIndex=0: writes a modeled 16-byte big-endian CellVideoOutState to the guest pointer: enabled=0, RGB colorSpace=1, 6 reserved bytes zero, default resolutionId=2 (720), scanMode=1 (progressive), conversion=0, default aspect=2 (16:9), 2 reserved bytes zero, refreshRates=1 (59.94 Hz); reports the resolutionId and resolved aspect recorded by a successful cellVideoOutConfigure for primary device 0 (default 720p 16:9 before configure); returns 0;"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("cellVideoOutGetResolution returns 0 (writes the modeled 4-byte CellVideoOutResolution 1280x720 to 0x7ffefa10)"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("cellVideoOutGetResolutionAvailability returns 1 (boolean availability for the modeled primary 720p 16:9 mode)"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("cellSysutil cellVideoOutConfigure (u32 videoOut, a 16-byte CellVideoOutConfiguration pointer, option and waitForEvent in the low 32 bits of r3-r6, high bits ignored: a null config returns ILLEGAL_PARAMETER 0x8002b222 first, zero pitch returns PARAMETER_OUT_OF_RANGE 0x8002b223, resolutionId 0x92 or 0xa1 returns ILLEGAL_CONFIGURATION 0x8002b221, and an unknown resolutionId or any resolutionId >= 0x81 with stereo disabled returns UNSUPPORTED_DISPLAY_MODE 0x8002b226; success records resolutionId/format/pitch and the resolved aspect (4:3 stays 4:3, AUTO or unknown becomes modeled 16:9), sets requested_vsync=true and returns 0, and updates the modeled resolutionId/aspect reported by cellVideoOutGetState for primary device 0 (default 720p 16:9 before a successful configure); videoOut, option, waitForEvent, format and aspect are not validated and option is never dereferenced; an unmapped 16-byte config fails loudly; no video backend)"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("cellGcmSetFlipMode (void setter: low 32 bits of r3 are mode; stores requested_vsync = (mode == 2) in RSX renderer state independent of GCM init, other modes clear it; high 32 bits ignored; leaves r3 unchanged; no GCM init check, error return or guest memory access; no RSX backend consumes it)"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("cellGcmSetDisplayBuffer (id in the low 8 bits of r3 and offset/pitch/width/height in the low 32 bits of r4-r7, high bits ignored; id > 7 returns CELL_GCM_ERROR_FAILURE; after init records the four fields in one of eight internal CellGcmDisplayInfo slots, raises the display-buffer count to at least id + 1 and returns 0; a valid call before init fails loudly; no guest-visible display-info array or RSX consumer exists)"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("cellGcmAddressToOffset (address in the low 32 bits of r3 and output pointer in the low 32 bits of r4, high bits ignored; before init fails loudly because no offset table exists; maps address - local_address when that 32-bit wrapping subtraction is below local_size; otherwise looks up the 1 MiB EA page address >> 20 in the 0xC00-entry ea_to_io table and accepts (io_page << 20) | (address & 0xFFFFF) only when io_page << 20 is below the modeled 256 MiB main-memory size; an unmapped 0xffff sentinel, an IO page at or above 256 MiB or an EA page outside the table returns CELL_GCM_ERROR_FAILURE 0x802100ff without writing *offset and before output-pointer checks; on success writes the big-endian u32 offset and returns 0; a null or unmapped 4-byte output range on the success path fails loudly; no RSX IO space or consumer exists)"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("cellSpurs cellSpursJobGuardInitialize (low 32 bits of r3-r5 are jobChain, jobGuard and notifyCount and low 8 bits of r6/r7 are requestSpuCount and autoReset, high bits ignored; null jobChain or jobGuard returns CELL_SPURS_JOB_ERROR_NULL_POINTER 0x80410a11 first, either pointer not 128-byte aligned returns CELL_SPURS_JOB_ERROR_ALIGN 0x80410a10, then a mapped 0x110-byte job chain is checked and workloadId at +0x74 >= 32 returns CELL_SPURS_JOB_ERROR_INVAL 0x80410a02; success zeroes the mapped 0x80-byte job guard and writes ncount0 +0x00 and ncount1 +0x04 = notifyCount, jobChain +0x08, requestSpuCount +0x10 and autoReset +0x20 as u32, zero +0x30 = 0 and returns 0; errors leave the guard untouched; unmapped or partially mapped job chain or job guard fails loudly)"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("cellSpurs cellSpursJobGuardReset (low 32 bits of r3 are the job guard pointer, high bits ignored; null jobGuard returns CELL_SPURS_JOB_ERROR_NULL_POINTER 0x80410a11 first, a pointer not 128-byte aligned returns CELL_SPURS_JOB_ERROR_ALIGN 0x80410a10, then the mapped 0x80-byte job guard is required (unmapped fails loudly); success copies the big-endian u32 ncount1 at +0x04 to ncount0 at +0x00, leaves all other guard bytes untouched and returns 0)"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("cellSpurs cellSpursRunJobChain (low 32 bits of r3 are the job chain pointer, high bits ignored; null jobChain returns CELL_SPURS_JOB_ERROR_NULL_POINTER 0x80410a11 first, a pointer not 128-byte aligned returns CELL_SPURS_JOB_ERROR_ALIGN 0x80410a10, then the mapped 0x110-byte job chain is required (unmapped fails loudly) and workloadId at +0x74 >= 32 returns CELL_SPURS_JOB_ERROR_INVAL 0x80410a02 and jmVer at +0x2d <= 1 returns CELL_SPURS_JOB_ERROR_PERM 0x80410a09; the big-endian u64 spurs pointer at +0x78 uses its low 32 bits: null returns policy CELL_SPURS_POLICY_MODULE_ERROR_NULL_POINTER 0x80410811 and a misaligned pointer returns policy CELL_SPURS_POLICY_MODULE_ERROR_ALIGN 0x80410810 without dereferencing, an aligned pointer requires the mapped prefix through +0xd70 (unmapped fails loudly), the ignored cellSpursSendWorkloadSignal result is modeled by setting bit 0x8000 >> (wid % 16) in wklSignal1 +0x70 or wklSignal2 +0x78 only for a valid enabled runnable workload with no exception, and cellSpursWakeUp returns CELL_SPURS_JOB_ERROR_STAT 0x80410a0f on a nonzero exception or else sets handlerDirty +0xd64 = 1 and returns 0; handlerWaiting is untouched and no workload state is registered)"),
            "{}",
            backend.detail
        );
        assert!(
            backend.detail.contains("cellGcmSys cellGcmSetFlipMode(2) records requested_vsync=true at 70,487,535 instructions, cellGcmSys cellGcmSetDisplayBuffer(0, 0x400000, 0x1400, 0x500, 0x2d0) records display buffer 0 at 70,516,424 instructions, cellSysutil cellVideoOutConfigure no longer blocks at 70,516,511 instructions, cellGcmSys cellGcmAddressToOffset succeeds at 70,575,982 instructions, cellSpurs cellSpursJobGuardInitialize succeeds at 70,639,516 instructions (clears/fills the 0x80-byte job guard and returns 0), cellSpurs cellSpursJobGuardReset succeeds at 70,639,533 instructions (restores ncount0 from ncount1 and returns 0), cellSpurs cellSpursRunJobChain succeeds at 70,640,213 instructions (validates the job chain and SPURS pointer, sets handlerDirty=1 and returns 0 at 70,640,214; no workload signal bit is set), and execution currently stops after 70,839,954 instructions at PC 0x6fa398 (std r7,0(r6)) with unmapped memory write at 0xc0f08080 (RSX local memory beyond the mapped 0x301000-byte command buffer at 0xC0000000; not a missing import)"),
            "{}",
            backend.detail
        );
        assert!(r.ok(), "{:?}", r.failures);
    }

    #[test]
    fn preflight_fails_loudly_for_an_unsupported_self_key_revision() {
        let sfb = minimal_sfb();
        let sfo = minimal_sfo();
        let elf = hello_elf(b"boot self\n", 0);
        let mut eboot = wrap_encrypted_self(&elf, false);
        eboot[8..10].copy_from_slice(&0x0002u16.to_be_bytes());
        let img = build_iso(&[
            ("PS3_DISC.SFB", &sfb),
            ("PS3_GAME/PARAM.SFO", &sfo),
            ("PS3_GAME/USRDIR/EBOOT.BIN", &eboot),
        ]);
        let p = temp_file("unsupported-self-key-iso", &img);
        let r = preflight(&p);
        let _ = std::fs::remove_file(&p);

        let eboot_step = r.steps.iter().find(|s| s.name == "EBOOT.BIN").unwrap();
        assert_eq!(eboot_step.status, StepStatus::Failed);
        assert!(
            eboot_step.detail.contains("SELF payload decryption failed"),
            "{}",
            eboot_step.detail
        );
        assert!(
            eboot_step.detail.contains("key revision 0x0002"),
            "{}",
            eboot_step.detail
        );
        assert_eq!(
            r.steps
                .iter()
                .find(|s| s.name == "execution backend")
                .unwrap()
                .status,
            StepStatus::Skipped
        );
        assert_eq!(r.failures.len(), 1, "{:?}", r.failures);
    }

    #[test]
    fn preflight_fails_loudly_on_a_malformed_rpf_header() {
        let sfb = minimal_sfb();
        let sfo = minimal_sfo();
        let eboot = vec![0xAAu8; 2048];
        let mut bad_rpf = rpf2_archive(&[("a.bin", b"abc")]);
        bad_rpf[8..12].copy_from_slice(&0u32.to_be_bytes()); // entry count 0
        let img = build_iso(&[
            ("PS3_DISC.SFB", &sfb),
            ("PS3_GAME/PARAM.SFO", &sfo),
            ("PS3_GAME/USRDIR/EBOOT.BIN", &eboot),
            ("PS3_GAME/USRDIR/bad.rpf", &bad_rpf),
        ]);
        let p = temp_file("malformed-rpf-iso", &img);
        let r = preflight(&p);
        let _ = std::fs::remove_file(&p);

        let rpf_step = r
            .steps
            .iter()
            .find(|s| s.name == "RAGE packages")
            .unwrap();
        assert_eq!(rpf_step.status, StepStatus::Failed);
        let d = &rpf_step.detail;
        assert!(
            d.contains("BAD.RPF: RPF2 header fields are implausible in both byte orders"),
            "{d}"
        );
        assert!(
            d.contains("1 package(s) under PS3_GAME/USRDIR; 0 with a valid RPF table; 1 without"),
            "{d}"
        );
        assert_eq!(r.failures.len(), 2, "{:?}", r.failures);
    }

    /// Plaintext big-endian RPF2 archive with `n` entries: root directory 0
    /// plus `n - 1` empty binary files that share the name "a". The TOC is
    /// `n * 16` bytes plus a small name table, rounded up to 16.
    fn rpf2_flat_empty_files(n: u32) -> Vec<u8> {
        assert!(n >= 1);
        let entries_bytes = n as usize * 16;
        let names: &[u8] = b"root\0a\0";
        let toc_size = (entries_bytes + names.len()).next_multiple_of(16);
        let mut out = vec![0u8; 0x800 + toc_size];
        out[0..4].copy_from_slice(b"RPF2");
        out[4..8].copy_from_slice(&(toc_size as u32).to_be_bytes());
        out[8..12].copy_from_slice(&n.to_be_bytes());
        // Root directory entry: name "root", children 1..n.
        out[0x800..0x804].copy_from_slice(&0u32.to_be_bytes());
        out[0x808..0x80c].copy_from_slice(&(0x8000_0000u32 | 1).to_be_bytes());
        out[0x80c..0x810].copy_from_slice(&(n - 1).to_be_bytes());
        for i in 1..n as usize {
            let b = 0x800 + i * 16;
            out[b..b + 4].copy_from_slice(&5u32.to_be_bytes()); // name "a"
            // size 0, offset 0, stored size 0 (binary, not compressed)
        }
        out[0x800 + entries_bytes..0x800 + entries_bytes + names.len()].copy_from_slice(names);
        out
    }

    #[test]
    fn preflight_rereads_a_large_rpf_table_of_contents() {
        let sfb = minimal_sfb();
        let sfo = minimal_sfo();
        let eboot = vec![0xAAu8; 2048];
        let rpf = rpf2_flat_empty_files(5000);
        // TOC end = 0x800 + 80,016 = 82,064 > the 64 KiB first read.
        assert!(0x800 + 80_016 > 64 * 1024);
        let img = build_iso(&[
            ("PS3_DISC.SFB", &sfb),
            ("PS3_GAME/PARAM.SFO", &sfo),
            ("PS3_GAME/USRDIR/EBOOT.BIN", &eboot),
            ("PS3_GAME/USRDIR/COUNT.RPF", &rpf),
        ]);
        let p = temp_file("large-toc-rpf-iso", &img);
        let r = preflight(&p);
        let _ = std::fs::remove_file(&p);

        let step = r
            .steps
            .iter()
            .find(|s| s.name == "RAGE packages")
            .unwrap();
        assert_eq!(step.status, StepStatus::Ok, "{}", step.detail);
        assert_eq!(
            step.detail,
            "1 package(s), all with a valid RPF2/RPF3 table: COUNT.RPF: RPF2, 5000 entries, 80016-byte TOC at 0x800; plaintext TOC; 4999 file(s) (4999 binary, 0 resource, 0 compressed)"
        );
        // EBOOT.BIN is still the only blocker.
        assert_eq!(r.failures.len(), 1, "{:?}", r.failures);
    }

    #[test]
    fn preflight_fails_loudly_on_truncated_and_oversized_rpf_tables() {
        let sfb = minimal_sfb();
        let sfo = minimal_sfo();
        let eboot = vec![0xAAu8; 2048];
        let base = rpf2_archive(&[("a.bin", b"abc")]);
        let mut truncated = base.clone();
        truncated[4..8].copy_from_slice(&0x20_000u32.to_be_bytes()); // 128 KiB TOC
        let mut oversized = base.clone();
        oversized[4..8].copy_from_slice(&0x0500_0000u32.to_be_bytes()); // 80 MiB TOC
        let img = build_iso(&[
            ("PS3_DISC.SFB", &sfb),
            ("PS3_GAME/PARAM.SFO", &sfo),
            ("PS3_GAME/USRDIR/EBOOT.BIN", &eboot),
            ("PS3_GAME/USRDIR/SHORT.RPF", &truncated),
            ("PS3_GAME/USRDIR/HUGE.RPF", &oversized),
        ]);
        let p = temp_file("bad-toc-rpf-iso", &img);
        let r = preflight(&p);
        let _ = std::fs::remove_file(&p);

        let step = r
            .steps
            .iter()
            .find(|s| s.name == "RAGE packages")
            .unwrap();
        assert_eq!(step.status, StepStatus::Failed);
        let d = &step.detail;
        assert!(
            d.contains("2 package(s) under PS3_GAME/USRDIR; 0 with a valid RPF table; 2 without"),
            "{d}"
        );
        assert!(
            d.contains("SHORT.RPF: RPF2 table of contents is truncated: need 133120 bytes (0x800 + 131072), file is 6144 bytes"),
            "{d}"
        );
        assert!(
            d.contains("HUGE.RPF: RPF2 table of contents (83888128 bytes) exceeds the 67108864-byte limit"),
            "{d}"
        );
        assert_eq!(r.failures.len(), 2, "{:?}", r.failures);
    }
}
