//! Test-only fixture builders: hand-assembled PowerPC64 PS3 programs,
//! plaintext SELF wrappers, PARAM.SFO, PS3_DISC.SFB, minimal ISO9660 disc
//! images, RAGE package (RPF2/RPF3) archives and CgBinaryProgram shader blobs.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

pub fn temp_file(tag: &str, bytes: &[u8]) -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!(
        "tombox-ps3-test-{}-{tag}-{n}.iso",
        std::process::id()
    ));
    std::fs::write(&p, bytes).unwrap();
    p
}

// ----- PowerPC instruction encoders (big-endian instruction words) ---------

pub fn lis(rd: u32, imm: u16) -> u32 {
    (15 << 26) | (rd << 21) | imm as u32
}
pub fn ori(ra: u32, rs: u32, imm: u16) -> u32 {
    (24 << 26) | (rs << 21) | (ra << 16) | imm as u32
}
pub fn li(rd: u32, imm: i16) -> u32 {
    (14 << 26) | (rd << 21) | (imm as u16 as u32)
}
pub fn lwz(rt: u32, d: u16, ra: u32) -> u32 {
    (32 << 26) | (rt << 21) | (ra << 16) | d as u32
}
pub fn andi(ra: u32, rs: u32, imm: u16) -> u32 {
    (28 << 26) | (rs << 21) | (ra << 16) | imm as u32
}
pub fn or(ra: u32, rs: u32, rb: u32) -> u32 {
    (31 << 26) | (rs << 21) | (ra << 16) | (rb << 11) | (444 << 1)
}
pub const SC: u32 = 0x4400_0002;
pub const B_SELF: u32 = 0x4800_0000;

/// Build an ELF64 big-endian PPC64 `ET_EXEC` image with `code` at 0x10000 and
/// `data` at 0x11000. The mapping covers 0x10000..0x12100 so guest code can
/// use 0x12000 for small result words.
pub fn elf_from_code(code: &[u32], data: &[u8], memsz: u64) -> Vec<u8> {
    assert!(code.len() * 4 <= 0x1000, "code does not fit below 0x11000");
    assert!(data.len() <= 0x1000, "data does not fit below 0x12000");
    let mut seg = vec![0u8; 0x1000 + data.len()];
    for (i, w) in code.iter().enumerate() {
        seg[i * 4..i * 4 + 4].copy_from_slice(&w.to_be_bytes());
    }
    seg[0x1000..0x1000 + data.len()].copy_from_slice(data);
    let filesz = seg.len() as u64;
    let mut out = vec![0u8; 0x1000];
    out[0..4].copy_from_slice(b"\x7fELF");
    out[4] = 2; // ELFCLASS64
    out[5] = 2; // ELFDATA2MSB
    out[6] = 1; // EV_CURRENT
    out[16..18].copy_from_slice(&2u16.to_be_bytes()); // ET_EXEC
    out[18..20].copy_from_slice(&21u16.to_be_bytes()); // EM_PPC64
    out[20..24].copy_from_slice(&1u32.to_be_bytes());
    out[24..32].copy_from_slice(&0x10000u64.to_be_bytes());
    out[32..40].copy_from_slice(&64u64.to_be_bytes());
    out[52..54].copy_from_slice(&64u16.to_be_bytes());
    out[54..56].copy_from_slice(&56u16.to_be_bytes());
    out[56..58].copy_from_slice(&1u16.to_be_bytes());
    out[58..60].copy_from_slice(&64u16.to_be_bytes());
    out[64..68].copy_from_slice(&1u32.to_be_bytes()); // PT_LOAD
    out[68..72].copy_from_slice(&7u32.to_be_bytes()); // PF_R | PF_W | PF_X
    out[72..80].copy_from_slice(&0x1000u64.to_be_bytes()); // p_offset
    out[80..88].copy_from_slice(&0x10000u64.to_be_bytes()); // p_vaddr
    out[88..96].copy_from_slice(&0x10000u64.to_be_bytes()); // p_paddr
    out[96..104].copy_from_slice(&filesz.to_be_bytes());
    out[104..112].copy_from_slice(&memsz.to_be_bytes());
    out[112..120].copy_from_slice(&0x1000u64.to_be_bytes());
    out.extend_from_slice(&seg);
    out
}

/// A tiny PS3 program: `sys_tty_write(0, message, len, &written)` then
/// `sys_process_exit(exit_code)`.
pub fn hello_elf(message: &[u8], exit_code: i32) -> Vec<u8> {
    assert!(message.len() <= 0x1000);
    let code = [
        li(3, 0),                       // channel 0 (stdout)
        lis(4, 0x0001),
        ori(4, 4, 0x1000),              // r4 = 0x11000 (message)
        li(5, message.len() as i16),    // len
        lis(6, 0x0001),
        ori(6, 6, 0x2000),              // r6 = 0x12000 (written count)
        li(11, 403),                    // SYS_TTY_WRITE
        SC,
        li(3, exit_code as i16),        // exit code
        li(11, 3),                      // SYS_PROCESS_EXIT
        SC,
        B_SELF,                         // never reached when exit works
    ];
    elf_from_code(&code, message, 0x2100)
}

/// Wrap the ELF's single PT_LOAD segment in a plaintext SELF v2 header.
pub fn wrap_plain_self(elf: &[u8]) -> Vec<u8> {
    assert!(elf.len() >= 64 + 56);
    let p_offset = u64::from_be_bytes(elf[72..80].try_into().unwrap()) as usize;
    let filesz = u64::from_be_bytes(elf[96..104].try_into().unwrap()) as usize;
    let phnum = u16::from_be_bytes(elf[56..58].try_into().unwrap()) as usize;
    assert_eq!(phnum, 1, "test SELF wrapper supports one program header");
    let data_off = 0x200usize;
    let mut out = vec![0u8; data_off + filesz];
    // SCE header
    out[0..4].copy_from_slice(&0x5343_4500u32.to_be_bytes());
    out[4..8].copy_from_slice(&2u32.to_be_bytes());
    out[8..10].copy_from_slice(&0x8000u16.to_be_bytes()); // fake/debug key: plaintext
    out[10..12].copy_from_slice(&1u16.to_be_bytes()); // SELF
    out[12..16].copy_from_slice(&0x200u32.to_be_bytes());
    out[16..24].copy_from_slice(&(data_off as u64).to_be_bytes());
    out[24..32].copy_from_slice(&(filesz as u64).to_be_bytes());
    // Extended header (absolute offsets)
    out[0x20..0x28].copy_from_slice(&3u64.to_be_bytes());
    out[0x28..0x30].copy_from_slice(&0x70u64.to_be_bytes());
    out[0x30..0x38].copy_from_slice(&0x80u64.to_be_bytes()); // elf_offset
    out[0x38..0x40].copy_from_slice(&0xc0u64.to_be_bytes()); // phdr_offset
    out[0x48..0x50].copy_from_slice(&0x100u64.to_be_bytes()); // segment_info_offset
    out[0x80..0xc0].copy_from_slice(&elf[0..64]);
    out[0xc0..0xf8].copy_from_slice(&elf[64..120]);
    // Segment info: offset, size, compression 1 (plain), unknown, encryption 0
    out[0x100..0x108].copy_from_slice(&(data_off as u64).to_be_bytes());
    out[0x108..0x110].copy_from_slice(&(filesz as u64).to_be_bytes());
    out[0x110..0x114].copy_from_slice(&1u32.to_be_bytes());
    out[0x118..0x120].copy_from_slice(&0u64.to_be_bytes());
    out[data_off..data_off + filesz].copy_from_slice(&elf[p_offset..p_offset + filesz]);
    out
}

// ----- Disc metadata fixture builders --------------------------------------

pub fn minimal_sfb() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b".SFB");
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    out
}

/// Sector 0 of the retail GTA IV PS3 disc image (BLUS30127 v01.01): count 2,
/// boundaries 0x69f, 0x521840, 0x54185f (last sector). Observed on the disc.
pub fn gta_iv_disc_sector0() -> Vec<u8> {
    let mut sec0 = vec![0u8; 2048];
    sec0[0..4].copy_from_slice(&2u32.to_be_bytes());
    sec0[12..16].copy_from_slice(&0x69fu32.to_be_bytes());
    sec0[16..20].copy_from_slice(&0x521840u32.to_be_bytes());
    sec0[20..24].copy_from_slice(&0x54185fu32.to_be_bytes());
    sec0
}

pub fn minimal_sfo() -> Vec<u8> {
    let entries: [(&str, u16, Vec<u8>); 4] = [
        ("TITLE", 0x0204, b"Test Program\0".to_vec()),
        ("TITLE_ID", 0x0204, b"TEST00001\0".to_vec()),
        ("VERSION", 0x0204, b"01.00\0".to_vec()),
        ("BOOTABLE", 0x0404, 1u32.to_le_bytes().to_vec()),
    ];
    let mut key_table = Vec::new();
    let mut data_table = Vec::new();
    let mut table = Vec::new();
    for (key, fmt, value) in &entries {
        let key_off = key_table.len() as u16;
        key_table.extend_from_slice(key.as_bytes());
        key_table.push(0);
        while data_table.len() % 4 != 0 {
            data_table.push(0);
        }
        let data_off = data_table.len() as u32;
        data_table.extend_from_slice(value);
        table.push((key_off, *fmt, value.len() as u32, data_off));
    }
    let count = entries.len() as u32;
    let key_start = 20 + 16 * count;
    let data_start = key_start + key_table.len() as u32;
    let mut out = Vec::new();
    out.extend_from_slice(b"\0PSF");
    out.extend_from_slice(&0x0000_0101u32.to_le_bytes());
    out.extend_from_slice(&key_start.to_le_bytes());
    out.extend_from_slice(&data_start.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    for (key_off, fmt, len, data_off) in table {
        let mut max_len = len;
        while max_len % 4 != 0 {
            max_len += 1;
        }
        out.extend_from_slice(&key_off.to_le_bytes());
        out.extend_from_slice(&fmt.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&max_len.to_le_bytes());
        out.extend_from_slice(&data_off.to_le_bytes());
    }
    out.extend_from_slice(&key_table);
    out.extend_from_slice(&data_table);
    out
}

// ----- Minimal ISO9660 image with a directory tree ---------------------------

const SECTOR: usize = 2048;

struct IsoDir {
    parent: usize,
    subdirs: Vec<(String, usize)>,
    files: Vec<(String, usize, Vec<u8>)>,
    lba: u32,
}

fn put_le32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}
fn put_be32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_be_bytes());
}

fn iso_record(name: &[u8], lba: u32, len: u32, flags: u8) -> Vec<u8> {
    let mut rec_len = 33 + name.len();
    if name.len() % 2 == 0 {
        rec_len += 1;
    }
    let mut r = vec![0u8; rec_len];
    r[0] = rec_len as u8;
    put_le32(&mut r, 2, lba);
    put_be32(&mut r, 6, lba);
    put_le32(&mut r, 10, len);
    put_be32(&mut r, 14, len);
    r[25] = flags;
    r[32] = name.len() as u8;
    r[33..33 + name.len()].copy_from_slice(name);
    r
}

/// Build an ISO9660 image containing `files` (paths with `/` separators).
pub fn build_iso(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut dirs: Vec<IsoDir> = vec![IsoDir {
        parent: 0,
        subdirs: Vec::new(),
        files: Vec::new(),
        lba: 0,
    }];
    for (path, data) in files {
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        assert!(!parts.is_empty());
        let mut cur = 0usize;
        for part in &parts[..parts.len() - 1] {
            let upper = part.to_ascii_uppercase();
            let next = dirs[cur].subdirs.iter().find(|(n, _)| *n == upper).map(|(_, i)| *i);
            cur = match next {
                Some(i) => i,
                None => {
                    let i = dirs.len();
                    dirs.push(IsoDir {
                        parent: cur,
                        subdirs: Vec::new(),
                        files: Vec::new(),
                        lba: 0,
                    });
                    dirs[cur].subdirs.push((upper, i));
                    i
                }
            };
        }
        let name = format!("{};1", parts[parts.len() - 1].to_ascii_uppercase());
        dirs[cur].files.push((name, 0, data.to_vec()));
    }
    let mut next_lba = 20u32;
    for d in dirs.iter_mut() {
        d.lba = next_lba;
        next_lba += 1;
    }
    for d in dirs.iter_mut() {
        for (_, lba, data) in d.files.iter_mut() {
            *lba = next_lba as usize;
            let sectors = data.len().div_ceil(SECTOR).max(1) as u32;
            next_lba += sectors;
        }
    }
    let mut img = vec![0u8; next_lba as usize * SECTOR];
    {
        let pvd = &mut img[16 * SECTOR..17 * SECTOR];
        pvd[0] = 1;
        pvd[1..6].copy_from_slice(b"CD001");
        pvd[6] = 1;
        let vol = b"TEST_DISC";
        pvd[40..40 + vol.len()].copy_from_slice(vol);
        for b in &mut pvd[40 + vol.len()..72] {
            *b = b' ';
        }
        let root = iso_record(&[0], dirs[0].lba, SECTOR as u32, 2);
        pvd[156..156 + root.len()].copy_from_slice(&root);
    }
    for (i, d) in dirs.iter().enumerate() {
        let mut recs = Vec::new();
        recs.extend_from_slice(&iso_record(&[0], d.lba, SECTOR as u32, 2));
        recs.extend_from_slice(&iso_record(
            &[1],
            dirs[d.parent].lba,
            SECTOR as u32,
            2,
        ));
        for (name, idx) in &d.subdirs {
            recs.extend_from_slice(&iso_record(
                name.as_bytes(),
                dirs[*idx].lba,
                SECTOR as u32,
                2,
            ));
        }
        for (name, lba, data) in &d.files {
            recs.extend_from_slice(&iso_record(name.as_bytes(), *lba as u32, data.len() as u32, 0));
        }
        assert!(recs.len() <= SECTOR, "directory {i} does not fit in one ISO sector");
        let start = d.lba as usize * SECTOR;
        img[start..start + recs.len()].copy_from_slice(&recs);
        for (_, lba, data) in &d.files {
            let start = *lba * SECTOR;
            img[start..start + data.len()].copy_from_slice(data);
        }
    }
    img
}

// ----- RAGE package (RPF2 / RPF3) archive builder ---------------------------

fn put_u32_order(b: &mut [u8], o: usize, v: u32, little_endian: bool) {
    if little_endian {
        b[o..o + 4].copy_from_slice(&v.to_le_bytes());
    } else {
        b[o..o + 4].copy_from_slice(&v.to_be_bytes());
    }
}

/// Placeholder name hash for the RPF3 test builder (not GTA's hash).
fn rpf_name_hash(name: &str) -> u32 {
    let mut h = 5381u32;
    for b in name.bytes() {
        h = h.wrapping_mul(33) ^ b as u32;
    }
    h
}

/// Build a plaintext, uncompressed RPF2/RPF3 archive with a directory tree
/// derived from the paths. RPF2 carries a name table; RPF3 carries synthetic
/// 32-bit name hashes.
fn build_rpf(magic: &[u8; 4], little_endian: bool, files: &[(&str, &[u8])]) -> Vec<u8> {
    struct Node {
        name: String,
        children: Vec<usize>,
        data: Option<Vec<u8>>,
    }
    let mut nodes: Vec<Node> = vec![Node {
        name: "root".into(),
        children: Vec::new(),
        data: None,
    }];
    for (path, bytes) in files {
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        assert!(!parts.is_empty());
        let mut cur = 0usize;
        for part in &parts[..parts.len() - 1] {
            let found = nodes[cur]
                .children
                .iter()
                .copied()
                .find(|&c| nodes[c].data.is_none() && nodes[c].name == *part);
            cur = match found {
                Some(c) => c,
                None => {
                    let i = nodes.len();
                    nodes.push(Node {
                        name: part.to_string(),
                        children: Vec::new(),
                        data: None,
                    });
                    nodes[cur].children.push(i);
                    i
                }
            };
        }
        let i = nodes.len();
        nodes.push(Node {
            name: parts[parts.len() - 1].to_string(),
            children: Vec::new(),
            data: Some(bytes.to_vec()),
        });
        nodes[cur].children.push(i);
    }

    // TOC order: root = 0; every directory's children are contiguous.
    let n = nodes.len();
    let mut order: Vec<usize> = vec![0];
    let mut ranges: Vec<(u32, u32)> = vec![(0, 0); n];
    let mut queue: Vec<usize> = vec![0];
    let mut qi = 0;
    while qi < queue.len() {
        let d = queue[qi];
        qi += 1;
        let start = order.len() as u32;
        for &c in &nodes[d].children {
            order.push(c);
            if nodes[c].data.is_none() {
                queue.push(c);
            }
        }
        ranges[d] = (start, nodes[d].children.len() as u32);
    }
    assert_eq!(order.len(), n);

    // Name table (RPF2 only).
    let mut names: Vec<u8> = Vec::new();
    let mut name_off: Vec<u32> = vec![0; n];
    for (new_idx, &node) in order.iter().enumerate() {
        name_off[new_idx] = names.len() as u32;
        names.extend_from_slice(nodes[node].name.as_bytes());
        names.push(0);
    }
    let entries_bytes = n * 16;
    let is_rpf2 = magic == b"RPF2";
    let toc_min = entries_bytes + if is_rpf2 { names.len() } else { 0 };
    let toc_size = toc_min.next_multiple_of(16).max(2048);
    let data_start = (0x800 + toc_size).next_multiple_of(0x800);

    // Data offsets: every file starts on a 0x800 boundary.
    let mut file_off: Vec<Option<u32>> = vec![None; n];
    let mut cursor = data_start;
    for (new_idx, &node) in order.iter().enumerate() {
        if let Some(d) = &nodes[node].data {
            file_off[new_idx] = Some(cursor as u32);
            cursor += d.len().next_multiple_of(0x800);
        }
    }
    let total = cursor.max(0x800 + toc_size);
    let mut out = vec![0u8; total];
    out[0..4].copy_from_slice(magic);
    put_u32_order(&mut out, 4, toc_size as u32, little_endian);
    put_u32_order(&mut out, 8, n as u32, little_endian);
    put_u32_order(&mut out, 12, 0, little_endian);
    put_u32_order(&mut out, 16, 0, little_endian);
    put_u32_order(&mut out, 20, 0, little_endian);
    for (new_idx, &node) in order.iter().enumerate() {
        let base = 0x800 + new_idx * 16;
        let d0 = if is_rpf2 {
            name_off[new_idx]
        } else {
            rpf_name_hash(&nodes[node].name)
        };
        let (d1, d2, d3);
        if let Some(data) = &nodes[node].data {
            let off = file_off[new_idx].unwrap();
            d1 = data.len() as u32;
            d2 = off;
            d3 = data.len() as u32; // uncompressed binary entry
            out[off as usize..off as usize + data.len()].copy_from_slice(data);
        } else {
            let (start, count) = ranges[node];
            d1 = 0; // directory flags
            d2 = 0x8000_0000 | start;
            d3 = count;
        }
        put_u32_order(&mut out, base, d0, little_endian);
        put_u32_order(&mut out, base + 4, d1, little_endian);
        put_u32_order(&mut out, base + 8, d2, little_endian);
        put_u32_order(&mut out, base + 12, d3, little_endian);
    }
    if is_rpf2 {
        out[0x800 + entries_bytes..0x800 + entries_bytes + names.len()].copy_from_slice(&names);
    }
    out
}

/// Plaintext big-endian RPF2 archive (GTA IV) with the given files.
pub fn rpf2_archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    build_rpf(b"RPF2", false, files)
}

/// Plaintext little-endian RPF2 archive (PC layout).
pub fn rpf2_archive_le(files: &[(&str, &[u8])]) -> Vec<u8> {
    build_rpf(b"RPF2", true, files)
}

/// Plaintext big-endian RPF3 archive (GTA IV audio) with hashed names.
pub fn rpf3_archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    build_rpf(b"RPF3", false, files)
}

/// Little-endian RPF2 archive whose table of contents is encrypted the way
/// retail GTA IV archives store it: header encryption tag `0xffffffff` and
/// the TOC block encrypted with the GTA IV RAGE cipher (16 chained
/// AES-256-ECB operations per 16-byte block, public GTA IV key).
pub fn rpf2_archive_le_encrypted_toc(tag: u32, files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = build_rpf(b"RPF2", true, files);
    let toc_size = u32::from_le_bytes(out[4..8].try_into().unwrap()) as usize;
    out[16..20].copy_from_slice(&tag.to_le_bytes());
    crate::crypto::rage_encrypt(
        &mut out[0x800..0x800 + toc_size],
        &crate::rpf::GTA_IV_RAGE_KEY,
    );
    out
}

/// Encrypt one 2048-byte sector in place the way a retail PS3 ISO stores it:
/// AES-128-CBC with `key` and IV = 12 zero bytes || big-endian sector number.
pub fn encrypt_disc_sector(key: &[u8; 16], sector: u64, block: &mut [u8]) {
    assert_eq!(block.len(), 2048);
    let mut iv = [0u8; 16];
    iv[12..16].copy_from_slice(&(sector as u32).to_be_bytes());
    crate::crypto::Aes128::new(key).encrypt_cbc(&iv, block);
}

/// Encrypt the whole sectors `[start, end)` of an image in place with the
/// disc-sector cipher.
pub fn encrypt_disc_range(image: &mut [u8], key: &[u8; 16], start: u64, end: u64) {
    for sector in start..end {
        let o = sector as usize * 2048;
        encrypt_disc_sector(key, sector, &mut image[o..o + 2048]);
    }
}

// ----- CgBinaryProgram shader blobs -----------------------------------------

fn put_be16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_be_bytes());
}

/// Wrap raw RSX microcode in a big-endian CgBinaryProgram blob.
pub fn cg_blob(
    profile: u32,
    instruction_count: u32,
    register_count: u32,
    output_from_h0: bool,
    ucode: &[u8],
) -> Vec<u8> {
    let ucode_offset = 64usize;
    let total = ucode_offset + ucode.len();
    let mut out = vec![0u8; total];
    put_be32(&mut out, 0, profile);
    put_be32(&mut out, 4, 1); // binaryFormatRevision
    put_be32(&mut out, 8, total as u32);
    put_be32(&mut out, 12, 0); // parameterCount
    put_be32(&mut out, 16, 32); // parameterArray
    put_be32(&mut out, 20, 32); // program
    put_be32(&mut out, 24, ucode.len() as u32);
    put_be32(&mut out, 28, ucode_offset as u32);
    put_be32(&mut out, 32, instruction_count);
    if profile == 7003 {
        put_be32(&mut out, 36, 0); // instructionSlot
        put_be32(&mut out, 40, register_count);
        put_be32(&mut out, 44, 0xffff); // attributeInputMask
        put_be32(&mut out, 48, 0x1); // attributeOutputMask
        put_be32(&mut out, 52, 0); // userClipMask
    } else {
        put_be32(&mut out, 36, 0xffff); // attributeInputMask
        put_be32(&mut out, 40, 0); // partialTexType
        put_be16(&mut out, 44, 0xffff); // texCoordsInputMask
        put_be16(&mut out, 46, 0); // texCoords2D
        put_be16(&mut out, 48, 0); // texCoordsCentroid
        out[50] = register_count as u8;
        out[51] = output_from_h0 as u8;
        out[52] = 0; // depthReplace
        out[53] = 0; // pixelKill
    }
    out[ucode_offset..].copy_from_slice(ucode);
    out
}

/// Encode four decoded fragment instruction words into 16 ucode bytes. The
/// four words are (dst, src0, src1, src2).
pub fn fp_instr(dst: u32, src0: u32, src1: u32, src2: u32) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&dst.rotate_left(16).to_be_bytes());
    out[4..8].copy_from_slice(&src0.rotate_left(16).to_be_bytes());
    out[8..12].copy_from_slice(&src1.rotate_left(16).to_be_bytes());
    out[12..16].copy_from_slice(&src2.rotate_left(16).to_be_bytes());
    out
}
