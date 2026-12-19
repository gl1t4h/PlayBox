#![cfg_attr(all(not(debug_assertions), not(test)), windows_subsystem = "windows")]

mod ui;

use std::path::PathBuf;
use std::process::ExitCode;
use tombox_launcher::{
    compile_shaders, default_config_path, default_shader_cache_dir, launch_game, scan_isos, Config,
    LaunchOutcome, APP_NAME, APP_VERSION,
};

const USAGE: &str = "\
PlayBox Launcher {version}

Usage:
  playbox-launcher                      Open the launcher window
  playbox-launcher --scan <folder>      List ISO files in a folder
  playbox-launcher --compile-shaders <iso>
                                        Compile shaders ahead of launch
  playbox-launcher --launch <iso> [--compile-shaders-on-launch] [--dkey <spec>]
                                        Compile shaders (optional), boot preflight, run
                                        EBOOT.BIN; --dkey takes 32 hex digits or a key
                                        file and decrypts encrypted disc sectors; exit
                                        code = game exit code (low 8 bits), or 1 for
                                        every other outcome
  playbox-launcher --version
  playbox-launcher --help
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return run_gui();
    }
    match args[0].as_str() {
        "--help" | "-h" => {
            print!("{}", USAGE.replace("{version}", APP_VERSION));
            ExitCode::SUCCESS
        }
        "--version" | "-V" => {
            println!("{APP_NAME} {APP_VERSION}");
            ExitCode::SUCCESS
        }
        "--scan" => match args.get(1) {
            Some(dir) => match scan_isos(&PathBuf::from(dir)) {
                Ok(isos) => {
                    for iso in &isos {
                        println!("{}", iso.display());
                    }
                    if isos.is_empty() {
                        eprintln!("no .iso files in {dir}");
                        ExitCode::FAILURE
                    } else {
                        ExitCode::SUCCESS
                    }
                }
                Err(err) => {
                    eprintln!("cannot read folder {dir}: {err}");
                    ExitCode::FAILURE
                }
            },
            None => usage_error("--scan needs a folder"),
        },
        "--compile-shaders" => match args.get(1) {
            Some(iso) => {
                let mut log = Vec::new();
                let ok = compile_shaders(
                    &PathBuf::from(iso),
                    &default_shader_cache_dir(),
                    &mut log,
                );
                print_log(&log);
                if ok {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            }
            None => usage_error("--compile-shaders needs an ISO file"),
        },
        "--launch" => {
            let Some(iso) = args.get(1) else {
                return usage_error("--launch needs an ISO file");
            };
            let mut compile = false;
            let mut dkey: Option<String> = None;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--compile-shaders-on-launch" => compile = true,
                    "--dkey" => {
                        i += 1;
                        match args.get(i) {
                            Some(spec) => dkey = Some(spec.clone()),
                            None => return usage_error("--dkey needs 32 hex digits or a key file"),
                        }
                    }
                    other => return usage_error(&format!("unknown option: {other}")),
                }
                i += 1;
            }
            // --dkey overrides the disc key saved in launcher.conf (the GUI
            // uses the saved key); without either, the image is read as stored.
            let key_spec = dkey.or_else(|| Config::load(&default_config_path()).disc_key);
            let mut log = Vec::new();
            let outcome = launch_game(
                &PathBuf::from(iso),
                compile,
                &default_shader_cache_dir(),
                key_spec.as_deref(),
                &mut log,
            );
            print_log(&log);
            println!("Launch outcome: {outcome:?}");
            // A game that exits through LV2 passes its exit code through (low
            // 8 bits); every other outcome exits with 1.
            match &outcome {
                LaunchOutcome::GameExited { code, .. } => ExitCode::from(*code as u8),
                _ => ExitCode::FAILURE,
            }
        }
        other => usage_error(&format!("unknown argument: {other}")),
    }
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("{message}");
    eprint!("{}", USAGE.replace("{version}", APP_VERSION));
    ExitCode::from(2)
}

fn print_log(log: &[String]) {
    for line in log {
        println!("{line}");
    }
}

fn run_gui() -> ExitCode {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([760.0, 640.0])
            .with_min_inner_size([620.0, 500.0]),
        centered: true,
        ..Default::default()
    };
    match eframe::run_native(
        APP_NAME,
        options,
        Box::new(|_cc| Ok(Box::new(ui::LauncherApp::new()))),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let _ = rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title(APP_NAME)
                .set_description(format!("{APP_NAME} could not start: {err}"))
                .show();
            ExitCode::FAILURE
        }
    }
}
