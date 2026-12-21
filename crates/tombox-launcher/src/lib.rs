//! Core logic for the PlayBox Launcher.
//!
//! The launcher keeps a game folder setting, scans it for `.iso` files, runs
//! RSX shader precompilation on request (or right before launch), and launches
//! through the real PS3 boot preflight and the PS3 execution layer. It never
//! reports success when a step failed: shader precompilation and execution
//! errors name the missing or unsupported feature.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use tombox_ps3::boot::{preflight_with_key, StepStatus};
use tombox_ps3::exec::DEFAULT_MAX_STEPS;
use tombox_ps3::{run_disc_with_key, shaders, DiscKey, RunStop};

pub const APP_NAME: &str = "PlayBox Launcher";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Persistent launcher settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    /// Folder that holds the user's ISO files ("added" to the launcher).
    pub iso_dir: Option<PathBuf>,
    /// Last selected ISO file.
    pub selected_iso: Option<PathBuf>,
    /// Compile shaders right before launch instead of only on request.
    pub compile_shaders_on_launch: bool,
    /// Optional PS3 disc key: 32 hex digits or a path to a `.dkey` / key file.
    /// Kept in the local settings file only; never committed.
    pub disc_key: Option<String>,
}

impl Config {
    /// Read settings from a simple `key=value` file. Missing files and
    /// unknown keys give defaults; this is local user configuration, not
    /// untrusted input.
    pub fn load(path: &Path) -> Config {
        let mut config = Config::default();
        let Ok(text) = fs::read_to_string(path) else {
            return config;
        };
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key.trim() {
                "iso_dir" if !value.is_empty() => config.iso_dir = Some(PathBuf::from(value)),
                "selected_iso" if !value.is_empty() => {
                    config.selected_iso = Some(PathBuf::from(value));
                }
                "compile_shaders_on_launch" => {
                    config.compile_shaders_on_launch = value.trim() == "true";
                }
                "disc_key" if !value.trim().is_empty() => {
                    config.disc_key = Some(value.trim().to_string());
                }
                _ => {}
            }
        }
        config
    }

    /// Write the settings file, creating its parent folder.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let mut text = String::new();
        if let Some(dir) = &self.iso_dir {
            text.push_str(&format!("iso_dir={}\n", dir.display()));
        }
        if let Some(iso) = &self.selected_iso {
            text.push_str(&format!("selected_iso={}\n", iso.display()));
        }
        text.push_str(&format!(
            "compile_shaders_on_launch={}\n",
            self.compile_shaders_on_launch
        ));
        if let Some(key) = &self.disc_key {
            text.push_str(&format!("disc_key={key}\n"));
        }
        fs::write(path, text)
    }
}

/// Default settings file: `%APPDATA%\PlayBox\launcher.conf`.
pub fn default_config_path() -> PathBuf {
    match std::env::var_os("APPDATA") {
        Some(dir) => PathBuf::from(dir).join("PlayBox").join("launcher.conf"),
        None => PathBuf::from("playbox-launcher.conf"),
    }
}

/// Default shader cache folder: `%LOCALAPPDATA%\PlayBox\shader-cache`.
pub fn default_shader_cache_dir() -> PathBuf {
    match std::env::var_os("LOCALAPPDATA") {
        Some(dir) => PathBuf::from(dir).join("PlayBox").join("shader-cache"),
        None => PathBuf::from("playbox-shader-cache"),
    }
}

/// List the `.iso` files directly in `dir`, sorted by file name without
/// regard to case.
pub fn scan_isos(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut isos = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !entry.file_type()?.is_file() {
            continue;
        }
        let is_iso = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("iso"));
        if is_iso {
            isos.push(path);
        }
    }
    isos.sort_by_key(|p| {
        p.file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
    });
    Ok(isos)
}

/// Apply a scanned folder to the settings: store `dir` and keep the old ISO
/// selection only if it is still in `isos`, otherwise select the first ISO.
pub fn apply_folder_to_config(config: &mut Config, dir: &Path, isos: &[PathBuf]) {
    config.iso_dir = Some(dir.to_path_buf());
    let keep = config
        .selected_iso
        .as_ref()
        .is_some_and(|prev| isos.iter().any(|p| p == prev));
    if !keep {
        config.selected_iso = isos.first().cloned();
    }
}

/// Compile shaders for `iso` now, ahead of any launch. Returns true only if
/// compilation succeeded. Each result line is appended to `log`.
pub fn compile_shaders(iso: &Path, cache_dir: &Path, log: &mut Vec<String>) -> bool {
    log.push(format!("Compiling shaders for {} ...", iso.display()));
    match shaders::precompile(iso, cache_dir) {
        Ok(report) => {
            for note in &report.notes {
                log.push(format!("  {note}"));
            }
            log.push(format!(
                "Shader compilation finished: {} program(s) translated to GLSL, {} cache file(s) in {} (manifest: {}).",
                report.programs_compiled,
                report.cache_files.len(),
                cache_dir.display(),
                report.manifest.display()
            ));
            true
        }
        Err(err) => {
            log.push(format!("Shader compilation failed: {err}"));
            false
        }
    }
}

/// Result of a launch request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchOutcome {
    /// The ISO path does not exist.
    InvalidIso,
    /// The configured disc key could not be parsed or read; launch stopped.
    InvalidDiscKey(String),
    /// A requested shader compilation step failed; launch stopped.
    ShaderCompileFailed,
    /// The boot preflight reported `n` blockers; the game did not start.
    PreflightBlocked(usize),
    /// Preflight passed, but loading or executing the program failed; the
    /// message names the error.
    ExecutionFailed(String),
    /// The game ran and exited through an LV2 exit syscall with this code.
    GameExited { code: i32, steps: u64 },
    /// The game ran until the instruction limit without calling exit.
    RunLimitReached { steps: u64 },
}

/// Launch a game: optionally compile shaders right before launch, run the PS3
/// boot preflight, then execute `EBOOT.BIN` on the PS3 execution layer.
///
/// `disc_key` is an optional key spec (32 hex digits or a path to a `.dkey` /
/// 16-byte key file). With a key, the preflight and execution read encrypted
/// disc sectors decrypted, and execution decrypts encrypted SELF segments
/// with the built-in APP loader key.
/// The program runs until it exits through an LV2 syscall or reaches
/// [`DEFAULT_MAX_STEPS`] instructions. Load and execution errors are reported
/// as [`LaunchOutcome::ExecutionFailed`] with the real error text.
pub fn launch_game(
    iso: &Path,
    compile_on_launch: bool,
    cache_dir: &Path,
    disc_key: Option<&str>,
    log: &mut Vec<String>,
) -> LaunchOutcome {
    if !iso.is_file() {
        log.push(format!(
            "Cannot launch: ISO file not found: {}",
            iso.display()
        ));
        return LaunchOutcome::InvalidIso;
    }
    let key = match disc_key {
        Some(spec) => match DiscKey::parse_spec(spec) {
            Ok(k) => {
                log.push("Disc key loaded: encrypted disc sectors will be read decrypted.".to_string());
                Some(k)
            }
            Err(err) => {
                log.push(format!("Cannot launch: disc key is invalid: {err}"));
                return LaunchOutcome::InvalidDiscKey(err.to_string());
            }
        },
        None => None,
    };
    if compile_on_launch && !compile_shaders(iso, cache_dir, log) {
        log.push("Launch stopped: shader compilation did not succeed.".to_string());
        return LaunchOutcome::ShaderCompileFailed;
    }
    log.push(format!("Running PS3 boot preflight: {}", iso.display()));
    let report = preflight_with_key(iso, key.as_ref());
    for step in &report.steps {
        let tag = match step.status {
            StepStatus::Ok => "ok  ",
            StepStatus::Failed => "FAIL",
            StepStatus::Skipped => "skip",
        };
        log.push(format!("  [{tag}] {}: {}", step.name, step.detail));
    }
    if !report.ok() {
        log.push(format!(
            "Game cannot start: {} blocker(s).",
            report.failures.len()
        ));
        for failure in &report.failures {
            log.push(format!("  - {failure}"));
        }
        return LaunchOutcome::PreflightBlocked(report.failures.len());
    }
    log.push("Boot preflight passed; starting game execution.".to_string());
    match run_disc_with_key(iso, key.as_ref(), DEFAULT_MAX_STEPS) {
        Ok(run) => {
            log.push(format!("Executable: {}", run.executable));
            let tty = run.tty_output.trim_end_matches(['\r', '\n']);
            if !tty.is_empty() {
                for line in tty.split('\n') {
                    log.push(format!("[tty] {}", line.trim_end_matches('\r')));
                }
            }
            match run.stop {
                RunStop::Exited(code) => {
                    log.push(format!(
                        "Game exited with code {code} after {} instruction(s).",
                        run.steps
                    ));
                    LaunchOutcome::GameExited {
                        code,
                        steps: run.steps,
                    }
                }
                RunStop::StepLimit => {
                    log.push(format!(
                        "Execution stopped at the {DEFAULT_MAX_STEPS} instruction limit (PC {:#x}) without an exit syscall.",
                        run.pc
                    ));
                    LaunchOutcome::RunLimitReached { steps: run.steps }
                }
            }
        }
        Err(err) => {
            log.push(format!("Game execution failed: {err}"));
            LaunchOutcome::ExecutionFailed(err.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_ID: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tombox-launcher-test-{}-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed),
            tag
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn scan_isos_lists_only_iso_files_sorted() {
        let dir = temp_dir("scan");
        fs::write(dir.join("b.iso"), b"x").unwrap();
        fs::write(dir.join("A.ISO"), b"x").unwrap();
        fs::write(dir.join("notes.txt"), b"x").unwrap();
        fs::create_dir(dir.join("folder.iso")).unwrap();
        let names: Vec<String> = scan_isos(&dir)
            .unwrap()
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["A.ISO", "b.iso"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn config_round_trip_preserves_settings() {
        let dir = temp_dir("config");
        let path = dir.join("nested").join("launcher.conf");
        let cfg = Config {
            iso_dir: Some(PathBuf::from(r"C:\Games\ISOs")),
            selected_iso: Some(PathBuf::from(r"C:\Games\ISOs\game=1.iso")),
            compile_shaders_on_launch: true,
            disc_key: Some("80004375BD894862186281CA9305C377".to_string()),
        };
        cfg.save(&path).unwrap();
        assert_eq!(Config::load(&path), cfg);
        assert_eq!(Config::load(&dir.join("missing.conf")), Config::default());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn launch_reports_an_invalid_disc_key() {
        let dir = temp_dir("dkey");
        let iso = dir.join("fake.iso");
        fs::write(&iso, b"not a disc image").unwrap();
        let mut log = Vec::new();
        let outcome = launch_game(&iso, false, &dir.join("cache"), Some("not-a-key"), &mut log);
        assert!(matches!(outcome, LaunchOutcome::InvalidDiscKey(_)), "{outcome:?}");
        assert!(
            log.iter().any(|l| l.contains("disc key is invalid")),
            "{log:?}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn launch_rejects_missing_iso() {
        let mut log = Vec::new();
        let missing = std::env::temp_dir().join("tombox-launcher-no-such-iso.iso");
        let outcome = launch_game(&missing, false, &std::env::temp_dir(), None, &mut log);
        assert_eq!(outcome, LaunchOutcome::InvalidIso);
        assert!(
            log.iter().any(|l| l.contains("ISO file not found")),
            "{log:?}"
        );
    }

    #[test]
    fn compile_on_launch_stops_when_shader_compilation_fails() {
        let dir = temp_dir("shader");
        let iso = dir.join("fake.iso");
        fs::write(&iso, b"not a disc image").unwrap();
        let mut log = Vec::new();
        let outcome = launch_game(&iso, true, &dir.join("cache"), None, &mut log);
        assert_eq!(outcome, LaunchOutcome::ShaderCompileFailed);
        assert!(
            log.iter().any(|l| l.starts_with("Compiling shaders")),
            "{log:?}"
        );
        assert!(
            log.iter().any(|l| l.contains("Shader compilation failed")),
            "{log:?}"
        );
        assert!(
            log.iter().any(|l| l.contains("Launch stopped")),
            "{log:?}"
        );
        assert!(
            !log.iter().any(|l| l.contains("Running PS3 boot preflight")),
            "{log:?}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn apply_folder_keeps_selection_that_is_still_listed() {
        let dir = PathBuf::from(r"C:\Games\ISOs");
        let a = dir.join("a.iso");
        let b = dir.join("b.iso");
        let mut config = Config {
            selected_iso: Some(b.clone()),
            ..Config::default()
        };
        apply_folder_to_config(&mut config, &dir, &[a, b.clone()]);
        assert_eq!(config.iso_dir, Some(dir));
        assert_eq!(config.selected_iso, Some(b));
    }

    #[test]
    fn apply_folder_selects_first_iso_or_none() {
        let dir = PathBuf::from(r"C:\Games\ISOs");
        let old = PathBuf::from(r"C:\Games\Old\gone.iso");
        let a = dir.join("a.iso");
        let mut config = Config {
            selected_iso: Some(old),
            ..Config::default()
        };
        apply_folder_to_config(&mut config, &dir, &[a.clone()]);
        assert_eq!(config.selected_iso, Some(a));

        let empty = dir.join("empty");
        apply_folder_to_config(&mut config, &empty, &[]);
        assert_eq!(config.iso_dir, Some(empty));
        assert_eq!(config.selected_iso, None);
    }

    #[test]
    fn launch_without_shader_step_reports_preflight_blockers() {
        let dir = temp_dir("launch");
        let iso = dir.join("fake.iso");
        fs::write(&iso, b"not a disc image").unwrap();
        let mut log = Vec::new();
        let outcome = launch_game(&iso, false, &dir.join("cache"), None, &mut log);
        assert_eq!(outcome, LaunchOutcome::PreflightBlocked(1));
        assert!(
            log.iter().any(|l| l.contains("Running PS3 boot preflight")),
            "{log:?}"
        );
        assert!(
            log.iter().any(|l| l.contains("[FAIL] disc image")),
            "{log:?}"
        );
        assert!(
            !log.iter().any(|l| l.starts_with("Compiling shaders")),
            "{log:?}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    // ----- synthetic bootable disc -----------------------------------------

    fn hello_elf(message: &[u8], exit_code: i32) -> Vec<u8> {
        let lis = |rd: u32, imm: u16| (15 << 26) | (rd << 21) | imm as u32;
        let ori = |ra: u32, rs: u32, imm: u16| (24 << 26) | (rs << 21) | (ra << 16) | imm as u32;
        let li = |rd: u32, imm: i16| (14 << 26) | (rd << 21) | (imm as u16 as u32);
        let code = [
            li(3, 0),
            lis(4, 0x0001),
            ori(4, 4, 0x1000),
            li(5, message.len() as i16),
            lis(6, 0x0001),
            ori(6, 6, 0x2000),
            li(11, 403),
            0x4400_0002,
            li(3, exit_code as i16),
            li(11, 3),
            0x4400_0002,
            0x4800_0000,
        ];
        let mut seg = vec![0u8; 0x1000 + message.len()];
        for (i, w) in code.iter().enumerate() {
            seg[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
        }
        seg[0x1000..].copy_from_slice(message);
        let filesz = seg.len() as u64;
        let mut out = vec![0u8; 0x1000];
        out[0..4].copy_from_slice(b"\x7fELF");
        out[4] = 2;
        out[5] = 2;
        out[6] = 1;
        out[16..18].copy_from_slice(&2u16.to_be_bytes());
        out[18..20].copy_from_slice(&21u16.to_be_bytes());
        out[20..24].copy_from_slice(&1u32.to_be_bytes());
        out[24..32].copy_from_slice(&0x10000u64.to_be_bytes());
        out[32..40].copy_from_slice(&64u64.to_be_bytes());
        out[52..54].copy_from_slice(&64u16.to_be_bytes());
        out[54..56].copy_from_slice(&56u16.to_be_bytes());
        out[56..58].copy_from_slice(&1u16.to_be_bytes());
        out[58..60].copy_from_slice(&64u16.to_be_bytes());
        out[64..68].copy_from_slice(&1u32.to_be_bytes());
        out[68..72].copy_from_slice(&7u32.to_be_bytes());
        out[72..80].copy_from_slice(&0x1000u64.to_be_bytes());
        out[80..88].copy_from_slice(&0x10000u64.to_be_bytes());
        out[88..96].copy_from_slice(&0x10000u64.to_be_bytes());
        out[96..104].copy_from_slice(&filesz.to_be_bytes());
        out[104..112].copy_from_slice(&0x2100u64.to_be_bytes());
        out[112..120].copy_from_slice(&0x1000u64.to_be_bytes());
        out.extend_from_slice(&seg);
        out
    }

    fn param_sfo() -> Vec<u8> {
        let entries: [(&str, u16, Vec<u8>); 4] = [
            ("TITLE", 0x0204, b"Test Program\0".to_vec()),
            ("TITLE_ID", 0x0204, b"TEST00001\0".to_vec()),
            ("VERSION", 0x0204, b"01.00\0".to_vec()),
            ("BOOTABLE", 0x0404, 1u32.to_le_bytes().to_vec()),
        ];
        let mut keys = Vec::new();
        let mut data = Vec::new();
        let mut table = Vec::new();
        for (k, fmt, v) in &entries {
            let ko = keys.len() as u16;
            keys.extend_from_slice(k.as_bytes());
            keys.push(0);
            while data.len() % 4 != 0 {
                data.push(0);
            }
            table.push((ko, *fmt, v.len() as u32, data.len() as u32));
            data.extend_from_slice(v);
        }
        let count = entries.len() as u32;
        let key_start = 20 + 16 * count;
        let data_start = key_start + keys.len() as u32;
        let mut out = Vec::new();
        out.extend_from_slice(b"\0PSF");
        out.extend_from_slice(&0x0000_0101u32.to_le_bytes());
        out.extend_from_slice(&key_start.to_le_bytes());
        out.extend_from_slice(&data_start.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        for (ko, fmt, len, doff) in table {
            let mut max_len = len;
            while max_len % 4 != 0 {
                max_len += 1;
            }
            out.extend_from_slice(&ko.to_le_bytes());
            out.extend_from_slice(&fmt.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(&max_len.to_le_bytes());
            out.extend_from_slice(&doff.to_le_bytes());
        }
        out.extend_from_slice(&keys);
        out.extend_from_slice(&data);
        out
    }

    fn iso_record(name: &[u8], lba: u32, len: u32, flags: u8) -> Vec<u8> {
        let mut rec_len = 33 + name.len();
        if name.len() % 2 == 0 {
            rec_len += 1;
        }
        let mut r = vec![0u8; rec_len];
        r[0] = rec_len as u8;
        r[2..6].copy_from_slice(&lba.to_le_bytes());
        r[6..10].copy_from_slice(&lba.to_be_bytes());
        r[10..14].copy_from_slice(&len.to_le_bytes());
        r[14..18].copy_from_slice(&len.to_be_bytes());
        r[25] = flags;
        r[32] = name.len() as u8;
        r[33..33 + name.len()].copy_from_slice(name);
        r
    }

    /// Minimal ISO9660 image: root files PS3_DISC.SFB and PS3_GAME/{PARAM.SFO,USRDIR/<files>}.
    fn bootable_iso(usrdir_files: &[(&str, &[u8])]) -> Vec<u8> {
        const SEC: usize = 2048;
        let mut sfb = b".SFB".to_vec();
        sfb.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        let root_files = vec![("PS3_DISC.SFB".to_string(), sfb)];
        let game_files = vec![("PARAM.SFO".to_string(), param_sfo())];
        let usr_files: Vec<(String, Vec<u8>)> = usrdir_files
            .iter()
            .map(|(n, d)| (n.to_ascii_uppercase(), d.to_vec()))
            .collect();
        // Sector layout: 16 PVD, 20 root, 21 PS3_GAME, 22 USRDIR, then file data.
        let root_lba = 20u32;
        let game_lba = 21u32;
        let usr_lba = 22u32;
        let mut next = 23u32;
        let mut assign = |files: &Vec<(String, Vec<u8>)>| -> Vec<u32> {
            let mut lbas = Vec::new();
            for (_, d) in files.iter() {
                lbas.push(next);
                next += d.len().div_ceil(SEC).max(1) as u32;
            }
            lbas
        };
        let root_lbas = assign(&root_files);
        let game_lbas = assign(&game_files);
        let usr_lbas = assign(&usr_files);
        let mut img = vec![0u8; next as usize * SEC];
        {
            let pvd = &mut img[16 * SEC..17 * SEC];
            pvd[0] = 1;
            pvd[1..6].copy_from_slice(b"CD001");
            pvd[6] = 1;
            pvd[40..48].copy_from_slice(b"TESTDISC");
            for b in &mut pvd[48..72] {
                *b = b' ';
            }
            let rr = iso_record(&[0], root_lba, SEC as u32, 2);
            pvd[156..156 + rr.len()].copy_from_slice(&rr);
        }
        let mut write_dir = |lba: u32, parent: u32, entries: Vec<Vec<u8>>| {
            let mut recs = Vec::new();
            recs.extend_from_slice(&iso_record(&[0], lba, SEC as u32, 2));
            recs.extend_from_slice(&iso_record(&[1], parent, SEC as u32, 2));
            for e in entries {
                recs.extend_from_slice(&e);
            }
            assert!(recs.len() <= SEC);
            let start = lba as usize * SEC;
            img[start..start + recs.len()].copy_from_slice(&recs);
        };
        {
            let mut entries = vec![iso_record(b"PS3_GAME", game_lba, SEC as u32, 2)];
            for (i, (name, data)) in root_files.iter().enumerate() {
                entries.push(iso_record(name.as_bytes(), root_lbas[i], data.len() as u32, 0));
            }
            write_dir(root_lba, root_lba, entries);
        }
        {
            let mut entries = vec![iso_record(b"USRDIR", usr_lba, SEC as u32, 2)];
            for (i, (name, data)) in game_files.iter().enumerate() {
                entries.push(iso_record(name.as_bytes(), game_lbas[i], data.len() as u32, 0));
            }
            write_dir(game_lba, root_lba, entries);
        }
        {
            let mut entries = Vec::new();
            for (i, (name, data)) in usr_files.iter().enumerate() {
                entries.push(iso_record(name.as_bytes(), usr_lbas[i], data.len() as u32, 0));
            }
            write_dir(usr_lba, game_lba, entries);
        }
        for (files, lbas) in [
            (&root_files, &root_lbas),
            (&game_files, &game_lbas),
            (&usr_files, &usr_lbas),
        ] {
            for ((_, data), lba) in files.iter().zip(lbas.iter()) {
                let start = *lba as usize * SEC;
                img[start..start + data.len()].copy_from_slice(data);
            }
        }
        img
    }

    fn fp_nop_blob() -> Vec<u8> {
        let mut ucode = [0u8; 16];
        // Decoded word 1 (end flag only), stored with the 16-bit half swap.
        ucode[0..4].copy_from_slice(&1u32.rotate_left(16).to_be_bytes());
        let total = 64 + ucode.len();
        let mut out = vec![0u8; total];
        let put = |b: &mut [u8], o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_be_bytes());
        put(&mut out, 0, 7004);
        put(&mut out, 4, 1);
        put(&mut out, 8, total as u32);
        put(&mut out, 12, 0);
        put(&mut out, 16, 32);
        put(&mut out, 20, 32);
        put(&mut out, 24, ucode.len() as u32);
        put(&mut out, 28, 64);
        put(&mut out, 32, 1); // instructionCount
        put(&mut out, 36, 0xffff);
        out[50] = 8; // registerCount
        out[51] = 0; // outputFromH0
        out[64..].copy_from_slice(&ucode);
        out
    }

    #[test]
    fn launch_runs_bootable_iso_until_the_program_exits() {
        let dir = temp_dir("game");
        let iso = dir.join("game.iso");
        let elf = hello_elf(b"hello from the game\n", 5);
        fs::write(&iso, bootable_iso(&[("EBOOT.BIN", &elf)])).unwrap();
        let mut log = Vec::new();
        let outcome = launch_game(&iso, false, &dir.join("cache"), None, &mut log);
        match outcome {
            LaunchOutcome::GameExited { code, steps } => {
                assert_eq!(code, 5);
                assert!(steps >= 11, "{steps}");
            }
            other => panic!("unexpected outcome {other:?} log: {log:?}"),
        }
        assert!(
            log.iter().any(|l| l.contains("[ok  ] execution backend")),
            "{log:?}"
        );
        assert!(log.iter().any(|l| l == "[tty] hello from the game"), "{log:?}");
        assert!(
            log.iter().any(|l| l.contains("Game exited with code 5")),
            "{log:?}"
        );
        assert!(!dir.join("cache").exists(), "no shader step was requested");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn compile_on_launch_succeeds_and_then_runs_the_game() {
        let dir = temp_dir("game-shaders");
        let iso = dir.join("game.iso");
        let elf = hello_elf(b"shaders ok\n", 0);
        let shader = fp_nop_blob();
        fs::write(
            &iso,
            bootable_iso(&[("EBOOT.BIN", &elf), ("TEST.FPO", &shader)]),
        )
        .unwrap();
        let cache = dir.join("cache");
        let mut log = Vec::new();
        let outcome = launch_game(&iso, true, &cache, None, &mut log);
        match outcome {
            LaunchOutcome::GameExited { code, .. } => assert_eq!(code, 0, "{log:?}"),
            other => panic!("unexpected outcome {other:?} log: {log:?}"),
        }
        assert!(
            log.iter()
                .any(|l| l.contains("Shader compilation finished: 1 program(s)")),
            "{log:?}"
        );
        assert!(log.iter().any(|l| l == "[tty] shaders ok"), "{log:?}");
        let entries: Vec<String> = fs::read_dir(&cache)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(entries.iter().any(|n| n == "manifest.txt"), "{entries:?}");
        assert!(
            entries
                .iter()
                .any(|n| n.starts_with("fp-") && n.ends_with(".glsl")),
            "{entries:?}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn launch_reports_execution_failure_for_a_bad_eboot() {
        let dir = temp_dir("game-bad");
        let iso = dir.join("game.iso");
        let mut elf = hello_elf(b"", 0);
        // Replace the first entry instruction with an invalid word (0).
        elf[0x1000..0x1004].copy_from_slice(&0u32.to_be_bytes());
        fs::write(&iso, bootable_iso(&[("EBOOT.BIN", &elf)])).unwrap();
        let mut log = Vec::new();
        let outcome = launch_game(&iso, false, &dir.join("cache"), None, &mut log);
        assert!(
            matches!(outcome, LaunchOutcome::ExecutionFailed(_)),
            "unexpected outcome {outcome:?} log: {log:?}"
        );
        assert!(
            log.iter().any(|l| l.contains("unsupported instruction")),
            "{log:?}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
