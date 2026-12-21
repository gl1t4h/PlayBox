//! ps3-inspect — inspect a PS3 disc image (UDF/ISO9660), PARAM.SFO, EBOOT.BIN
//! and RAGE packages.
//!
//! Usage:
//!   ps3-inspect <image.iso> [--tree] [--sfo] [--eboot] [--all] [--depth N] [--file <path>] [--rpf <path>] [--extract <path> <out>] [--dkey <spec>]

use std::process::ExitCode;
use tombox_ps3::{
    entropy, AppInfo, DiscImage, DiscKey, ElfFile, ParamSfo, RpfArchive, RpfEntryKind, SelfFile,
    SfoValue,
};

fn print_help() {
    println!("ps3-inspect <image.iso> [--tree] [--sfo] [--eboot] [--all] [--depth N] [--file <path>] [--rpf <path>] [--extract <path> <out>] [--dkey <spec>]");
    println!("  --tree        list the filesystem tree (default depth 6)");
    println!("  --sfo         print every PARAM.SFO entry");
    println!("  --eboot       inspect PS3_GAME/USRDIR/EBOOT.BIN (SELF or ELF)");
    println!("  --all         --tree --sfo --eboot");
    println!("  --depth N     maximum tree depth");
    println!("  --file <path> print file size and extents");
    println!("  --rpf <path>  parse an RPF2/RPF3 package on the disc and list its files");
    println!("  --rpf-extract <rpf-path> <inner-path> <out>");
    println!("                write a file from an RPF2/RPF3 package (decompressed if needed) to <out>");
    println!("  --extract <path> <out>  write a (decrypted) file from the disc to <out>");
    println!("  --dkey <spec> decrypt encrypted disc sectors: 32 hex digits or a key file");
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
    let mut extract: Option<(String, String)> = None;
    let mut rpf_extract: Option<(String, String, String)> = None;
    let mut dkey: Option<String> = None;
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
            "--rpf-extract" => {
                let rpf = args.get(i + 1).cloned();
                let inner = args.get(i + 2).cloned();
                let out = args.get(i + 3).cloned();
                match (rpf, inner, out) {
                    (Some(r), Some(n), Some(o)) => {
                        rpf_extract = Some((r, n, o));
                        i += 3;
                    }
                    _ => {
                        eprintln!("--rpf-extract needs <rpf-path> <inner-path> <out-file>");
                        return ExitCode::from(2);
                    }
                }
            }
            "--extract" => {
                let src = args.get(i + 1).cloned();
                let out = args.get(i + 2).cloned();
                match (src, out) {
                    (Some(s), Some(o)) => {
                        extract = Some((s, o));
                        i += 2;
                    }
                    _ => {
                        eprintln!("--extract needs <disc-path> and <out-file>");
                        return ExitCode::from(2);
                    }
                }
            }
            "--dkey" => {
                i += 1;
                match args.get(i) {
                    Some(spec) => dkey = Some(spec.clone()),
                    None => {
                        eprintln!("--dkey needs 32 hex digits or a key file path");
                        return ExitCode::from(2);
                    }
                }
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
    let mut disc = match DiscImage::open_with_key(std::path::Path::new(&image), key.as_ref()) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{image}: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "{image}: {} filesystem, volume \"{}\", {} bytes{}",
        disc.fs_kind().name(),
        disc.volume_id(),
        disc.image_size(),
        if disc.has_disc_key() {
            " (disc key supplied: encrypted sectors are read decrypted)"
        } else {
            ""
        }
    );
    let key_hint = if disc.has_disc_key() {
        " (a disc key was supplied; it may not match this disc)"
    } else {
        ""
    };

    if let Some((src, out)) = &extract {
        match disc.read_file(src, 1 << 30) {
            Ok(bytes) => {
                if let Err(e) = std::fs::write(out, &bytes) {
                    eprintln!("{src}: cannot write {out}: {e}");
                    return ExitCode::FAILURE;
                }
                println!("{src}: wrote {} bytes to {out}", bytes.len());
            }
            Err(e) => {
                eprintln!("{src}: {e}");
                return ExitCode::FAILURE;
            }
        }
    }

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

    if let Some((rp, inner, out)) = &rpf_extract {
        // Read the whole package (up to 1 GiB) so entry data beyond the
        // table-of-contents buffer can be extracted too.
        let result = disc.read_file(rp, 1 << 30).and_then(|pkg| {
            let archive = RpfArchive::parse_full(pkg)?;
            let idx = archive
                .find(inner)
                .ok_or_else(|| tombox_ps3::Error::Format(format!("no file {inner:?} in {rp}")))?;
            archive.read(archive.entry(idx).unwrap())
        });
        match result {
            Ok(bytes) => {
                if let Err(e) = std::fs::write(out, &bytes) {
                    eprintln!("{rp}:{inner}: cannot write {out}: {e}");
                    return ExitCode::FAILURE;
                }
                println!("{rp}:{inner}: wrote {} bytes to {out}", bytes.len());
            }
            Err(e) => {
                eprintln!("{rp}:{inner}: {e}{key_hint}");
                return ExitCode::FAILURE;
            }
        }
    }

    if let Some(rp) = &rpf_path {
        match RpfArchive::from_disc(&mut disc, rp) {
            Ok(archive) => {
                let files = archive.files();
                println!("RPF: {}", archive.describe());
                println!(
                    "  {} entries, {} file(s):",
                    archive.entries().len(),
                    files.len()
                );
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
            Err(e) => {
                eprintln!("{rp}: {e}{key_hint}");
                return ExitCode::FAILURE;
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
        let max_eboot = 64 * 1024 * 1024usize;
        match disc.read_prefix(p, max_eboot + 1) {
            Ok((bytes, size)) if bytes.len() > max_eboot => {
                println!("EBOOT.BIN: {size} bytes (exceeds the {max_eboot}-byte inspection limit)");
                return ExitCode::FAILURE;
            }
            Ok((bytes, size)) => {
                println!("EBOOT.BIN: {size} bytes");
                if bytes.starts_with(b"SCE\0") {
                    match SelfFile::parse(&bytes) {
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
                            if let Some(app) = &s.app_info {
                                println!(
                                    "  app info: self type {} ({}), auth id {:#x}, vendor id {:#x}, version {:#x}",
                                    app.self_type,
                                    AppInfo::type_name(app.self_type),
                                    app.auth_id,
                                    app.vendor_id,
                                    app.version
                                );
                            }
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
                            match s.load_payload(&bytes) {
                                Ok(payload) => {
                                    if let Some(meta) = &payload.metadata {
                                        println!(
                                            "  metadata: decrypted, {} section(s), {} key(s)",
                                            meta.sections.len(),
                                            meta.keys.len()
                                        );
                                        for (i, sec) in meta.sections.iter().enumerate() {
                                            println!(
                                                "    section {i}: type {}, program {}, offset {:#x}, size {:#x}, encryption {} ({}), compression {} ({})",
                                                sec.section_type,
                                                sec.program_idx,
                                                sec.data_offset,
                                                sec.data_size,
                                                sec.encrypted,
                                                sec.encryption_name(),
                                                sec.compressed,
                                                sec.compression_name()
                                            );
                                        }
                                        println!(
                                            "  payload: decrypted ({} encrypted segment(s) decrypted, {} zlib-compressed segment(s) inflated)",
                                            payload.encrypted_segments_decrypted,
                                            payload.compressed_segments_inflated
                                        );
                                    } else if payload.compressed_segments_inflated > 0 {
                                        println!(
                                            "  payload: plaintext ({} zlib-compressed segment(s) inflated)",
                                            payload.compressed_segments_inflated
                                        );
                                    } else {
                                        println!("  payload: plaintext");
                                    }
                                }
                                Err(e) => {
                                    println!("  payload decryption failed: {e}");
                                    return ExitCode::FAILURE;
                                }
                            }
                        }
                        Err(e) => {
                            println!("  SELF parse error: {e}");
                            return ExitCode::FAILURE;
                        }
                    }
                } else if bytes.starts_with(b"\x7fELF") {
                    match ElfFile::parse(&bytes) {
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
                    let ent = entropy(&bytes);
                    println!(
                        "  not a PS3 SELF or ELF: first bytes [{}], entropy {:.4} bits/byte",
                        bytes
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

    if !tree
        && !sfo_flag
        && !eboot_flag
        && file_path.is_none()
        && rpf_path.is_none()
        && extract.is_none()
        && rpf_extract.is_none()
    {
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
