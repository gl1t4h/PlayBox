//! egui front end for the PlayBox Launcher.

use eframe::egui;
use std::path::PathBuf;
use tombox_launcher::{
    apply_folder_to_config, compile_shaders, default_config_path, default_shader_cache_dir,
    launch_game, scan_isos, Config, LaunchOutcome, APP_NAME, APP_VERSION,
};

pub struct LauncherApp {
    config_path: PathBuf,
    cache_dir: PathBuf,
    config: Config,
    dir_input: String,
    isos: Vec<PathBuf>,
    log: Vec<String>,
    status: String,
}

impl LauncherApp {
    pub fn new() -> Self {
        let config_path = default_config_path();
        let config = Config::load(&config_path);
        let dir_input = config
            .iso_dir
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let mut app = Self {
            config_path,
            cache_dir: default_shader_cache_dir(),
            config,
            dir_input,
            isos: Vec::new(),
            log: Vec::new(),
            status: "Ready".to_string(),
        };
        app.log_line(format!(
            "{APP_NAME} {APP_VERSION}: ELF/SELF execution through the PPE and SPU interpreter subsets, cooperative PPU threads (LV2 subset), with encrypted SELF segments decrypted using the built-in APP loader key and RSX shader translation to GLSL enabled; launch reports the real preflight result. Most PRX/NID libraries and RSX GPU drawing are not implemented."
        ));
        if app.config.iso_dir.is_some() {
            app.apply_folder(false);
        }
        app
    }

    fn log_line(&mut self, line: impl Into<String>) {
        self.log.push(line.into());
    }

    fn extend_log(&mut self, lines: Vec<String>) {
        self.log.extend(lines);
    }

    fn persist_config(&mut self) {
        if let Err(err) = self.config.save(&self.config_path) {
            self.log_line(format!(
                "Cannot save settings to {}: {err}",
                self.config_path.display()
            ));
        }
    }

    fn require_iso(&mut self, action: &str) -> Option<PathBuf> {
        if let Some(iso) = self.config.selected_iso.clone() {
            return Some(iso);
        }
        self.log_line(format!("Select an ISO file before {action}."));
        self.status = "No ISO selected".to_string();
        None
    }

    fn apply_folder(&mut self, announce: bool) {
        let dir = PathBuf::from(self.dir_input.trim());
        if self.dir_input.trim().is_empty() || !dir.is_dir() {
            self.log_line(format!("Folder not found: {}", dir.display()));
            self.status = "Folder not found".to_string();
            return;
        }
        match scan_isos(&dir) {
            Ok(isos) => {
                apply_folder_to_config(&mut self.config, &dir, &isos);
                self.isos = isos;
                self.persist_config();
                if announce {
                    self.log_line(format!(
                        "Game folder: {} ({} ISO file(s))",
                        dir.display(),
                        self.isos.len()
                    ));
                }
                if self.isos.is_empty() {
                    self.log_line(format!(
                        "No .iso files in {}. Put your PS3 disc image there, then press Use Folder.",
                        dir.display()
                    ));
                    self.status = "No ISO files in folder".to_string();
                } else {
                    self.status = format!("{} ISO file(s) in folder", self.isos.len());
                }
            }
            Err(err) => {
                self.log_line(format!("Cannot read folder {}: {err}", dir.display()));
                self.status = "Cannot read folder".to_string();
            }
        }
    }

    fn browse_folder(&mut self) {
        let start = self
            .config
            .iso_dir
            .clone()
            .filter(|p| p.is_dir())
            .or_else(|| {
                let typed = PathBuf::from(self.dir_input.trim());
                typed.is_dir().then_some(typed)
            });
        let mut dialog =
            rfd::FileDialog::new().set_title("Choose the folder that contains your PS3 ISO files");
        if let Some(dir) = start {
            dialog = dialog.set_directory(dir);
        }
        if let Some(picked) = dialog.pick_folder() {
            self.dir_input = picked.display().to_string();
            self.apply_folder(true);
        }
    }

    fn select_iso(&mut self, iso: PathBuf) {
        self.log_line(format!("Selected ISO: {}", iso.display()));
        self.config.selected_iso = Some(iso);
        self.persist_config();
        self.status = "ISO selected".to_string();
    }

    fn compile_now(&mut self) {
        let Some(iso) = self.require_iso("compiling shaders") else {
            return;
        };
        let mut lines = Vec::new();
        let ok = compile_shaders(&iso, &self.cache_dir, &mut lines);
        self.extend_log(lines);
        self.status = if ok {
            "Shaders compiled".to_string()
        } else {
            "Shader compilation failed (see log)".to_string()
        };
    }

    fn launch_now(&mut self) {
        let Some(iso) = self.require_iso("launching") else {
            return;
        };
        self.log_line(format!("Launch requested: {}", iso.display()));
        let mut lines = Vec::new();
        let outcome = launch_game(
            &iso,
            self.config.compile_shaders_on_launch,
            &self.cache_dir,
            self.config.disc_key.as_deref(),
            &mut lines,
        );
        self.extend_log(lines);
        self.status = match outcome {
            LaunchOutcome::InvalidIso => "Cannot launch: ISO file not found".to_string(),
            LaunchOutcome::InvalidDiscKey(_) => {
                "Cannot launch: disc key is invalid (see log)".to_string()
            }
            LaunchOutcome::ShaderCompileFailed => {
                "Cannot launch: shader compilation failed".to_string()
            }
            LaunchOutcome::PreflightBlocked(n) => {
                format!("Cannot launch: {n} blocker(s) (see log)")
            }
            LaunchOutcome::ExecutionFailed(_) => "Execution failed (see log)".to_string(),
            LaunchOutcome::GameExited { code, steps } => {
                format!("Game exited with code {code} after {steps} instruction(s)")
            }
            LaunchOutcome::RunLimitReached { steps } => {
                format!("Stopped at instruction limit ({steps} steps)")
            }
        };
    }
}

impl eframe::App for LauncherApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let _ = egui::CentralPanel::default().show(ui, |ui| {
            ui.heading(APP_NAME);
            ui.label(
                "Choose the folder that contains your PS3 ISO file, pick an ISO, then launch. You can compile shaders now or right before launch.",
            );
            ui.add_space(8.0);

            ui.group(|ui| {
                ui.label(egui::RichText::new("Game folder").strong());
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.dir_input)
                            .desired_width(400.0)
                            .hint_text("Folder with your .iso files"),
                    );
                    if ui.button("Browse...").clicked() {
                        self.browse_folder();
                    }
                    if ui.button("Use Folder").clicked() {
                        self.apply_folder(true);
                    }
                });
                let typed = PathBuf::from(self.dir_input.trim());
                let applied = self.config.iso_dir.as_deref() == Some(typed.as_path());
                if !self.dir_input.trim().is_empty() && !applied {
                    ui.label(
                        egui::RichText::new("Not applied yet: press Use Folder to scan this path.")
                            .small()
                            .weak(),
                    );
                }
            });

            ui.add_space(6.0);
            ui.group(|ui| {
                ui.label(egui::RichText::new("Game ISO").strong());
                let selected_name = self
                    .config
                    .selected_iso
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "(no ISO selected)".to_string());
                let isos = self.isos.clone();
                let mut chosen: Option<PathBuf> = None;
                egui::ComboBox::from_id_salt("iso_select")
                    .selected_text(selected_name)
                    .width(400.0)
                    .show_ui(ui, |ui| {
                        for iso in &isos {
                            let name = iso
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| iso.display().to_string());
                            let selected = self.config.selected_iso.as_ref() == Some(iso);
                            if ui.selectable_label(selected, name).clicked() {
                                chosen = Some(iso.clone());
                            }
                        }
                    });
                if let Some(iso) = chosen {
                    self.select_iso(iso);
                }
                if self.isos.is_empty() {
                    ui.label("No ISO files found yet. Add the folder that holds your ISO.");
                }
            });

            ui.add_space(6.0);
            ui.group(|ui| {
                ui.label(egui::RichText::new("Disc key (optional)").strong());
                let mut key_text = self.config.disc_key.clone().unwrap_or_default();
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut key_text)
                        .password(true)
                        .desired_width(400.0)
                        .hint_text("32 hex digits, or path to a .dkey / key file"),
                );
                // Save as soon as the text changes, so a Launch click right
                // after typing or pasting cannot use a stale config.
                if resp.changed() {
                    let t = key_text.trim();
                    let new = if t.is_empty() { None } else { Some(t.to_string()) };
                    if new != self.config.disc_key {
                        self.config.disc_key = new;
                        self.persist_config();
                    }
                }
                ui.label(
                    "Retail PS3 images store game data in encrypted sectors. With the disc key, PlayBox decrypts the image while reading (it opens RAGE packages, decrypts the SELF metadata and encrypted SELF segments with the built-in APP loader key, and inflates compressed segments). The key is saved only in the local settings file.",
                );
            });

            ui.add_space(6.0);
            ui.group(|ui| {
                ui.label(egui::RichText::new("Shaders").strong());
                if ui.button("Compile Shaders Now").clicked() {
                    self.compile_now();
                }
                let mut on_launch = self.config.compile_shaders_on_launch;
                if ui
                    .checkbox(
                        &mut on_launch,
                        "Compile shaders on launch (right before the game starts)",
                    )
                    .changed()
                {
                    self.config.compile_shaders_on_launch = on_launch;
                    self.persist_config();
                    self.status = if on_launch {
                        "Shaders will compile right before launch".to_string()
                    } else {
                        "Shaders will not compile on launch".to_string()
                    };
                }
                ui.label(
                    "Compile Shaders Now runs the shader step ahead of time. With the checkbox on, Launch runs the shader step first.",
                );
            });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Launch Game").clicked() {
                    self.launch_now();
                }
                if ui.button("Clear Log").clicked() {
                    self.log.clear();
                }
                ui.label(format!("Status: {}", self.status));
            });

            ui.add_space(6.0);
            ui.label(egui::RichText::new("Log").strong());
            let _ = egui::ScrollArea::vertical()
                .max_height(190.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for line in &self.log {
                        let _ = ui.monospace(line);
                    }
                });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(format!("Settings: {}", self.config_path.display()))
                    .small()
                    .weak(),
            );
        });
    }
}
