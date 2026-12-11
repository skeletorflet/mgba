//! Port of `src/debugger/stack-trace.c`.
//!
//! Frames are stored oldest-first, as in the C vector; `get_frame(0)` returns
//! the newest frame. Formatting reproduces `mStackTraceFormatFrame`, including
//! the C99 `snprintf` truncation and length-reporting behavior.
//!
//! MSVC's `snprintf` (which the C original uses on Windows) reports `-1` and
//! does not NUL-terminate when truncated. This port follows the C99 rule, so
//! callers that need to match a Windows C build byte-for-byte on a
//! truncating buffer should not rely on the C return value there.

use crate::symbols::SymbolTable;

/// One stack frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackFrame {
    /// Segment of the call site.
    pub call_segment: i32,
    /// Address of the call site.
    pub call_address: u32,
    /// Segment of the function entry point.
    pub entry_segment: i32,
    /// Address of the function entry point.
    pub entry_address: u32,
    /// Segment of the stack pointer.
    pub frame_base_segment: i32,
    /// Stack pointer at frame creation.
    pub frame_base_address: u32,
    /// Raw register snapshot.
    pub regs: Vec<u8>,
    /// Whether the frame has returned.
    pub finished: bool,
    /// Whether to break when the frame returns.
    pub break_when_finished: bool,
    /// Whether execution should be interrupted.
    pub interrupt: bool,
}

/// The optional register formatter. The C original passes a 1024-byte buffer
/// with a 1022-byte limit; returned strings are truncated to 1021 bytes.
pub type RegisterFormatter = Box<dyn Fn(&StackFrame) -> String>;

/// A stack trace, newest frame on top.
#[derive(Default)]
pub struct StackTrace {
    stack: Vec<StackFrame>,
    registers_size: usize,
    /// Optional register formatter, called with the frame and inserted with
    /// `%s` by the C original.
    pub format_registers: Option<RegisterFormatter>,
}

impl StackTrace {
    /// C `mStackTraceInit`.
    #[must_use]
    pub fn new(registers_size: usize) -> Self {
        Self {
            stack: Vec::new(),
            registers_size,
            format_registers: None,
        }
    }

    /// C `mStackTraceDeinit`.
    pub fn clear(&mut self) {
        self.stack.clear();
    }

    /// C `mStackTraceGetDepth`.
    #[must_use]
    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    /// C `mStackTracePush`.
    pub fn push(&mut self, pc: u32, dest_address: u32, sp: u32, regs: &[u8]) -> &mut StackFrame {
        let mut snapshot = vec![0u8; self.registers_size];
        let count = snapshot.len().min(regs.len());
        snapshot[..count].copy_from_slice(&regs[..count]);
        self.stack.push(StackFrame {
            call_segment: -1,
            call_address: pc,
            entry_segment: -1,
            entry_address: dest_address,
            frame_base_segment: -1,
            frame_base_address: sp,
            regs: snapshot,
            finished: false,
            break_when_finished: false,
            interrupt: false,
        });
        self.stack.last_mut().expect("just pushed")
    }

    /// C `mStackTracePushSegmented`.
    #[allow(clippy::too_many_arguments)]
    pub fn push_segmented(
        &mut self,
        pc_segment: i32,
        pc: u32,
        dest_segment: i32,
        dest_address: u32,
        sp_segment: i32,
        sp: u32,
        regs: &[u8],
    ) -> &mut StackFrame {
        let frame = self.push(pc, dest_address, sp, regs);
        frame.call_segment = pc_segment;
        frame.entry_segment = dest_segment;
        frame.frame_base_segment = sp_segment;
        frame
    }

    /// C `mStackTraceGetFrame`. `frame` counts from the newest frame.
    #[must_use]
    pub fn get_frame(&self, frame: usize) -> Option<&StackFrame> {
        self.stack
            .len()
            .checked_sub(frame + 1)
            .map(|index| &self.stack[index])
    }

    /// Mutable variant of [`Self::get_frame`].
    #[must_use]
    pub fn get_frame_mut(&mut self, frame: usize) -> Option<&mut StackFrame> {
        let index = self.stack.len().checked_sub(frame + 1)?;
        Some(&mut self.stack[index])
    }

    /// C `mStackTracePop`.
    pub fn pop(&mut self) {
        self.stack.pop();
    }

    /// C `mStackTraceFormatFrame`.
    ///
    /// Writes at most `out.len()` bytes including the trailing NUL, and stores
    /// the would-be total length in `length`, like `snprintf`.
    pub fn format_frame(
        &self,
        symbols: &SymbolTable,
        frame: u32,
        out: &mut [u8],
        length: &mut usize,
    ) {
        let mut writer = Writer {
            out,
            written: 0,
            limit: *length,
        };
        writer.push_str(&format!("#{}  ", frame as i32));
        if writer.truncated() {
            *length = writer.written;
            return;
        }

        let stack_frame = self.get_frame(frame as usize);
        let Some(stack_frame) = stack_frame else {
            writer.push_str("(no stack frame available)\n");
            *length = writer.written;
            return;
        };

        let mut function_name =
            symbols.reverse_lookup(stack_frame.entry_address as i32, stack_frame.entry_segment);
        if let Some(name) = function_name {
            let mut text = c_string(name).to_vec();
            text.push(b' ');
            writer.push_bytes(&text);
        } else if stack_frame.entry_segment >= 0 {
            writer.push_str(&format!(
                "0x{:02X}:{:08X} ",
                stack_frame.entry_segment, stack_frame.entry_address
            ));
        } else {
            writer.push_str(&format!("0x{:08X} ", stack_frame.entry_address));
        }
        if writer.truncated() {
            *length = writer.written;
            return;
        }

        if let Some(formatter) = &self.format_registers {
            writer.push_str("(");
            if writer.truncated() {
                *length = writer.written;
                return;
            }
            let formatted = formatter(stack_frame);
            let bytes = c_string(formatted.as_bytes());
            let end = bytes.len().min(1021);
            let mut text = bytes[..end].to_vec();
            text.extend_from_slice(b")\n    ");
            writer.push_bytes(&text);
            if writer.truncated() {
                *length = writer.written;
                return;
            }
        }

        if stack_frame.call_segment >= 0 {
            writer.push_str(&format!(
                "at 0x{:02X}:{:08X}",
                stack_frame.call_segment, stack_frame.call_address
            ));
        } else {
            writer.push_str(&format!("at 0x{:08X}", stack_frame.call_address));
        }
        if writer.truncated() {
            *length = writer.written;
            return;
        }

        if let Some(previous) = self.get_frame(frame.wrapping_add(1) as usize) {
            let offset = stack_frame
                .call_address
                .wrapping_sub(previous.entry_address) as i32;
            if offset >= 0 {
                function_name =
                    symbols.reverse_lookup(previous.entry_address as i32, previous.entry_segment);
                if let Some(name) = function_name {
                    let mut text = b" [".to_vec();
                    text.extend_from_slice(c_string(name));
                    text.push(b'+');
                    text.extend_from_slice(offset.to_string().as_bytes());
                    text.push(b']');
                    writer.push_bytes(&text);
                } else if previous.entry_segment >= 0 {
                    writer.push_str(&format!(
                        " [0x{:02X}:{:08X}+{}]",
                        previous.entry_segment, previous.entry_address, offset
                    ));
                } else {
                    writer.push_str(&format!(" [0x{:08X}+{}]", previous.entry_address, offset));
                }
            }
        }
        if writer.truncated() {
            *length = writer.written;
            return;
        }

        writer.push_str("\n");
        *length = writer.written;
    }
}

fn c_string(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(end) => &bytes[..end],
        None => bytes,
    }
}

struct Writer<'a> {
    out: &'a mut [u8],
    written: usize,
    limit: usize,
}

impl Writer<'_> {
    fn push_bytes(&mut self, bytes: &[u8]) {
        let capacity = self.limit.min(self.out.len());
        if self.written < capacity {
            let available = capacity - self.written;
            if available > 0 {
                let count = bytes.len().min(available - 1);
                self.out[self.written..self.written + count].copy_from_slice(&bytes[..count]);
                self.out[self.written + count] = 0;
            }
        }
        self.written += bytes.len();
    }

    fn push_str(&mut self, string: &str) {
        self.push_bytes(string.as_bytes());
    }

    fn truncated(&self) -> bool {
        self.written >= self.limit
    }
}
