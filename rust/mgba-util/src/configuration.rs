//! `Configuration`, ported from `src/util/configuration.c` (inih parsing included).
//!
//! Keys and values are owned `String`s in a `HashTable`, so write order matches the C
//! implementation (bucket order). The INI reader follows inih's defaults used by mGBA:
//! `;`/`#` comments, inline `;` comments after whitespace, continuation lines with leading
//! whitespace, a BOM on the first line, and no no-value keys.

use crate::formatting::format_g;
use crate::table::HashTable;
use crate::vfs::VFile;

pub struct Configuration {
    sections: HashTable<HashTable<String>>,
    root: HashTable<String>,
}

impl Default for Configuration {
    fn default() -> Self {
        Self::new()
    }
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

fn rstrip(string: &str) -> &str {
    string.trim_end_matches(|c: char| c.is_ascii() && is_space(c as u8))
}

fn lskip(string: &str) -> &str {
    string.trim_start_matches(|c: char| c.is_ascii() && is_space(c as u8))
}

/// inih's `find_chars_or_comment`: stop at one of `chars`, or at an inline `;` comment that
/// follows whitespace.
fn find_stop(bytes: &[u8], chars: &[u8]) -> usize {
    let mut was_space = false;
    for (index, &byte) in bytes.iter().enumerate() {
        if chars.contains(&byte) {
            return index;
        }
        if was_space && byte == b';' {
            return index;
        }
        was_space = is_space(byte);
    }
    bytes.len()
}

impl Configuration {
    pub fn new() -> Self {
        Self {
            sections: HashTable::new(0),
            root: HashTable::new(0),
        }
    }

    fn table(&self, section: Option<&str>) -> Option<&HashTable<String>> {
        match section {
            None => Some(&self.root),
            Some(name) => self.sections.get(name.as_bytes()),
        }
    }

    fn table_mut(&mut self, section: Option<&str>) -> Option<&mut HashTable<String>> {
        match section {
            None => Some(&mut self.root),
            Some(name) => self.sections.get_mut(name.as_bytes()),
        }
    }

    pub fn set(&mut self, section: Option<&str>, key: &str, value: Option<&str>) {
        if let Some(name) = section
            && self.sections.get(name.as_bytes()).is_none()
        {
            if value.is_none() {
                return;
            }
            self.sections.insert(name.as_bytes(), HashTable::new(0));
        }
        if let Some(table) = self.table_mut(section) {
            match value {
                Some(value) => table.insert(key.as_bytes(), value.to_string()),
                None => table.remove(key.as_bytes()),
            }
        }
    }

    pub fn set_int(&mut self, section: Option<&str>, key: &str, value: i32) {
        self.set(section, key, Some(&value.to_string()));
    }

    pub fn set_uint(&mut self, section: Option<&str>, key: &str, value: u32) {
        self.set(section, key, Some(&value.to_string()));
    }

    pub fn set_float(&mut self, section: Option<&str>, key: &str, value: f32) {
        self.set(section, key, Some(&format_g(value)));
    }

    pub fn get(&self, section: Option<&str>, key: &str) -> Option<&str> {
        self.table(section)?.get(key.as_bytes()).map(String::as_str)
    }

    pub fn clear_value(&mut self, section: Option<&str>, key: &str) {
        if let Some(table) = self.table_mut(section) {
            table.remove(key.as_bytes());
        }
    }

    pub fn has_section(&self, section: &str) -> bool {
        self.sections.get(section.as_bytes()).is_some()
    }

    pub fn delete_section(&mut self, section: &str) {
        self.sections.remove(section.as_bytes());
    }

    pub fn enumerate_sections(&self) -> Vec<&str> {
        self.sections
            .iter()
            .map(|(name, _)| std::str::from_utf8(name).unwrap_or(""))
            .collect()
    }

    pub fn enumerate(&self, section: Option<&str>) -> Vec<(&str, &str)> {
        let Some(table) = self.table(section) else {
            return Vec::new();
        };
        table
            .iter()
            .map(|(key, value)| (std::str::from_utf8(key).unwrap_or(""), value.as_str()))
            .collect()
    }

    /// Parses an INI document, replacing the current contents. Returns false on a parse error
    /// (the C `ConfigurationReadVFile` returns whether inih reported no error).
    pub fn read_str(&mut self, text: &str) -> bool {
        self.root.clear();
        self.sections.clear();

        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut section: Option<String> = None;
        let mut prev_name: Option<String> = None;
        let mut error = false;

        for line in text.split('\n') {
            let trimmed = rstrip(line);
            let start = lskip(trimmed);
            let had_leading = start.len() != trimmed.len();

            if start.starts_with(';') || start.starts_with('#') {
                continue;
            }
            if let Some(name) = &prev_name
                && !start.is_empty()
                && had_leading
                && !name.is_empty()
            {
                self.handle(&section, name, start);
                continue;
            }
            if let Some(rest) = start.strip_prefix('[') {
                let end = find_stop(rest.as_bytes(), b"]");
                if end < rest.len() && rest.as_bytes()[end] == b']' {
                    section = Some(rest[..end].to_string());
                    prev_name = None;
                } else {
                    error = true;
                }
                continue;
            }
            if start.is_empty() {
                continue;
            }
            let end = find_stop(start.as_bytes(), b"=:");
            let separator = start.as_bytes().get(end).copied();
            if separator == Some(b'=') || separator == Some(b':') {
                let name = rstrip(&start[..end]).to_string();
                let mut value = &start[end + 1..];
                let inline = find_stop(value.as_bytes(), b"");
                value = rstrip(lskip(&value[..inline]));
                prev_name = Some(name.clone());
                self.handle(&section, &name, value);
            } else {
                error = true;
            }
        }
        !error
    }

    fn handle(&mut self, section: &Option<String>, key: &str, value: &str) {
        let section = match section {
            Some(name) if name.is_empty() => None,
            Some(name) => Some(name.as_str()),
            None => None,
        };
        self.set(section, key, Some(value));
    }

    pub fn write_string(&self) -> String {
        let mut out = String::new();
        for (key, value) in self.root.iter() {
            out.push_str(std::str::from_utf8(key).unwrap_or(""));
            out.push('=');
            out.push_str(value);
            out.push('\n');
        }
        for (name, table) in self.sections.iter() {
            out.push('[');
            out.push_str(std::str::from_utf8(name).unwrap_or(""));
            out.push_str("]\n");
            for (key, value) in table.iter() {
                out.push_str(std::str::from_utf8(key).unwrap_or(""));
                out.push('=');
                out.push_str(value);
                out.push('\n');
            }
            out.push('\n');
        }
        out
    }

    pub fn read(&mut self, file: &mut dyn VFile) -> bool {
        let mut bytes = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => bytes.extend_from_slice(&buffer[..read]),
                Err(_) => return false,
            }
        }
        self.read_str(&String::from_utf8_lossy(&bytes))
    }

    pub fn write(&self, file: &mut dyn VFile) -> bool {
        let text = self.write_string();
        let mut remaining = text.as_bytes();
        while !remaining.is_empty() {
            match file.write(remaining) {
                Ok(0) => return false,
                Ok(written) => remaining = &remaining[written..],
                Err(_) => return false,
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::Configuration;

    #[test]
    fn reads_and_writes_ini() {
        let text = "\u{feff}; comment\nroot=1\n[sec]\na = b ; inline\nmulti = one\n  continued\n";
        let mut config = Configuration::new();
        assert!(config.read_str(text));
        assert_eq!(config.get(None, "root"), Some("1"));
        assert_eq!(config.get(Some("sec"), "a"), Some("b"));
        assert_eq!(config.get(Some("sec"), "multi"), Some("continued"));
        assert_eq!(
            config.write_string(),
            "root=1\n[sec]\na=b\nmulti=continued\n\n"
        );
    }
}
