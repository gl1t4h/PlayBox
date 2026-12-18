//! ps3-run — load a plain ELF64 big-endian PowerPC64 file and run it on the
//! Cell PPE interpreter.
//!
//! Usage:
//!   ps3-run <elf-file> [--max-steps N]
//!
//! The interpreter stops after N instructions (default 1,000,000) and prints
//! the register state. Unsupported instructions, traps, unmapped memory and
//! system calls fail loudly with a non-zero exit code.

use std::process::ExitCode;
use tombox_ps3::Ppc64;

fn print_help() {
    println!("ps3-run <elf-file> [--max-steps N]");
    println!("  --max-steps N  stop after N instructions (default 1000000)");
}

fn print_state(cpu: &Ppc64) {
    println!(
        "PC {:#018x}  LR {:#018x}  CTR {:#018x}  CR {:#010x}  XER {:#x}  FPSCR {:#010x}",
        cpu.pc, cpu.lr, cpu.ctr, cpu.cr, cpu.xer, cpu.fpscr
    );
    for row in 0..4 {
        let mut line = String::new();
        for col in 0..8 {
            let r = row * 8 + col;
            line.push_str(&format!(" r{r:<2}={:#018x}", cpu.gpr[r]));
        }
        println!("{line}");
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let mut path: Option<String> = None;
    let mut max_steps: u64 = 1_000_000;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--max-steps" => {
                i += 1;
                match args.get(i).and_then(|s| s.parse::<u64>().ok()) {
                    Some(n) => max_steps = n,
                    None => {
                        eprintln!("--max-steps needs a non-negative number");
                        return ExitCode::from(2);
                    }
                }
            }
            "-h" | "--help" => {
                print_help();
                return ExitCode::SUCCESS;
            }
            s if !s.starts_with("--") => path = Some(s.to_string()),
            other => {
                eprintln!("unknown argument: {other}");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }
    let Some(path) = path else {
        print_help();
        return ExitCode::from(2);
    };
    let data = match std::fs::read(&path) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut cpu = match Ppc64::load_elf(&data) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "loaded {path}: entry {:#x}, {} bytes mapped",
        cpu.pc,
        cpu.memory.mapped_bytes()
    );
    match cpu.run(max_steps) {
        Ok(steps) => {
            println!("stopped after {steps} instruction(s) at PC {:#x} (step limit reached)", cpu.pc);
            print_state(&cpu);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!(
                "execution stopped at PC {:#x} after {} instruction(s): {e}",
                cpu.pc, cpu.instructions
            );
            print_state(&cpu);
            ExitCode::FAILURE
        }
    }
}
