//! Inflate for whole images: the input is complete and the size of the output is known.
//!
//! Large streams are decoded in parallel although deflate was not made for it. Every worker looks
//! for the start of a block near its share of the input and decodes from there. What it copies
//! from before that point is not known yet, so its output consists of 16-bit values: bytes, or
//! positions in the 32 KiB before its start. These are filled in once the part before is complete.
//! A part only counts when the part before it ends at exactly the bit where it started, so a wrong
//! guess costs time but never changes the result. The checksum is verified in the end.
use crate::graphics::{parallel_for, return_buffer, take_buffer_dirty, worker_count};
use std::sync::Mutex;

const WINDOW: usize = 32768;
/// Compressed bytes from which on several threads are worth it, and the least for each of them.
const PARALLEL: usize = 256 << 10;
const PART: usize = 64 << 10;

/// Input as a stream of bits. Reading past the end yields zeros, which `position` reveals.
#[derive(Clone, Copy)]
struct Bits<'a> {
    src: &'a [u8],
    next: usize,
    buf: u64,
    count: u32,
}
impl<'a> Bits<'a> {
    fn new(src: &'a [u8], bit: usize) -> Self {
        let mut bits = Self {
            src,
            next: bit / 8,
            buf: 0,
            count: 0,
        };
        bits.refill();
        bits.skip(bit as u32 % 8);
        bits
    }
    fn position(&self) -> usize {
        self.next * 8 - self.count as usize
    }
    /// Afterwards at least 56 bits are available.
    #[inline(always)]
    fn refill(&mut self) {
        if let Some(word) = self.src.get(self.next..self.next + 8) {
            self.buf |= u64::from_le_bytes(word.try_into().unwrap()) << self.count;
            self.next += (63 - self.count as usize) >> 3;
            self.count |= 56;
            return;
        }
        while self.count < 56 {
            let byte = self.src.get(self.next).copied().unwrap_or(0);
            self.buf |= u64::from(byte) << self.count;
            self.next += 1;
            self.count += 8;
        }
    }
    #[inline(always)]
    fn skip(&mut self, n: u32) {
        self.buf >>= n;
        self.count -= n;
    }
    /// At most 32 bits, which a refill has to provide first.
    #[inline(always)]
    fn take(&mut self, n: u32) -> usize {
        let value = self.buf & ((1 << n) - 1);
        self.skip(n);
        value as usize
    }
}

// Table entries. The low byte is the number of bits to skip, including extra bits.
/// A literal in bits 16 to 23. All other flags are meaningless then.
const LITERAL: u32 = 1 << 31;
/// Another literal follows, in bits 8 to 15.
const PAIR: u32 = 1 << 24;
/// None of the below: the end of the block, or one of the next two.
const SPECIAL: u32 = 1 << 15;
/// The code is longer than the index. Bits 16 to 30 point to the rest of the table, which is
/// indexed with the number of bits in bits 8 to 11.
const LONG: u32 = 1 << 14;
const INVALID: u32 = 1 << 13;
// Otherwise a length or distance: its base in bits 16 to 30, and the bits before the extra bits
// in bits 8 to 11.

const LITERAL_BITS: u32 = 11;
const DISTANCE_BITS: u32 = 8;

const LENGTHS: [(u16, u8); 29] = [
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (11, 1),
    (13, 1),
    (15, 1),
    (17, 1),
    (19, 2),
    (23, 2),
    (27, 2),
    (31, 2),
    (35, 3),
    (43, 3),
    (51, 3),
    (59, 3),
    (67, 4),
    (83, 4),
    (99, 4),
    (115, 4),
    (131, 5),
    (163, 5),
    (195, 5),
    (227, 5),
    (258, 0),
];

/// The entry for a symbol without the length of its code.
fn literal_entry(symbol: usize) -> u32 {
    match symbol {
        0..=255 => LITERAL | (symbol as u32) << 16,
        256 => SPECIAL,
        257..=285 => {
            let (base, extra) = LENGTHS[symbol - 257];
            u32::from(base) << 16 | u32::from(extra)
        }
        _ => SPECIAL | INVALID,
    }
}
fn distance_entry(symbol: usize) -> u32 {
    match symbol as u32 {
        s @ 0..=3 => (s + 1) << 16,
        s @ 4..=29 => {
            let extra = s / 2 - 1;
            (((2 + s % 2) << extra) + 1) << 16 | extra
        }
        _ => SPECIAL | INVALID,
    }
}

/// Like zlib, accept an incomplete code only if it has a single symbol of one bit, or none.
fn complete(lengths: &[u8]) -> bool {
    let (mut sum, mut longest) = (0u32, 0);
    for &len in lengths.iter().filter(|l| **l > 0) {
        sum += 1 << (15 - len);
        longest = longest.max(len);
    }
    sum == 1 << 15 || (sum < 1 << 15 && longest <= 1)
}

/// Fill a table for canonical codes, whose lengths are `complete`.
fn build(table: &mut [u32], bits: u32, lengths: &[u8], entry: fn(usize) -> u32) {
    let mut count = [0usize; 16];
    for &len in lengths {
        count[len as usize] += 1;
    }
    count[0] = 0;
    let mut at = [0usize; 17];
    for len in 1..16 {
        at[len + 1] = at[len] + count[len];
    }
    let mut sorted = [0u16; 320];
    for (symbol, &len) in lengths.iter().enumerate().filter(|(_, l)| **l > 0) {
        sorted[at[len as usize]] = symbol as u16;
        at[len as usize] += 1;
    }
    let used = count.iter().sum::<usize>();
    let sorted = &sorted[..used];
    if used < 2 {
        table[..1 << bits].fill(SPECIAL | INVALID);
    }
    let with_length = |symbol: u16, len: u32| {
        let entry = entry(symbol as usize);
        // Skip the code and the extra bits at once, and remember the former.
        entry
            + len
            + if entry & (LITERAL | SPECIAL) == 0 {
                len << 8
            } else {
                0
            }
    };
    // Codes start with their highest bit, so count up from the left.
    let following = |code: usize, len: u32| {
        let all = (1usize << len) - 1;
        if code == all {
            return 0;
        }
        let bit = 1usize << (usize::BITS - 1 - (code ^ all).leading_zeros());
        code & (bit - 1) | bit
    };
    let mut symbols = sorted.iter();
    let mut code = 0;
    for len in 1..=bits {
        // All shorter codes repeat in the other half.
        table.copy_within(0..1 << (len - 1), 1 << (len - 1));
        for &symbol in symbols.by_ref().take(count[len as usize]) {
            table[code] = with_length(symbol, len);
            code = following(code, len);
        }
    }
    let mut end = 1 << bits;
    let mut start = 0;
    let mut prefix = usize::MAX;
    for len in bits + 1..=15 {
        for left in (1..=count[len as usize]).rev() {
            let symbol = *symbols.next().unwrap();
            if code & ((1 << bits) - 1) != prefix {
                prefix = code & ((1 << bits) - 1);
                start = end;
                let mut sub_bits = len - bits;
                let mut space = left;
                while space < 1 << sub_bits && bits + sub_bits < 15 {
                    sub_bits += 1;
                    space = space * 2 + count[(bits + sub_bits) as usize];
                }
                end += 1 << sub_bits;
                table[prefix] = SPECIAL | LONG | (start as u32) << 16 | sub_bits << 8 | bits;
            }
            let entry = with_length(symbol, len - bits);
            let step = 1 << (len - bits);
            for slot in table[start..end][code >> bits..].iter_mut().step_by(step) {
                *slot = entry;
            }
            code = following(code, len);
        }
    }
}

struct Tables {
    literals: [u32; 2400],
    distances: [u32; 512],
}
impl Tables {
    fn new() -> Box<Self> {
        Box::new(Self {
            literals: [0; 2400],
            distances: [0; 512],
        })
    }
    fn build(&mut self, codes: &Codes) {
        let (literals, distances) =
            codes.lengths[..codes.literals + codes.distances].split_at(codes.literals);
        build(&mut self.literals, LITERAL_BITS, literals, literal_entry);
        // Join two literals whose codes are short enough for a single look. The second one is at
        // a lower index, where no pairs are yet when going down.
        for i in (0..1 << LITERAL_BITS).rev() {
            let first = self.literals[i];
            if first & LITERAL != 0 {
                let second = self.literals[i >> (first & 31)];
                if second & LITERAL != 0 && (first & 31) + (second & 31) <= LITERAL_BITS {
                    let value = second >> 16 & 255;
                    self.literals[i] = (first | PAIR | value << 8) + (second & 31);
                }
            }
        }
        build(
            &mut self.distances,
            DISTANCE_BITS,
            distances,
            distance_entry,
        );
    }
}

/// Code lengths of a block.
struct Codes {
    lengths: [u8; 320],
    literals: usize,
    distances: usize,
}
impl Codes {
    fn fixed() -> Self {
        let mut lengths = [8; 320];
        lengths[144..256].fill(9);
        lengths[256..280].fill(7);
        lengths[288..].fill(5);
        Self {
            lengths,
            literals: 288,
            distances: 32,
        }
    }
    /// Read and check the head of a block with codes of its own.
    fn read(bits: &mut Bits) -> Option<Self> {
        const ORDER: [usize; 19] = [
            16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
        ];
        bits.refill();
        let literals = bits.take(5) + 257;
        let distances = bits.take(5) + 1;
        let count = bits.take(4) + 4;
        if literals > 286 || distances > 30 {
            return None;
        }
        let mut first = [0u8; 19];
        for &i in &ORDER[..count] {
            bits.refill();
            first[i] = bits.take(3) as u8;
        }
        if first
            .iter()
            .map(|&l| if l > 0 { 128 >> l } else { 0 })
            .sum::<u32>()
            != 128
        {
            return None;
        }
        let mut table = [0u32; 128];
        build(&mut table, 7, &first, |symbol| (symbol as u32) << 16);
        let mut lengths = [0u8; 320];
        let total = literals + distances;
        let mut i = 0;
        while i < total {
            bits.refill();
            let entry = table[bits.buf as usize & 127];
            bits.skip(entry & 7);
            let symbol = (entry >> 16) as u8;
            let (value, repeat) = match symbol {
                0..16 => (symbol, 1),
                16 => (*lengths.get(i.checked_sub(1)?)?, 3 + bits.take(2)),
                17 => (0, 3 + bits.take(3)),
                _ => (0, 11 + bits.take(7)),
            };
            lengths[..total].get_mut(i..i + repeat)?.fill(value);
            i += repeat;
        }
        let (first, second) = lengths[..total].split_at(literals);
        (first[256] != 0 && complete(first) && complete(second)).then_some(Self {
            lengths,
            literals,
            distances,
        })
    }
}

/// A byte, or for parts whose beginning is unknown, also a position before the start.
trait Value: Copy + From<u8> + PartialEq + Send {}
impl Value for u8 {}
impl Value for u16 {}

enum Step {
    EndOfBlock,
    /// More room is needed to go on.
    Full,
}

/// Decode symbols until the end of the block or of `out`.
fn symbols<T: Value>(
    bits: &mut Bits,
    tables: &Tables,
    out: &mut [T],
    at: &mut usize,
) -> Option<Step> {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("bmi2") {
        #[target_feature(enable = "bmi2")]
        fn with_bmi2<T: Value>(
            bits: &mut Bits,
            tables: &Tables,
            out: &mut [T],
            at: &mut usize,
        ) -> Option<Step> {
            symbols_with(bits, tables, out, at)
        }
        // SAFETY: the processor has the feature.
        return unsafe { with_bmi2(bits, tables, out, at) };
    }
    symbols_with(bits, tables, out, at)
}

#[inline(always)]
fn symbols_with<T: Value>(
    bits: &mut Bits,
    tables: &Tables,
    out: &mut [T],
    at: &mut usize,
) -> Option<Step> {
    /// Copies write up to this much beyond their end.
    const SLACK: usize = 16;
    /// One round writes four pairs of literals, or three and the longest match.
    const ROUND: usize = 8 + 258 + SLACK;
    let base = out.as_mut_ptr();
    let mut pos = *at;
    let src = bits.src;
    let pos_end = out.len().checked_sub(ROUND);
    let next_end = src.len().checked_sub(24);
    if let (Some(pos_end), Some(next_end)) = (pos_end, next_end)
        && pos <= pos_end
        && bits.next <= next_end
    {
        let (mut buf, mut next) = (bits.buf, bits.next);
        // Only the low byte counts. That allows to subtract a whole entry.
        let mut count = bits.count;
        macro_rules! refill {
            () => {
                // SAFETY: a round starts at least 24 bytes before the end and refills twice, by at
                // most 7 bytes.
                let word = unsafe { src.as_ptr().add(next).cast::<u64>().read_unaligned() };
                buf |= u64::from_le(word).wrapping_shl(count);
                next += (63 - (count as usize & 63)) >> 3;
                count |= 56;
            };
        }
        macro_rules! skip {
            ($entry:expr) => {
                buf = buf.wrapping_shr($entry);
                count = count.wrapping_sub($entry);
            };
        }
        macro_rules! look {
            ($table:ident, $start:expr, $bits:expr) => {{
                let index = $start + (buf & ((1 << $bits) - 1)) as usize;
                debug_assert!(index < tables.$table.len());
                // SAFETY: `build` only makes entries that lead to other entries of the table.
                unsafe { *tables.$table.get_unchecked(index) }
            }};
        }
        macro_rules! put {
            ($entry:expr) => {
                // SAFETY: the loop condition leaves room for everything written in one round.
                unsafe {
                    *base.add(pos) = T::from(($entry >> 16) as u8);
                    *base.add(pos + 1) = T::from(($entry >> 8) as u8);
                }
                pos += 1 + ($entry >> 24 & 1) as usize;
                skip!($entry);
            };
        }
        let mut step = None;
        // Every round starts with the next entry and at least 56 bits, which include its own.
        // Looking it up before the refill lets the processor do both at once.
        refill!();
        let mut entry = look!(literals, 0, LITERAL_BITS);
        while pos <= pos_end && next <= next_end {
            if entry & LITERAL != 0 {
                put!(entry);
                entry = look!(literals, 0, LITERAL_BITS);
                if entry & LITERAL != 0 {
                    put!(entry);
                    entry = look!(literals, 0, LITERAL_BITS);
                    if entry & LITERAL != 0 {
                        put!(entry);
                        entry = look!(literals, 0, LITERAL_BITS);
                        if entry & LITERAL != 0 {
                            put!(entry);
                            entry = look!(literals, 0, LITERAL_BITS);
                            refill!();
                            continue;
                        }
                    }
                }
                refill!();
            }
            if entry & SPECIAL != 0 {
                if entry & LONG != 0 {
                    skip!(LITERAL_BITS);
                    entry = look!(literals, (entry >> 16) as usize, (entry >> 8 & 15));
                    if entry & LITERAL != 0 {
                        put!(entry);
                        entry = look!(literals, 0, LITERAL_BITS);
                        refill!();
                        continue;
                    }
                }
                if entry & SPECIAL != 0 {
                    if entry & INVALID != 0 {
                        return None;
                    }
                    skip!(entry & 31);
                    step = Some(Step::EndOfBlock);
                    break;
                }
            }
            // 56 bits cover a length of up to 20 and a distance of up to 28 bits.
            let len = value(buf, entry);
            skip!(entry);
            let mut far = look!(distances, 0, DISTANCE_BITS);
            if far & SPECIAL != 0 {
                if far & INVALID != 0 {
                    return None;
                }
                skip!(DISTANCE_BITS);
                far = look!(distances, (far >> 16) as usize, (far >> 8 & 15));
                if far & SPECIAL != 0 {
                    return None;
                }
            }
            let distance = value(buf, far);
            skip!(far);
            refill!();
            entry = look!(literals, 0, LITERAL_BITS);
            if distance > pos {
                return None;
            }
            // SAFETY: the source starts within the output, and the loop condition leaves room for
            // the longest match and the slack.
            unsafe {
                let mut to = base.add(pos);
                let mut from = to.sub(distance);
                let end = to.add(len);
                if distance == 1 {
                    let value = *from;
                    std::slice::from_raw_parts_mut(to, len).fill(value);
                } else {
                    // Each turn makes as many good values as the distance, if it is short.
                    let stride = distance.min(SLACK);
                    macro_rules! turn {
                        () => {
                            to.cast::<[T; SLACK]>()
                                .write_unaligned(from.cast::<[T; SLACK]>().read_unaligned());
                            (from, to) = (from.add(stride), to.add(stride));
                        };
                    }
                    // Most matches are short. Leave the processor nothing to guess for them.
                    turn!();
                    turn!();
                    while to < end {
                        turn!();
                    }
                }
            }
            pos += len;
        }
        *bits = Bits {
            src,
            next,
            buf,
            count: count & 63,
        };
        if step.is_some() {
            *at = pos;
            return step;
        }
    }
    let literals = |b: &Bits| tables.literals[b.buf as usize & ((1 << LITERAL_BITS) - 1)];
    let mut b = *bits;
    // The same near the end of the input or output, one checked step at a time.
    loop {
        (*at, *bits) = (pos, b);
        b.refill();
        if b.position() > b.src.len() * 8 {
            return None;
        }
        let mut entry = literals(&b);
        if entry & (SPECIAL | LONG) == SPECIAL | LONG && entry & LITERAL == 0 {
            b.skip(LITERAL_BITS);
            let index = b.buf as usize & ((1 << (entry >> 8 & 15)) - 1);
            entry = tables.literals[(entry >> 16) as usize + index];
        }
        if entry & LITERAL != 0 {
            b.skip(entry & 31);
            let values = [T::from((entry >> 16) as u8), T::from((entry >> 8) as u8)];
            let values = &values[..1 + (entry & PAIR != 0) as usize];
            let Some(to) = out.get_mut(pos..pos + values.len()) else {
                return Some(Step::Full);
            };
            to.copy_from_slice(values);
            pos += values.len();
            continue;
        }
        if entry & SPECIAL != 0 {
            if entry & INVALID != 0 {
                return None;
            }
            b.skip(entry & 31);
            *bits = b;
            return Some(Step::EndOfBlock);
        }
        let len = value(b.buf, entry);
        b.skip(entry & 31);
        let mut entry = tables.distances[b.buf as usize & ((1 << DISTANCE_BITS) - 1)];
        if entry & (SPECIAL | LONG) == SPECIAL | LONG {
            b.skip(DISTANCE_BITS);
            let index = b.buf as usize & ((1 << (entry >> 8 & 15)) - 1);
            entry = tables.distances[(entry >> 16) as usize + index];
        }
        if entry & SPECIAL != 0 {
            return None;
        }
        let distance = value(b.buf, entry);
        b.skip(entry & 31);
        if distance > pos {
            return None;
        }
        if len > out.len() - pos {
            return Some(Step::Full);
        }
        for i in pos..pos + len {
            out[i] = out[i - distance];
        }
        pos += len;
    }
}

/// Base plus extra bits of a length or distance.
#[inline(always)]
fn value(buf: u64, entry: u32) -> usize {
    let bits = buf & ((1 << (entry & 31)) - 1);
    (entry >> 16) as usize + (bits >> (entry >> 8 & 15)) as usize
}

/// Decode whole blocks up to the first that ends at bit `until` or later. Returns whether it was
/// the last one. `grow` provides more room, or None if there must not be more output.
fn blocks<'o, T: Value>(
    bits: &mut Bits,
    mut out: &'o mut [T],
    at: &mut usize,
    until: usize,
    tables: &mut Tables,
    mut grow: impl FnMut(&'o mut [T], usize) -> Option<&'o mut [T]>,
) -> Option<bool> {
    loop {
        bits.refill();
        let last = bits.take(1) == 1;
        match bits.take(2) {
            0 => {
                let start = bits.position().div_ceil(8);
                let head = bits.src.get(start..start + 4)?;
                let len = u16::from_le_bytes([head[0], head[1]]);
                if len != !u16::from_le_bytes([head[2], head[3]]) {
                    return None;
                }
                let len = usize::from(len);
                let data = bits.src.get(start + 4..start + 4 + len)?;
                while out.len() - *at < len {
                    out = grow(out, *at)?;
                }
                for (to, from) in out[*at..*at + len].iter_mut().zip(data) {
                    *to = T::from(*from);
                }
                *at += len;
                *bits = Bits::new(bits.src, (start + 4 + len) * 8);
            }
            kind @ (1 | 2) => {
                let codes = if kind == 1 {
                    Codes::fixed()
                } else {
                    Codes::read(bits)?
                };
                tables.build(&codes);
                while let Step::Full = symbols(bits, tables, out, at)? {
                    out = grow(out, *at)?;
                }
            }
            _ => return None,
        }
        if bits.position() > bits.src.len() * 8 {
            return None;
        }
        if last || bits.position() >= until {
            return Some(last);
        }
    }
}

/// First bit in the range that looks like the start of a block with codes of its own, which is
/// not the last one. It hardly ever is not, and `blocks` notices.
fn find_block(src: &[u8], from: usize, to: usize) -> Option<usize> {
    let word = |bit: usize| {
        let bytes = src.get(bit / 8..bit / 8 + 8)?;
        Some(u64::from_le_bytes(bytes.try_into().unwrap()) >> (bit % 8))
    };
    let mut bit = from;
    while bit < to {
        // Three bits 0, 0, 1, at 48 positions at once.
        let w = word(bit)?;
        let mut found = !w & !(w >> 1) & (w >> 2) & ((1 << 48) - 1);
        while found != 0 {
            let start = bit + found.trailing_zeros() as usize;
            found &= found - 1;
            let head = word(start)?;
            if head >> 3 & 31 > 29 || head >> 8 & 31 > 29 {
                continue;
            }
            // Cheaper than reading everything: do the first lengths make a complete code?
            let count = (head >> 13 & 15) as u32 + 4;
            let mut lengths = word(start + 17)? & ((1 << (3 * count)) - 1);
            let mut sum = 0;
            while lengths != 0 {
                sum += (0x0102_0408_1020_4000u64 >> ((lengths & 7) * 8)) as u8 as u32;
                lengths >>= 3;
            }
            if sum == 128 && Codes::read(&mut Bits::new(src, start + 3)).is_some() {
                return (start < to).then_some(start);
            }
        }
        bit += 48;
    }
    None
}

/// Output of one worker, starting with `WINDOW` values that stand for what comes before.
struct Part {
    start: usize,
    end: usize,
    last: bool,
    memory: Vec<u8>,
    len: usize,
}
impl Drop for Part {
    fn drop(&mut self) {
        return_buffer(std::mem::take(&mut self.memory));
    }
}
fn values(memory: &mut [u8]) -> &mut [u16] {
    // SAFETY: every bit pattern is a valid u16.
    unsafe { memory.align_to_mut::<u16>().1 }
}
impl Part {
    fn decode(
        src: &[u8],
        start: usize,
        until: usize,
        expected: usize,
        limit: usize,
    ) -> Option<Self> {
        let bytes = |len: usize| (WINDOW + len + 1) * 2;
        let mut part = Self {
            start,
            end: 0,
            last: false,
            memory: take_buffer_dirty(bytes(expected.min(limit))),
            len: 0,
        };
        for (i, v) in values(&mut part.memory)[..WINDOW].iter_mut().enumerate() {
            *v = 256 + i as u16;
        }
        let mut bits = Bits::new(src, start);
        let mut tables = Tables::new();
        let mut at = WINDOW;
        // Go on block by block, because the memory moves when it grows.
        loop {
            let (saved, before) = (bits, at);
            let mut full = false;
            let out = values(&mut part.memory);
            let result = blocks(&mut bits, out, &mut at, 0, &mut tables, |_, _| {
                full = true;
                None
            });
            if full {
                (bits, at) = (saved, before);
                let room = part.memory.len() / 2 - 1 - WINDOW;
                if room >= limit {
                    return None;
                }
                let mut more = take_buffer_dirty(bytes((room * 2).min(limit)));
                values(&mut more)[..at].copy_from_slice(&values(&mut part.memory)[..at]);
                return_buffer(std::mem::replace(&mut part.memory, more));
                continue;
            }
            part.last = result?;
            part.end = bits.position();
            part.len = at - WINDOW;
            if part.last || part.end >= until {
                return Some(part);
            }
        }
    }
    fn output(&mut self) -> &mut [u16] {
        &mut values(&mut self.memory)[WINDOW..WINDOW + self.len]
    }
}

/// Replace positions before the start by what is there.
fn resolve(from: &[u16], window: &[u8; WINDOW], to: &mut [u8]) {
    let (blocks, rest) = from.as_chunks::<32>();
    let (out, out_rest) = to.as_chunks_mut::<32>();
    let one = |v: u16| {
        if v < 256 {
            v as u8
        } else {
            window[usize::from(v - 256) % WINDOW]
        }
    };
    for (from, to) in blocks.iter().zip(out) {
        if from.iter().fold(0, |a, v| a | v) < 256 {
            for (to, from) in to.iter_mut().zip(from) {
                *to = *from as u8;
            }
        } else {
            for (to, from) in to.iter_mut().zip(from) {
                *to = one(*from);
            }
        }
    }
    for (to, from) in out_rest.iter_mut().zip(rest) {
        *to = one(*from);
    }
}

/// Checksum of two pieces from the checksum of each and the length of the second.
fn join_adler(a: u32, b: u32, len: usize) -> u32 {
    const BASE: u64 = 65521;
    let (a1, a2) = (u64::from(a & 0xffff), u64::from(a >> 16));
    let (b1, b2) = (u64::from(b & 0xffff), u64::from(b >> 16));
    let len = len as u64 % BASE;
    let low = (a1 + b1 + BASE - 1) % BASE;
    let high = (a2 + b2 + len * (a1 + BASE - 1)) % BASE;
    (high << 16 | low) as u32
}

/// Returns the checksum of the output and the bit where the stream ends.
fn inflate_parallel(src: &[u8], out: &mut [u8], count: usize) -> Option<(u32, usize)> {
    let total = src.len() * 8;
    let share = |i: usize| total / count * i;
    let until = |i: usize| if i + 1 == count { total } else { share(i + 1) };
    let average = out.len() / count;
    let size = out.len();
    let first = Mutex::new((&mut *out, None));
    let parts: Vec<_> = (0..count).map(|_| Mutex::new(None)).collect();
    let ok = parallel_for(count, &|i| {
        if i == 0 {
            // Nothing is unknown here.
            let mut first = first.lock().unwrap();
            let (out, result) = &mut *first;
            let (mut bits, mut at) = (Bits::new(src, 0), 0);
            let last = blocks(
                &mut bits,
                out,
                &mut at,
                until(0),
                &mut Tables::new(),
                |_, _| None,
            );
            *result = last.map(|last| (at, bits.position(), last));
        } else if let Some(start) = find_block(src, share(i), until(i)) {
            // A wrong start must not use up all memory.
            let limit = (average * 8).max(4 << 20).min(size);
            let part = Part::decode(src, start, until(i), average * 3 / 2, limit);
            *parts[i].lock().unwrap() = part;
        }
    });
    let (mut done, mut end, mut last) = first.into_inner().ok()?.1?;
    if !ok {
        return None;
    }
    let head = done;

    // Put the parts that fit together in order, each with the 32 KiB before it.
    let mut window = Box::new([0u8; WINDOW]);
    let known = head.min(WINDOW);
    window[WINDOW - known..].copy_from_slice(&out[head - known..head]);
    if known < WINDOW && !last {
        // Cannot tell a reference to before the start of the stream from a valid one.
        return None;
    }
    let mut rest = parts
        .into_iter()
        .filter_map(|p| p.into_inner().ok()?)
        .peekable();
    let mut pieces = Vec::new();
    while !last {
        while rest.next_if(|p| p.start < end).is_some() {}
        let mut part = match rest.next_if(|p| p.start == end) {
            Some(part) => part,
            None => {
                // Blocks that `find_block` does not see.
                let until = rest.peek().map_or(total, |p| p.start);
                Part::decode(src, end, until, PART * 4, size - done)?
            }
        };
        (end, last) = (part.end, part.last);
        if part.len > size - done {
            return None;
        }
        done += part.len;
        let mut next = window.clone();
        let output = part.output();
        let new = output.len().min(WINDOW);
        next.copy_within(new.., 0);
        resolve(
            &output[output.len() - new..],
            &window,
            &mut next[WINDOW - new..],
        );
        pieces.push((part, std::mem::replace(&mut window, next)));
    }
    if done != size {
        return None;
    }

    let (head, mut left) = out.split_at_mut(head);
    let mut jobs = vec![Mutex::new((head, None, 0))];
    for piece in pieces {
        let (to, more) = left.split_at_mut(piece.0.len);
        left = more;
        jobs.push(Mutex::new((to, Some(piece), 0)));
    }
    let ok = parallel_for(jobs.len(), &|i| {
        let mut job = jobs[i].lock().unwrap();
        let (to, piece, sum) = &mut *job;
        if let Some((mut part, window)) = piece.take() {
            resolve(part.output(), &window, to);
        }
        *sum = simd_adler32::adler32(&&**to);
    });
    let sum = jobs.into_iter().try_fold(1, |sum, job| {
        let (to, _, part) = job.into_inner().ok()?;
        Some(join_adler(sum, part, to.len()))
    });
    Some((sum.filter(|_| ok)?, end))
}

/// Decompress a complete zlib stream to exactly `out.len()` bytes. Returns false for anything
/// else, and leaves `out` in an undefined state then.
pub fn zlib(src: &[u8], out: &mut [u8]) -> bool {
    let count = (src.len() / PART).min(worker_count() + 1);
    zlib_with(src, out, if src.len() < PARALLEL { 1 } else { count })
}
fn zlib_with(src: &[u8], out: &mut [u8], count: usize) -> bool {
    let Some((&[method, flags], data)) = src.split_first_chunk::<2>() else {
        return false;
    };
    let head = u16::from_be_bytes([method, flags]);
    if method & 15 != 8 || method >> 4 > 7 || head % 31 != 0 || flags & 32 != 0 {
        return false;
    }
    let parallel = if count > 1 {
        inflate_parallel(data, out, count)
    } else {
        None
    };
    let result = parallel.or_else(|| {
        let (mut bits, mut at) = (Bits::new(data, 0), 0);
        let until = usize::MAX;
        blocks(
            &mut bits,
            out,
            &mut at,
            until,
            &mut Tables::new(),
            |_, _| None,
        )?;
        (at == out.len()).then(|| (simd_adler32::adler32(&&*out), bits.position()))
    });
    result.is_some_and(|(sum, end)| {
        let end = end.div_ceil(8);
        data.get(end..end + 4) == Some(&sum.to_be_bytes())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    struct Random(u64);
    impl Random {
        fn next(&mut self, below: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 20) as usize % below
        }
        /// Noise, runs, repeats near and far, and flat areas.
        fn data(&mut self, len: usize) -> Vec<u8> {
            let mut out = Vec::with_capacity(len + 70000);
            while out.len() < len {
                let most = [20, 300, 5000, 60000][self.next(4)];
                let n = 1 + self.next(most);
                let mask = [255, 15, 3, 63][self.next(4)];
                match self.next(4) {
                    0 | 1 => out.extend((0..n).map(|_| self.next(256) as u8 & mask)),
                    2 => out.extend(std::iter::repeat_n(mask, n)),
                    _ if out.is_empty() => {}
                    _ => {
                        let most = [8, 40, 32768][self.next(3)];
                        let distance = 1 + self.next(out.len().min(most));
                        (0..n).for_each(|_| out.push(out[out.len() - distance]));
                    }
                }
            }
            out.truncate(len);
            out
        }
    }
    fn compress(data: &[u8], level: u32, flush: usize) -> Vec<u8> {
        let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::new(level));
        for part in data.chunks(flush) {
            z.write_all(part).unwrap();
            if part.len() == flush {
                z.flush().unwrap();
            }
        }
        z.finish().unwrap()
    }

    #[test]
    fn streams_match_with_any_number_of_parts() {
        let mut random = Random(0x9e37_79b9_7f4a_7c15);
        // Without optimization, this would take most of the time of all tests.
        for round in 0..if cfg!(debug_assertions) { 12 } else { 60 } {
            let len = [0, 1, 300, 40_000, 400_000, 1_500_000][round % 6] + random.next(1000);
            let data = random.data(len);
            let flush = [usize::MAX, 70_000, 9_000][random.next(3)];
            let z = compress(&data, [0, 1, 6, 6, 9][random.next(5)], flush);
            let mut out = vec![7; len];
            for parts in [1, 2, 3, 9] {
                out.fill(7);
                assert!(zlib_with(&z, &mut out, parts), "{round} {parts}");
                assert!(out == data, "{round} {parts}");
            }
            assert!(!zlib(&z, &mut vec![0; len + 1]));
            assert!(len == 0 || !zlib(&z, &mut vec![0; len - 1]));
            assert!(!zlib(&z[..z.len() - 1], &mut out));
        }
    }

    #[test]
    fn damaged_streams_are_judged_like_flate2_does() {
        let mut random = Random(0x1234_5678_9abc_def1);
        let data = random.data(150_000);
        let good = compress(&data, 6, usize::MAX);
        let small = compress(&data[..2000], 6, usize::MAX);
        for round in 0..1500 {
            let (mut z, len) = if round % 10 == 0 {
                (good.clone(), data.len())
            } else {
                (small.clone(), 2000)
            };
            // Mostly the head of the first block, where the codes are.
            let end = if round % 3 == 0 { z.len() } else { 90 };
            for _ in 0..1 + random.next(3) {
                z[random.next(end)] ^= 1 << random.next(8);
            }
            let mut expected = vec![0; len];
            let mut reference = flate2::read::ZlibDecoder::new(&z[..]);
            let valid = reference.read_exact(&mut expected).is_ok()
                && matches!(reference.read(&mut [0]), Ok(0));
            for parts in [1, 4] {
                let mut out = vec![0; len];
                assert_eq!(zlib_with(&z, &mut out, parts), valid, "{round}");
                assert!(!valid || out == expected);
            }
        }
    }
}
