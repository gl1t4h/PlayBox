//! Core logic for the PlayBox Launcher.
//!
//! The launcher keeps a game folder setting, scans it for `.iso` files, runs
//! shader precompilation on request, and launches through the real PS3 boot
//! preflight. It never reports success when a backend step is missing: shader
//! precompilation fails loudly until the RSX shader translator exists, and
//! launch reports the real preflight blockers.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use tombox_ps3::boot::{preflight, StepStatus};
use tombox_ps3::shaders;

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
        Ok(()) => {
            log.push("Shader compilation finished.".to_string());
            true
        }
        Err(err) => {
            log.push(format!("Shader compilation failed: {err}"));
            false
        }
    }
}

/// Result of a launch request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchOutcome {
    /// The ISO path does not exist.
    InvalidIso,
    /// A requested shader compilation step failed; launch stopped.
    ShaderCompileFailed,
    /// The boot preflight reported `n` blockers; the game did not start.
    PreflightBlocked(usize),
    /// Preflight passed, but there is no game execution backend yet.
    ExecutionUnavailable,
}

/// Launch a game: optionally compile shaders right before launch, then run
/// the PS3 boot preflight and report its real result. The game only starts
/// when the port has an execution backend; this build reports blockers
/// instead of pretending to start.
pub fn launch_game(
    iso: &Path,
    compile_on_launch: bool,
    cache_dir: &Path,
    log: &mut Vec<String>,
) -> LaunchOutcome {
    if !iso.is_file() {
        log.push(format!(
            "Cannot launch: ISO file not found: {}",
            iso.display()
        ));
        return LaunchOutcome::InvalidIso;
    }
    if compile_on_launch && !compile_shaders(iso, cache_dir, log) {
        log.push("Launch stopped: shader compilation did not succeed.".to_string());
        return LaunchOutcome::ShaderCompileFailed;
    }
    log.push(format!("Running PS3 boot preflight: {}", iso.display()));
    let report = preflight(iso);
    for step in &report.steps {
        let tag = match step.status {
            StepStatus::Ok => "ok  ",
            StepStatus::Failed => "FAIL",
            StepStatus::Skipped => "skip",
        };
        log.push(format!("  [{tag}] {}: {}", step.name, step.detail));
    }
    if report.ok() {
        log.push(
            "Boot preflight passed, but this build has no game execution backend, so the game did not start."
                .to_string(),
        );
        return LaunchOutcome::ExecutionUnavailable;
    }
    log.push(format!(
        "Game cannot start: {} blocker(s).",
        report.failures.len()
    ));
    for failure in &report.failures {
        log.push(format!("  - {failure}"));
    }
    LaunchOutcome::PreflightBlocked(report.failures.len())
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
        };
        cfg.save(&path).unwrap();
        assert_eq!(Config::load(&path), cfg);
        assert_eq!(Config::load(&dir.join("missing.conf")), Config::default());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn launch_rejects_missing_iso() {
        let mut log = Vec::new();
        let missing = std::env::temp_dir().join("tombox-launcher-no-such-iso.iso");
        let outcome = launch_game(&missing, false, &std::env::temp_dir(), &mut log);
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
        let outcome = launch_game(&iso, true, &dir.join("cache"), &mut log);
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
        let outcome = launch_game(&iso, false, &dir.join("cache"), &mut log);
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
}
