//! Port of `src/debugger/symbols.c`.
//!
//! Symbol storage keeps the forward name table and reverse address table as
//! two hash maps. The C implementation's reverse table is keyed by the raw
//! `struct mDebuggerSymbol` bytes, i.e. by `(value, segment)`; a later symbol
//! with the same address replaces the previous name, while adding a name with a
//! new address intentionally leaves the old reverse entry in place.
//!
//! Names are byte strings, matching the C `char*` API.

use std::collections::HashMap;

/// A debugger symbol table.
#[derive(Clone, Debug, Default)]
pub struct SymbolTable {
    names: HashMap<Vec<u8>, (i32, i32)>,
    reverse: HashMap<(i32, i32), Vec<u8>>,
}

impl SymbolTable {
    /// Creates an empty table.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// C `mDebuggerSymbolLookup`.
    #[must_use]
    pub fn lookup(&self, name: &str) -> Option<(i32, i32)> {
        self.lookup_bytes(name.as_bytes())
    }

    /// C `mDebuggerSymbolLookup` for a byte identifier.
    #[must_use]
    pub fn lookup_bytes(&self, name: &[u8]) -> Option<(i32, i32)> {
        self.names.get(name).copied()
    }

    /// C `mDebuggerSymbolReverseLookup`.
    #[must_use]
    pub fn reverse_lookup(&self, value: i32, segment: i32) -> Option<&[u8]> {
        self.reverse.get(&(value, segment)).map(Vec::as_slice)
    }

    /// C `mDebuggerSymbolReverseLookup` when the name is valid UTF-8.
    #[must_use]
    pub fn reverse_lookup_str(&self, value: i32, segment: i32) -> Option<&str> {
        self.reverse_lookup(value, segment)
            .and_then(|name| std::str::from_utf8(name).ok())
    }

    /// C `mDebuggerSymbolAdd`.
    ///
    /// Re-adding a name updates the forward mapping and inserts the new reverse
    /// mapping. As in the C original, a previous reverse mapping for a
    /// different address is not removed.
    pub fn add(&mut self, name: &str, value: i32, segment: i32) {
        self.add_bytes(name.as_bytes(), value, segment);
    }

    /// C `mDebuggerSymbolAdd` for a byte name.
    pub fn add_bytes(&mut self, name: &[u8], value: i32, segment: i32) {
        self.names.insert(name.to_vec(), (value, segment));
        self.reverse.insert((value, segment), name.to_vec());
    }

    /// C `mDebuggerSymbolRemove`.
    pub fn remove(&mut self, name: &str) {
        self.remove_bytes(name.as_bytes());
    }

    /// C `mDebuggerSymbolRemove` for a byte name.
    pub fn remove_bytes(&mut self, name: &[u8]) {
        if let Some(address) = self.names.remove(name) {
            self.reverse.remove(&address);
        }
    }

    /// Number of symbol names.
    #[must_use]
    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// Whether the table holds no symbols.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// C `mDebuggerLoadARMIPSSymbols`.
    ///
    /// Reads the text format emitted by ARMIPS: eight hexadecimal address
    /// digits, optional whitespace, a name, and an optional `,size` suffix.
    /// Lines longer than the C loader's 511-byte buffer are split exactly the
    /// way `VFileReadline` splits them.
    pub fn load_armips_symbols(&mut self, data: &[u8]) {
        let mut position = 0usize;
        while position < data.len() {
            let start = position;
            let mut end = position;
            while end < data.len() && end - start < 511 {
                let byte = data[end];
                end += 1;
                if byte == b'\n' {
                    break;
                }
            }
            if end == start {
                break;
            }
            if let Some((address, name)) = parse_armips_line(&data[start..end]) {
                self.add_bytes(&name, address as i32, -1);
            }
            position = end;
        }
    }
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | 0x0B | 0x0C)
}

fn parse_armips_line(chunk: &[u8]) -> Option<(u32, Vec<u8>)> {
    if chunk.len() < 8 {
        return None;
    }
    let mut line = chunk.to_vec();
    let raw_len = chunk.len();
    if line.last() == Some(&b'\n')
        && let Some(last) = line.last_mut()
    {
        *last = 0;
    }

    let mut address = 0u32;
    for &byte in &line[..8] {
        address = (address << 4) | u32::from(hex_digit(byte)?);
    }

    let mut bytes_read = raw_len.checked_sub(8)?;
    let mut index = 8usize;
    while bytes_read > 0 {
        let byte = line.get(index).copied().unwrap_or(0);
        if byte == 0 || !is_space(byte) {
            break;
        }
        bytes_read -= 1;
        index += 1;
    }
    if bytes_read == 0 {
        return None;
    }
    if line.get(index).copied().unwrap_or(0) == b'.' {
        return None;
    }

    let mut end = index;
    while end < line.len() {
        let byte = line[end];
        if byte == 0 || byte == b',' {
            break;
        }
        end += 1;
    }
    Some((address, line[index..end].to_vec()))
}
