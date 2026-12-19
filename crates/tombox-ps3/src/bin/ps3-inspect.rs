//! ps3-inspect — inspect a PS3 disc image (UDF/ISO9660), PARAM.SFO, EBOOT.BIN
//! and RAGE packages.
//!
//! Usage:
//!   ps3-inspect <image.iso> [--tree] [--sfo] [--eboot] [--all] [--depth N] [--file <path>] [--rpf <path>]

use std::process::ExitCode;
use tombox_ps3::{
    entropy, DiscImage, ElfFile, ParamSfo, RpfArchive, RpfEntryKind, RpfHeader, SelfFile, SfoValue,
};

fn print_help() {
    println!("ps3-inspect <image.iso> [--tree] [--sfo] [--eboot] [--all] [--depth N] [--file <path>] [--rpf <path>]");
    println!("  --tree        list the filesystem tree (default depth 6)");
    println!("  --sfo         print every PARAM.SFO entry");
    println!("  --eboot       inspect PS3_GAME/USRDIR/EBOOT.BIN (SELF or ELF)");
    println!("  --all         --tree --sfo --eboot");
    println!("  --depth N     maximum tree depth");
    println!("  --file <path> print file size and extents");
    println!("  --rpf <path>  parse an RPF2/RPF3 package on the disc and list its files");
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let mut image: Option<String> = None;
    let mut tree = false;
    let mut sfo_flag = false;
    let mut eboot_flag = false;
    let mut all = false;
    let mut depth = 6usize;
    let mut file_path: Option<String> = None;
    let mut rpf_path: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--tree" => tree = true,
            "--sfo" => sfo_flag = true,
            "--eboot" => eboot_flag = true,
            "--all" => all = true,
            "--depth" => {
                i += 1;
                depth = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(6);
            }
            "--file" => {
                i += 1;
                file_path = args.get(i).cloned();
            }
            "--rpf" => {
                i += 1;
                rpf_path = args.get(i).cloned();
            }
            "-h" | "--help" => {
                print_help();
                return ExitCode::SUCCESS;
            }
            s if !s.starts_with("--") => image = Some(s.to_string()),
            other => {
                eprintln!("unknown argument: {other}");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }
    let Some(image) = image else {
        print_help();
        return ExitCode::from(2);
    };
    if all {
        tree = true;
        sfo_flag = true;
        eboot_flag = true;
    }
    let mut disc = match DiscImage::open(std::path::Path::new(&image)) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{image}: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "{image}: {} filesystem, volume \"{}\", {} bytes",
        disc.fs_kind().name(),
        disc.volume_id(),
        disc.image_size()
    );

    if let Some(fp) = &file_path {
        match disc.stat(fp) {
            Ok(info) => {
                println!(
                    "{fp}: {} ({} bytes)",
                    if info.is_dir { "directory" } else { "file" },
                    info.size
                );
                for e in &info.extents {
                    println!(
                        "  extent: partition {} block {:#x}, {} bytes, sector {}",
                        e.part, e.block, e.bytes, e.sector
                    );
                }
            }
            Err(e) => {
                eprintln!("{fp}: {e}");
                return ExitCode::FAILURE;
            }
        }
    }

    if let Some(rp) = &rpf_path {
        let (prefix, size) = match disc.read_prefix(rp, 64 * 1024) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("{rp}: {e}");
                return ExitCode::FAILURE;
            }
        };
        let header = match RpfHeader::parse(&prefix) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("{rp}: {e}");
                return ExitCode::FAILURE;
            }
        };
        println!("RPF: {}", header.describe());
        if header.file_encryption_tag != 0 {
            eprintln!(
                "{rp}: file contents are encrypted (FileDecryptionTag {:#010x}): the RAGE key is not available and decryption is out of scope (CLAUDE.md rule 4)",
                header.file_encryption_tag
            );
            return ExitCode::FAILURE;
        }
        let need = header.toc_end();
        if need > size {
            eprintln!(
                "{rp}: {} table of contents is truncated: need {need} bytes, file is {size} bytes",
                header.version.name()
            );
            return ExitCode::FAILURE;
        }
        if need > 64 * 1024 * 1024 {
            eprintln!(
                "{rp}: table of contents ({need} bytes) exceeds the 64 MiB limit"
            );
            return ExitCode::FAILURE;
        }
        let buf = if need <= prefix.len() as u64 {
            prefix
        } else {
            match disc.read_prefix(rp, need as usize) {
                Ok((b, _)) => b,
                Err(e) => {
                    eprintln!("{rp}: {e}");
                    return ExitCode::FAILURE;
                }
            }
        };
        let archive = match RpfArchive::parse(&buf) {
            Ok(a) => a,
            Err(e) => {
                eprintln!("{rp}: {e}");
                return ExitCode::FAILURE;
            }
        };
        if let Err(e) = archive.validate_extents(size) {
            eprintln!("{rp}: {e}");
            return ExitCode::FAILURE;
        }
        let files = archive.files();
        println!("  {} entries, {} file(s):", archive.entries().len(), files.len());
        for f in &files {
            match &f.entry.kind {
                RpfEntryKind::Binary {
                    offset,
                    stored_size,
                    size,
                    compressed,
                } => println!(
                    "  [{}] {} ({}{} bytes, {} bytes uncompressed, offset {:#x})",
                    f.entry.index,
                    f.path,
                    if *compressed { "compressed, " } else { "" },
                    stored_size,
                    size,
                    offset
                ),
                RpfEntryKind::Resource {
                    offset,
                    stored_size,
                    resource_type,
                    flags,
                } => println!(
                    "  [{}] {} (resource, {} bytes, offset {:#x}, type {:#04x}, flags {:#x})",
                    f.entry.index, f.path, stored_size, offset, resource_type, flags
                ),
                RpfEntryKind::Directory { .. } => {}
            }
        }
    }

    if tree {
        println!("tree:");
        match disc.walk(depth) {
            Ok(entries) => {
                for (p, is_dir, size) in entries {
                    if is_dir {
                        println!("  {p}/");
                    } else {
                        println!("  {p}  ({size} bytes)");
                    }
                }
            }
            Err(e) => {
                eprintln!("tree error: {e}");
                return ExitCode::FAILURE;
            }
        }
    }

    if sfo_flag {
        match disc.read_file("PS3_GAME/PARAM.SFO", 1 << 20) {
            Ok(bytes) => match ParamSfo::parse(&bytes) {
                Ok(sfo) => {
                    println!(
                        "PARAM.SFO: version {:#010x}, {} entries",
                        sfo.version,
                        sfo.entries.len()
                    );
                    for e in &sfo.entries {
                        let v = match &e.value {
                            SfoValue::Utf8(s) => format!("{s:?}"),
                            SfoValue::U32(n) => n.to_string(),
                            SfoValue::Bytes(b) => format!("<{} bytes>", b.len()),
                        };
                        println!("  {:<20} fmt {:#06x} len {:<4} = {}", e.key, e.format, e.len, v);
                    }
                }
                Err(e) => {
                    eprintln!("PARAM.SFO: {e}");
                    return ExitCode::FAILURE;
                }
            },
            Err(e) => {
                eprintln!("PARAM.SFO: {e}");
                return ExitCode::FAILURE;
            }
        }
    }

    if eboot_flag {
        let p = "PS3_GAME/USRDIR/EBOOT.BIN";
        match disc.read_prefix(p, 1 << 20) {
            Ok((prefix, size)) => {
                println!("EBOOT.BIN: {size} bytes");
                if prefix.starts_with(b"SCE\0") {
                    match SelfFile::parse(&prefix) {
                        Ok(s) => {
                            println!(
                                "  SELF: version {}, key revision {:#06x}, header type {}, metadata offset {:#x}, header {} bytes, data {} bytes",
                                s.sce.version,
                                s.sce.key_revision,
                                s.sce.header_type,
                                s.sce.metadata_offset,
                                s.sce.header_len,
                                s.sce.data_len
                            );
                            println!(
                                "  extended header: version {}, ELF offset {:#x}, PHDR offset {:#x}, SHDR offset {:#x}, segment info offset {:#x}",
                                s.header.header_type,
                                s.header.elf_offset,
                                s.header.phdr_offset,
                                s.header.shdr_offset,
                                s.header.segment_info_offset
                            );
                            if let Some(eh) = &s.elf {
                                println!(
                                    "  ELF: {} ELF64 big-endian, machine {} (EM_PPC64), entry {:#x}, {} program headers, {} section headers",
                                    eh.type_name(),
                                    eh.e_machine,
                                    eh.e_entry,
                                    s.phdrs.len(),
                                    s.shdrs.len()
                                );
                            }
                            for (i, ph) in s.phdrs.iter().enumerate() {
                                let seg = s.segments.get(i);
                                println!(
                                    "  phdr {i}: {:<16} ({:#010x}) flags {:#x} offset {:#x} vaddr {:#x} filesz {:#x} memsz {:#x}{}",
                                    ph.type_name(),
                                    ph.p_type,
                                    ph.p_flags,
                                    ph.p_offset,
                                    ph.p_vaddr,
                                    ph.p_filesz,
                                    ph.p_memsz,
                                    match seg {
                                        Some(g) => format!(
                                            " | segment: offset {:#x} size {:#x} compression {} ({}) encryption {} ({})",
                                            g.offset,
                                            g.size,
                                            g.compression,
                                            g.compression_name(),
                                            g.encryption,
                                            g.encryption_name()
                                        ),
                                        None => String::new(),
                                    }
                                );
                            }
                            for n in &s.notes {
                                println!("  note: {n}");
                            }
                            println!(
                                "  payload: {}",
                                if s.payload_is_plaintext() {
                                    "plaintext"
                                } else if s.is_encrypted() {
                                    "encrypted (not decrypted)"
                                } else {
                                    "compressed (not decompressed)"
                                }
                            );
                        }
                        Err(e) => {
                            println!("  SELF parse error: {e}");
                            return ExitCode::FAILURE;
                        }
                    }
                } else if prefix.starts_with(b"\x7fELF") {
                    match ElfFile::parse(&prefix) {
                        Ok(elf) => {
                            println!(
                                "  ELF64 {} big-endian PowerPC64, entry {:#x}, {} program headers, {} section headers",
                                elf.header.type_name(),
                                elf.header.e_entry,
                                elf.phdrs.len(),
                                elf.shdrs.len()
                            );
                            for (i, ph) in elf.phdrs.iter().enumerate() {
                                println!(
                                    "  phdr {i}: {:<16} ({:#010x}) flags {:#x} offset {:#x} vaddr {:#x} filesz {:#x} memsz {:#x}",
                                    ph.type_name(),
                                    ph.p_type,
                                    ph.p_flags,
                                    ph.p_offset,
                                    ph.p_vaddr,
                                    ph.p_filesz,
                                    ph.p_memsz
                                );
                            }
                            for sh in &elf.shdrs {
                                if !sh.name.is_empty() {
                                    println!(
                                        "  section {:<20} type {:#010x} addr {:#x} offset {:#x} size {:#x}",
                                        sh.name, sh.sh_type, sh.sh_addr, sh.sh_offset, sh.sh_size
                                    );
                                }
                            }
                        }
                        Err(e) => {
                            println!("  ELF parse error: {e}");
                            return ExitCode::FAILURE;
                        }
                    }
                } else {
                    let ent = entropy(&prefix);
                    println!(
                        "  not a PS3 SELF or ELF: first bytes [{}], entropy {:.4} bits/byte",
                        prefix
                            .iter()
                            .take(16)
                            .map(|b| format!("{b:02x}"))
                            .collect::<Vec<_>>()
                            .join(" "),
                        ent
                    );
                }
            }
            Err(e) => {
                eprintln!("EBOOT.BIN: {e}");
                return ExitCode::FAILURE;
            }
        }
    }

    if !tree && !sfo_flag && !eboot_flag && file_path.is_none() {
        match disc
            .read_file("PS3_GAME/PARAM.SFO", 1 << 20)
            .and_then(|b| ParamSfo::parse(&b))
        {
            Ok(sfo) => println!(
                "PARAM.SFO: TITLE {:?}, TITLE_ID {:?}, VERSION {:?}",
                sfo.get_str("TITLE").unwrap_or("?"),
                sfo.get_str("TITLE_ID").unwrap_or("?"),
                sfo.get_str("VERSION").unwrap_or("?")
            ),
            Err(e) => println!("PARAM.SFO: {e}"),
        }
        match disc.list_dir("PS3_GAME/USRDIR") {
            Ok(entries) => {
                println!("PS3_GAME/USRDIR:");
                for e in entries {
                    println!(
                        "  {}{}  ({} bytes)",
                        e.name,
                        if e.is_dir { "/" } else { "" },
                        e.size
                    );
                }
            }
            Err(e) => println!("PS3_GAME/USRDIR: {e}"),
        }
    }

    ExitCode::SUCCESS
}
