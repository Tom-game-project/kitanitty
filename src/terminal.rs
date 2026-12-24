use crate::grid::{Color, Grid, Style};
use arrayvec::ArrayVec;

#[derive(Default)]
enum State {
    #[default]
    Ground,
    Esc,
    Csi,
    Osc,
    OscEsc,
    Dcs,
    DcsEsc,
    Apc,
    ApcEsc,
}

pub struct Terminal {
    pub grid: Grid,
    alternate: Option<Grid>,
    state: State,
    params: ArrayVec<u8, 256>,
    utf8: ArrayVec<u8, 4>,
    pub style: Style,
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    pub mouse_mode: u16,
    pub mouse_sgr: bool,
    pub synchronized: bool,
    saved_cursor: (usize, usize),
}
impl Terminal {
    pub fn new(cols: usize, rows: usize, scrollback: usize) -> Self {
        Self {
            grid: Grid::new(cols, rows, scrollback),
            alternate: None,
            state: State::Ground,
            params: ArrayVec::new(),
            utf8: ArrayVec::new(),
            style: Style::default(),
            app_cursor: false,
            bracketed_paste: false,
            mouse_mode: 0,
            mouse_sgr: false,
            synchronized: false,
            saved_cursor: (0, 0),
        }
    }
    pub fn resize(&mut self, cols: usize, rows: usize) {
        self.grid.resize(cols, rows);
        if let Some(alt) = &mut self.alternate {
            alt.resize(cols, rows);
        }
    }
    pub fn feed(&mut self, bytes: &[u8], replies: &mut Vec<u8>) {
        for &byte in bytes {
            self.byte(byte, replies);
        }
    }
    fn byte(&mut self, b: u8, replies: &mut Vec<u8>) {
        if matches!(self.state, State::Ground)
            && !self.utf8.is_empty()
            && !(0x80..=0xbf).contains(&b)
        {
            self.grid.put('�', self.style);
            self.utf8.clear();
        }
        match self.state {
            State::Ground => match b {
                0x1b => self.state = State::Esc,
                b'\r' => {
                    self.grid.cursor_x = 0;
                    self.grid.wrap_pending = false;
                }
                b'\n' | 0x0b | 0x0c => self.grid.linefeed(),
                0x08 => {
                    self.grid.cursor_x = self.grid.cursor_x.saturating_sub(1);
                    self.grid.wrap_pending = false;
                }
                b'\t' => {
                    self.grid.cursor_x = ((self.grid.cursor_x / 8 + 1) * 8).min(self.grid.cols - 1)
                }
                0x20..=0x7e => self.grid.put(b as char, self.style),
                0x80..=0xff => {
                    if self.utf8.is_empty() && !(0xc2..=0xf4).contains(&b) {
                        self.grid.put('�', self.style);
                        return;
                    }
                    self.utf8.push(b);
                    match std::str::from_utf8(&self.utf8) {
                        Ok(s) => {
                            if let Some(ch) = s.chars().next() {
                                self.grid.put(ch, self.style);
                                self.utf8.clear();
                            }
                        }
                        Err(error) if error.error_len().is_some() || self.utf8.len() == 4 => {
                            self.grid.put('�', self.style);
                            self.utf8.clear();
                        }
                        Err(_) => {}
                    }
                }
                _ => {}
            },
            State::Esc => {
                self.state = State::Ground;
                match b {
                    b'[' => {
                        self.params.clear();
                        self.state = State::Csi;
                    }
                    b']' => self.state = State::Osc,
                    b'P' => self.state = State::Dcs,
                    b'_' => self.state = State::Apc,
                    b'7' => self.saved_cursor = (self.grid.cursor_x, self.grid.cursor_y),
                    b'8' => self.restore_cursor(),
                    b'D' => self.grid.linefeed(),
                    b'E' => {
                        self.grid.cursor_x = 0;
                        self.grid.linefeed();
                    }
                    b'M' => {
                        if self.grid.cursor_y == self.grid.scroll_top {
                            self.grid.scroll_down(1);
                        } else {
                            self.grid.cursor_y = self.grid.cursor_y.saturating_sub(1);
                        }
                    }
                    b'c' => {
                        self.grid.clear();
                        self.style = Style::default();
                    }
                    _ => {}
                }
            }
            State::Csi => {
                if (0x40..=0x7e).contains(&b) {
                    self.csi(b, replies);
                    self.state = State::Ground;
                } else if self.params.len() < 256 {
                    self.params.push(b);
                } else {
                    self.state = State::Ground;
                }
            }
            State::Osc => {
                if b == 7 {
                    self.state = State::Ground;
                } else if b == 0x1b {
                    self.state = State::OscEsc;
                }
            }
            State::OscEsc => {
                self.state = if b == b'\\' {
                    State::Ground
                } else {
                    State::Osc
                }
            }
            State::Dcs => {
                if b == 0x1b {
                    self.state = State::DcsEsc;
                }
            }
            State::DcsEsc => {
                self.state = if b == b'\\' {
                    State::Ground
                } else {
                    State::Dcs
                }
            }
            State::Apc => {
                if b == 0x1b {
                    self.state = State::ApcEsc;
                }
            }
            State::ApcEsc => {
                self.state = if b == b'\\' {
                    State::Ground
                } else {
                    State::Apc
                }
            }
        }
    }
    fn restore_cursor(&mut self) {
        self.grid.cursor_x = self.saved_cursor.0.min(self.grid.cols - 1);
        self.grid.cursor_y = self.saved_cursor.1.min(self.grid.rows - 1);
    }
    fn csi(&mut self, code: u8, replies: &mut Vec<u8>) {
        if code != b'm' {
            self.grid.wrap_pending = false;
        }
        let private = self.params.first() == Some(&b'?');
        let raw = if private {
            &self.params[1..]
        } else {
            &self.params[..]
        };
        let mut values = ArrayVec::<usize, 32>::new();
        for part in raw.split(|b| *b == b';' || *b == b':') {
            let value = std::str::from_utf8(part)
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            if values.try_push(value).is_err() {
                break;
            }
        }
        let n = |i: usize, default: usize| {
            values
                .get(i)
                .copied()
                .filter(|v| *v != 0)
                .unwrap_or(default)
        };
        match code {
            b'A' => self.grid.cursor_y = self.grid.cursor_y.saturating_sub(n(0, 1)),
            b'B' => self.grid.cursor_y = (self.grid.cursor_y + n(0, 1)).min(self.grid.rows - 1),
            b'C' => self.grid.cursor_x = (self.grid.cursor_x + n(0, 1)).min(self.grid.cols - 1),
            b'D' => self.grid.cursor_x = self.grid.cursor_x.saturating_sub(n(0, 1)),
            b'E' => {
                self.grid.cursor_y = (self.grid.cursor_y + n(0, 1)).min(self.grid.rows - 1);
                self.grid.cursor_x = 0;
            }
            b'F' => {
                self.grid.cursor_y = self.grid.cursor_y.saturating_sub(n(0, 1));
                self.grid.cursor_x = 0;
            }
            b'G' => self.grid.cursor_x = n(0, 1).saturating_sub(1).min(self.grid.cols - 1),
            b'H' | b'f' => {
                self.grid.cursor_y = n(0, 1).saturating_sub(1).min(self.grid.rows - 1);
                self.grid.cursor_x = n(1, 1).saturating_sub(1).min(self.grid.cols - 1);
            }
            b'd' => self.grid.cursor_y = n(0, 1).saturating_sub(1).min(self.grid.rows - 1),
            b'J' => self.grid.erase_display(n(0, 0)),
            b'K' => self.grid.erase_line(n(0, 0)),
            b'@' => self.grid.insert_chars(n(0, 1)),
            b'P' => self.grid.delete_chars(n(0, 1)),
            b'X' => {
                let x = self.grid.cursor_x;
                let count = n(0, 1).min(self.grid.cols - x);
                self.grid.cells[self.grid.cursor_y][x..x + count]
                    .fill(crate::grid::Cell::default());
                self.grid.dirty[self.grid.cursor_y] = true;
            }
            b'L' => self.grid.insert_lines(n(0, 1)),
            b'M' => self.grid.delete_lines(n(0, 1)),
            b'S' => self.grid.scroll_up(n(0, 1)),
            b'T' => self.grid.scroll_down(n(0, 1)),
            b'r' => {
                let top = n(0, 1).saturating_sub(1);
                let bottom = n(1, self.grid.rows)
                    .saturating_sub(1)
                    .min(self.grid.rows - 1);
                if top < bottom {
                    self.grid.scroll_top = top;
                    self.grid.scroll_bottom = bottom;
                    self.grid.cursor_x = 0;
                    self.grid.cursor_y = 0;
                }
            }
            b'm' => self.sgr(&values),
            b's' => self.saved_cursor = (self.grid.cursor_x, self.grid.cursor_y),
            b'u' => self.restore_cursor(),
            b'n' if !private => match n(0, 0) {
                5 => replies.extend_from_slice(b"\x1b[0n"),
                6 => replies.extend_from_slice(
                    format!(
                        "\x1b[{};{}R",
                        self.grid.cursor_y + 1,
                        self.grid.cursor_x + 1
                    )
                    .as_bytes(),
                ),
                _ => {}
            },
            b'c' => replies.extend_from_slice(b"\x1b[?1;2c"),
            b'h' | b'l' if private => {
                let enabled = code == b'h';
                for value in values {
                    self.mode(value, enabled);
                }
            }
            _ => {}
        }
    }
    fn mode(&mut self, value: usize, enabled: bool) {
        match value {
            1 => self.app_cursor = enabled,
            25 => self.grid.cursor_visible = enabled,
            47 | 1047 | 1049 => {
                if enabled && self.alternate.is_none() {
                    let mut alt = Grid::new(self.grid.cols, self.grid.rows, 0);
                    std::mem::swap(&mut alt, &mut self.grid);
                    self.alternate = Some(alt);
                } else if !enabled && let Some(mut original) = self.alternate.take() {
                    std::mem::swap(&mut original, &mut self.grid);
                    self.grid.mark_all();
                }
            }
            1000 | 1002 | 1003 => self.mouse_mode = if enabled { value as u16 } else { 0 },
            1006 => self.mouse_sgr = enabled,
            2004 => self.bracketed_paste = enabled,
            2026 => self.synchronized = enabled,
            _ => {}
        }
    }
    fn sgr(&mut self, values: &[usize]) {
        let mut i = 0;
        while i < values.len() {
            match values[i] {
                0 => self.style = Style::default(),
                1 => self.style.bold = true,
                4 => self.style.underline = true,
                7 => self.style.inverse = true,
                22 => self.style.bold = false,
                24 => self.style.underline = false,
                27 => self.style.inverse = false,
                30..=37 => self.style.fg = Color::Indexed((values[i] - 30) as u8),
                40..=47 => self.style.bg = Color::Indexed((values[i] - 40) as u8),
                90..=97 => self.style.fg = Color::Indexed((values[i] - 90 + 8) as u8),
                100..=107 => self.style.bg = Color::Indexed((values[i] - 100 + 8) as u8),
                39 => self.style.fg = Color::Default,
                49 => self.style.bg = Color::Default,
                38 | 48 => {
                    let fg = values[i] == 38;
                    let color = match values.get(i + 1) {
                        Some(5) if i + 2 < values.len() => {
                            i += 2;
                            Some(Color::Indexed(values[i].min(255) as u8))
                        }
                        Some(2) if i + 4 < values.len() => {
                            let c = Color::Rgb(
                                values[i + 2].min(255) as u8,
                                values[i + 3].min(255) as u8,
                                values[i + 4].min(255) as u8,
                            );
                            i += 4;
                            Some(c)
                        }
                        _ => None,
                    };
                    if let Some(color) = color {
                        if fg {
                            self.style.fg = color;
                        } else {
                            self.style.bg = color;
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alternate_screen_restores_text() {
        let mut t = Terminal::new(8, 2, 3);
        let mut r = vec![];
        t.feed(b"main\x1b[?1049halt\x1b[?1049l", &mut r);
        assert!(t.grid.cells[0][0].text.as_str() == "m");
    }
    #[test]
    fn truecolor_and_cursor_report() {
        let mut t = Terminal::new(8, 2, 0);
        let mut r = vec![];
        t.feed(b"\x1b[38;2;1;2;3mX\x1b[6n", &mut r);
        assert_eq!(t.grid.cells[0][0].style.fg, Color::Rgb(1, 2, 3));
        assert!(!r.is_empty());
    }
    #[test]
    fn bracketed_paste_mode() {
        let mut t = Terminal::new(8, 2, 0);
        t.feed(b"\x1b[?2004h", &mut vec![]);
        assert!(t.bracketed_paste);
    }
    #[test]
    fn split_utf8_and_invalid_prefix() {
        let mut t = Terminal::new(8, 2, 0);
        t.feed(&[0xe7, 0x95], &mut vec![]);
        t.feed(&[0x8c, 0xc0, b'X'], &mut vec![]);
        assert_eq!(t.grid.cells[0][0].text.as_str(), "界");
        assert_eq!(t.grid.cells[0][1].width, 0);
        assert_eq!(t.grid.cells[0][2].text.as_str(), "�");
        assert_eq!(t.grid.cells[0][3].text.as_str(), "X");
    }
    #[test]
    fn cursor_position_cancels_pending_wrap() {
        let mut t = Terminal::new(2, 2, 0);
        t.feed(b"ab\x1b[1;1HX", &mut vec![]);
        assert_eq!(t.grid.cells[0][0].text.as_str(), "X");
        assert_eq!(t.grid.cells[0][1].text.as_str(), "b");
    }
}
