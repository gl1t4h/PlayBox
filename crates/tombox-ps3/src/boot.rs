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
use crate::rpf::{RpfArchive, RpfEntryKind};
use crate::self_file::SelfFile;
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
        Ok(_) => match disc.read_prefix(eboot_path, 1 << 20) {
            Ok((prefix, size)) => {
                if prefix.len() >= 4 && &prefix[0..4] == b"\x7fELF" {
                    match ElfFile::parse(&prefix) {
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
                } else if prefix.len() >= 4 && &prefix[0..4] == b"SCE\0" {
                    match SelfFile::parse(&prefix) {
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
                            let detail = format!(
                                "SELF v{}, key revision {:#06x}, ELF64 {} big-endian PowerPC64 (entry {:#x}), {}",
                                s.sce.version,
                                s.sce.key_revision,
                                eh.type_name(),
                                eh.e_entry,
                                seg_summary
                            );
                            if s.is_encrypted() {
                                report.push(
                                    "EBOOT.BIN",
                                    StepStatus::Failed,
                                    format!("{detail}; payload is encrypted (SELF segment decryption is not implemented)"),
                                );
                            } else if s.is_compressed() {
                                report.push(
                                    "EBOOT.BIN",
                                    StepStatus::Failed,
                                    format!("{detail}; payload is zlib-compressed (decompression is not implemented yet)"),
                                );
                            } else {
                                executable_et_dyn = eh.e_type == ET_DYN;
                                report.push(
                                    "EBOOT.BIN",
                                    StepStatus::Ok,
                                    format!("{detail}; payload is plaintext"),
                                );
                                executable_parsed = true;
                            }
                        }
                        Err(e) => report.push(
                            "EBOOT.BIN",
                            StepStatus::Failed,
                            format!("SELF parse error: {e}"),
                        ),
                    }
                } else {
                    let ent = entropy(&prefix);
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
                            hex_prefix(&prefix, 16),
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
                "plain ET_EXEC executable: the Cell PPE interpreter (ppc.rs), LV2 syscall subset (lv2.rs) and ELF/plaintext-SELF loader (exec.rs) are implemented. Not implemented: SPU emulation, PRX/NID libraries and RSX GPU rendering; shaders can be translated to GLSL offline (shaders.rs) but nothing draws them yet",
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
        build_iso, encrypt_disc_range, gta_iv_disc_sector0, minimal_sfb, minimal_sfo, rpf2_archive,
        rpf2_archive_le_encrypted_toc, rpf3_archive, temp_file,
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
