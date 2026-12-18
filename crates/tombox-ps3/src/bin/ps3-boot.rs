//! ps3-boot — run the PS3 boot preflight on a disc image and report the first
//! missing platform layer.
//!
//! Usage:
//!   ps3-boot <disc-image.iso>

use std::path::PathBuf;
use std::process::ExitCode;
use tombox_ps3::boot::{preflight, StepStatus};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let Some(path) = args.get(1) else {
        eprintln!("usage: ps3-boot <disc-image.iso>");
        return ExitCode::from(2);
    };
    if path == "-h" || path == "--help" {
        println!("usage: ps3-boot <disc-image.iso>");
        return ExitCode::SUCCESS;
    }
    let report = preflight(&PathBuf::from(path));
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
