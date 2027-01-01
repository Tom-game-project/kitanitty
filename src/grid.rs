use crate::cell::History;
pub use crate::cell::{Cell, Color, Style};
use std::{
    collections::VecDeque,
    ops::{Deref, DerefMut},
    sync::{
        LazyLock,
        atomic::{AtomicU64, Ordering},
    },
};
use unicode_width::UnicodeWidthChar;

/// Display width of a character, 0 for control characters.
pub fn char_width(ch: char) -> usize {
    ch.width().unwrap_or(0)
}
// `char_width` of the whole Basic Multilingual Plane, for bulk text.
static WIDTHS: LazyLock<Box<[u8]>> = LazyLock::new(|| {
    (0..=0xffffu32)
        .map(|c| char::from_u32(c).map_or(0, |c| char_width(c) as u8))
        .collect()
});

/// A line of cells. Two rows with the same stamp have the same content, in any grid, so snapshots
/// and the renderer skip rows they already hold. The stamp moves with the row when it scrolls.
#[derive(Clone, Debug, Default)]
pub struct Row {
    cells: Vec<Cell>,
    /// Cells from here on are blank, in the default color. Most lines are short, and clearing,
    /// copying and storing them stops here.
    used: usize,
    pub stamp: u64,
}
impl Row {
    /// Become a copy of `src`, cut or padded to `cols`. Returns whether anything was copied.
    fn sync_from(&mut self, src: &Row, cols: usize, stamps: &mut Stamps) -> bool {
        if src.cells.len() == cols {
            if self.stamp == src.stamp && self.cells.len() == cols {
                return false;
            }
            self.set_len(cols);
            self.cells[..src.used].copy_from_slice(&src.cells[..src.used]);
            self.shrink_used(src.used);
            self.stamp = src.stamp;
        } else {
            self.cells.clear();
            self.cells
                .extend_from_slice(&src.cells[..src.cells.len().min(cols)]);
            self.fit(cols, stamps);
        }
        true
    }
    /// The same for a line of the history.
    fn sync_from_history(
        &mut self,
        history: &History,
        line: usize,
        cols: usize,
        stamps: &mut Stamps,
    ) -> bool {
        let (stamp, len) = history.info(line);
        if len == cols && self.stamp == stamp && self.cells.len() == cols {
            return false;
        }
        self.cells.clear();
        history.read(line, &mut self.cells);
        if len == cols {
            self.cells.resize(cols, Cell::default());
            self.used = cols;
            self.stamp = stamp;
        } else {
            self.cells.truncate(cols);
            self.fit(cols, stamps);
        }
        true
    }
    fn set_len(&mut self, cols: usize) {
        if self.cells.len() != cols {
            self.cells.resize(cols, Cell::default());
            self.used = self.used.min(cols);
        }
    }
    /// Blank the cells between `used` and the previous end.
    #[inline(always)]
    fn shrink_used(&mut self, used: usize) {
        if used < self.used {
            self.cells[used..self.used].fill(Cell::default());
        }
        self.used = used;
    }
    fn fit(&mut self, cols: usize, stamps: &mut Stamps) {
        self.cells.resize(cols, Cell::default());
        if self.cells[cols - 1].width() == 2 {
            self.cells[cols - 1] = Cell::default();
        }
        self.used = cols;
        self.stamp = stamps.next();
    }
    /// Turn into an empty line, reusing the allocation.
    #[inline]
    fn blank(&mut self, cols: usize, bg: Color, stamps: &mut Stamps) {
        self.set_len(cols);
        if bg == Color::DEFAULT {
            self.shrink_used(0);
        } else {
            self.cells.fill(Cell::blank(bg));
            self.used = cols;
        }
        self.stamp = stamps.next();
    }
    /// Blank a part of the line.
    fn erase(&mut self, range: std::ops::Range<usize>, bg: Color) {
        if bg == Color::DEFAULT && range.end >= self.used {
            self.shrink_used(self.used.min(range.start));
        } else {
            self[range].fill(Cell::blank(bg));
        }
    }
    /// Cells that may show something.
    #[inline(always)]
    pub fn used(&self) -> &[Cell] {
        &self.cells[..self.used]
    }
    /// Writable cells for text that ends before column `end`.
    #[inline(always)]
    fn text_until(&mut self, end: usize) -> &mut [Cell] {
        self.used = self.used.max(end);
        &mut self.cells
    }
}
/// Source of row stamps. Every grid has its own range, so stamps are unique across grids without
/// an atomic operation per change.
#[derive(Debug)]
struct Stamps(u64);
impl Stamps {
    fn new() -> Self {
        static GRIDS: AtomicU64 = AtomicU64::new(1);
        Self(GRIDS.fetch_add(1, Ordering::Relaxed) << 40)
    }
    #[inline(always)]
    fn next(&mut self) -> u64 {
        self.0 += 1;
        self.0
    }
}
impl PartialEq for Row {
    fn eq(&self, other: &Self) -> bool {
        self.cells == other.cells
    }
}
impl Deref for Row {
    type Target = [Cell];
    #[inline(always)]
    fn deref(&self) -> &[Cell] {
        &self.cells
    }
}
impl DerefMut for Row {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [Cell] {
        self.used = self.cells.len();
        &mut self.cells
    }
}

fn blank_rows(cols: usize, rows: usize, stamps: &mut Stamps) -> VecDeque<Row> {
    (0..rows)
        .map(|_| blank_row(cols, Color::DEFAULT, stamps))
        .collect()
}
fn blank_row(cols: usize, bg: Color, stamps: &mut Stamps) -> Row {
    let mut row = Row::default();
    row.blank(cols, bg, stamps);
    row
}

#[derive(Debug)]
pub struct Grid {
    stamps: Stamps,
    pub cols: usize,
    pub rows: usize,
    pub cell_w: usize,
    pub cell_h: usize,
    pub cells: VecDeque<Row>,
    pub cursor_x: usize,
    pub cursor_y: usize,
    pub kitty: crate::kitty::Kitty,
    pub images: Vec<crate::graphics::Placement>,
    /// Keep deleted images until they are replaced. On during synchronized updates.
    pub hold_removed: bool,
    /// Last time a synchronized update placed an image.
    pub placed_at: Option<std::time::Instant>,
    pub erase_bg: Color,
    pub keyboard_flags: u8,
    pub keyboard_stack: arrayvec::ArrayVec<u8, 16>,
    pub cursor_shape: u8,
    pub autowrap: bool,
    pub origin: bool,
    pub cursor_visible: bool,
    pub has_text: bool,
    pub scrollback: History,
    pub scrollback_limit: usize,
    pub scroll_offset: usize,
    pub scroll_top: usize,
    pub scroll_bottom: usize,
    pub wrap_pending: bool,
}
/// First character of `bytes` and its size, if it is valid UTF-8 or a single ASCII character
/// between others.
#[inline(always)]
fn decode(bytes: &[u8]) -> Option<(char, usize)> {
    let next = |i: usize| match bytes.get(i) {
        Some(b @ 0x80..=0xbf) => Some(u32::from(b & 0x3f)),
        _ => None,
    };
    let first = u32::from(*bytes.first()?);
    // The smallest character of each size rules out overlong forms, `from_u32` the rest.
    let (ch, least, size) = match first {
        0xe0..=0xef => (first << 12 & 0xf000 | next(1)? << 6 | next(2)?, 0x800, 3),
        0xc2..=0xdf => (first << 6 & 0x7c0 | next(1)?, 0x80, 2),
        0xf0..=0xf4 => {
            let low = next(1)? << 12 | next(2)? << 6 | next(3)?;
            (first << 18 & 0x1c_0000 | low, 0x1_0000, 4)
        }
        0x20..=0x7e if bytes.get(1).is_some_and(|b| *b >= 0x80) => (first, 0, 1),
        _ => return None,
    };
    Some((char::from_u32(ch).filter(|_| ch >= least)?, size))
}

impl Grid {
    /// Mark a row as changed. Has to follow every direct change to its cells.
    #[inline(always)]
    pub fn touch(&mut self, y: usize) {
        self.cells[y].stamp = self.stamps.next();
    }
    pub fn set_cell_size(&mut self, cell_w: usize, cell_h: usize) {
        self.cell_w = cell_w.max(1);
        self.cell_h = cell_h.max(1);
    }
    pub fn scroll_view(&mut self, delta: isize) -> bool {
        let max_off = self.scrollback.len();
        let next = if delta >= 0 {
            self.scroll_offset
                .saturating_add(delta as usize)
                .min(max_off)
        } else {
            self.scroll_offset.saturating_sub(delta.unsigned_abs())
        };
        let changed = next != self.scroll_offset;
        self.scroll_offset = next;
        changed
    }
    pub fn reset_scroll_view(&mut self) -> bool {
        let changed = self.scroll_offset != 0;
        self.scroll_offset = 0;
        changed
    }
    /// Whether drawing `other` instead would look the same.
    pub fn same_view(&self, other: &Self) -> bool {
        let cursor =
            |g: &Self| (g.cursor_visible).then_some((g.cursor_x, g.cursor_y, g.cursor_shape));
        let place = |p: &crate::graphics::Placement| {
            (
                p.image.key,
                p.x,
                p.y,
                p.w,
                p.h,
                p.src.map(f32::to_bits),
                p.id,
                p.z,
            )
        };
        self.cols == other.cols
            && cursor(self) == cursor(other)
            && (self.cells.iter().map(|r| r.stamp)).eq(other.cells.iter().map(|r| r.stamp))
            && self
                .images
                .iter()
                .map(place)
                .eq(other.images.iter().map(place))
    }
    /// Copy what is visible, touching only rows that changed since `dst` was last filled.
    /// Returns the number of copied rows.
    pub fn visible_snapshot_into(&self, dst: &mut Self) -> usize {
        let off = self.scroll_offset.min(self.scrollback.len());
        dst.cell_w = self.cell_w;
        dst.cell_h = self.cell_h;
        dst.cols = self.cols;
        dst.rows = self.rows;
        dst.cells.truncate(self.rows);
        while dst.cells.len() < self.rows {
            dst.cells.push_back(Row::default());
        }
        let mut copied = 0;
        for (y, row) in dst.cells.iter_mut().enumerate() {
            let changed = if y < off {
                let line = self.scrollback.len() - off + y;
                row.sync_from_history(&self.scrollback, line, self.cols, &mut dst.stamps)
            } else {
                row.sync_from(&self.cells[y - off], self.cols, &mut dst.stamps)
            };
            copied += usize::from(changed);
        }
        dst.images.clear();
        for p in &self.images {
            if p.y + (off as i32) < self.rows as i32 {
                let mut shifted = p.clone();
                shifted.y += off as i32;
                dst.images.push(shifted);
            }
        }
        self.kitty
            .resolve_virtual(&dst.cells, self.cell_w, self.cell_h, &mut dst.images);
        dst.has_text = self.has_text || off > 0;
        dst.cursor_x = self.cursor_x;
        dst.cursor_y = (self.cursor_y + off).min(self.rows - 1);
        dst.cursor_visible = self.cursor_visible && self.cursor_y + off < self.rows;
        dst.scroll_offset = off;
        dst.erase_bg = self.erase_bg;
        dst.keyboard_flags = self.keyboard_flags;
        dst.cursor_shape = self.cursor_shape;
        dst.autowrap = self.autowrap;
        dst.origin = self.origin;
        dst.scroll_top = self.scroll_top;
        dst.scroll_bottom = self.scroll_bottom;
        dst.wrap_pending = self.wrap_pending;
        copied
    }
    #[cfg(test)]
    pub fn visible_snapshot(&self) -> Self {
        let mut snap = Self::new(self.cols, self.rows, 0);
        self.visible_snapshot_into(&mut snap);
        snap
    }
    pub fn new(cols: usize, rows: usize, scrollback_limit: usize) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let mut stamps = Stamps::new();
        Self {
            cols,
            rows,
            cell_w: crate::graphics::CW,
            cell_h: crate::graphics::CH,
            cells: blank_rows(cols, rows, &mut stamps),
            stamps,
            cursor_x: 0,
            cursor_y: 0,
            kitty: Default::default(),
            images: vec![],
            hold_removed: false,
            placed_at: None,
            erase_bg: Color::DEFAULT,
            keyboard_flags: 0,
            keyboard_stack: Default::default(),
            cursor_shape: 0,
            autowrap: true,
            origin: false,
            cursor_visible: true,
            has_text: false,
            scrollback: History::default(),
            scrollback_limit,
            scroll_offset: 0,
            scroll_top: 0,
            scroll_bottom: rows - 1,
            wrap_pending: false,
        }
    }
    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.max(1);
        let rows = rows.max(1);
        for row in &mut self.cells {
            if row.len() != cols {
                row.fit(cols, &mut self.stamps);
            }
        }
        self.cells.truncate(rows);
        let missing = rows - self.cells.len();
        self.cells
            .extend(blank_rows(cols, missing, &mut self.stamps));
        self.cols = cols;
        self.rows = rows;
        self.cursor_x = self.cursor_x.min(cols - 1);
        self.cursor_y = self.cursor_y.min(rows - 1);
        self.scroll_offset = self.scroll_offset.min(self.scrollback.len());
        self.scroll_top = 0;
        self.scroll_bottom = rows - 1;
        self.wrap_pending = false;
    }
    pub fn scroll_up(&mut self, count: usize) {
        if !self.images.is_empty() {
            self.shift_images(
                self.scroll_top,
                self.scroll_bottom,
                -(count.min(self.rows) as i32),
            );
        }
        let full_screen = self.scroll_top == 0 && self.scroll_bottom == self.rows - 1;
        let bg = self.erase_bg;
        let lines = count.min(self.scroll_bottom - self.scroll_top + 1);
        for _ in 0..lines {
            if full_screen {
                // The line on top becomes the new one at the bottom, while it is still cached.
                let mut row = self.cells.pop_front().unwrap();
                let cells = &row.cells[..row.used];
                self.scrollback
                    .push(cells, row.cells.len(), row.stamp, self.scrollback_limit);
                row.blank(self.cols, bg, &mut self.stamps);
                self.cells.push_back(row);
            } else {
                let mut row = self.cells.remove(self.scroll_top).unwrap();
                row.blank(self.cols, bg, &mut self.stamps);
                self.cells.insert(self.scroll_bottom, row);
            }
        }
        if full_screen && self.scrollback_limit > 0 && self.scroll_offset > 0 {
            self.scroll_offset = (self.scroll_offset + lines).min(self.scrollback.len());
        }
        self.has_text |= self.erase_bg != Color::DEFAULT;
    }
    pub fn scroll_down(&mut self, count: usize) {
        if !self.images.is_empty() {
            self.shift_images(
                self.scroll_top,
                self.scroll_bottom,
                count.min(self.rows) as i32,
            );
        }
        let bg = self.erase_bg;
        for _ in 0..count.min(self.scroll_bottom - self.scroll_top + 1) {
            let mut removed = self.cells.remove(self.scroll_bottom).unwrap();
            removed.blank(self.cols, bg, &mut self.stamps);
            self.cells.insert(self.scroll_top, removed);
        }
        self.has_text |= self.erase_bg != Color::DEFAULT;
    }
    pub fn linefeed(&mut self) {
        self.wrap_pending = false;
        if self.cursor_y == self.scroll_bottom {
            self.scroll_up(1);
        } else {
            self.cursor_y = (self.cursor_y + 1).min(self.rows - 1);
        }
    }
    #[inline]
    pub fn put_ascii(&mut self, mut bytes: &[u8], style: Style) {
        while !bytes.is_empty() {
            if self.autowrap && self.wrap_pending {
                self.cells[self.cursor_y][self.cols - 1].set_wrapped();
                self.cursor_x = 0;
                self.linefeed();
            }
            let x = self.cursor_x;
            let cols = self.cols;
            let take = bytes.len().min(cols - x);
            let bg = self.erase_bg;
            let row = &mut self.cells[self.cursor_y];
            row.stamp = self.stamps.next();
            let row = &mut row.text_until((x + take + 1).min(cols))[..cols];
            if x > 0 && row[x].is_spacer() {
                row[x - 1] = Cell::blank(bg);
            }
            if x + take < cols && row[x + take].is_spacer() {
                row[x + take] = Cell::blank(bg);
            }
            for (cell, &b) in row[x..x + take].iter_mut().zip(&bytes[..take]) {
                *cell = Cell::ascii(b, style);
            }
            self.has_text = true;
            bytes = &bytes[take..];
            if x + take >= cols {
                self.cursor_x = cols - 1;
                self.wrap_pending = self.autowrap;
                if !self.autowrap {
                    if let Some(&last) = bytes.last() {
                        self.cells[self.cursor_y][cols - 1] = Cell::ascii(last, style);
                    }
                    break;
                }
            } else {
                self.cursor_x = x + take;
            }
        }
    }
    /// Print the characters that `bytes` start with, with the same result as `put` for each, one
    /// row segment at a time. Stops at control characters, invalid or incomplete UTF-8, and at
    /// longer ASCII, which `put_ascii` does better. Returns the bytes used and the last character.
    pub fn put_utf8(&mut self, bytes: &[u8], style: Style) -> (usize, Option<char>) {
        let widths = &**WIDTHS;
        let width = |ch: char| match widths.get(ch as usize) {
            Some(&w) => usize::from(w),
            None => char_width(ch),
        };
        let (cols, bg) = (self.cols, self.erase_bg);
        let (mut at, mut last) = (0, None);
        let mut next = decode(bytes);
        while let Some((first, size)) = next {
            let mut w = width(first);
            if w == 0 || self.wrap_pending || self.cursor_x + w > cols {
                self.put(first, style);
                at += size;
                last = Some(first);
                next = decode(&bytes[at..]);
                continue;
            }
            self.touch(self.cursor_y);
            let row = &mut self.cells[self.cursor_y];
            let used = &mut row.used;
            let row = &mut row.cells[..cols];
            let mut x = self.cursor_x;
            if x > 0 && row[x].is_spacer() {
                row[x - 1] = Cell::blank(bg);
            }
            let (mut ch, mut size) = (first, size);
            loop {
                row[x] = Cell::new(ch, w, style);
                if w == 2 {
                    row[x + 1] = Cell::spacer(style);
                }
                x += w;
                at += size;
                next = decode(&bytes[at..]);
                let Some((following, bytes)) = next else {
                    break;
                };
                w = width(following);
                if w == 0 || x + w > cols {
                    break;
                }
                (ch, size) = (following, bytes);
            }
            last = Some(ch);
            if x < cols && row[x].is_spacer() {
                row[x] = Cell::blank(bg);
            }
            *used = (*used).max((x + 1).min(cols));
            self.has_text = true;
            self.cursor_x = x.min(cols - 1);
            self.wrap_pending = x >= cols && self.autowrap;
        }
        (at, last)
    }
    pub fn put(&mut self, ch: char, style: Style) {
        let width = char_width(ch);
        if width == 0 {
            let mut x = if self.wrap_pending {
                self.cursor_x
            } else {
                self.cursor_x.saturating_sub(1)
            };
            if self.cells[self.cursor_y][x].is_spacer() {
                x = x.saturating_sub(1);
            }
            self.cells[self.cursor_y][x].push(ch);
            self.touch(self.cursor_y);
            self.has_text = true;
            return;
        }
        let width = width.min(self.cols);
        if self.autowrap && (self.wrap_pending || self.cursor_x + width > self.cols) {
            self.cells[self.cursor_y][self.cols - 1].set_wrapped();
            self.cursor_x = 0;
            self.linefeed();
        }
        if self.cursor_x + width > self.cols {
            return;
        }
        let x = self.cursor_x;
        let row = &mut self.cells[self.cursor_y];
        if x > 0 && row[x].is_spacer() {
            row[x - 1] = Cell::blank(self.erase_bg);
        }
        if x + width < self.cols && row[x + width].is_spacer() {
            row[x + width] = Cell::blank(self.erase_bg);
        }
        row[x] = Cell::new(ch, width, style);
        if width == 2 {
            row[x + 1] = Cell::spacer(style);
        }
        self.touch(self.cursor_y);
        self.has_text = true;
        if self.cursor_x + width >= self.cols {
            self.cursor_x = self.cols - 1;
            self.wrap_pending = self.autowrap;
        } else {
            self.cursor_x += width;
        }
    }
    pub fn erase_line(&mut self, mode: usize) {
        let (start, end) = match mode {
            1 => (0, self.cursor_x + 1),
            2 => (0, self.cols),
            _ => (self.cursor_x, self.cols),
        };
        self.cells[self.cursor_y].erase(start..end, self.erase_bg);
        self.touch(self.cursor_y);
        self.has_text |= self.erase_bg != Color::DEFAULT;
    }
    pub fn erase_chars(&mut self, columns: std::ops::Range<usize>, bg: Color) {
        self.cells[self.cursor_y].erase(columns, bg);
        self.touch(self.cursor_y);
    }
    pub fn insert_chars(&mut self, count: usize) {
        let x = self.cursor_x;
        let n = count.min(self.cols - x);
        self.cells[self.cursor_y][x..].rotate_right(n);
        self.cells[self.cursor_y][x..x + n].fill(Cell::blank(self.erase_bg));
        self.touch(self.cursor_y);
        self.has_text |= self.erase_bg != Color::DEFAULT;
    }
    pub fn delete_chars(&mut self, count: usize) {
        let x = self.cursor_x;
        let n = count.min(self.cols - x);
        self.cells[self.cursor_y][x..].rotate_left(n);
        self.cells[self.cursor_y][self.cols - n..].fill(Cell::blank(self.erase_bg));
        self.touch(self.cursor_y);
        self.has_text |= self.erase_bg != Color::DEFAULT;
    }
    pub fn insert_lines(&mut self, count: usize) {
        if !(self.scroll_top..=self.scroll_bottom).contains(&self.cursor_y) {
            return;
        }
        self.shift_images(
            self.cursor_y,
            self.scroll_bottom,
            count.min(self.rows) as i32,
        );
        for _ in 0..count.min(self.scroll_bottom - self.cursor_y + 1) {
            self.cells.remove(self.scroll_bottom);
            let blank = blank_row(self.cols, self.erase_bg, &mut self.stamps);
            self.cells.insert(self.cursor_y, blank);
        }
        self.has_text |= self.erase_bg != Color::DEFAULT;
    }
    pub fn delete_lines(&mut self, count: usize) {
        if !(self.scroll_top..=self.scroll_bottom).contains(&self.cursor_y) {
            return;
        }
        self.shift_images(
            self.cursor_y,
            self.scroll_bottom,
            -(count.min(self.rows) as i32),
        );
        for _ in 0..count.min(self.scroll_bottom - self.cursor_y + 1) {
            self.cells.remove(self.cursor_y);
            let blank = blank_row(self.cols, self.erase_bg, &mut self.stamps);
            self.cells.insert(self.scroll_bottom, blank);
        }
        self.has_text |= self.erase_bg != Color::DEFAULT;
    }
    pub fn erase_display(&mut self, mode: usize) {
        match mode {
            3 => {
                self.scrollback.clear();
                self.scroll_offset = 0;
            }
            2 => {
                self.images.clear();
                for row in &mut self.cells {
                    row.erase(0..self.cols, self.erase_bg);
                    row.stamp = self.stamps.next();
                }
                self.has_text = self.erase_bg != Color::DEFAULT;
            }
            1 => {
                for y in 0..self.cursor_y {
                    self.cells[y].erase(0..self.cols, self.erase_bg);
                    self.touch(y);
                }
                self.erase_line(1);
            }
            _ => {
                self.erase_line(0);
                for y in self.cursor_y + 1..self.rows {
                    self.cells[y].erase(0..self.cols, self.erase_bg);
                    self.touch(y);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Parsing speed is bound by writing cells to the scrollback. Measure before growing this.
    #[test]
    fn cell_stays_small() {
        assert_eq!(size_of::<Cell>(), 16);
    }
    #[test]
    fn wide_and_combining() {
        let mut g = Grid::new(4, 2, 2);
        g.put('界', Style::default());
        g.put('\u{301}', Style::default());
        assert_eq!(g.cells[0][0].text().as_str(), "界\u{301}");
        assert_eq!(g.cells[0][1].width(), 0);
    }
    #[test]
    fn scrollback_is_bounded() {
        let mut g = Grid::new(2, 2, 1);
        g.put('a', Style::default());
        g.scroll_up(2);
        assert_eq!(g.scrollback.len(), 1);
    }
    #[test]
    fn full_scroll_recycles_oldest_row() {
        let mut g = Grid::new(3, 2, 1);
        g.put('a', Style::default());
        g.cursor_y = 1;
        g.cursor_x = 0;
        g.put('b', Style::default());
        g.scroll_up(1);
        assert_eq!(g.cells[0][0].text().as_str(), "b");
        assert_eq!(g.scrollback.text(0), "a");
        g.scroll_up(1);
        assert_eq!(g.scrollback.text(0), "b");
        assert!(g.cells[1][0].is_empty());
    }
    #[test]
    fn snapshot_excludes_scrollback() {
        let mut g = Grid::new(2, 2, 5);
        g.put('a', Style::default());
        g.scroll_up(1);
        let visible = g.visible_snapshot();
        assert_eq!(g.scrollback.len(), 1);
        assert!(visible.scrollback.len() == 0);
        assert_eq!(visible.cells, g.cells);
    }
    #[test]
    fn resize_clamps_cursor() {
        let mut g = Grid::new(10, 10, 0);
        g.cursor_x = 9;
        g.cursor_y = 9;
        g.resize(2, 2);
        assert_eq!((g.cursor_x, g.cursor_y), (1, 1));
    }
    #[test]
    fn insert_delete_chars() {
        let mut g = Grid::new(5, 1, 0);
        g.put('a', Style::default());
        g.put('b', Style::default());
        g.cursor_x = 1;
        g.insert_chars(1);
        assert_eq!(g.cells[0][2].text().as_str(), "b");
        g.delete_chars(1);
        assert_eq!(g.cells[0][1].text().as_str(), "b");
    }
    #[test]
    fn scrollback_view_and_anchor() {
        let mut g = Grid::new(4, 2, 10);
        for ch in ['a', 'b', 'c', 'd'] {
            g.cursor_x = 0;
            g.cursor_y = 1;
            g.put(ch, Style::default());
            g.linefeed();
        }
        assert!(g.scrollback.len() >= 3);
        assert!(g.scroll_view(2));
        let mut snap = Grid::new(4, 2, 0);
        g.visible_snapshot_into(&mut snap);
        assert_eq!(snap.scroll_offset, 2);
        assert!(!snap.cursor_visible);
        let top_char = snap.cells[0][0].text().as_str().to_owned();
        assert_eq!(top_char, "b");

        // Scrolling more output keeps viewport anchored to the same line.
        g.cursor_x = 0;
        g.cursor_y = 1;
        g.put('e', Style::default());
        g.linefeed();
        g.visible_snapshot_into(&mut snap);
        assert_eq!(snap.cells[0][0].text().as_str(), "b");

        // Resizing while scrolled handles narrower width safely.
        g.resize(2, 2);
        g.visible_snapshot_into(&mut snap);
        assert_eq!(snap.cols, 2);
        assert_eq!(snap.cells[0][0].text().as_str(), "b");

        // Reset returns to live bottom.
        assert!(g.reset_scroll_view());
        g.visible_snapshot_into(&mut snap);
        assert_eq!(snap.scroll_offset, 0);
        assert!(snap.cursor_visible);
    }

    /// Work per frame has to follow the size of the change, not of the screen.
    #[test]
    fn snapshot_copies_only_changed_rows() {
        let mut t = crate::terminal::Terminal::new(80, 24, 100);
        let mut snap = Grid::new(80, 24, 0);
        let mut frame = |seq: &str| {
            t.feed(seq.as_bytes(), &mut vec![]);
            let copied = t.grid.visible_snapshot_into(&mut snap);
            assert_eq!(snap.cells, t.grid.visible_snapshot().cells);
            copied
        };
        frame("\x1b[2J\x1b[5;1Hhello 世界");
        assert_eq!(frame(""), 0);
        assert_eq!(frame("\x1b[H\x1b[31m"), 0);
        for one in [
            "x", "漢字", "\x1b[K", "\x1b[5X", "\x1b[2P", "\x1b[2@", "e\u{301}", "\x1b[1K",
        ] {
            assert_eq!(frame(one), 1, "{one:?}");
        }
        assert_eq!(frame("\x1b[3;1Ha\r\nb"), 2);
        assert_eq!(frame("\x1b[10;12r\x1b[10;1H\x1b[L"), 3);
        assert_eq!(frame("\x1b[M"), 3);
        assert_eq!(frame("\x1b[r\x1b[24;1H\n"), 24);
    }

    /// Bulk text has to behave exactly like one `put` per character.
    #[test]
    fn put_utf8_matches_put() {
        let alphabet: Vec<char> = "ab漢字かな│é\u{301}\u{200d}\u{3000}😀🇯\u{fe0f}\u{85}"
            .chars()
            .collect();
        let mut x = 7u32;
        let mut rand = |n: usize| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 16) as usize % n
        };
        for round in 0..3000 {
            let (cols, rows) = (1 + rand(9), 1 + rand(3));
            let mut a = Grid::new(cols, rows, 5);
            a.autowrap = round % 5 != 0;
            a.erase_bg = Color::indexed(3);
            let mut b = Grid::new(cols, rows, 5);
            (b.autowrap, b.erase_bg) = (a.autowrap, a.erase_bg);
            for _ in 0..6 {
                let text: String = (0..rand(12))
                    .map(|_| alphabet[rand(alphabet.len())])
                    .collect();
                let at = rand(cols);
                for g in [&mut a, &mut b] {
                    if round % 2 == 0 {
                        (g.cursor_x, g.wrap_pending) = (at, false);
                    }
                }
                let mut rest = text.as_bytes();
                while !rest.is_empty() {
                    let mut used = a.put_utf8(rest, Style::default()).0;
                    if used == 0 {
                        a.put_ascii(&rest[..1], Style::default());
                        used = 1;
                    }
                    rest = &rest[used..];
                }
                text.chars().for_each(|c| b.put(c, Style::default()));
                assert_eq!(a.cells, b.cells, "{cols}x{rows} {text:?}");
                let lines = |g: &Grid| {
                    (0..g.scrollback.len())
                        .map(|i| g.scrollback.text(i))
                        .collect::<Vec<_>>()
                };
                assert_eq!(lines(&a), lines(&b));
                assert_eq!(
                    (a.cursor_x, a.cursor_y, a.wrap_pending),
                    (b.cursor_x, b.cursor_y, b.wrap_pending),
                    "{cols}x{rows} {text:?}"
                );
            }
        }
    }

    #[test]
    fn decode_agrees_with_the_standard_library() {
        for a in 0x7f..=0xffu8 {
            for b in (0..=0xff)
                .step_by(3)
                .chain([0x80, 0x8f, 0x90, 0x9f, 0xa0, 0xbf, 0xc0])
            {
                for tail in [
                    &b""[..],
                    b"\x80",
                    b"\xbf\x80",
                    b"\x80\xbf",
                    b"a",
                    b"\xbf\xc0",
                ] {
                    let bytes = [&[a, b], tail].concat();
                    let valid = match std::str::from_utf8(&bytes) {
                        Ok(s) => s,
                        Err(e) => std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap(),
                    };
                    let expected = valid.chars().next().filter(|c| *c as u32 >= 0x80);
                    assert_eq!(decode(&bytes).map(|d| d.0), expected, "{bytes:x?}");
                }
            }
        }
    }

    #[test]
    fn visible_snapshot_into_across_alternate_screen() {
        let mut t = crate::terminal::Terminal::new(6, 2, 0);
        let mut snap = Grid::new(6, 2, 0);
        assert!(!t.grid.has_text);
        t.feed(b"hello", &mut vec![]);
        assert!(t.grid.has_text);
        t.grid.visible_snapshot_into(&mut snap);
        assert_eq!(snap.cells[0][0].text().as_str(), "h");
        // Enter alternate screen without copying stale primary rows.
        t.feed(b"\x1b[?1049h", &mut vec![]);
        assert!(!t.grid.has_text);
        t.grid.visible_snapshot_into(&mut snap);
        assert!(snap.cells[0][0].is_empty());
        t.feed(b"world", &mut vec![]);
        t.grid.visible_snapshot_into(&mut snap);
        assert_eq!(snap.cells[0][0].text().as_str(), "w");
        // Leave alternate screen -> primary text reappears.
        t.feed(b"\x1b[?1049l", &mut vec![]);
        t.grid.visible_snapshot_into(&mut snap);
        assert_eq!(snap.cells[0][0].text().as_str(), "h");
    }
}
