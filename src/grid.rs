use arrayvec::ArrayString;
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicU64, Ordering},
};
use unicode_width::UnicodeWidthChar;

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub text: ArrayString<32>,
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

#[derive(Debug)]
pub struct Grid {
    pub grid_id: u64,
    pub cols: usize,
    pub rows: usize,
    pub cell_w: usize,
    pub cell_h: usize,
    pub cells: VecDeque<Vec<Cell>>,
    pub cursor_x: usize,
    pub cursor_y: usize,
    pub kitty: crate::kitty::Kitty,
    pub images: Vec<crate::graphics::Placement>,
    pub erase_bg: Color,
    pub keyboard_flags: u8,
    pub keyboard_stack: arrayvec::ArrayVec<u8, 16>,
    pub cursor_shape: u8,
    pub autowrap: bool,
    pub origin: bool,
    pub cursor_visible: bool,
    pub dirty: Vec<bool>,
    pub cell_version: u64,
    pub has_text: bool,
    pub scrollback: VecDeque<Vec<Cell>>,
    pub scrollback_limit: usize,
    pub scroll_offset: usize,
    pub scroll_top: usize,
    pub scroll_bottom: usize,
    pub wrap_pending: bool,
}
impl Grid {
    fn next_id() -> u64 {
        static NEXT_GRID_ID: AtomicU64 = AtomicU64::new(1);
        NEXT_GRID_ID.fetch_add(1, Ordering::Relaxed)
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
    fn copy_row_resized(src: &[Cell], dst: &mut Vec<Cell>, cols: usize) {
        if src.len() == cols {
            dst.clone_from_slice(src);
            return;
        }
        dst.clear();
        let take = src.len().min(cols);
        dst.extend_from_slice(&src[..take]);
        if take < cols {
            dst.resize(cols, Cell::default());
        } else if cols > 0 && dst[cols - 1].width == 2 {
            dst[cols - 1] = Cell::default();
        }
    }
    pub fn visible_snapshot_into(&self, dst: &mut Self) {
        let off = self.scroll_offset.min(self.scrollback.len());
        dst.cell_w = self.cell_w;
        dst.cell_h = self.cell_h;
        dst.images.clear();
        if off == 0 {
            dst.images.extend_from_slice(&self.images);
            self.kitty
                .resolve_virtual(&self.cells, self.cell_w, self.cell_h, &mut dst.images);
            if dst.cols != self.cols || dst.rows != self.rows {
                dst.cells = self.cells.clone();
                dst.cols = self.cols;
                dst.rows = self.rows;
                dst.dirty = vec![true; self.rows];
                dst.grid_id = self.grid_id;
                dst.cell_version = self.cell_version;
            } else if dst.grid_id != self.grid_id
                || dst.cell_version != self.cell_version
                || dst.scroll_offset != 0
            {
                for y in 0..self.rows {
                    dst.cells[y].clone_from(&self.cells[y]);
                }
                dst.dirty.clone_from(&self.dirty);
                dst.grid_id = self.grid_id;
                dst.cell_version = self.cell_version;
            }
            dst.has_text = self.has_text;
            dst.cursor_x = self.cursor_x;
            dst.cursor_y = self.cursor_y;
            dst.cursor_visible = self.cursor_visible;
        } else {
            if dst.cols != self.cols || dst.rows != self.rows {
                dst.cells = VecDeque::from(vec![vec![Cell::default(); self.cols]; self.rows]);
                dst.cols = self.cols;
                dst.rows = self.rows;
                dst.dirty = vec![true; self.rows];
            } else {
                dst.dirty.fill(true);
            }
            let sb_start = self.scrollback.len() - off;
            for y in 0..self.rows {
                if y < off {
                    Self::copy_row_resized(
                        &self.scrollback[sb_start + y],
                        &mut dst.cells[y],
                        self.cols,
                    );
                } else {
                    dst.cells[y].clone_from(&self.cells[y - off]);
                }
            }
            for p in &self.images {
                let mut shifted = p.clone();
                shifted.y += off as i32;
                if shifted.y < self.rows as i32 {
                    dst.images.push(shifted);
                }
            }
            self.kitty
                .resolve_virtual(&dst.cells, self.cell_w, self.cell_h, &mut dst.images);
            dst.grid_id = self.grid_id;
            dst.cell_version = self.cell_version;
            dst.has_text = true;
            dst.cursor_x = self.cursor_x;
            if self.cursor_y + off < self.rows {
                dst.cursor_y = self.cursor_y + off;
                dst.cursor_visible = self.cursor_visible;
            } else {
                dst.cursor_y = self.rows - 1;
                dst.cursor_visible = false;
            }
        }
        dst.scroll_offset = off;
        dst.erase_bg = self.erase_bg;
        dst.keyboard_flags = self.keyboard_flags;
        dst.cursor_shape = self.cursor_shape;
        dst.autowrap = self.autowrap;
        dst.origin = self.origin;
        dst.scroll_top = self.scroll_top;
        dst.scroll_bottom = self.scroll_bottom;
        dst.wrap_pending = self.wrap_pending;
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
        Self {
            grid_id: Self::next_id(),
            cols,
            rows,
            cell_w: crate::graphics::CW,
            cell_h: crate::graphics::CH,
            cells: VecDeque::from(vec![vec![Cell::default(); cols]; rows]),
            cursor_x: 0,
            cursor_y: 0,
            kitty: Default::default(),
            images: vec![],
            erase_bg: Color::Default,
            keyboard_flags: 0,
            keyboard_stack: Default::default(),
            cursor_shape: 0,
            autowrap: true,
            origin: false,
            cursor_visible: true,
            dirty: vec![true; rows],
            cell_version: 1,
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
            row.resize(cols, Cell::default());
            if row[cols - 1].width == 2 {
                row[cols - 1] = Cell::default();
            }
        }
        self.cells.resize(rows, vec![Cell::default(); cols]);
        self.cols = cols;
        self.rows = rows;
        self.cursor_x = self.cursor_x.min(cols - 1);
        self.cursor_y = self.cursor_y.min(rows - 1);
        self.scroll_offset = self.scroll_offset.min(self.scrollback.len());
        self.scroll_top = 0;
        self.scroll_bottom = rows - 1;
        self.dirty = vec![true; rows];
        self.cell_version = self.cell_version.wrapping_add(1);
        self.wrap_pending = false;
    }
    pub fn mark_all(&mut self) {
        self.dirty.fill(true);
        self.cell_version = self.cell_version.wrapping_add(1);
    }
    pub fn clear(&mut self) {
        self.kitty = Default::default();
        self.images.clear();
        for row in &mut self.cells {
            row.fill(Cell::default());
        }
        self.has_text = false;
        self.scroll_offset = 0;
        self.mark_all();
        self.cursor_x = 0;
        self.cursor_y = 0;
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
                recycled.unwrap_or_else(|| vec![Cell::blank(bg); self.cols])
            } else {
                removed
            };
            if blank.len() != self.cols {
                blank.resize(self.cols, Cell::blank(bg));
            }
            for cell in &mut blank {
                cell.reset_blank(bg);
            }
            if full_screen {
                self.cells.push_back(blank);
            } else {
                self.cells.insert(self.scroll_bottom, blank);
            }
        }
        if full_screen && self.scrollback_limit > 0 && self.scroll_offset > 0 {
            self.scroll_offset = (self.scroll_offset + lines).min(self.scrollback.len());
        }
        self.dirty[self.scroll_top..=self.scroll_bottom].fill(true);
        self.has_text |= self.erase_bg != Color::Default;
        self.cell_version = self.cell_version.wrapping_add(1);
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
            for cell in &mut removed {
                cell.reset_blank(bg);
            }
            self.cells.insert(self.scroll_top, removed);
        }
        self.dirty[self.scroll_top..=self.scroll_bottom].fill(true);
        self.has_text |= self.erase_bg != Color::Default;
        self.cell_version = self.cell_version.wrapping_add(1);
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
            self.dirty[self.cursor_y] = true;
            self.has_text = true;
            self.cell_version = self.cell_version.wrapping_add(1);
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
    pub fn put(&mut self, ch: char, style: Style) {
        let width = UnicodeWidthChar::width(ch).unwrap_or(0);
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
            self.dirty[self.cursor_y] = true;
            self.has_text = true;
            self.cell_version = self.cell_version.wrapping_add(1);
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
        self.dirty[self.cursor_y] = true;
        self.has_text = true;
        self.cell_version = self.cell_version.wrapping_add(1);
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
        self.dirty[self.cursor_y] = true;
        self.has_text |= self.erase_bg != Color::Default;
        self.cell_version = self.cell_version.wrapping_add(1);
    }
    pub fn insert_chars(&mut self, count: usize) {
        let x = self.cursor_x;
        let n = count.min(self.cols - x);
        self.cells[self.cursor_y][x..].rotate_right(n);
        self.cells[self.cursor_y][x..x + n].fill(Cell::blank(self.erase_bg));
        self.dirty[self.cursor_y] = true;
        self.has_text |= self.erase_bg != Color::Default;
        self.cell_version = self.cell_version.wrapping_add(1);
    }
    pub fn delete_chars(&mut self, count: usize) {
        let x = self.cursor_x;
        let n = count.min(self.cols - x);
        self.cells[self.cursor_y][x..].rotate_left(n);
        self.cells[self.cursor_y][self.cols - n..].fill(Cell::blank(self.erase_bg));
        self.dirty[self.cursor_y] = true;
        self.has_text |= self.erase_bg != Color::Default;
        self.cell_version = self.cell_version.wrapping_add(1);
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
            self.cells
                .insert(self.cursor_y, vec![Cell::blank(self.erase_bg); self.cols]);
        }
        self.dirty[self.cursor_y..=self.scroll_bottom].fill(true);
        self.has_text |= self.erase_bg != Color::Default;
        self.cell_version = self.cell_version.wrapping_add(1);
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
            self.cells.insert(
                self.scroll_bottom,
                vec![Cell::blank(self.erase_bg); self.cols],
            );
        }
        self.dirty[self.cursor_y..=self.scroll_bottom].fill(true);
        self.has_text |= self.erase_bg != Color::Default;
        self.cell_version = self.cell_version.wrapping_add(1);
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
                }
                self.has_text = self.erase_bg != Color::Default;
                self.mark_all();
            }
            1 => {
                for y in 0..self.cursor_y {
                    self.cells[y].fill(Cell::blank(self.erase_bg));
                    self.dirty[y] = true;
                }
                self.erase_line(1);
            }
            _ => {
                self.erase_line(0);
                for y in self.cursor_y + 1..self.rows {
                    self.cells[y].fill(Cell::blank(self.erase_bg));
                    self.dirty[y] = true;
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

    #[test]
    fn visible_snapshot_into_tracks_grid_id_across_alternate_screen() {
        let mut t = crate::terminal::Terminal::new(6, 2, 0);
        let mut snap = Grid::new(6, 2, 0);
        assert!(!t.grid.has_text);
        t.feed(b"hello", &mut vec![]);
        assert!(t.grid.has_text);
        t.grid.visible_snapshot_into(&mut snap);
        assert_eq!(snap.cells[0][0].text.as_str(), "h");
        // Enter alternate screen and match the exact same cell_version as primary.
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
