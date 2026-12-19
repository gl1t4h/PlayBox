//! ps3-boot — run the PS3 boot preflight on a disc image and report the first
//! missing platform layer.
//!
//! Usage:
//!   ps3-boot <disc-image.iso> [--dkey <32 hex digits | key file>]

use std::path::PathBuf;
use std::process::ExitCode;
use tombox_ps3::boot::{preflight_with_key, StepStatus};
use tombox_ps3::DiscKey;

const USAGE: &str = "usage: ps3-boot <disc-image.iso> [--dkey <32 hex digits | key file>]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let mut path: Option<String> = None;
    let mut dkey: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                println!("  --dkey <spec>  decrypt encrypted disc sectors: 32 hex digits or a key file (16 raw bytes / 32 hex digits)");
                return ExitCode::SUCCESS;
            }
            "--dkey" => {
                i += 1;
                match args.get(i) {
                    Some(spec) => dkey = Some(spec.clone()),
                    None => {
                        eprintln!("--dkey needs a key: 32 hex digits or a key file path\n{USAGE}");
                        return ExitCode::from(2);
                    }
                }
            }
            s if s.starts_with("--") => {
                eprintln!("unknown argument: {s}\n{USAGE}");
                return ExitCode::from(2);
            }
            s => {
                if path.is_some() {
                    eprintln!("unexpected extra argument: {s}\n{USAGE}");
                    return ExitCode::from(2);
                }
                path = Some(s.to_string());
            }
        }
        i += 1;
    }
    let Some(path) = path else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let key = match dkey {
        Some(spec) => match DiscKey::parse_spec(&spec) {
            Ok(k) => Some(k),
            Err(e) => {
                eprintln!("invalid disc key: {e}");
                return ExitCode::from(2);
            }
        },
        None => None,
    };
    let report = preflight_with_key(&PathBuf::from(&path), key.as_ref());
    println!("PS3 boot preflight: {path}");
    for s in &report.steps {
        let tag = match s.status {
            StepStatus::Ok => "ok  ",
            StepStatus::Failed => "FAIL",
            StepStatus::Skipped => "skip",
        };
        println!("  [{tag}] {}: {}", s.name, s.detail);
    }
    if report.ok() {
        println!("RESULT: preflight passed");
        ExitCode::SUCCESS
    } else {
        println!("RESULT: cannot boot ({} blocker(s))", report.failures.len());
        for f in &report.failures {
            println!("  - {f}");
        }
        ExitCode::FAILURE
    }
}
