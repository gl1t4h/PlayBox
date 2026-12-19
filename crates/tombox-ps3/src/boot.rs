//! Fail-loud boot preflight for a PS3 disc image.
//!
//! This is the PS3 port's equivalent of TomBox's "run the title" path. It
//! walks the boot chain that can be verified without emulation:
//! disc image -> PS3_DISC.SFB -> PARAM.SFO -> disc encryption -> RAGE
//! packages -> EBOOT.BIN -> execution backend. Every step reports what was
//! observed; each missing platform layer is named explicitly. It never claims
//! a game can run when the required CPU/GPU layer does not exist.

use crate::disc::{DiscImage, DiscRegions, SECTOR};
use crate::elf::{ElfFile, ET_DYN};
use crate::self_file::SelfFile;
use crate::sfo::ParamSfo;
use crate::entropy;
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

/// Explain an unreadable file whose first sector is in an encrypted region
/// listed in sector 0 of the image.
fn encrypted_file_note(regions: Option<&DiscRegions>, sector: u64) -> Option<String> {
    let regions = regions?;
    if !regions.is_encrypted(sector) {
        return None;
    }
    Some(format!(
        "the file starts at sector {sector:#x}, inside the encrypted sector range(s) [{}] listed in sector 0: this is encrypted retail disc data, not a plaintext header. Decryption needs the per-disc key and is out of scope (CLAUDE.md rule 4)",
        sector_ranges(&regions.encrypted_ranges())
    ))
}

pub fn preflight(path: &Path) -> BootReport {
    let mut report = BootReport {
        steps: Vec::new(),
        failures: Vec::new(),
    };
    let mut disc = match DiscImage::open(path) {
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

    // PS3 disc encryption region table (sector 0).
    let total_sectors = disc.image_size() / SECTOR;
    let regions = disc
        .read_raw_sector(0)
        .ok()
        .and_then(|sector0| DiscRegions::parse(&sector0, total_sectors).ok());
    match &regions {
        Some(r) => report.push(
            "disc encryption",
            StepStatus::Ok,
            format!(
                "sector 0 region table: encrypted sectors [{}], unencrypted sectors [{}]; the per-disc key is not in the image and decryption is out of scope (CLAUDE.md rule 4)",
                sector_ranges(&r.encrypted_ranges()),
                sector_ranges(&r.unencrypted_ranges())
            ),
        ),
        None => report.push(
            "disc encryption",
            StepStatus::Skipped,
            "sector 0 has no PS3 disc region table (plain, decrypted or synthetic image)",
        ),
    }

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
                let mut bad = Vec::new();
                for (p, _, size) in &rpfs {
                    let name = p.strip_prefix(USRDIR_PREFIX).unwrap_or(p);
                    match disc.read_prefix(p, 64 * 1024) {
                        Ok((b, _)) => {
                            let magic = &b[..b.len().min(4)];
                            let is_rpf = magic.len() == 4
                                && &magic[0..3] == b"RPF"
                                && magic[3].is_ascii_digit();
                            if is_rpf {
                                good += 1;
                            } else {
                                let ent = entropy(&b);
                                bad.push(format!(
                                    "{name} ({size} bytes, first bytes [{}], entropy {:.4} over {} bytes)",
                                    hex_prefix(&b, 4),
                                    ent,
                                    b.len()
                                ));
                            }
                        }
                        Err(err) => bad.push(format!("{name}: {err}")),
                    }
                }
                if bad.is_empty() {
                    report.push(
                        "RAGE packages",
                        StepStatus::Ok,
                        format!("{} package(s), all have an RPF header", rpfs.len()),
                    );
                } else {
                    let all_encrypted = regions.as_ref().filter(|r| {
                        rpfs.iter().all(|(p, _, _)| {
                            file_first_sector(&mut disc, p)
                                .map(|s| r.is_encrypted(s))
                                .unwrap_or(false)
                        })
                    });
                    let note = match all_encrypted {
                        Some(r) => format!(
                            "; all {} package(s) start in the encrypted sector range(s) [{}] listed in sector 0: their contents are encrypted retail disc data, so no plaintext RPF header can exist without decryption (out of scope: CLAUDE.md rule 4)",
                            rpfs.len(),
                            sector_ranges(&r.encrypted_ranges())
                        ),
                        None => String::new(),
                    };
                    report.push(
                        "RAGE packages",
                        StepStatus::Failed,
                        format!(
                            "{} package(s) under PS3_GAME/USRDIR; {good} with a valid RPF header; {} without: {}{}",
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
                                    format!("{detail}; payload is encrypted (decryption is out of scope)"),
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
                    let note = match sector.and_then(|s| encrypted_file_note(regions.as_ref(), s)) {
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
        let mut sec0 = vec![0u8; 2048];
        sec0[0..4].copy_from_slice(&2u32.to_be_bytes());
        sec0[12..16].copy_from_slice(&0x69fu32.to_be_bytes());
        sec0[16..20].copy_from_slice(&0x521840u32.to_be_bytes());
        sec0[20..24].copy_from_slice(&0x54185fu32.to_be_bytes());
        let r = DiscRegions::parse(&sec0, 5_511_264).unwrap();

        let note = encrypted_file_note(Some(&r), 0x517cba).unwrap();
        assert!(note.contains("sector 0x517cba"), "{note}");
        assert!(note.contains("0x69f..0x521840"), "{note}");
        assert!(note.contains("encrypted retail disc data"), "{note}");
        assert!(note.contains("out of scope"), "{note}");

        // The update region and a missing table give no encryption note.
        assert!(encrypted_file_note(Some(&r), 0x521840).is_none());
        assert!(encrypted_file_note(None, 0x517cba).is_none());
    }
}
