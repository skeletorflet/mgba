#![forbid(unsafe_code)]
//! Safe Rust port of mGBA's memory search (`src/core/mem-search.c`).
//!
//! The search walks the memory blocks reported by a [`Core`], matching integer
//! values, strings or decimal/hex "guess" values. Results are appended to a
//! [`SearchResults`] list in the same order as the C implementation, using the
//! same growth policy (an initial capacity of four entries, doubled as needed).
//!
//! Integer values are read little-endian. This matches the C original, which
//! reads host-order integers and currently only supports little-endian hosts
//! (`// TODO: Big endian` in the original).

/// Kind of value being searched for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum SearchType {
    /// Integer search rooted at `SearchParams::value_int`.
    Int = 0,
    /// Byte-string search rooted at `SearchParams::value_str`.
    String = 1,
    /// Decimal/hex search rooted at `SearchParams::value_str`.
    Guess = 2,
}

/// Comparison used by integer and guess searches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(i32)]
pub enum SearchOp {
    /// Value equals the search value.
    Equal = 0,
    /// Value is greater than the search value.
    Greater = 1,
    /// Value is less than the search value.
    Less = 2,
    /// Everything matches.
    Any = 3,
    /// First pass behaves like [`SearchOp::Equal`]; repeats compare the delta.
    Delta = 4,
    /// The delta from the previous value is positive.
    DeltaPositive = 5,
    /// The delta from the previous value is negative.
    DeltaNegative = 6,
    /// The delta from the previous value is nonzero.
    DeltaAny = 7,
}

impl SearchOp {
    /// Whether this operation works on deltas during a repeat search.
    #[must_use]
    pub fn is_delta(self) -> bool {
        matches!(
            self,
            SearchOp::Delta
                | SearchOp::DeltaPositive
                | SearchOp::DeltaNegative
                | SearchOp::DeltaAny
        )
    }
}

/// One block of memory reported to a search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryBlock {
    /// Identifier passed back to [`Core::memory_block`].
    pub id: usize,
    /// First address covered by the block.
    pub start: u32,
    /// One past the last address covered by the block.
    pub end: u32,
    /// `mCORE_MEMORY_*` flags describing the block.
    pub flags: u32,
}

/// The minimal core interface used by memory search.
pub trait Core {
    /// C `listMemoryBlocks`.
    fn list_memory_blocks(&self) -> &[MemoryBlock];

    /// C `getMemoryBlock`; `None` models a null result.
    fn memory_block(&self, id: usize) -> Option<&[u8]>;

    /// C `rawRead8`.
    fn raw_read8(&self, address: u32, segment: i32) -> u32;

    /// C `rawRead16`.
    fn raw_read16(&self, address: u32, segment: i32) -> u32;

    /// C `rawRead32`.
    fn raw_read32(&self, address: u32, segment: i32) -> u32;
}

/// Parameters for [`search`] and [`search_repeat`], mirroring
/// `mCoreMemorySearchParams`.
///
/// `value_int` is used for [`SearchType::Int`]; `value_str` is used for
/// [`SearchType::String`] and [`SearchType::Guess`]. As in C, the two live in a
/// union, but keeping both fields is harmless because only one is consulted.
#[derive(Clone, Copy, Debug)]
pub struct SearchParams<'a> {
    /// Block flags that must be present (`memoryFlags`).
    pub memory_flags: u32,
    /// Search kind.
    pub search_type: SearchType,
    /// Comparison operation.
    pub op: SearchOp,
    /// Alignment: `-1` or the search width for an integer search.
    pub align: i32,
    /// Integer width (1, 2, 4), string length, or guess width (`-1`, 1, 2, 4).
    pub width: i32,
    /// Integer search value.
    pub value_int: i32,
    /// String or guess search value.
    pub value_str: &'a str,
}

impl Default for SearchParams<'_> {
    fn default() -> Self {
        Self {
            memory_flags: 0,
            search_type: SearchType::Int,
            op: SearchOp::Equal,
            align: -1,
            width: 4,
            value_int: 0,
            value_str: "",
        }
    }
}

/// A single match, mirroring `mCoreMemorySearchResult`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchResult {
    /// Address of the match.
    pub address: u32,
    /// Segment, always `-1` in the current implementation.
    pub segment: i32,
    /// Guess scaling divisor.
    pub guess_divisor: u32,
    /// Guess scaling multiplier.
    pub guess_multiplier: u32,
    /// Kind of match.
    pub search_type: SearchType,
    /// Width in bytes, or string length.
    pub width: i32,
    /// Value found at the address (integer and guess searches).
    pub old_value: i32,
}

impl SearchResult {
    fn int(address: u32, width: i32, old_value: i32) -> Self {
        Self {
            address,
            segment: -1,
            guess_divisor: 1,
            guess_multiplier: 1,
            search_type: SearchType::Int,
            width,
            old_value,
        }
    }

    fn string(address: u32, width: i32) -> Self {
        Self {
            address,
            segment: -1,
            guess_divisor: 0,
            guess_multiplier: 0,
            search_type: SearchType::String,
            width,
            old_value: 0,
        }
    }
}

/// Appended result list, with the same capacity growth as the C vector.
#[derive(Clone, Debug)]
pub struct SearchResults {
    items: Vec<SearchResult>,
    capacity: usize,
}

impl Default for SearchResults {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchResults {
    /// C `mCoreMemorySearchResultsInit(&results, 0)`.
    #[must_use]
    pub fn new() -> Self {
        Self::with_capacity(0)
    }

    /// C `mCoreMemorySearchResultsInit(&results, capacity)`, where a capacity of
    /// zero becomes four.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        let capacity = if capacity == 0 { 4 } else { capacity };
        Self {
            items: Vec::with_capacity(capacity),
            capacity,
        }
    }

    /// C `mCoreMemorySearchResultsSize`.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the list is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Current logical capacity, matching the C vector.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// C `mCoreMemorySearchResultsClear`.
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// The results in insertion order.
    #[must_use]
    pub fn as_slice(&self) -> &[SearchResult] {
        &self.items
    }

    /// Iterates over the results in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = &SearchResult> {
        self.items.iter()
    }

    /// C `mCoreMemorySearchResultsAppend`.
    fn push(&mut self, result: SearchResult) {
        let needed = self.items.len() + 1;
        if needed > self.capacity {
            while needed > self.capacity {
                self.capacity <<= 1;
            }
            self.items.reserve_exact(self.capacity - self.items.len());
        }
        self.items.push(result);
    }

    /// C `mCoreMemorySearchResultsResize(&results, -1)`.
    fn pop(&mut self) -> Option<SearchResult> {
        self.items.pop()
    }
}

/// C `_op`.
fn compare(value: i32, match_value: i32, op: SearchOp) -> bool {
    match op {
        SearchOp::Greater => value > match_value,
        SearchOp::Less => value < match_value,
        SearchOp::Equal | SearchOp::Delta => value == match_value,
        SearchOp::DeltaPositive => value > 0,
        SearchOp::DeltaNegative => value < 0,
        SearchOp::DeltaAny => value != 0,
        SearchOp::Any => true,
    }
}

fn load_u16(mem: &[u8], offset: usize) -> u16 {
    match mem.get(offset..offset + 2) {
        Some(bytes) => u16::from_le_bytes([bytes[0], bytes[1]]),
        None => {
            let mut bytes = [0u8; 2];
            if let Some(tail) = mem.get(offset..) {
                let n = tail.len().min(2);
                bytes[..n].copy_from_slice(&tail[..n]);
            }
            u16::from_le_bytes(bytes)
        }
    }
}

fn load_u32(mem: &[u8], offset: usize) -> u32 {
    match mem.get(offset..offset + 4) {
        Some(bytes) => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        None => {
            let mut bytes = [0u8; 4];
            if let Some(tail) = mem.get(offset..) {
                let n = tail.len().min(4);
                bytes[..n].copy_from_slice(&tail[..n]);
            }
            u32::from_le_bytes(bytes)
        }
    }
}

/// C `_search32`.
fn search32(
    mem: &[u8],
    size: usize,
    block: &MemoryBlock,
    value: u32,
    op: SearchOp,
    out: &mut SearchResults,
    limit: usize,
) -> usize {
    let mut found = 0;
    let mut i = 0;
    while (limit == 0 || found < limit) && i < size {
        let read = load_u32(mem, i);
        if compare(read as i32, value as i32, op) {
            out.push(SearchResult::int(
                block.start.wrapping_add(i as u32),
                4,
                read as i32,
            ));
            found += 1;
        }
        i += 4;
    }
    found
}

/// C `_search16`.
fn search16(
    mem: &[u8],
    size: usize,
    block: &MemoryBlock,
    value: u16,
    op: SearchOp,
    out: &mut SearchResults,
    limit: usize,
) -> usize {
    let mut found = 0;
    let mut i = 0;
    while (limit == 0 || found < limit) && i < size {
        let read = load_u16(mem, i);
        if compare(i32::from(read), i32::from(value), op) {
            out.push(SearchResult::int(
                block.start.wrapping_add(i as u32),
                2,
                i32::from(read),
            ));
            found += 1;
        }
        i += 2;
    }
    found
}

/// C `_search8`.
fn search8(
    mem: &[u8],
    size: usize,
    block: &MemoryBlock,
    value: u8,
    op: SearchOp,
    out: &mut SearchResults,
    limit: usize,
) -> usize {
    let mut found = 0;
    let mut i = 0;
    while (limit == 0 || found < limit) && i < size {
        let read = mem.get(i).copied().unwrap_or(0);
        if compare(i32::from(read), i32::from(value), op) {
            out.push(SearchResult::int(
                block.start.wrapping_add(i as u32),
                1,
                i32::from(read),
            ));
            found += 1;
        }
        i += 1;
    }
    found
}

/// C `_searchInt`.
fn search_int(
    mem: &[u8],
    size: usize,
    block: &MemoryBlock,
    params: &SearchParams<'_>,
    out: &mut SearchResults,
    limit: usize,
) -> usize {
    if params.align == params.width || params.align == -1 {
        match params.width {
            4 => search32(
                mem,
                size,
                block,
                params.value_int as u32,
                params.op,
                out,
                limit,
            ),
            2 => search16(
                mem,
                size,
                block,
                params.value_int as u16,
                params.op,
                out,
                limit,
            ),
            1 => search8(
                mem,
                size,
                block,
                params.value_int as u8,
                params.op,
                out,
                limit,
            ),
            _ => 0,
        }
    } else {
        0
    }
}

/// C `_searchStr`. Note the original loop bound is `i < size - len`, i.e. the
/// final possible position is not examined; that off-by-one is preserved.
fn search_str(
    mem: &[u8],
    size: usize,
    block: &MemoryBlock,
    value: &[u8],
    width: i32,
    out: &mut SearchResults,
    limit: usize,
) -> usize {
    if width < 0 {
        return 0;
    }
    let len = width as usize;
    // `size - len` would underflow in C, after which the original reads out of
    // bounds. A match cannot be represented safely in that case.
    let Some(end) = size.checked_sub(len) else {
        return 0;
    };
    let mut found = 0;
    let mut i = 0;
    while (limit == 0 || found < limit) && i < end {
        let matched = mem
            .get(i..i + len)
            .is_some_and(|candidate| candidate == value);
        if matched {
            out.push(SearchResult::string(
                block.start.wrapping_add(i as u32),
                width,
            ));
            found += 1;
        }
        i += 1;
    }
    found
}

/// Result width chosen by `_searchGuess` for an unconstrained (`width == -1`)
/// or explicit width.
fn guess_width(width: i32, value: i64) -> i32 {
    if (width == -1 && value > 0x1_0000) || width == 4 {
        4
    } else if (width == -1 && value > 0x100) || width == 2 {
        2
    } else {
        1
    }
}

fn search_guess_value(
    mem: &[u8],
    size: usize,
    block: &MemoryBlock,
    value: i64,
    params: &SearchParams<'_>,
    out: &mut SearchResults,
    limit: usize,
) -> usize {
    match guess_width(params.width, value) {
        4 => search32(mem, size, block, value as u32, params.op, out, limit),
        2 => search16(mem, size, block, value as u16, params.op, out, limit),
        _ => search8(mem, size, block, value as u8, params.op, out, limit),
    }
}

/// C `_searchGuess`.
fn search_guess(
    mem: &[u8],
    size: usize,
    block: &MemoryBlock,
    params: &SearchParams<'_>,
    out: &mut SearchResults,
    limit: usize,
) -> usize {
    let mut found = 0;
    let mut tmp = SearchResults::new();
    let bytes = params.value_str.as_bytes();

    // Decimal.
    let (mut value, end) = parse_i64(bytes, 10);
    if end == bytes.len() {
        found += search_guess_value(
            mem,
            size,
            block,
            value,
            params,
            out,
            if limit == 0 {
                0
            } else {
                limit.wrapping_sub(found)
            },
        );

        let mut divisor: u32 = 1;
        while value != 0 && value % 10 == 0 {
            tmp.clear();
            value /= 10;
            divisor = divisor.wrapping_mul(10);
            found += search_guess_value(
                mem,
                size,
                block,
                value,
                params,
                &mut tmp,
                if limit == 0 {
                    0
                } else {
                    limit.wrapping_sub(found)
                },
            );
            for mut result in tmp.as_slice().iter().copied() {
                result.guess_divisor = divisor;
                out.push(result);
            }
        }
    }

    // Hex.
    let (mut value, end) = parse_i64(bytes, 16);
    if end == bytes.len() {
        found += search_guess_value(
            mem,
            size,
            block,
            value,
            params,
            out,
            if limit == 0 {
                0
            } else {
                limit.wrapping_sub(found)
            },
        );

        let mut divisor: u32 = 1;
        while value != 0 && value & 0xF == 0 {
            tmp.clear();
            value >>= 4;
            divisor = divisor.wrapping_shl(4);
            found += search_guess_value(
                mem,
                size,
                block,
                value,
                params,
                &mut tmp,
                if limit == 0 {
                    0
                } else {
                    limit.wrapping_sub(found)
                },
            );
            for mut result in tmp.as_slice().iter().copied() {
                result.guess_divisor = divisor;
                out.push(result);
            }
        }
    }

    found
}

/// C `_search`.
fn search_one(
    mem: &[u8],
    size: usize,
    block: &MemoryBlock,
    params: &SearchParams<'_>,
    out: &mut SearchResults,
    limit: usize,
) -> usize {
    match params.search_type {
        SearchType::Int => search_int(mem, size, block, params, out, limit),
        SearchType::String => search_str(
            mem,
            size,
            block,
            params.value_str.as_bytes(),
            params.width,
            out,
            limit,
        ),
        SearchType::Guess => search_guess(mem, size, block, params, out, limit),
    }
}

/// C `mCoreMemorySearch`. Appends matches to `out` and returns the number found.
pub fn search<C: Core + ?Sized>(
    core: &C,
    params: &SearchParams<'_>,
    out: &mut SearchResults,
    limit: usize,
) -> usize {
    let blocks = core.list_memory_blocks();
    let mut found = 0;
    let mut b = 0;
    while (limit == 0 || found < limit) && b < blocks.len() {
        let block = &blocks[b];
        b += 1;
        if block.flags & params.memory_flags == 0 {
            continue;
        }
        let Some(mem) = core.memory_block(block.id) else {
            continue;
        };
        let mut size = mem.len();
        let range = block.end.wrapping_sub(block.start);
        if size > range as usize {
            size = range as usize;
        }
        found += search_one(
            mem,
            size,
            block,
            params,
            out,
            if limit == 0 {
                0
            } else {
                limit.wrapping_sub(found)
            },
        );
    }
    found
}

fn scaled_guess(result: &SearchResult, read: i64, offset: i64) -> i32 {
    // The C expression `value * guessDivisor / guessMultiplier - offset` is
    // computed in int64_t and then truncated to int32_t at the call to `_op`.
    (read.wrapping_mul(i64::from(result.guess_divisor)) / i64::from(result.guess_multiplier)
        - offset) as i32
}

/// C `_testSpecificGuess`.
fn test_specific_guess<C: Core + ?Sized>(
    core: &C,
    result: &mut SearchResult,
    op_value: i64,
    op: SearchOp,
) -> bool {
    let offset = if op.is_delta() {
        i64::from(result.old_value)
    } else {
        0
    };
    result.old_value = (i64::from(result.old_value).wrapping_add(op_value)) as i32;

    let mut read = i64::from(core.raw_read8(result.address, result.segment));
    if compare(scaled_guess(result, read, offset), op_value as i32, op) {
        result.old_value = read as i32;
        return true;
    }
    if result.address & 1 == 0 && (result.width >= 2 || result.width == -1) {
        read = i64::from(core.raw_read16(result.address, result.segment));
        if compare(scaled_guess(result, read, offset), op_value as i32, op) {
            result.old_value = read as i32;
            return true;
        }
    }
    if result.address & 3 == 0 && (result.width >= 4 || result.width == -1) {
        read = i64::from(core.raw_read32(result.address, result.segment));
        if compare(scaled_guess(result, read, offset), op_value as i32, op) {
            result.old_value = read as i32;
            return true;
        }
    }
    result.old_value = (i64::from(result.old_value).wrapping_sub(op_value)) as i32;
    false
}

/// C `_testGuess`. Both parses run even when the whole string was not consumed.
fn test_guess<C: Core + ?Sized>(
    core: &C,
    result: &mut SearchResult,
    params: &SearchParams<'_>,
) -> bool {
    let bytes = params.value_str.as_bytes();
    let (value, _) = parse_i64(bytes, 10);
    if test_specific_guess(core, result, value, params.op) {
        return true;
    }
    let (value, _) = parse_i64(bytes, 16);
    test_specific_guess(core, result, value, params.op)
}

/// C `mCoreMemorySearchRepeat`. Filters `inout` in place, preserving the C
/// removal order (a failing entry is replaced by the last entry).
pub fn search_repeat<C: Core + ?Sized>(
    core: &C,
    params: &SearchParams<'_>,
    inout: &mut SearchResults,
) {
    let mut i = 0;
    while i < inout.len() {
        let remove = match inout.items[i].search_type {
            SearchType::Int => match params.search_type {
                SearchType::Guess => !test_guess(core, &mut inout.items[i], params),
                SearchType::Int => {
                    let result = &inout.items[i];
                    let value = match params.width {
                        1 => core.raw_read8(result.address, result.segment),
                        2 => core.raw_read16(result.address, result.segment),
                        4 => core.raw_read32(result.address, result.segment),
                        _ => 0,
                    } as i32;
                    let mut op_value = value;
                    if params.op.is_delta() {
                        op_value = op_value.wrapping_sub(result.old_value);
                    }
                    if compare(op_value, params.value_int, params.op) {
                        inout.items[i].old_value = value;
                        false
                    } else {
                        true
                    }
                }
                SearchType::String => false,
            },
            SearchType::String | SearchType::Guess => false,
        };
        if remove {
            let last = inout.pop().expect("loop bounds guarantee an entry");
            if i < inout.len() {
                inout.items[i] = last;
            }
        } else {
            i += 1;
        }
    }
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

fn digit_value(byte: u8) -> u32 {
    match byte {
        b'0'..=b'9' => u32::from(byte - b'0'),
        b'a'..=b'f' => u32::from(byte - b'a') + 10,
        b'A'..=b'F' => u32::from(byte - b'A') + 10,
        _ => 16,
    }
}

/// C `strtoll` for base 10 and 16, returning the value and the end offset.
///
/// When no digits are consumed the end offset is zero, matching C's rule that
/// `endptr` receives the original pointer.
fn parse_i64(bytes: &[u8], radix: u32) -> (i64, usize) {
    let mut i = 0;
    while i < bytes.len() && is_space(bytes[i]) {
        i += 1;
    }
    let mut negative = false;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        negative = bytes[i] == b'-';
        i += 1;
    }
    if radix == 16
        && i + 2 < bytes.len()
        && bytes[i] == b'0'
        && matches!(bytes[i + 1], b'x' | b'X')
        && digit_value(bytes[i + 2]) < 16
    {
        i += 2;
    }

    let mut any = false;
    let mut magnitude: i128 = 0;
    while i < bytes.len() {
        let digit = digit_value(bytes[i]);
        if digit >= radix {
            break;
        }
        any = true;
        magnitude = magnitude * i128::from(radix) + i128::from(digit);
        if magnitude > (i64::MAX as i128) + 1 {
            magnitude = (i64::MAX as i128) + 1;
        }
        i += 1;
    }
    if !any {
        return (0, 0);
    }

    let signed = if negative { -magnitude } else { magnitude };
    let clamped = if signed > i64::MAX as i128 {
        i64::MAX
    } else if signed < i64::MIN as i128 {
        i64::MIN
    } else {
        signed as i64
    };
    (clamped, i)
}
