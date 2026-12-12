//! Text codecs, ported from `src/util/text-codec.c` plus the string conversions the C
//! util layer exposes alongside it.
//!
//! The TBL codec is a byte trie: each input sequence maps to a short output word, and
//! [`TextCodecIterator::advance`] consumes one byte at a time, emitting a word whenever
//! the trie reaches a leaf. Ambiguous prefixes (a word that is also the start of a longer
//! word) are resolved by preferring the longer word, exactly as the C recursion does.

mod gbk;
pub mod unicode;

pub use gbk::gbk_to_utf8;

use std::collections::HashMap;
use std::fmt;
use std::io::{self, Read};

/// A node in the encoder/decoder trie (`struct TextCodecNode`).
#[derive(Default)]
struct Node {
    /// `None` and an empty leaf behave the same in the C code (`leafLength == 0`).
    leaf: Option<Vec<u8>>,
    children: HashMap<u8, usize>,
}

impl Node {
    fn leaf_length(&self) -> usize {
        self.leaf.as_ref().map_or(0, Vec::len)
    }
}

/// A loaded TBL codec (`struct TextCodec`).
pub struct TextCodec {
    nodes: Vec<Node>,
    forward_root: usize,
    reverse_root: Option<usize>,
}

/// Failure to load a TBL file.
#[derive(Debug)]
pub enum TextCodecError {
    /// The reader failed while reading a line.
    Io(io::Error),
    /// A line was not valid TBL syntax.
    Malformed,
}

impl fmt::Display for TextCodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "I/O error while reading TBL: {error}"),
            Self::Malformed => f.write_str("malformed TBL line"),
        }
    }
}

impl std::error::Error for TextCodecError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Malformed => None,
        }
    }
}

impl From<io::Error> for TextCodecError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl TextCodec {
    /// Loads a TBL file (`TextCodecLoadTBL`).
    ///
    /// `create_reverse` additionally builds the encoder trie. The C reader treats a
    /// read error as EOF; here I/O errors are reported.
    pub fn load_tbl(mut reader: impl Read, create_reverse: bool) -> Result<Self, TextCodecError> {
        let mut codec = Self {
            nodes: vec![Node::default()],
            forward_root: 0,
            reverse_root: None,
        };
        if create_reverse {
            codec.reverse_root = Some(codec.add_node());
        }

        // `VFileReadline` caps a line at `sizeof(lineBuffer) - 1` bytes and NUL
        // terminates it in place. The buffer persists across lines, so the bytes past
        // the terminator keep their previous values; malformed lines can observe them.
        let mut line = [0u8; 128];
        loop {
            let mut length = read_line(&mut reader, &mut line)?;
            if length == 0 {
                break;
            }
            if line[length - 1] == b'\n' || line[length - 1] == b'\r' {
                length -= 1;
            }
            if length == 0 {
                continue;
            }
            if line[length - 1] == b'\r' {
                length -= 1;
            }
            if length == 0 {
                continue;
            }

            let mut word = [0u8; 5];
            let mut i = 0;
            while i < word.len() - 1 && i < length {
                match hex8(&line, i * 2) {
                    Some(value) => word[i] = value,
                    None => break,
                }
                i += 1;
            }

            if i == 0 {
                let output = match line[0] {
                    b'*' => b'\n',
                    b'\\' => 0x1E,
                    b'/' => 0x1F,
                    _ => return Err(TextCodecError::Malformed),
                };
                let start = if line[1] == b'=' { 2 } else { 1 };
                for j in 0..word.len() - 1 {
                    match hex8(&line, start + j * 2) {
                        Some(value) => word[j] = value,
                        None => break,
                    }
                    i = j + 1;
                }
                if i == 0 {
                    return Err(TextCodecError::Malformed);
                }
                codec.insert_leaf(codec.forward_root, &word[..i], &[output]);
                if let Some(root) = codec.reverse_root {
                    codec.insert_leaf(root, &[output], &word[..i]);
                }
            } else {
                if line[i * 2] != b'=' {
                    return Err(TextCodecError::Malformed);
                }
                let offset = i * 2 + 1;
                if offset > length {
                    return Err(TextCodecError::Malformed);
                }
                let output = &line[offset..length];
                codec.insert_leaf(codec.forward_root, &word[..i], output);
                if let Some(root) = codec.reverse_root {
                    codec.insert_leaf(root, output, &word[..i]);
                }
            }
        }
        Ok(codec)
    }

    /// Loads a TBL file from a byte slice.
    pub fn from_tbl_bytes(bytes: &[u8], create_reverse: bool) -> Result<Self, TextCodecError> {
        Self::load_tbl(bytes, create_reverse)
    }

    fn add_node(&mut self) -> usize {
        let index = self.nodes.len();
        self.nodes.push(Node::default());
        index
    }

    fn insert_leaf(&mut self, mut node: usize, word: &[u8], output: &[u8]) {
        for &byte in word {
            let next = match self.nodes[node].children.get(&byte) {
                Some(&next) => next,
                None => {
                    let next = self.add_node();
                    self.nodes[node].children.insert(byte, next);
                    next
                }
            };
            node = next;
        }
        self.nodes[node].leaf = Some(output.to_vec());
    }

    /// Starts decoding (`TextCodecStartDecode`).
    pub fn start_decode(&self) -> TextCodecIterator<'_> {
        TextCodecIterator {
            codec: self,
            root: self.forward_root,
            current: self.forward_root,
        }
    }

    /// Starts encoding (`TextCodecStartEncode`), or `None` when the reverse trie was not
    /// built. The C code would dereference a null root in that case.
    pub fn start_encode(&self) -> Option<TextCodecIterator<'_>> {
        let root = self.reverse_root?;
        Some(TextCodecIterator {
            codec: self,
            root,
            current: root,
        })
    }

    /// Decodes all of `input`, emitting each completed word.
    pub fn decode(&self, input: &[u8]) -> Vec<u8> {
        self.run(input, false)
    }

    /// Encodes all of `input`; empty when no reverse trie exists.
    pub fn encode(&self, input: &[u8]) -> Vec<u8> {
        self.run(input, true)
    }

    fn run(&self, input: &[u8], encode: bool) -> Vec<u8> {
        let iterator = if encode {
            self.start_encode()
        } else {
            Some(self.start_decode())
        };
        let Some(mut iterator) = iterator else {
            return Vec::new();
        };
        // A TBL line is at most 127 bytes, so no word (forward or reverse) is longer
        // than this buffer.
        let mut output = Vec::with_capacity(input.len());
        let mut buffer = [0u8; 128];
        for &byte in input {
            let length = iterator.advance(byte, &mut buffer);
            if length > 0 {
                output.extend_from_slice(&buffer[..(length as usize).min(buffer.len())]);
            }
        }
        let length = iterator.finish(&mut buffer);
        if length > 0 {
            output.extend_from_slice(&buffer[..(length as usize).min(buffer.len())]);
        }
        output
    }
}

/// A decode/encode cursor (`struct TextCodecIterator`).
pub struct TextCodecIterator<'a> {
    codec: &'a TextCodec,
    root: usize,
    current: usize,
}

impl TextCodecIterator<'_> {
    /// Consumes one byte, returning the emitted byte count or a negative failure.
    pub fn advance(&mut self, byte: u8, output: &mut [u8]) -> isize {
        if let Some(&node) = self.codec.nodes[self.current].children.get(&byte) {
            if self.codec.nodes[node].children.is_empty() {
                self.current = self.root;
                return finish_internal(&self.codec.nodes[node], output);
            }
            self.current = node;
            return 0;
        }

        let mut size = finish_internal(&self.codec.nodes[self.current], output);
        if size < 0 {
            size = 0;
        }
        let written = size as usize;
        if written >= output.len() {
            return size;
        }
        if self.current == self.root {
            return -1;
        }
        self.current = self.root;
        let new_size = self.advance(byte, &mut output[written..]);
        if new_size < 0 && size > 0 {
            return size;
        }
        new_size + size
    }

    /// Flushes a completed word at the cursor (`TextCodecFinish`).
    pub fn finish(&mut self, output: &mut [u8]) -> isize {
        let node = self.current;
        self.current = self.root;
        let node = &self.codec.nodes[node];
        if node.leaf_length() == 0 {
            return 0;
        }
        finish_internal(node, output)
    }
}

/// `_TextCodecFinishInternal`: copies at most the output length, returns the full word
/// length, or -1 when there is no word.
fn finish_internal(node: &Node, output: &mut [u8]) -> isize {
    let length = node.leaf_length();
    if length == 0 {
        return -1;
    }
    let copy = output.len().min(length);
    output[..copy].copy_from_slice(&node.leaf.as_ref().expect("length > 0")[..copy]);
    length as isize
}

/// `VFileReadline` with a 128-byte buffer: reads through `\n` or until 127 bytes,
/// NUL terminates in place, and returns the length.
fn read_line(reader: &mut impl Read, buffer: &mut [u8; 128]) -> io::Result<usize> {
    let mut length = 0;
    while length < buffer.len() - 1 {
        let mut byte = [0u8; 1];
        let read = reader.read(&mut byte)?;
        if read == 0 {
            break;
        }
        buffer[length] = byte[0];
        length += 1;
        if byte[0] == b'\n' {
            break;
        }
    }
    buffer[length] = 0;
    Ok(length)
}

/// `hex8`: parses two hex digits at `index`, reading the NUL terminator (or stale bytes)
/// like the C code does.
fn hex8(buffer: &[u8; 128], index: usize) -> Option<u8> {
    let high = hex_digit(*buffer.get(index).unwrap_or(&0))?;
    let low = hex_digit(*buffer.get(index + 1).unwrap_or(&0))?;
    Some((high << 4) | low)
}

/// `hexDigit`.
fn hex_digit(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}
