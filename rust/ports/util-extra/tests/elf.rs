//! ELF32 parsing tests over synthetic fixtures.
//!
//! libelf is not available on Windows, so the ELF reader cannot be diffed against
//! `src/util/elf-read.c` here. The fixtures are built independently below (heading,
//! program headers, section headers and data), and `MGBA_ELF_FIXTURE` can point at a
//! real ELF file to exercise the parser on external data.

use std::io::Cursor;

use util_extra::{Elf, ProgramHeader, SectionHeader};

struct SectionSpec {
    name: &'static str,
    sh_type: u32,
    sh_flags: u32,
    sh_addr: u32,
    sh_link: u32,
    sh_info: u32,
    sh_entsize: u32,
    data: Vec<u8>,
}

fn put_u16(bytes: &mut [u8], offset: usize, value: u16, little: bool) {
    let encoded = if little {
        value.to_le_bytes()
    } else {
        value.to_be_bytes()
    };
    bytes[offset..offset + 2].copy_from_slice(&encoded);
}

fn put_u32(bytes: &mut [u8], offset: usize, value: u32, little: bool) {
    let encoded = if little {
        value.to_le_bytes()
    } else {
        value.to_be_bytes()
    };
    bytes[offset..offset + 4].copy_from_slice(&encoded);
}

fn build_elf(
    little: bool,
    entry: u32,
    machine: u16,
    program_headers: &[[u32; 8]],
    sections: &[SectionSpec],
) -> Vec<u8> {
    let phnum = program_headers.len();
    let shnum = sections.len() + 2; // null section + user sections + .shstrtab
    let phoff = 52;
    let shoff = phoff + phnum * 32;
    let data_start = shoff + shnum * 40;

    let mut names = vec![0u8];
    let mut name_offsets = Vec::new();
    for section in sections {
        name_offsets.push(names.len() as u32);
        names.extend_from_slice(section.name.as_bytes());
        names.push(0);
    }
    let shstrtab_name = names.len() as u32;
    names.extend_from_slice(b".shstrtab\0");

    let mut offsets = Vec::new();
    let mut cursor = data_start;
    for section in sections {
        offsets.push(cursor as u32);
        cursor += section.data.len();
    }
    let shstrtab_offset = cursor as u32;
    cursor += names.len();

    let mut bytes = vec![0u8; cursor];
    bytes[..4].copy_from_slice(b"\x7FELF");
    bytes[4] = 1; // ELFCLASS32
    bytes[5] = if little { 1 } else { 2 };
    bytes[6] = 1; // EV_CURRENT

    put_u16(&mut bytes, 16, 2, little); // ET_EXEC
    put_u16(&mut bytes, 18, machine, little);
    put_u32(&mut bytes, 20, 1, little);
    put_u32(&mut bytes, 24, entry, little);
    put_u32(&mut bytes, 28, phoff as u32, little);
    put_u32(&mut bytes, 32, shoff as u32, little);
    put_u32(&mut bytes, 36, 0, little);
    put_u16(&mut bytes, 40, 52, little);
    put_u16(&mut bytes, 42, 32, little);
    put_u16(&mut bytes, 44, phnum as u16, little);
    put_u16(&mut bytes, 46, 40, little);
    put_u16(&mut bytes, 48, shnum as u16, little);
    put_u16(&mut bytes, 50, (shnum - 1) as u16, little);

    let mut offset = phoff;
    for header in program_headers {
        for (index, value) in header.iter().enumerate() {
            put_u32(&mut bytes, offset + index * 4, *value, little);
        }
        offset += 32;
    }

    // Section 0 is the null section and already zeroed.
    for (index, section) in sections.iter().enumerate() {
        let offset = shoff + (index + 1) * 40;
        put_u32(&mut bytes, offset, name_offsets[index], little);
        put_u32(&mut bytes, offset + 4, section.sh_type, little);
        put_u32(&mut bytes, offset + 8, section.sh_flags, little);
        put_u32(&mut bytes, offset + 12, section.sh_addr, little);
        put_u32(&mut bytes, offset + 16, offsets[index], little);
        put_u32(&mut bytes, offset + 20, section.data.len() as u32, little);
        put_u32(&mut bytes, offset + 24, section.sh_link, little);
        put_u32(&mut bytes, offset + 28, section.sh_info, little);
        put_u32(&mut bytes, offset + 32, 4, little);
        put_u32(&mut bytes, offset + 36, section.sh_entsize, little);
    }

    let offset = shoff + (sections.len() + 1) * 40;
    put_u32(&mut bytes, offset, shstrtab_name, little);
    put_u32(&mut bytes, offset + 4, 3, little); // SHT_STRTAB
    put_u32(&mut bytes, offset + 16, shstrtab_offset, little);
    put_u32(&mut bytes, offset + 20, names.len() as u32, little);
    put_u32(&mut bytes, offset + 32, 1, little);

    for (index, section) in sections.iter().enumerate() {
        let start = offsets[index] as usize;
        bytes[start..start + section.data.len()].copy_from_slice(&section.data);
    }
    bytes[shstrtab_offset as usize..].copy_from_slice(&names);
    bytes
}

fn symbol(name: u32, value: u32, size: u32, info: u8, shndx: u16) -> Vec<u8> {
    let mut bytes = vec![0u8; 16];
    put_u32(&mut bytes, 0, name, true);
    put_u32(&mut bytes, 4, value, true);
    put_u32(&mut bytes, 8, size, true);
    bytes[12] = info;
    put_u16(&mut bytes, 14, shndx, true);
    bytes
}

fn fixture(little: bool) -> Vec<u8> {
    let mut symtab = Vec::new();
    symtab.extend_from_slice(&symbol(0, 0, 0, 0, 0));
    symtab.extend_from_slice(&symbol(1, 0x0800_0000, 4, 0x12, 1)); // main, global func
    symtab.extend_from_slice(&symbol(6, 0x0800_0000, 4, 0x12, 1)); // foo
    let sections = [
        SectionSpec {
            name: ".text",
            sh_type: 1,
            sh_flags: 6,
            sh_addr: 0x0800_0000,
            sh_link: 0,
            sh_info: 0,
            sh_entsize: 0,
            data: vec![0xAA, 0xBB, 0xCC, 0xDD],
        },
        SectionSpec {
            name: ".strtab",
            sh_type: 3,
            sh_flags: 0,
            sh_addr: 0,
            sh_link: 0,
            sh_info: 0,
            sh_entsize: 0,
            data: b"\0main\0foo\0".to_vec(),
        },
        SectionSpec {
            name: ".symtab",
            sh_type: 2,
            sh_flags: 0,
            sh_addr: 0,
            sh_link: 2,
            sh_info: 1,
            sh_entsize: 16,
            data: symtab,
        },
    ];
    let program_headers = [
        [1, 0x100, 0x0800_0000, 0x0800_0000, 0x100, 0x100, 5, 4],
        [1, 0x400, 0x0200_0000, 0x0200_0000, 0x40, 0x40, 6, 4],
    ];
    build_elf(little, 0x0800_0000, 0x28, &program_headers, &sections)
}

#[test]
fn parses_little_endian_fixture() {
    let bytes = fixture(true);
    let elf = Elf::from_bytes(bytes.clone()).expect("valid ELF");
    assert_eq!(elf.bytes(), bytes.as_slice());
    assert_eq!(elf.machine(), 0x28);
    assert_eq!(elf.entry(), 0x0800_0000);

    assert_eq!(
        elf.program_headers(),
        &[
            ProgramHeader {
                p_type: 1,
                p_offset: 0x100,
                p_vaddr: 0x0800_0000,
                p_paddr: 0x0800_0000,
                p_filesz: 0x100,
                p_memsz: 0x100,
                p_flags: 5,
                p_align: 4,
            },
            ProgramHeader {
                p_type: 1,
                p_offset: 0x400,
                p_vaddr: 0x0200_0000,
                p_paddr: 0x0200_0000,
                p_filesz: 0x40,
                p_memsz: 0x40,
                p_flags: 6,
                p_align: 4,
            },
        ]
    );

    assert_eq!(elf.section_headers().len(), 5);
    assert_eq!(elf.section_header(0), Some(&SectionHeader::default()));
    let text = elf.section_header(1).unwrap();
    assert_eq!(text.sh_type, 1);
    assert_eq!(text.sh_flags, 6);
    assert_eq!(text.sh_addr, 0x0800_0000);
    assert_eq!(text.sh_size, 4);
    let symtab = elf.section_header(3).unwrap();
    assert_eq!(symtab.sh_type, 2);
    assert_eq!(symtab.sh_link, 2);
    assert_eq!(symtab.sh_info, 1);
    assert_eq!(symtab.sh_entsize, 16);
    assert_eq!(symtab.sh_size, 48);
    assert_eq!(elf.section_header(5), None);

    assert_eq!(elf.find_section(".text"), 1);
    assert_eq!(elf.find_section(".strtab"), 2);
    assert_eq!(elf.find_section(".symtab"), 3);
    assert_eq!(elf.find_section(".shstrtab"), 4);
    assert_eq!(elf.find_section(".missing"), 0);

    assert_eq!(elf.get_string(2, 1), Some(b"main".as_slice()));
    assert_eq!(elf.get_string(2, 6), Some(b"foo".as_slice()));
    assert_eq!(elf.get_string(1, 0), None, "not a string table");
    assert_eq!(elf.get_string(2, 999), None, "offset past the table");
    assert_eq!(elf.get_string(99, 0), None, "missing section");

    let mut cursor = Cursor::new(bytes);
    let from_reader = Elf::open(&mut cursor).expect("read").expect("ELF");
    assert_eq!(from_reader.machine(), 0x28);
}

#[test]
fn parses_big_endian_fixture() {
    let bytes = fixture(false);
    let elf = Elf::from_bytes(bytes).expect("valid ELF");
    assert_eq!(elf.machine(), 0x28);
    assert_eq!(elf.entry(), 0x0800_0000);
    assert_eq!(elf.program_headers()[1].p_offset, 0x400);
    assert_eq!(elf.section_header(1).unwrap().sh_addr, 0x0800_0000);
    assert_eq!(elf.find_section(".symtab"), 3);
    assert_eq!(elf.get_string(2, 6), Some(b"foo".as_slice()));
}

#[test]
fn rejects_non_elf_and_bad_ident() {
    assert!(Elf::from_bytes(Vec::new()).is_none());
    assert!(Elf::from_bytes(b"not an elf file at all".to_vec()).is_none());
    let mut bad_class = fixture(true);
    bad_class[4] = 9;
    assert!(Elf::from_bytes(bad_class).is_none());
    let mut bad_endian = fixture(true);
    bad_endian[5] = 9;
    assert!(Elf::from_bytes(bad_endian).is_none());
    assert!(Elf::from_bytes(b"\x7FELF".to_vec()).is_none());
}

#[test]
fn opens_elf64_without_32_bit_headers() {
    let mut bytes = vec![0u8; 64];
    bytes[..4].copy_from_slice(b"\x7FELF");
    bytes[4] = 2; // ELFCLASS64
    bytes[5] = 1;
    bytes[6] = 1;
    let elf = Elf::from_bytes(bytes.clone()).expect("libelf accepts ELF64");
    assert_eq!(elf.bytes(), bytes.as_slice());
    assert_eq!(elf.machine(), 0);
    assert_eq!(elf.entry(), 0);
    assert!(elf.program_headers().is_empty());
    assert!(elf.section_headers().is_empty());
    assert_eq!(elf.find_section(".text"), 0);
}

#[test]
fn no_program_headers_or_sections() {
    let bytes = build_elf(true, 0x1234, 0x03, &[], &[]);
    let elf = Elf::from_bytes(bytes).unwrap();
    assert_eq!(elf.machine(), 0x03);
    assert_eq!(elf.entry(), 0x1234);
    assert!(elf.program_headers().is_empty());
    // The builder always emits the null section and `.shstrtab`.
    assert_eq!(elf.section_headers().len(), 2);
    assert_eq!(elf.find_section(".shstrtab"), 1);
}

#[test]
fn real_fixture_from_environment() {
    let Some(path) = std::env::var_os("MGBA_ELF_FIXTURE") else {
        return;
    };
    let bytes = std::fs::read(path).expect("read MGBA_ELF_FIXTURE");
    let elf = Elf::from_bytes(bytes.clone()).expect("MGBA_ELF_FIXTURE is an ELF file");
    assert_eq!(elf.bytes(), bytes.as_slice());
}
