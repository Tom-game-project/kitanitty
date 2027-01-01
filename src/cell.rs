//! A screen cell in 16 bytes: one word for the character and attributes, three for colors. A cell
//! of all zeros is blank.
use arrayvec::ArrayString;
use std::{collections::HashMap, hash::BuildHasherDefault, sync::RwLock};

/// Base character and combining marks. A Kitty placeholder needs at most 16 bytes.
pub type Text = ArrayString<24>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct Color(u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorKind {
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}
impl Color {
    pub const DEFAULT: Self = Self(0);
    #[inline(always)]
    pub const fn indexed(n: u8) -> Self {
        Self(1 << 24 | n as u32)
    }
    #[inline(always)]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self(2 << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32)
    }
    #[inline(always)]
    pub const fn kind(self) -> ColorKind {
        let [n, r, g, b] = self.0.to_be_bytes();
        match n {
            0 => ColorKind::Default,
            1 => ColorKind::Indexed(b),
            _ => ColorKind::Rgb(r, g, b),
        }
    }
    /// The number that Kitty placeholders store in a color.
    pub const fn number(self) -> u32 {
        self.0 & 0xff_ffff
    }
}

// Layout of `Cell::head`: character (or cluster number), width, flags, attributes.
const CHAR: u32 = (1 << 21) - 1;
const WIDTH: u32 = 3 << 21;
/// Widths are stored so that zero means one column.
const SPACER: u32 = 1 << 21;
const WIDE: u32 = 2 << 21;
const WRAPPED: u32 = 1 << 23;
const CLUSTER: u32 = 1 << 24;
pub const BOLD: u32 = 1 << 25;
pub const DIM: u32 = 1 << 26;
pub const ITALIC: u32 = 1 << 27;
pub const UNDERLINE: u32 = 1 << 28;
pub const INVERSE: u32 = 1 << 29;
pub const HIDDEN: u32 = 1 << 30;
pub const STRIKE: u32 = 1 << 31;
const ATTRS: u32 = !(CHAR | WIDTH | WRAPPED | CLUSTER);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    attrs: u32,
    pub fg: Color,
    pub bg: Color,
    pub ul: Color,
}
impl Style {
    #[inline(always)]
    pub fn has(self, attrs: u32) -> bool {
        self.attrs & attrs != 0
    }
    #[inline(always)]
    pub fn set(&mut self, attrs: u32, on: bool) {
        self.attrs = self.attrs & !attrs | if on { attrs } else { 0 };
    }
    #[cfg(test)]
    pub fn colors(self) -> ((u8, u8, u8), (u8, u8, u8)) {
        crate::config::Palette::DEFAULT.style_colors(self)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C, align(16))]
pub struct Cell {
    head: u32,
    fg: Color,
    bg: Color,
    ul: Color,
}
impl Cell {
    #[inline(always)]
    pub const fn blank(bg: Color) -> Self {
        Self {
            head: 0,
            fg: Color::DEFAULT,
            bg,
            ul: Color::DEFAULT,
        }
    }
    #[inline(always)]
    fn with(head: u32, style: Style) -> Self {
        Self {
            head: head | style.attrs,
            fg: style.fg,
            bg: style.bg,
            ul: style.ul,
        }
    }
    /// A character of one column.
    #[inline(always)]
    pub fn ascii(byte: u8, style: Style) -> Self {
        Self::with(byte.into(), style)
    }
    #[inline(always)]
    pub fn new(ch: char, width: usize, style: Style) -> Self {
        let wide = if width == 2 { WIDE } else { 0 };
        Self::with(ch as u32 | wide, style)
    }
    /// The right half of a wide character.
    #[inline(always)]
    pub fn spacer(style: Style) -> Self {
        Self::with(SPACER, style)
    }
    #[inline(always)]
    pub fn width(&self) -> u8 {
        [1, 0, 2, 1][((self.head & WIDTH) >> 21) as usize]
    }
    #[inline(always)]
    pub fn is_spacer(&self) -> bool {
        self.head & WIDTH == SPACER
    }
    /// The line continues in the next row.
    pub fn wrapped(&self) -> bool {
        self.head & WRAPPED != 0
    }
    pub fn set_wrapped(&mut self) {
        self.head |= WRAPPED;
    }
    #[inline(always)]
    pub fn style(&self) -> Style {
        Style {
            attrs: self.head & ATTRS,
            fg: self.fg,
            bg: self.bg,
            ul: self.ul,
        }
    }
    #[inline(always)]
    pub fn has_style(&self, style: Style) -> bool {
        let pair = |a: u32, b: Color| u64::from(a) | u64::from(b.0) << 32;
        let first = pair(self.head & ATTRS, self.fg) ^ pair(style.attrs, style.fg);
        let second = pair(self.bg.0, self.ul) ^ pair(style.bg.0, style.ul);
        first | second == 0
    }
    /// The character if it is ASCII and can be seen.
    #[inline(always)]
    pub fn ascii_char(&self) -> Option<u8> {
        let code = self.head & (CHAR | CLUSTER);
        (0x21..0x7f).contains(&code).then_some(code as u8)
    }
    /// The only character of the cell, `'\0'` without one, or None for a cluster.
    #[inline(always)]
    pub fn single(&self) -> Option<char> {
        if self.head & CLUSTER != 0 {
            return None;
        }
        char::from_u32(self.head & CHAR)
    }
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.head & (CHAR | CLUSTER) == 0
    }
    /// Nothing to see but the background.
    #[inline(always)]
    pub fn is_blank(&self) -> bool {
        matches!(self.single(), Some('\0' | ' '))
    }
    pub fn text(&self) -> Text {
        match self.single() {
            None => cluster(self.head & CHAR),
            Some('\0') => Text::new(),
            Some(ch) => {
                let mut text = Text::new();
                text.push(ch);
                text
            }
        }
    }
    pub fn first(&self) -> Option<char> {
        match self.single() {
            None => cluster(self.head & CHAR).chars().next(),
            Some('\0') => None,
            ch => ch,
        }
    }
    /// Append a combining mark.
    pub fn push(&mut self, mark: char) {
        let content = self.head & (CHAR | CLUSTER);
        if content == 0 {
            self.head |= mark as u32;
        } else if let Some(id) = append(content, self, mark) {
            self.head = self.head & !CHAR | CLUSTER | id;
        }
    }
}

/// Characters with combining marks, numbered in order of appearance and shared by all grids, so
/// that equal cells have equal numbers. Entries stay: the limit only matters to programs that
/// make up endless combinations, whose further marks are dropped.
#[derive(Default)]
struct Clusters {
    /// By previous content and mark.
    ids: HashMap<u64, u32, BuildHasherDefault<Mix>>,
    texts: Vec<Text>,
}
const MAX_CLUSTERS: usize = 1 << 20;
static CLUSTERS: RwLock<Option<Clusters>> = RwLock::new(None);

fn cluster(id: u32) -> Text {
    let all = CLUSTERS.read().unwrap();
    all.as_ref()
        .map_or_else(Text::new, |c| c.texts[id as usize])
}
fn append(content: u32, cell: &Cell, mark: char) -> Option<u32> {
    let key = u64::from(content) << 32 | u64::from(mark);
    if let Some(&id) = (CLUSTERS.read().unwrap().as_ref()).and_then(|c| c.ids.get(&key)) {
        return Some(id);
    }
    let mut text = cell.text();
    text.try_push(mark).ok()?;
    let mut all = CLUSTERS.write().unwrap();
    let all = all.get_or_insert_default();
    let id = all.texts.len();
    if id >= MAX_CLUSTERS {
        return None;
    }
    // Only the I/O thread appends, but tests run several.
    Some(*all.ids.entry(key).or_insert_with(|| {
        all.texts.push(text);
        id as u32
    }))
}
#[derive(Default)]
struct Mix(u64);
impl std::hash::Hasher for Mix {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!("only for u64 keys");
    }
    fn write_u64(&mut self, n: u64) {
        let n = n.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.0 = n ^ n >> 32;
    }
}

/// Lines that left the screen, oldest first. They are packed: a run of cells with one style takes
/// a header and one byte per ASCII character. That keeps heavy output within the CPU caches, and
/// a long history small.
#[derive(Debug, Default)]
pub struct History {
    lines: std::collections::VecDeque<Line>,
    pages: std::collections::VecDeque<Page>,
    /// Number of the first page.
    first_page: u32,
    spare: Vec<u8>,
}
#[derive(Debug, Clone, Copy)]
struct Line {
    stamp: u64,
    page: u32,
    start: u32,
    end: u32,
    cols: u32,
}
#[derive(Debug, Default)]
struct Page {
    data: Vec<u8>,
    lines: usize,
}
const PAGE: usize = 1 << 16;
/// Style, then the number of cells with the top bit set if they take four bytes each.
const RUN: usize = 20;
const LONG: u32 = 1 << 31;

impl History {
    pub fn len(&self) -> usize {
        self.lines.len()
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    /// Stamp and length of a line.
    pub fn info(&self, line: usize) -> (u64, usize) {
        (self.lines[line].stamp, self.lines[line].cols as usize)
    }
    fn pop(&mut self) {
        if self.lines.pop_front().is_none() {
            return;
        }
        self.pages[0].lines -= 1;
        if self.pages[0].lines == 0 && self.pages.len() > 1 {
            self.spare = self.pages.pop_front().unwrap().data;
            self.first_page += 1;
        }
    }
    /// Append a line whose cells after `cells` up to `cols` are blank.
    pub fn push(&mut self, cells: &[Cell], cols: usize, stamp: u64, limit: usize) {
        if limit == 0 {
            return;
        }
        while self.lines.len() >= limit {
            self.pop();
        }
        // Room for the worst case, a style per cell.
        let most = cells.len() * (RUN + 4);
        let fits = |p: &Page| p.data.capacity() - p.data.len() >= most;
        if !self.pages.back().is_some_and(fits) {
            let mut data = std::mem::take(&mut self.spare);
            data.clear();
            data.reserve(most.max(PAGE));
            self.pages.push_back(Page { data, lines: 0 });
        }
        let number = self.first_page + self.pages.len() as u32 - 1;
        let page = self.pages.back_mut().unwrap();
        let start = page.data.len();
        pack(cells, &mut page.data);
        page.lines += 1;
        self.lines.push_back(Line {
            stamp,
            page: number,
            start: start as u32,
            end: page.data.len() as u32,
            cols: cols as u32,
        });
    }
    /// Append the cells of a line. Blank cells at its end may be missing.
    pub fn read(&self, line: usize, out: &mut Vec<Cell>) {
        let line = self.lines[line];
        let page = &self.pages[(line.page - self.first_page) as usize];
        let mut data = &page.data[line.start as usize..line.end as usize];
        while let Some((run, rest)) = data.split_first_chunk::<RUN>() {
            let word = |i: usize| u32::from_ne_bytes(run[i * 4..i * 4 + 4].try_into().unwrap());
            let cell = |head: u32| Cell {
                head: head | word(0),
                fg: Color(word(1)),
                bg: Color(word(2)),
                ul: Color(word(3)),
            };
            let count = (word(4) & !LONG) as usize;
            if word(4) & LONG != 0 {
                let (heads, next) = rest.split_at(count * 4);
                let heads = heads.as_chunks::<4>().0.iter();
                out.extend(heads.map(|h| cell(u32::from_ne_bytes(*h))));
                data = next;
            } else {
                let (bytes, next) = rest.split_at(count);
                out.extend(bytes.iter().map(|&b| cell(b.into())));
                data = next;
            }
        }
    }
    #[cfg(test)]
    pub fn text(&self, line: usize) -> String {
        let mut cells = Vec::new();
        self.read(line, &mut cells);
        cells.iter().map(|c| c.text().to_string()).collect()
    }
}

/// Write `cells` as runs. `out` must have room for `RUN + 4` bytes per cell.
#[inline]
fn pack(cells: &[Cell], out: &mut Vec<u8>) {
    assert!(out.capacity() - out.len() >= cells.len() * (RUN + 4));
    let mut rest = cells;
    while let Some(first) = rest.first() {
        let style = first.style();
        let at = out.len();
        // SAFETY: every run takes a header and at most four bytes per cell, which is within the
        // capacity checked above. The length is set to what was written.
        unsafe {
            let header = out.as_mut_ptr().add(at);
            let data = header.add(RUN);
            let mut count = plain_run(rest, style, data);
            let mut length = count as u32;
            let mut bytes = count;
            // A run that starts with other characters takes everything of the same style.
            if count == 0 {
                #[cfg(target_arch = "x86_64")]
                {
                    count = heads_run(rest, style, data);
                }
                for c in rest[count..].iter().take_while(|c| c.style() == style) {
                    let head = (c.head & !ATTRS).to_ne_bytes();
                    data.add(count * 4).cast::<[u8; 4]>().write(head);
                    count += 1;
                }
                length = count as u32 | LONG;
                bytes = count * 4;
            }
            let words = [style.attrs, style.fg.0, style.bg.0, style.ul.0, length];
            header.cast::<[u32; 5]>().write_unaligned(words);
            out.set_len(at + RUN + bytes);
            rest = &rest[count..];
        }
    }
}
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn style_vector(style: Style) -> std::arch::x86_64::__m128i {
    let [ul, bg, fg, attrs] = [style.ul.0, style.bg.0, style.fg.0, style.attrs].map(|n| n as i32);
    // SAFETY: SSE2 is part of x86-64.
    unsafe { std::arch::x86_64::_mm_set_epi32(ul, bg, fg, attrs) }
}
/// Write the first words of the cells in `style`, four at a time. Returns how many were done.
///
/// # Safety
/// `out` must have room for four bytes per cell.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn heads_run(cells: &[Cell], style: Style, out: *mut u8) -> usize {
    use std::arch::x86_64::*;
    let mut count = 0;
    // SAFETY: SSE2 is part of x86-64, cells are aligned to 16 bytes, and `out` is the caller's.
    unsafe {
        let want = style_vector(style);
        let ignore = _mm_set_epi32(0, 0, 0, !ATTRS as i32);
        for block in cells.as_chunks::<4>().0 {
            let c: [__m128i; 4] = std::array::from_fn(|i| {
                _mm_xor_si128(_mm_load_si128((&raw const block[i]).cast()), want)
            });
            let any = _mm_or_si128(_mm_or_si128(c[0], c[1]), _mm_or_si128(c[2], c[3]));
            let clean = _mm_cmpeq_epi32(_mm_andnot_si128(ignore, any), _mm_setzero_si128());
            if _mm_movemask_epi8(clean) != 0xffff {
                break;
            }
            let heads = _mm_unpacklo_epi64(
                _mm_unpacklo_epi32(c[0], c[1]),
                _mm_unpacklo_epi32(c[2], c[3]),
            );
            _mm_storeu_si128(out.add(count * 4).cast(), heads);
            count += 4;
        }
    }
    count
}
/// Length of the ASCII run in `style` that `cells` start with. Its characters go to `out`.
///
/// # Safety
/// `out` must have room for a byte per cell.
#[inline(always)]
unsafe fn plain_run(cells: &[Cell], style: Style, out: *mut u8) -> usize {
    let mut count = 0;
    #[cfg(target_arch = "x86_64")]
    // SAFETY: SSE2 is part of x86-64, cells are aligned to 16 bytes, and `out` is the caller's.
    unsafe {
        use std::arch::x86_64::*;
        let want = style_vector(style);
        let ignore = _mm_set_epi32(0, 0, 0, 0x7f);
        for block in cells.as_chunks::<8>().0 {
            let c: [__m128i; 8] = std::array::from_fn(|i| {
                _mm_xor_si128(_mm_load_si128((&raw const block[i]).cast()), want)
            });
            let all = |a, b| _mm_or_si128(a, b);
            let any = all(
                all(all(c[0], c[1]), all(c[2], c[3])),
                all(all(c[4], c[5]), all(c[6], c[7])),
            );
            let clean = _mm_cmpeq_epi32(_mm_andnot_si128(ignore, any), _mm_setzero_si128());
            if _mm_movemask_epi8(clean) != 0xffff {
                break;
            }
            // Only the seven bits of the characters are left in the first words.
            let four = |i: usize| {
                _mm_unpacklo_epi64(
                    _mm_unpacklo_epi32(c[i], c[i + 1]),
                    _mm_unpacklo_epi32(c[i + 2], c[i + 3]),
                )
            };
            let words = _mm_packs_epi32(four(0), four(4));
            _mm_storel_epi64(out.add(count).cast(), _mm_packus_epi16(words, words));
            count += 8;
        }
    }
    for c in &cells[count..] {
        if c.style() != style || c.head & !ATTRS & !0x7f != 0 {
            break;
        }
        // SAFETY: at most one byte per cell.
        unsafe { out.add(count).write(c.head as u8) };
        count += 1;
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::char_width;

    #[test]
    fn clusters_are_shared() {
        let mut a = Cell::new('e', 1, Style::default());
        a.push('\u{301}');
        a.push('\u{302}');
        let mut b = Cell::new('e', 1, Style::default());
        b.push('\u{301}');
        assert_ne!(a, b);
        assert_eq!(b.text().as_str(), "e\u{301}");
        b.push('\u{302}');
        assert_eq!(a, b);
        assert_eq!(
            (a.text().as_str(), a.first()),
            ("e\u{301}\u{302}", Some('e'))
        );
        for _ in 0..30 {
            a.push('\u{303}');
        }
        assert_eq!(a.text().len(), 23);
        let mut blank = Cell::default();
        blank.push('\u{301}');
        assert_eq!(
            (blank.text().as_str(), char_width('\u{301}')),
            ("\u{301}", 0)
        );
    }

    #[test]
    fn history_returns_what_was_stored() {
        let mut x = 5u32;
        let mut rand = |n: u32| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 16) % n
        };
        let mut history = History::default();
        let mut expected = std::collections::VecDeque::new();
        for stamp in 0..20_000u64 {
            let mut cells = Vec::new();
            let mut style = Style::default();
            let spread = 1 + rand(40);
            for _ in 0..rand(300) {
                if rand(spread) == 0 {
                    style.set([BOLD, ITALIC, STRIKE][rand(3) as usize], rand(2) == 0);
                    style.bg =
                        [Color::DEFAULT, Color::indexed(3), Color::rgb(1, 2, 3)][rand(3) as usize];
                }
                let ch = ['a', ' ', 'z', '漢', '│', '\u{10eeee}'][rand(6) as usize];
                let mut cell = Cell::new(ch, 1 + rand(2) as usize, style);
                match rand(30) {
                    0 => cell.push('\u{301}'),
                    1 => cell.set_wrapped(),
                    2 => cell = Cell::spacer(style),
                    3 => cell = Cell::blank(style.bg),
                    _ => {}
                }
                cells.push(cell);
            }
            history.push(&cells, 300, stamp, 1000);
            expected.push_back((stamp, cells));
            if expected.len() > 1000 {
                expected.pop_front();
            }
        }
        assert_eq!(history.len(), 1000);
        let mut cells = Vec::new();
        for (i, (stamp, line)) in expected.iter().enumerate() {
            cells.clear();
            history.read(i, &mut cells);
            assert_eq!((&cells, history.info(i)), (line, (*stamp, 300)));
        }
        let held: usize = history.pages.iter().map(|p| p.data.capacity()).sum();
        assert!(held < 1000 * 300 * 25);
        // A plain line costs little more than its text.
        let mut plain = History::default();
        plain.push(&[Cell::ascii(b'x', Style::default()); 80], 200, 1, 10);
        assert_eq!(plain.pages[0].data.len(), 80 + RUN);
    }
}
