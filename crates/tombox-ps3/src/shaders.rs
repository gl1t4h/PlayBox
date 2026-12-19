//! RSX shader precompilation: scan a PS3 disc for CgBinaryProgram shaders,
//! translate them to GLSL 330 and write the shader cache.
//!
//! The scanner reads `PS3_GAME/USRDIR/EBOOT.BIN` (up to 64 MiB) and loose
//! files with shader/executable extensions (`.vpo`, `.fpo`, `.cgb`, `.sprx`,
//! `.self`, `.elf`, `.bin`, up to 16 MiB each) and looks for the big-endian
//! CgBinaryProgram profile magic (7003 vertex, 7004 fragment). `.rpf` RAGE
//! packages are not opened yet (the RPF parser in `rpf.rs` reads plaintext
//! packages, but this scanner does not read package contents), so shaders
//! stored only inside RPF archives are not found.
//!
//! Every shader found is translated by [`crate::rsx`]. The cache directory
//! receives one `<vp|fp>-<sha256>.glsl` file per distinct program (keyed by
//! kind and microcode) plus `manifest.txt`. If no shader is found, or if any
//! found shader uses a feature outside the translator subset, `precompile`
//! fails loudly and writes nothing.

use crate::disc::DiscImage;
use crate::rsx::{scan_cg_binaries, CgShader};
use crate::sha256::sha256_hex;
use crate::{Error, Result};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

pub const EBOOT_PATH: &str = "PS3_GAME/USRDIR/EBOOT.BIN";
const MAX_EBOOT_SCAN: usize = 64 * 1024 * 1024;
const MAX_FILE_SCAN: usize = 16 * 1024 * 1024;
const SCAN_EXTENSIONS: &[&str] = &["vpo", "fpo", "cgb", "sprx", "self", "elf", "bin"];
const MAX_WALK_DEPTH: usize = 32;

/// Result of a successful shader precompilation.
#[derive(Debug, Clone)]
pub struct PrecompileReport {
    /// CgBinaryProgram blobs found on the disc.
    pub programs_found: usize,
    /// Blobs translated to GLSL (equals `programs_found` on success).
    pub programs_compiled: usize,
    /// GLSL cache files written (one per distinct program).
    pub cache_files: Vec<PathBuf>,
    /// Path of the generated `manifest.txt`.
    pub manifest: PathBuf,
    /// Disc files read and scanned for shader magic.
    pub scanned_inputs: usize,
    /// Per-input scan notes (EBOOT.BIN result, skipped oversized files).
    pub notes: Vec<String>,
}

struct FoundShader {
    source: String,
    shader: CgShader,
}

/// Precompile the shaders of a PS3 disc image into `cache_dir`.
pub fn precompile(iso: &Path, cache_dir: &Path) -> Result<PrecompileReport> {
    let mut disc = DiscImage::open(iso)?;
    let mut found: Vec<FoundShader> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut scanned_inputs = 0usize;

    match disc.read_prefix(EBOOT_PATH, MAX_EBOOT_SCAN) {
        Ok((bytes, size)) => {
            scanned_inputs += 1;
            let hits = scan_cg_binaries(&bytes);
            notes.push(format!(
                "{EBOOT_PATH} ({size} bytes, scanned {} bytes): {} shader(s)",
                bytes.len(),
                hits.len()
            ));
            for hit in hits {
                found.push(FoundShader {
                    source: format!("{EBOOT_PATH}+{:#x}", hit.offset),
                    shader: hit.shader,
                });
            }
        }
        Err(e) => notes.push(format!("{EBOOT_PATH}: not readable ({e})")),
    }

    let entries = disc.walk(MAX_WALK_DEPTH)?;
    let mut candidates: Vec<String> = Vec::new();
    for (path, is_dir, size) in entries {
        if is_dir || path.eq_ignore_ascii_case(EBOOT_PATH) {
            continue;
        }
        let ext_ok = path
            .rsplit('.')
            .next()
            .map(|e| e.to_ascii_lowercase())
            .is_some_and(|e| SCAN_EXTENSIONS.contains(&e.as_str()));
        if !ext_ok {
            continue;
        }
        if size > MAX_FILE_SCAN as u64 {
            notes.push(format!(
                "{path}: skipped ({size} bytes exceeds the {MAX_FILE_SCAN}-byte loose-file limit)"
            ));
            continue;
        }
        candidates.push(path);
    }
    candidates.sort();
    for path in candidates {
        let (bytes, size) = match disc.read_prefix(&path, MAX_FILE_SCAN + 1) {
            Ok(v) => v,
            Err(e) => {
                notes.push(format!("{path}: not readable ({e})"));
                continue;
            }
        };
        if bytes.len() > MAX_FILE_SCAN {
            notes.push(format!(
                "{path}: skipped ({size} bytes exceeds the {MAX_FILE_SCAN}-byte loose-file limit)"
            ));
            continue;
        }
        scanned_inputs += 1;
        let hits = scan_cg_binaries(&bytes);
        if !hits.is_empty() {
            notes.push(format!("{path} ({size} bytes): {} shader(s)", hits.len()));
        }
        for hit in hits {
            found.push(FoundShader {
                source: format!("{path}+{:#x}", hit.offset),
                shader: hit.shader,
            });
        }
    }

    if found.is_empty() {
        return Err(Error::Unsupported(format!(
            "no RSX shader programs found on this disc: scanned {scanned_inputs} input(s) for CgBinaryProgram profiles 7003/7004 ({}); .rpf packages are not scanned (shader precompilation does not read RPF package contents yet)",
            notes.join("; ")
        )));
    }

    // Translate everything before touching the cache directory so a failure
    // cannot leave a half-written cache behind.
    let mut compiled: Vec<(String, CgShader, String)> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    for f in &found {
        match f.shader.translate() {
            Ok(t) => compiled.push((f.source.clone(), f.shader.clone(), t.glsl)),
            Err(e) => failures.push(format!(
                "{} ({} program, {} instructions): {e}",
                f.source,
                f.shader.kind.name(),
                f.shader.instruction_count
            )),
        }
    }
    if !failures.is_empty() {
        return Err(Error::Unsupported(format!(
            "{} of {} RSX shader(s) could not be translated: {}",
            failures.len(),
            found.len(),
            failures.join("; ")
        )));
    }

    fs::create_dir_all(cache_dir)?;
    let mut manifest = String::from(
        "# PlayBox RSX shader cache: kind sha256 glsl_file disc_source\n",
    );
    let mut cache_files: Vec<PathBuf> = Vec::new();
    let mut written: BTreeSet<String> = BTreeSet::new();
    for (source, shader, glsl) in &compiled {
        let mut key_input = Vec::with_capacity(shader.ucode.len() + 3);
        key_input.extend_from_slice(shader.kind.short().as_bytes());
        key_input.push(b':');
        key_input.extend_from_slice(&shader.ucode);
        let hash = sha256_hex(&key_input);
        let file_name = format!("{}-{}.glsl", shader.kind.short(), hash);
        if written.insert(file_name.clone()) {
            fs::write(cache_dir.join(&file_name), glsl)?;
            cache_files.push(cache_dir.join(&file_name));
        }
        manifest.push_str(&format!(
            "{} {} {} {}\n",
            shader.kind.short(),
            hash,
            file_name,
            source
        ));
    }
    let manifest_path = cache_dir.join("manifest.txt");
    fs::write(&manifest_path, manifest)?;

    Ok(PrecompileReport {
        programs_found: found.len(),
        programs_compiled: compiled.len(),
        cache_files,
        manifest: manifest_path,
        scanned_inputs,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{build_iso, cg_blob, fp_instr, temp_file};

    fn temp_cache_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tombox-ps3-cache-{}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn vp_nop_blob() -> Vec<u8> {
        // One vertex NOP instruction with the end flag (d3 bit 0) set.
        let mut ucode = [0u8; 16];
        ucode[15] = 1;
        cg_blob(7003, 1, 8, false, &ucode)
    }

    fn fp_nop_blob() -> Vec<u8> {
        // One fragment NOP instruction with the end flag set: dst word = 1.
        cg_blob(7004, 1, 8, false, &fp_instr(1, 0, 0, 0))
    }

    #[test]
    fn scans_eboot_and_loose_files_translates_and_writes_cache() {
        let eboot = vp_nop_blob();
        let fpo = fp_nop_blob();
        let iso = build_iso(&[
            ("PS3_DISC.SFB", b".SFB\x00\x01\x00\x00"),
            (EBOOT_PATH, &eboot),
            ("PS3_GAME/USRDIR/shaders/test.FPO", &fpo),
            ("PS3_GAME/USRDIR/readme.txt", b"no shaders here"),
        ]);
        let path = temp_file("shaders-ok", &iso);
        let cache = temp_cache_dir("ok");
        let report = precompile(&path, &cache).unwrap();
        let _ = fs::remove_file(&path);

        assert_eq!(report.programs_found, 2);
        assert_eq!(report.programs_compiled, 2);
        assert_eq!(report.cache_files.len(), 2);
        assert_eq!(report.scanned_inputs, 2); // EBOOT.BIN + test.FPO
        assert!(report.notes.iter().any(|n| n.contains("EBOOT.BIN")), "{:?}", report.notes);
        assert!(report.manifest.exists());

        let manifest = fs::read_to_string(&report.manifest).unwrap();
        assert!(manifest.contains("EBOOT.BIN+0x0"), "{manifest}");
        // ISO9660 names are upper case; the manifest records the disc path.
        assert!(manifest.contains("SHADERS/TEST.FPO+0x0"), "{manifest}");
        let mut names: Vec<String> = Vec::new();
        for f in &report.cache_files {
            let name = f.file_name().unwrap().to_string_lossy().into_owned();
            assert!(
                (name.starts_with("vp-") || name.starts_with("fp-"))
                    && name.ends_with(".glsl")
                    && name.len() == 3 + 64 + 5,
                "{name}"
            );
            let glsl = fs::read_to_string(f).unwrap();
            assert!(glsl.starts_with("#version 330\n"), "{glsl}");
            assert!(manifest.contains(&name), "{manifest}");
            names.push(name);
        }
        assert!(names.iter().any(|n| n.starts_with("vp-")), "{names:?}");
        assert!(names.iter().any(|n| n.starts_with("fp-")), "{names:?}");
        fs::remove_dir_all(&cache).unwrap();
    }

    #[test]
    fn duplicate_shaders_share_one_cache_file() {
        let blob = vp_nop_blob();
        let iso = build_iso(&[
            (EBOOT_PATH, &blob),
            ("PS3_GAME/USRDIR/COPY.BIN", &blob),
        ]);
        let path = temp_file("shaders-dup", &iso);
        let cache = temp_cache_dir("dup");
        let report = precompile(&path, &cache).unwrap();
        let _ = fs::remove_file(&path);
        assert_eq!(report.programs_found, 2);
        assert_eq!(report.cache_files.len(), 1);
        let manifest = fs::read_to_string(&report.manifest).unwrap();
        assert_eq!(manifest.lines().filter(|l| !l.starts_with('#')).count(), 2);
        fs::remove_dir_all(&cache).unwrap();
    }

    #[test]
    fn no_shaders_fails_loudly_and_writes_nothing() {
        let elf = crate::test_support::hello_elf(b"no shaders\n", 0);
        let iso = build_iso(&[(EBOOT_PATH, &elf)]);
        let path = temp_file("shaders-none", &iso);
        let cache = temp_cache_dir("none");
        let err = precompile(&path, &cache).unwrap_err().to_string();
        let _ = fs::remove_file(&path);
        assert!(err.contains("no RSX shader programs found"), "{err}");
        assert!(
            err.contains("shader precompilation does not read RPF package contents yet"),
            "{err}"
        );
        assert!(err.contains("EBOOT.BIN"), "{err}");
        assert!(!cache.exists(), "cache dir must not be created on failure");
    }

    #[test]
    fn untranslatable_shader_fails_loudly_with_source_and_writes_nothing() {
        // Fragment TEX fetch (opcode 23), end flag set, no destination.
        let bad = cg_blob(7004, 1, 8, false, &fp_instr((23 << 24) | 1, 0, 0, 0));
        let iso = build_iso(&[(EBOOT_PATH, &bad)]);
        let path = temp_file("shaders-bad", &iso);
        let cache = temp_cache_dir("bad");
        let err = precompile(&path, &cache).unwrap_err().to_string();
        let _ = fs::remove_file(&path);
        assert!(err.contains("1 of 1 RSX shader(s) could not be translated"), "{err}");
        assert!(err.contains("EBOOT.BIN+0x0"), "{err}");
        assert!(err.contains("TEX"), "{err}");
        assert!(!cache.exists(), "cache dir must not be created on failure");
    }

    #[test]
    fn missing_disc_still_fails_at_open() {
        let missing = std::env::temp_dir().join("tombox-ps3-shader-no-such-disc.img");
        let _ = fs::remove_file(&missing);
        let cache = temp_cache_dir("missing");
        let err = precompile(&missing, &cache).unwrap_err().to_string();
        assert!(!err.contains("no RSX shader programs"), "{err}");
        assert!(!cache.exists());
    }
}
