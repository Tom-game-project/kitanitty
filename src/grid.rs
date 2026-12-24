use arrayvec::ArrayString;
use std::collections::VecDeque;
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
    pub bold: bool,
    pub underline: bool,
    pub inverse: bool,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            fg: Color::Default,
            bg: Color::Default,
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
    pub style: Style,
}
impl Default for Cell {
    fn default() -> Self {
        Self {
            text: ArrayString::new(),
            width: 1,
            style: Style::default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Grid {
    pub cols: usize,
    pub rows: usize,
    pub cells: VecDeque<Vec<Cell>>,
    pub cursor_x: usize,
    pub cursor_y: usize,
    pub cursor_visible: bool,
    pub dirty: Vec<bool>,
    pub scrollback: VecDeque<Vec<Cell>>,
    pub scrollback_limit: usize,
    pub scroll_top: usize,
    pub scroll_bottom: usize,
    pub wrap_pending: bool,
}
impl Grid {
    pub fn visible_snapshot(&self) -> Self {
        Self {
            cols: self.cols,
            rows: self.rows,
            cells: self.cells.clone(),
            cursor_x: self.cursor_x,
            cursor_y: self.cursor_y,
            cursor_visible: self.cursor_visible,
            dirty: self.dirty.clone(),
            scrollback: VecDeque::new(),
            scrollback_limit: 0,
            scroll_top: self.scroll_top,
            scroll_bottom: self.scroll_bottom,
            wrap_pending: self.wrap_pending,
        }
    }
    pub fn new(cols: usize, rows: usize, scrollback_limit: usize) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        Self {
            cols,
            rows,
            cells: VecDeque::from(vec![vec![Cell::default(); cols]; rows]),
            cursor_x: 0,
            cursor_y: 0,
            cursor_visible: true,
            dirty: vec![true; rows],
            scrollback: VecDeque::new(),
            scrollback_limit,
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
        }
        self.cells.resize(rows, vec![Cell::default(); cols]);
        self.cols = cols;
        self.rows = rows;
        self.cursor_x = self.cursor_x.min(cols - 1);
        self.cursor_y = self.cursor_y.min(rows - 1);
        self.scroll_top = 0;
        self.scroll_bottom = rows - 1;
        self.dirty = vec![true; rows];
        self.wrap_pending = false;
    }
    pub fn mark_all(&mut self) {
        self.dirty.fill(true);
    }
    pub fn clear(&mut self) {
        for row in &mut self.cells {
            row.fill(Cell::default());
        }
        self.mark_all();
        self.cursor_x = 0;
        self.cursor_y = 0;
    }
    pub fn scroll_up(&mut self, count: usize) {
        for _ in 0..count.min(self.scroll_bottom - self.scroll_top + 1) {
            let full_screen = self.scroll_top == 0 && self.scroll_bottom == self.rows - 1;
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
                recycled.unwrap_or_else(|| vec![Cell::default(); self.cols])
            } else {
                removed
            };
            blank.resize(self.cols, Cell::default());
            blank.fill(Cell::default());
            if full_screen {
                self.cells.push_back(blank);
            } else {
                self.cells.insert(self.scroll_bottom, blank);
            }
        }
        self.dirty[self.scroll_top..=self.scroll_bottom].fill(true);
    }
    pub fn scroll_down(&mut self, count: usize) {
        for _ in 0..count.min(self.scroll_bottom - self.scroll_top + 1) {
            let mut removed = self.cells.remove(self.scroll_bottom).unwrap();
            removed.fill(Cell::default());
            self.cells.insert(self.scroll_top, removed);
        }
        self.dirty[self.scroll_top..=self.scroll_bottom].fill(true);
    }
    pub fn linefeed(&mut self) {
        self.wrap_pending = false;
        if self.cursor_y == self.scroll_bottom {
            self.scroll_up(1);
        } else {
            self.cursor_y = (self.cursor_y + 1).min(self.rows - 1);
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
            return;
        }
        if self.wrap_pending {
            self.cursor_x = 0;
            self.linefeed();
            self.wrap_pending = false;
        }
        if self.cursor_x + width > self.cols {
            self.cursor_x = 0;
            self.linefeed();
        }
        let width = width.min(self.cols);
        let mut text = ArrayString::new();
        text.push(ch);
        self.cells[self.cursor_y][self.cursor_x] = Cell {
            text,
            width: width as u8,
            style,
        };
        if width == 2 {
            self.cells[self.cursor_y][self.cursor_x + 1] = Cell {
                text: ArrayString::new(),
                width: 0,
                style,
            };
        }
        self.dirty[self.cursor_y] = true;
        if self.cursor_x + width >= self.cols {
            self.cursor_x = self.cols - 1;
            self.wrap_pending = true;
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
        self.cells[self.cursor_y][start.min(self.cols)..end.min(self.cols)].fill(Cell::default());
        self.dirty[self.cursor_y] = true;
    }
    pub fn insert_chars(&mut self, count: usize) {
        let x = self.cursor_x;
        let n = count.min(self.cols - x);
        self.cells[self.cursor_y][x..].rotate_right(n);
        self.cells[self.cursor_y][x..x + n].fill(Cell::default());
        self.dirty[self.cursor_y] = true;
    }
    pub fn delete_chars(&mut self, count: usize) {
        let x = self.cursor_x;
        let n = count.min(self.cols - x);
        self.cells[self.cursor_y][x..].rotate_left(n);
        self.cells[self.cursor_y][self.cols - n..].fill(Cell::default());
        self.dirty[self.cursor_y] = true;
    }
    pub fn insert_lines(&mut self, count: usize) {
        if self.cursor_y > self.scroll_bottom {
            return;
        }
        for _ in 0..count.min(self.scroll_bottom - self.cursor_y + 1) {
            self.cells.remove(self.scroll_bottom);
            self.cells
                .insert(self.cursor_y, vec![Cell::default(); self.cols]);
        }
        self.dirty[self.cursor_y..=self.scroll_bottom].fill(true);
    }
    pub fn delete_lines(&mut self, count: usize) {
        if self.cursor_y > self.scroll_bottom {
            return;
        }
        for _ in 0..count.min(self.scroll_bottom - self.cursor_y + 1) {
            self.cells.remove(self.cursor_y);
            self.cells
                .insert(self.scroll_bottom, vec![Cell::default(); self.cols]);
        }
        self.dirty[self.cursor_y..=self.scroll_bottom].fill(true);
    }
    pub fn erase_display(&mut self, mode: usize) {
        match mode {
            2 | 3 => {
                for row in &mut self.cells {
                    row.fill(Cell::default());
                }
                self.mark_all();
            }
            1 => {
                for y in 0..self.cursor_y {
                    self.cells[y].fill(Cell::default());
                    self.dirty[y] = true;
                }
                let old = self.cursor_x;
                self.cursor_x = self.cols - 1;
                self.erase_line(1);
                self.cursor_x = old;
            }
            _ => {
                self.erase_line(0);
                for y in self.cursor_y + 1..self.rows {
                    self.cells[y].fill(Cell::default());
                    self.dirty[y] = true;
                }
            }
        }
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
}
