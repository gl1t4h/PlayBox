//! `tombox-ps3` — PlayStation 3 port foundation for TomBox.
//!
//! TomBox's Xbox Series X|S runtime runs native x86-64 game code. A PS3 does
//! not: its Cell PPE is 64-bit big-endian PowerPC (`EM_PPC64`), its SPUs are a
//! separate ISA, and its GPU is the RSX. This crate starts the PS3 port at the
//! boundary that can be established from evidence:
//!
//! * [`crypto`] — AES-128/256, CBC and the GTA IV RAGE block cipher
//!   (zero dependencies, FIPS-197 / NIST test vectors).
//! * [`disc`] — read PS3 disc images (UDF 2.50 hybrid, ISO9660 fallback) and
//!   decrypt encrypted disc sectors with a supplied per-disc key.
//! * [`sfo`] — parse `PARAM.SFO`.
//! * [`elf`] — parse ELF64 big-endian PowerPC64 executables.
//! * [`self_file`] — parse the PS3 SELF wrapper (payload decryption is not
//!   implemented yet).
//! * [`boot`] — fail-loud boot preflight: name the missing platform layer
//!   instead of pretending a game can run.
//! * [`ppc`] — Cell PPE interpreter (64-bit big-endian PowerPC) for plain
//!   ELF64 PPC64 code. Unsupported instructions fail loudly.
//! * [`lv2`] — LV2 syscall subset (process id/exit, TTY write, time, sleeps,
//!   user memory allocation). Other syscalls fail loudly.
//! * [`exec`] — game execution: load `EBOOT.BIN` (plain ELF or plaintext
//!   SELF) from a disc image and run it until exit or the step limit.
//! * [`rsx`] — CgBinaryProgram (RSX vertex/fragment microcode) parser and
//!   GLSL 330 translator for the documented opcode subset.
//! * [`shaders`] — RSX shader precompilation: scan a disc for CgBinaryProgram
//!   blobs, translate them and write a GLSL shader cache.
//! * [`rpf`] — RAGE package (RPF2/RPF3) archive parser and reader: header,
//!   table of contents (GTA IV RAGE-decrypted when tagged), directory tree,
//!   binary files including raw-deflate compressed entries.
//!
//! Every parser is bounds-checked and zero-dependency.

pub mod boot;
pub mod crypto;
pub mod disc;
pub mod elf;
pub mod exec;
pub mod lv2;
pub mod ppc;
pub mod rpf;
pub mod rsx;
pub mod self_file;
pub mod shaders;
mod inflate;
mod sha256;
#[cfg(test)]
mod test_support;
pub mod sfo;

pub use disc::{DiscImage, DiscKey, DiscRegions, Entry, Extent, FileInfo, FsKind};
pub use elf::{ElfFile, ElfHeader, ProgramHeader, SectionHeader};
pub use exec::{run_bytes, run_disc, RunReport, RunStop};
pub use lv2::Lv2;
pub use ppc::{Memory, Ppc64};
pub use rpf::{ByteOrder, RpfArchive, RpfEntry, RpfEntryKind, RpfFile, RpfHeader, RpfVersion};
pub use rsx::{CgShader, ShaderKind, TranslatedShader};
pub use self_file::{SceHeader, SegmentInfo, SelfFile, SelfHeader};
pub use sfo::{ParamSfo, SfoEntry, SfoValue};
pub use shaders::PrecompileReport;

use std::fmt;

/// Error type shared by the PS3 parsers and the boot preflight.
#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Format(String),
    Unsupported(String),
    Execution(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "I/O error: {e}"),
            Error::Format(m) => write!(f, "{m}"),
            Error::Unsupported(m) => write!(f, "unsupported: {m}"),
            Error::Execution(m) => write!(f, "execution error: {m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Shannon entropy in bits per byte (0 for an empty slice, 8 for uniform noise).
pub fn entropy(bytes: &[u8]) -> f64 {
    if bytes.is_empty() {
        return 0.0;
    }
    let mut counts = [0usize; 256];
    for &b in bytes {
        counts[b as usize] += 1;
    }
    let n = bytes.len() as f64;
    counts
        .iter()
        .filter(|&&c| c > 0)
        .map(|&c| {
            let p = c as f64 / n;
            -p * p.log2()
        })
        .sum()
}
