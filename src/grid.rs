use arrayvec::ArrayString;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub ul: Color,
    pub dim: bool,
    pub italic: bool,
    pub strike: bool,
    pub hidden: bool,
    pub bold: bool,
    pub underline: bool,
    pub inverse: bool,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            fg: Color::Default,
            bg: Color::Default,
            ul: Color::Default,
            dim: false,
            italic: false,
            strike: false,
            hidden: false,
            bold: false,
            underline: false,
            inverse: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    /// Base character and combining marks. A Kitty placeholder needs at most 16 bytes.
    pub text: ArrayString<24>,
    pub width: u8,
    pub wrapped: bool,
    pub style: Style,
}
impl Cell {
    pub fn blank(bg: Color) -> Self {
        Self {
            style: Style {
                bg,
                ..Style::default()
            },
            ..Self::default()
        }
    }
    #[inline(always)]
    pub fn reset_blank(&mut self, bg: Color) {
        self.text.clear();
        self.width = 1;
        self.wrapped = false;
        self.style = Style {
            bg,
            ..Style::default()
        };
    }
}
impl Default for Cell {
    fn default() -> Self {
        Self {
            text: ArrayString::new(),
            width: 1,
            wrapped: false,
            style: Style::default(),
        }
    }
}

/// A line of cells. Two rows with the same stamp have the same content, in any grid, so snapshots
/// and the renderer skip rows they already hold. The stamp moves with the row when it scrolls.
#[derive(Clone, Debug)]
pub struct Row {
    cells: Vec<Cell>,
    pub stamp: u64,
}
impl Row {
    /// Become a copy of `src`, cut or padded to `cols`. Returns whether anything was copied.
    fn sync_from(&mut self, src: &Row, cols: usize, stamps: &mut Stamps) -> bool {
        if src.cells.len() == cols {
            if self.stamp == src.stamp && self.cells.len() == cols {
                return false;
            }
            self.cells.clear();
            self.cells.extend_from_slice(&src.cells);
            self.stamp = src.stamp;
        } else {
            self.cells.clear();
            self.cells
                .extend_from_slice(&src.cells[..src.cells.len().min(cols)]);
            self.fit(cols, stamps);
        }
        true
    }
    fn fit(&mut self, cols: usize, stamps: &mut Stamps) {
        self.cells.resize(cols, Cell::default());
        if self.cells[cols - 1].width == 2 {
            self.cells[cols - 1] = Cell::default();
        }
        self.stamp = stamps.next();
    }
    /// Turn into an empty line, reusing the allocation.
    fn blank(&mut self, cols: usize, bg: Color, stamps: &mut Stamps) {
        if self.cells.len() != cols {
            self.cells.resize(cols, Cell::default());
        }
        for cell in &mut self.cells {
            cell.reset_blank(bg);
        }
        self.stamp = stamps.next();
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
    type Target = Vec<Cell>;
    fn deref(&self) -> &Vec<Cell> {
        &self.cells
    }
}
impl DerefMut for Row {
    fn deref_mut(&mut self) -> &mut Vec<Cell> {
        &mut self.cells
    }
}

fn blank_rows(cols: usize, rows: usize, stamps: &mut Stamps) -> VecDeque<Row> {
    (0..rows)
        .map(|_| blank_row(cols, Color::Default, stamps))
        .collect()
}
fn blank_row(cols: usize, bg: Color, stamps: &mut Stamps) -> Row {
    Row {
        cells: vec![Cell::blank(bg); cols],
        stamp: stamps.next(),
    }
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
    pub scrollback: VecDeque<Row>,
    pub scrollback_limit: usize,
    pub scroll_offset: usize,
    pub scroll_top: usize,
    pub scroll_bottom: usize,
    pub wrap_pending: bool,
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
            dst.cells.push_back(Row {
                cells: Vec::new(),
                stamp: 0,
            });
        }
        let mut copied = 0;
        let history = self.scrollback.range(self.scrollback.len() - off..);
        for (row, src) in dst.cells.iter_mut().zip(history.chain(&self.cells)) {
            copied += usize::from(row.sync_from(src, self.cols, &mut dst.stamps));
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
            erase_bg: Color::Default,
            keyboard_flags: 0,
            keyboard_stack: Default::default(),
            cursor_shape: 0,
            autowrap: true,
            origin: false,
            cursor_visible: true,
            has_text: false,
            scrollback: VecDeque::new(),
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
            let removed = if full_screen {
                self.cells.pop_front().unwrap()
            } else {
                self.cells.remove(self.scroll_top).unwrap()
            };
            let mut blank = if full_screen && self.scrollback_limit > 0 {
                let recycled = if self.scrollback.len() == self.scrollback_limit {
                    self.scrollback.pop_front()
                } else {
                    None
                };
                self.scrollback.push_back(removed);
                recycled.unwrap_or_else(|| Row {
                    cells: Vec::with_capacity(self.cols),
                    stamp: 0,
                })
            } else {
                removed
            };
            blank.blank(self.cols, bg, &mut self.stamps);
            if full_screen {
                self.cells.push_back(blank);
            } else {
                self.cells.insert(self.scroll_bottom, blank);
            }
        }
        if full_screen && self.scrollback_limit > 0 && self.scroll_offset > 0 {
            self.scroll_offset = (self.scroll_offset + lines).min(self.scrollback.len());
        }
        self.has_text |= self.erase_bg != Color::Default;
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
        self.has_text |= self.erase_bg != Color::Default;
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
                self.cells[self.cursor_y][self.cols - 1].wrapped = true;
                self.cursor_x = 0;
                self.linefeed();
            }
            let x = self.cursor_x;
            let cols = self.cols;
            let take = bytes.len().min(cols - x);
            let bg = self.erase_bg;
            let row = &mut self.cells[self.cursor_y];
            row.stamp = self.stamps.next();
            if x > 0 && row[x].width == 0 {
                row[x - 1].reset_blank(bg);
            }
            if x + take < cols && row[x + take].width == 0 {
                row[x + take].reset_blank(bg);
            }
            for (cell, &b) in row[x..x + take].iter_mut().zip(&bytes[..take]) {
                let single = [b];
                cell.text.clear();
                // SAFETY: `bytes` only contains printable ASCII (0x20..=0x7e), valid 1-byte UTF-8.
                let _ = cell
                    .text
                    .try_push_str(unsafe { std::str::from_utf8_unchecked(&single) });
                cell.width = 1;
                cell.wrapped = false;
                cell.style = style;
            }
            self.has_text = true;
            bytes = &bytes[take..];
            if x + take >= cols {
                self.cursor_x = cols - 1;
                self.wrap_pending = self.autowrap;
                if !self.autowrap {
                    if let Some(&last) = bytes.last() {
                        let cell = &mut self.cells[self.cursor_y][cols - 1];
                        cell.text.clear();
                        cell.text.push(last as char);
                        cell.width = 1;
                        cell.wrapped = false;
                        cell.style = style;
                    }
                    break;
                }
            } else {
                self.cursor_x = x + take;
            }
        }
    }
    /// Same result as `put` for every character, one row segment at a time.
    pub fn put_str(&mut self, text: &str, style: Style) {
        let widths = &**WIDTHS;
        let width = |ch: char| match widths.get(ch as usize) {
            Some(&w) => usize::from(w),
            None => char_width(ch),
        };
        let (cols, bg) = (self.cols, self.erase_bg);
        let mut chars = text.chars();
        let mut next = chars.next();
        while let Some(first) = next {
            let mut w = width(first);
            if w == 0 || self.wrap_pending || self.cursor_x + w > cols {
                self.put(first, style);
                next = chars.next();
                continue;
            }
            self.touch(self.cursor_y);
            let row = &mut self.cells[self.cursor_y];
            let row = &mut row.cells[..cols];
            let mut x = self.cursor_x;
            if x > 0 && row[x].width == 0 {
                row[x - 1] = Cell::blank(bg);
            }
            let mut ch = first;
            loop {
                let cell = &mut row[x];
                cell.text.clear();
                cell.text.push(ch);
                cell.width = w as u8;
                cell.wrapped = false;
                cell.style = style;
                if w == 2 {
                    let cell = &mut row[x + 1];
                    cell.text.clear();
                    cell.width = 0;
                    cell.wrapped = false;
                    cell.style = style;
                }
                x += w;
                next = chars.next();
                let Some(following) = next else { break };
                w = width(following);
                if w == 0 || x + w > cols {
                    break;
                }
                ch = following;
            }
            if x < cols && row[x].width == 0 {
                row[x] = Cell::blank(bg);
            }
            self.has_text = true;
            self.cursor_x = x.min(cols - 1);
            self.wrap_pending = x >= cols && self.autowrap;
        }
    }
    pub fn put(&mut self, ch: char, style: Style) {
        let width = char_width(ch);
        if width == 0 {
            let mut x = if self.wrap_pending {
                self.cursor_x
            } else {
                self.cursor_x.saturating_sub(1)
            };
            if self.cells[self.cursor_y][x].width == 0 {
                x = x.saturating_sub(1);
            }
            let _ = self.cells[self.cursor_y][x].text.try_push(ch);
            self.touch(self.cursor_y);
            self.has_text = true;
            return;
        }
        let width = width.min(self.cols);
        if self.autowrap && (self.wrap_pending || self.cursor_x + width > self.cols) {
            self.cells[self.cursor_y][self.cols - 1].wrapped = true;
            self.cursor_x = 0;
            self.linefeed();
        }
        if self.cursor_x + width > self.cols {
            return;
        }
        let x = self.cursor_x;
        let row = &mut self.cells[self.cursor_y];
        if x > 0 && row[x].width == 0 {
            row[x - 1] = Cell::blank(self.erase_bg);
        }
        if x + width < self.cols && row[x + width].width == 0 {
            row[x + width] = Cell::blank(self.erase_bg);
        }
        let mut text = ArrayString::new();
        text.push(ch);
        self.cells[self.cursor_y][self.cursor_x] = Cell {
            text,
            width: width as u8,
            wrapped: false,
            style,
        };
        if width == 2 {
            self.cells[self.cursor_y][self.cursor_x + 1] = Cell {
                text: ArrayString::new(),
                width: 0,
                wrapped: false,
                style,
            };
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
        self.cells[self.cursor_y][start.min(self.cols)..end.min(self.cols)]
            .fill(Cell::blank(self.erase_bg));
        self.touch(self.cursor_y);
        self.has_text |= self.erase_bg != Color::Default;
    }
    pub fn insert_chars(&mut self, count: usize) {
        let x = self.cursor_x;
        let n = count.min(self.cols - x);
        self.cells[self.cursor_y][x..].rotate_right(n);
        self.cells[self.cursor_y][x..x + n].fill(Cell::blank(self.erase_bg));
        self.touch(self.cursor_y);
        self.has_text |= self.erase_bg != Color::Default;
    }
    pub fn delete_chars(&mut self, count: usize) {
        let x = self.cursor_x;
        let n = count.min(self.cols - x);
        self.cells[self.cursor_y][x..].rotate_left(n);
        self.cells[self.cursor_y][self.cols - n..].fill(Cell::blank(self.erase_bg));
        self.touch(self.cursor_y);
        self.has_text |= self.erase_bg != Color::Default;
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
        self.has_text |= self.erase_bg != Color::Default;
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
        self.has_text |= self.erase_bg != Color::Default;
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
                    row.fill(Cell::blank(self.erase_bg));
                    row.stamp = self.stamps.next();
                }
                self.has_text = self.erase_bg != Color::Default;
            }
            1 => {
                for y in 0..self.cursor_y {
                    self.cells[y].fill(Cell::blank(self.erase_bg));
                    self.touch(y);
                }
                self.erase_line(1);
            }
            _ => {
                self.erase_line(0);
                for y in self.cursor_y + 1..self.rows {
                    self.cells[y].fill(Cell::blank(self.erase_bg));
                    self.touch(y);
                }
            }
        }
    }
}

impl Style {
    #[cfg(test)]
    pub fn colors(self) -> ((u8, u8, u8), (u8, u8, u8)) {
        crate::config::Palette::DEFAULT.style_colors(self)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    /// Parsing speed is bound by writing cells to the scrollback. Measure before growing this.
    #[test]
    fn cell_stays_small() {
        assert!(size_of::<Cell>() <= 52);
    }
    #[test]
    fn wide_and_combining() {
        let mut g = Grid::new(4, 2, 2);
        g.put('界', Style::default());
        g.put('\u{301}', Style::default());
        assert_eq!(g.cells[0][0].text.as_str(), "界\u{301}");
        assert_eq!(g.cells[0][1].width, 0);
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
        assert_eq!(g.cells[0][0].text.as_str(), "b");
        assert_eq!(g.scrollback[0][0].text.as_str(), "a");
        g.scroll_up(1);
        assert_eq!(g.scrollback[0][0].text.as_str(), "b");
        assert!(g.cells[1][0].text.is_empty());
    }
    #[test]
    fn snapshot_excludes_scrollback() {
        let mut g = Grid::new(2, 2, 5);
        g.put('a', Style::default());
        g.scroll_up(1);
        let visible = g.visible_snapshot();
        assert_eq!(g.scrollback.len(), 1);
        assert!(visible.scrollback.is_empty());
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
        assert_eq!(g.cells[0][2].text.as_str(), "b");
        g.delete_chars(1);
        assert_eq!(g.cells[0][1].text.as_str(), "b");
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
        let top_char = snap.cells[0][0].text.as_str().to_owned();
        assert_eq!(top_char, "b");

        // Scrolling more output keeps viewport anchored to the same line.
        g.cursor_x = 0;
        g.cursor_y = 1;
        g.put('e', Style::default());
        g.linefeed();
        g.visible_snapshot_into(&mut snap);
        assert_eq!(snap.cells[0][0].text.as_str(), "b");

        // Resizing while scrolled handles narrower width safely.
        g.resize(2, 2);
        g.visible_snapshot_into(&mut snap);
        assert_eq!(snap.cols, 2);
        assert_eq!(snap.cells[0][0].text.as_str(), "b");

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
    fn put_str_matches_put() {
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
            a.erase_bg = Color::Indexed(3);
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
                a.put_str(&text, Style::default());
                text.chars().for_each(|c| b.put(c, Style::default()));
                assert_eq!(a.cells, b.cells, "{cols}x{rows} {text:?}");
                assert_eq!(a.scrollback, b.scrollback);
                assert_eq!(
                    (a.cursor_x, a.cursor_y, a.wrap_pending),
                    (b.cursor_x, b.cursor_y, b.wrap_pending),
                    "{cols}x{rows} {text:?}"
                );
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
        assert_eq!(snap.cells[0][0].text.as_str(), "h");
        // Enter alternate screen without copying stale primary rows.
        t.feed(b"\x1b[?1049h", &mut vec![]);
        assert!(!t.grid.has_text);
        t.grid.visible_snapshot_into(&mut snap);
        assert!(snap.cells[0][0].text.is_empty());
        t.feed(b"world", &mut vec![]);
        t.grid.visible_snapshot_into(&mut snap);
        assert_eq!(snap.cells[0][0].text.as_str(), "w");
        // Leave alternate screen -> primary text reappears.
        t.feed(b"\x1b[?1049l", &mut vec![]);
        t.grid.visible_snapshot_into(&mut snap);
        assert_eq!(snap.cells[0][0].text.as_str(), "h");
    }
}
