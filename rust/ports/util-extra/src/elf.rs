//! ELF32 reading, ported from `src/util/elf-read.c`.
//!
//! The C unit uses libelf, which parses either endianness and converts fixed-width
//! fields to the host. This port does the same for ELF32, keeps the raw bytes for
//! [`Elf::bytes`], and reproduces the libelf accessors the C callers use. ELF64 files
//! still open (libelf reports them as ELF) but, as with `elf32_getehdr`, the 32-bit
//! accessors report zero/empty.

use std::io::{self, Read};

const ELFCLASS32: u8 = 1;
const ELFDATA2LSB: u8 = 1;
const ELFDATA2MSB: u8 = 2;

const SHT_STRTAB: u32 = 3;

/// `Elf32_Phdr`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProgramHeader {
    pub p_type: u32,
    pub p_offset: u32,
    pub p_vaddr: u32,
    pub p_paddr: u32,
    pub p_filesz: u32,
    pub p_memsz: u32,
    pub p_flags: u32,
    pub p_align: u32,
}

/// `Elf32_Shdr`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SectionHeader {
    pub sh_name: u32,
    pub sh_type: u32,
    pub sh_flags: u32,
    pub sh_addr: u32,
    pub sh_offset: u32,
    pub sh_size: u32,
    pub sh_link: u32,
    pub sh_info: u32,
    pub sh_addralign: u32,
    pub sh_entsize: u32,
}

#[derive(Clone, Copy, Debug)]
struct Ehdr {
    machine: u16,
    entry: u32,
    phoff: u32,
    phentsize: u16,
    phnum: u16,
    shoff: u32,
    shentsize: u16,
    shnum: u16,
    shstrndx: u16,
}

/// An opened ELF file (`struct ELF`).
#[derive(Clone, Debug)]
pub struct Elf {
    data: Vec<u8>,
    little_endian: bool,
    header: Option<Ehdr>,
    program_headers: Vec<ProgramHeader>,
    section_headers: Vec<SectionHeader>,
}

impl Elf {
    /// Reads a whole stream and parses it, like `ELFOpen` over a mapped `VFile`.
    pub fn open(mut reader: impl Read) -> io::Result<Option<Self>> {
        let mut data = Vec::new();
        reader.read_to_end(&mut data)?;
        Ok(Self::from_bytes(data))
    }

    /// Parses owned file bytes. Returns `None` when the data is not an ELF file, like
    /// `elf_kind(e) != ELF_K_ELF`.
    pub fn from_bytes(data: Vec<u8>) -> Option<Self> {
        if data.len() < 16 || &data[..4] != b"\x7FELF" {
            return None;
        }
        let class = data[4];
        if class != ELFCLASS32 && class != 2 {
            return None;
        }
        let little_endian = match data[5] {
            ELFDATA2LSB => true,
            ELFDATA2MSB => false,
            _ => return None,
        };

        let mut elf = Self {
            data,
            little_endian,
            header: None,
            program_headers: Vec::new(),
            section_headers: Vec::new(),
        };
        if class != ELFCLASS32 {
            // `elf32_getehdr` would return NULL; keep the file for `ELFBytes`.
            return Some(elf);
        }
        if elf.data.len() < 52 {
            return Some(elf);
        }

        let header = Ehdr {
            machine: elf.u16_at(18)?,
            entry: elf.u32_at(24)?,
            phoff: elf.u32_at(28)?,
            phentsize: elf.u16_at(42)?,
            phnum: elf.u16_at(44)?,
            shoff: elf.u32_at(32)?,
            shentsize: elf.u16_at(46)?,
            shnum: elf.u16_at(48)?,
            shstrndx: elf.u16_at(50)?,
        };
        elf.header = Some(header);
        elf.parse_program_headers();
        elf.parse_section_headers();
        Some(elf)
    }

    /// The originally mapped bytes (`ELFBytes`).
    pub fn bytes(&self) -> &[u8] {
        &self.data
    }

    /// `e_machine`, or 0 when there is no ELF32 header.
    pub fn machine(&self) -> u16 {
        self.header.map_or(0, |header| header.machine)
    }

    /// `e_entry`, or 0 when there is no ELF32 header.
    pub fn entry(&self) -> u32 {
        self.header.map_or(0, |header| header.entry)
    }

    /// Program headers, empty when the file has none (`ELFGetProgramHeaders`).
    pub fn program_headers(&self) -> &[ProgramHeader] {
        &self.program_headers
    }

    /// All section headers, starting at index 0 (`ELFGetSectionHeaders`).
    pub fn section_headers(&self) -> &[SectionHeader] {
        &self.section_headers
    }

    /// One section header by index (`ELFGetSectionHeader`).
    pub fn section_header(&self, index: usize) -> Option<&SectionHeader> {
        self.section_headers.get(index)
    }

    /// Finds a section by name, returning its index or 0 (`ELFFindSection`).
    ///
    /// As in C, `.shstrtab` returns `e_shstrndx` directly without validating it.
    pub fn find_section(&self, name: &str) -> usize {
        let Some(header) = self.header else {
            return 0;
        };
        if name == ".shstrtab" {
            return header.shstrndx as usize;
        }
        for (index, section) in self.section_headers.iter().enumerate() {
            if let Some(section_name) = self.section_string(section.sh_name)
                && section_name == name.as_bytes()
            {
                return index;
            }
        }
        0
    }

    /// A string from a string-table section (`ELFGetString`).
    ///
    /// Returns `None` for a missing section, a section that is not `SHT_STRTAB`, an
    /// out-of-range offset, or a string table outside the file.
    pub fn get_string(&self, section: usize, string: usize) -> Option<&[u8]> {
        let header = self.section_headers.get(section)?;
        if header.sh_type != SHT_STRTAB {
            return None;
        }
        if string >= header.sh_size as usize {
            return None;
        }
        let start = (header.sh_offset as usize).checked_add(string)?;
        let end = (header.sh_offset as usize).checked_add(header.sh_size as usize)?;
        if end > self.data.len() {
            return None;
        }
        let tail = &self.data[start..end];
        let end = tail
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(tail.len());
        Some(&tail[..end])
    }

    fn section_string(&self, offset: u32) -> Option<&[u8]> {
        let header = self.header?;
        self.get_string(header.shstrndx as usize, offset as usize)
    }

    fn parse_program_headers(&mut self) {
        let Some(header) = self.header else {
            return;
        };
        if header.phnum == 0 || header.phentsize < 32 {
            return;
        }
        let count = header.phnum as usize;
        let stride = header.phentsize as usize;
        let mut offset = header.phoff as usize;
        for _ in 0..count {
            let Some(end) = offset.checked_add(32) else {
                break;
            };
            if end > self.data.len() {
                break;
            }
            self.program_headers.push(ProgramHeader {
                p_type: self.u32_at(offset).unwrap_or(0),
                p_offset: self.u32_at(offset + 4).unwrap_or(0),
                p_vaddr: self.u32_at(offset + 8).unwrap_or(0),
                p_paddr: self.u32_at(offset + 12).unwrap_or(0),
                p_filesz: self.u32_at(offset + 16).unwrap_or(0),
                p_memsz: self.u32_at(offset + 20).unwrap_or(0),
                p_flags: self.u32_at(offset + 24).unwrap_or(0),
                p_align: self.u32_at(offset + 28).unwrap_or(0),
            });
            offset += stride;
        }
    }

    fn parse_section_headers(&mut self) {
        let Some(mut header) = self.header else {
            return;
        };
        if header.shoff == 0 || header.shentsize < 40 {
            return;
        }
        let stride = header.shentsize as usize;
        let table = header.shoff as usize;

        // ELF extended numbering: a zero count means section 0's `sh_size` is the count.
        // libelf resolves that when iterating section headers, which is what the C code
        // walks. `e_shstrndx` stays as stored, as the C code passes it to `elf_strptr`.
        if header.shnum == 0 && table + 20 <= self.data.len() {
            header.shnum = self.u32_at(table + 20).unwrap_or(0) as u16;
        }
        let mut offset = table;
        for _ in 0..header.shnum as usize {
            let Some(end) = offset.checked_add(40) else {
                break;
            };
            if end > self.data.len() {
                break;
            }
            self.section_headers.push(SectionHeader {
                sh_name: self.u32_at(offset).unwrap_or(0),
                sh_type: self.u32_at(offset + 4).unwrap_or(0),
                sh_flags: self.u32_at(offset + 8).unwrap_or(0),
                sh_addr: self.u32_at(offset + 12).unwrap_or(0),
                sh_offset: self.u32_at(offset + 16).unwrap_or(0),
                sh_size: self.u32_at(offset + 20).unwrap_or(0),
                sh_link: self.u32_at(offset + 24).unwrap_or(0),
                sh_info: self.u32_at(offset + 28).unwrap_or(0),
                sh_addralign: self.u32_at(offset + 32).unwrap_or(0),
                sh_entsize: self.u32_at(offset + 36).unwrap_or(0),
            });
            offset += stride;
        }
    }

    fn u16_at(&self, offset: usize) -> Option<u16> {
        let bytes: [u8; 2] = self.data.get(offset..offset + 2)?.try_into().ok()?;
        Some(if self.little_endian {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    }

    fn u32_at(&self, offset: usize) -> Option<u32> {
        let bytes: [u8; 4] = self.data.get(offset..offset + 4)?.try_into().ok()?;
        Some(if self.little_endian {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        })
    }
}
