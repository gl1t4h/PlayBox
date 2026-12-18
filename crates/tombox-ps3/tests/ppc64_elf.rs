//! Integration test: run the hand-built ELF64 PPC64 test program on the Cell
//! PPE interpreter.

use tombox_ps3::{ElfFile, Error, Ppc64};

const TEST_ELF: &[u8] = include_bytes!("fixtures/ppc64-sum.elf");

#[test]
fn test_elf_parses_as_ppc64_big_endian() {
    let elf = ElfFile::parse(TEST_ELF).unwrap();
    assert_eq!(elf.header.e_machine, 21);
    assert_eq!(elf.header.e_type, 2);
    assert_eq!(elf.header.e_entry, 0x10000);
    assert_eq!(elf.phdrs.len(), 1);
    assert_eq!(elf.phdrs[0].p_type, 1);
    assert_eq!(elf.phdrs[0].p_vaddr, 0x10000);
    assert_eq!(elf.phdrs[0].p_filesz, 0x44);
    assert_eq!(elf.phdrs[0].p_memsz, 0x200);
}

#[test]
fn runs_small_ppc64_test_elf() {
    let mut cpu = Ppc64::load_elf(TEST_ELF).unwrap();
    assert_eq!(cpu.pc, 0x10000);
    assert_eq!(cpu.gpr[1], 0x7ffe_fff0); // STACK_TOP - 16

    let steps = cpu.run(200).unwrap();
    assert_eq!(steps, 200);
    assert_eq!(cpu.gpr[3], 55);
    assert_eq!(cpu.gpr[4], 11);
    assert_eq!(cpu.gpr[5], 11);
    assert_eq!(cpu.gpr[6], 0x10100);
    assert_eq!(cpu.gpr[7], 7);
    assert_eq!(cpu.lr, 0x10030);
    assert_eq!(cpu.memory.read_u64(0x10100).unwrap(), 55);
    assert_eq!(cpu.memory.read_u64(0x10108).unwrap(), 7);
    assert_eq!(cpu.pc, 0x10034); // b . loop
}

#[test]
fn rejects_et_dyn_prx() {
    let mut data = TEST_ELF.to_vec();
    data[16..18].copy_from_slice(&3u16.to_be_bytes()); // ET_DYN
    let err = Ppc64::load_elf(&data).unwrap_err();
    assert!(matches!(err, Error::Unsupported(_)), "{err}");
    assert!(err.to_string().contains("ET_DYN"), "{err}");
}

#[test]
fn rejects_truncated_elf() {
    let err = Ppc64::load_elf(&TEST_ELF[..100]).unwrap_err();
    assert!(matches!(err, Error::Format(_)), "{err}");
}
