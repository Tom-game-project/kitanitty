use crate::{
    cell::*,
    config::{Osc52Mode, Palette},
    grid::Grid,
};
use arrayvec::ArrayVec;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::time::{Duration, Instant};

/// Longest time a synchronized update (mode 2026) may hold back the screen. A program that dies
/// inside one would otherwise freeze the window for good.
pub const SYNC_TIMEOUT: Duration = Duration::from_secs(1);
const APC_LIMIT: usize = 65536;
const OSC_LIMIT: usize = 1 << 20;

#[derive(Default)]
enum State {
    #[default]
    Ground,
    Esc,
    Charset(usize),
    IgnoreOne,
    Csi,
    Osc,
    OscEsc,
    Dcs,
    DcsEsc,
    Apc,
    ApcEsc,
}

#[derive(Default, Clone, Copy)]
struct SavedCursor {
    x: usize,
    y: usize,
    style: Style,
    sets: [bool; 2],
    active: usize,
    wrap: bool,
    origin: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Update {
    Unchanged,
    Pending,
    FrameEnd,
}
pub struct Terminal {
    pub grid: Grid,
    alternate: Option<(Grid, SavedCursor, SavedCursor)>,
    state: State,
    payload: Vec<u8>,
    sixel: crate::sixel::Stream,
    params: ArrayVec<u8, 256>,
    utf8: ArrayVec<u8, 4>,
    pub style: Style,
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    pub focus_events: bool,
    pub mouse_mode: u16,
    pub mouse_sgr: bool,
    pub synchronized: bool,
    sync_since: Option<Instant>,
    pub removed_image: bool,
    pub palette: Palette,
    pub osc52: Osc52Mode,
    pub pending_title: Option<String>,
    pub pending_clipboard: Option<String>,
    line_sets: [bool; 2],
    active_set: usize,
    last: Option<char>,
    insert: bool,
    saved_cursor: SavedCursor,
}
impl Terminal {
    #[cfg(test)]
    pub fn on_primary(&self) -> bool {
        self.alternate.is_none()
    }
    pub fn on_alt(&self) -> bool {
        self.alternate.is_some()
    }
    pub fn new(cols: usize, rows: usize, scrollback: usize) -> Self {
        Self {
            grid: Grid::new(cols, rows, scrollback),
            alternate: None,
            state: State::Ground,
            payload: vec![],
            sixel: Default::default(),
            params: ArrayVec::new(),
            utf8: ArrayVec::new(),
            style: Style::default(),
            app_cursor: false,
            bracketed_paste: false,
            focus_events: false,
            mouse_mode: 0,
            mouse_sgr: false,
            synchronized: false,
            sync_since: None,
            removed_image: false,
            palette: Palette::DEFAULT,
            osc52: Osc52Mode::Write,
            pending_title: None,
            pending_clipboard: None,
            line_sets: [false; 2],
            active_set: 0,
            last: None,
            insert: false,
            saved_cursor: SavedCursor::default(),
        }
    }
    pub fn set_cell_size(&mut self, cell_w: usize, cell_h: usize) {
        self.grid.set_cell_size(cell_w, cell_h);
        if let Some((alt, _, _)) = &mut self.alternate {
            alt.set_cell_size(cell_w, cell_h);
        }
    }
    pub fn resize(&mut self, cols: usize, rows: usize) {
        self.grid.resize(cols, rows);
        if let Some((alt, _, _)) = &mut self.alternate {
            alt.resize(cols, rows);
        }
    }
    /// End an overdue synchronized update. Returns the time left if one is still allowed to run.
    pub fn expire_sync(&mut self, now: Instant) -> Option<Duration> {
        if !self.synchronized {
            return None;
        }
        let left = SYNC_TIMEOUT.saturating_sub(now.duration_since(self.sync_since?));
        if left.is_zero() {
            self.synchronized = false;
            return None;
        }
        Some(left)
    }
    /// RIS: back to the initial state. History and user configuration stay.
    fn reset(&mut self) {
        if let Some((primary, _, _)) = self.alternate.take() {
            self.grid = primary;
        }
        let old = &mut self.grid;
        let mut next = Self::new(old.cols, old.rows, old.scrollback_limit);
        next.set_cell_size(old.cell_w, old.cell_h);
        next.grid.scrollback = std::mem::take(&mut old.scrollback);
        next.palette = self.palette;
        next.osc52 = self.osc52;
        next.pending_title = self.pending_title.take();
        next.pending_clipboard = self.pending_clipboard.take();
        next.payload = std::mem::take(&mut self.payload);
        *self = next;
    }
    pub fn scroll_view(&mut self, delta: isize) -> bool {
        if self.alternate.is_some() {
            return false;
        }
        self.grid.scroll_view(delta)
    }
    pub fn reset_scroll_view(&mut self) -> bool {
        self.grid.reset_scroll_view()
    }
    #[cfg(test)]
    pub fn feed(&mut self, mut bytes: &[u8], replies: &mut Vec<u8>) {
        while !bytes.is_empty() {
            let (used, _) = self.feed_frame(bytes, replies);
            bytes = &bytes[used..];
        }
    }

    /// Stop at a synchronized frame boundary, even if the next frame is
    /// already in the same PTY read. Payload fragments alone need no redraw.
    pub fn feed_frame(&mut self, bytes: &[u8], replies: &mut Vec<u8>) -> (usize, Update) {
        let mut update = Update::Unchanged;
        let mut rest = bytes;
        while !rest.is_empty() {
            if matches!(self.state, State::Ground)
                && self.utf8.is_empty()
                && !self.insert
                && !self.line_sets[self.active_set]
            {
                let left = rest.len();
                rest = self.ground(rest);
                if rest.len() < left {
                    update = Update::Pending;
                    continue;
                }
                // A complete Kitty command inside this read needs no copy into `payload`.
                if rest.starts_with(b"\x1b_")
                    && let Some(end) = memchr::memchr(0x1b, &rest[2..])
                    && end <= APC_LIMIT
                    && rest.get(end + 3) == Some(&b'\\')
                {
                    self.apc(&rest[2..end + 2], replies);
                    if !self.grid.kitty.receiving() {
                        update = Update::Pending;
                    }
                    rest = &rest[end + 4..];
                    continue;
                }
            }
            // Image and OSC payloads contain no terminator bytes before BEL/ESC.
            // Keep one extra byte on overflow so truncated strings are never decoded.
            if matches!(self.state, State::Dcs | State::Apc | State::Osc) {
                let (limit, end) = match self.state {
                    State::Dcs => (
                        crate::graphics::LIMIT,
                        memchr::memchr(0x1b, rest).unwrap_or(rest.len()),
                    ),
                    State::Apc => (APC_LIMIT, memchr::memchr(0x1b, rest).unwrap_or(rest.len())),
                    State::Osc => (
                        OSC_LIMIT,
                        memchr::memchr2(0x07, 0x1b, rest).unwrap_or(rest.len()),
                    ),
                    _ => unreachable!(),
                };
                let take = end.min((limit + 1).saturating_sub(self.payload.len()));
                self.payload.extend_from_slice(&rest[..take]);
                if matches!(self.state, State::Dcs) {
                    self.sixel.feed(&self.payload);
                }
                rest = &rest[end..];
                if rest.is_empty() {
                    break;
                }
            }
            let was_sync = self.synchronized;
            let byte = rest[0];
            match self.state {
                State::Ground if byte != 0x1b => update = Update::Pending,
                State::Esc if !matches!(byte, b'P' | b'_' | b'[' | b']') => {
                    update = Update::Pending
                }
                State::Csi if (0x40..=0x7e).contains(&byte) => update = Update::Pending,
                State::DcsEsc if byte == b'\\' => update = Update::Pending,
                _ => {}
            }
            let apc_end = matches!(self.state, State::ApcEsc) && byte == b'\\';
            self.byte(byte, replies);
            if (apc_end && !self.grid.kitty.receiving())
                || self.pending_title.is_some()
                || self.pending_clipboard.is_some()
            {
                update = Update::Pending;
            }
            rest = &rest[1..];
            if was_sync && !self.synchronized {
                update = Update::FrameEnd;
                break;
            }
        }
        (bytes.len() - rest.len(), update)
    }
    /// Text, simple control characters and the usual CSI sequences, as long as they are complete.
    /// Returns the rest, which starts with something that `byte` has to look at.
    #[inline]
    fn ground<'a>(&mut self, mut rest: &'a [u8]) -> &'a [u8] {
        while let Some(&first) = rest.first() {
            let used = match first {
                0x20..=0x7e => {
                    let n = printable(rest);
                    self.grid.put_ascii(&rest[..n], self.style);
                    self.last = Some(rest[n - 1] as char);
                    n
                }
                b'\r' => {
                    self.grid.cursor_x = 0;
                    self.grid.wrap_pending = false;
                    1
                }
                b'\n' => {
                    self.grid.linefeed();
                    1
                }
                0x1b => self.whole_csi(rest),
                0x80.. => {
                    let (used, last) = self.grid.put_utf8(rest, self.style);
                    self.last = last.or(self.last);
                    used
                }
                _ => 0,
            };
            if used == 0 {
                break;
            }
            rest = &rest[used..];
        }
        rest
    }
    /// Run the CSI sequence that `bytes` start with, if it is one of those that only take numbers
    /// and only touch the grid and style. Returns its length, or 0.
    #[inline]
    fn whole_csi(&mut self, bytes: &[u8]) -> usize {
        let mut values = [0usize; 32];
        let (mut n, mut value) = (0, 0usize);
        for (i, &b) in bytes.iter().enumerate().skip(1) {
            match b {
                b'[' if i == 1 => {}
                _ if i == 1 => return 0,
                b'0'..=b'9' => value = (value * 10 + usize::from(b - b'0')).min(1 << 20),
                b';'
                | b'@'..=b'H'
                | b'J'..=b'M'
                | b'P'
                | b'S'
                | b'T'
                | b'X'
                | b'`'
                | b'd'
                | b'f'
                | b'm'
                | b'r' => {
                    if n == values.len() {
                        return 0;
                    }
                    // Like any other number that does not fit.
                    values[n] = if value > 0xffff { 0 } else { value };
                    n += 1;
                    value = 0;
                    if b == b';' {
                        continue;
                    }
                    if b == b'm' {
                        self.sgr(&values[..n]);
                        self.grid.erase_bg = self.style.bg;
                    } else {
                        self.run_csi(b, false, &values[..n], &mut Vec::new());
                    }
                    return i + 1;
                }
                _ => return 0,
            }
        }
        0
    }
    fn print(&mut self, ch: char) {
        if self.insert {
            self.grid
                .insert_chars(unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0))
        }
        self.grid.put(ch, self.style);
        self.last = Some(ch);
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
                14 => self.active_set = 1,
                15 => self.active_set = 0,
                0x20..=0x7e => {
                    let ch = if self.line_sets[self.active_set] && b >= 96 {
                        "◆▒␉␌␍␊°±␤␋┘┐┌└┼⎺⎻─⎼⎽├┤┴┬│≤≥π≠£·"
                            .chars()
                            .nth((b - 96) as usize)
                            .unwrap_or(b as char)
                    } else {
                        b as char
                    };
                    self.print(ch)
                }
                0x80..=0xff => {
                    if self.utf8.is_empty() && !(0xc2..=0xf4).contains(&b) {
                        self.grid.put('�', self.style);
                        return;
                    }
                    self.utf8.push(b);
                    match std::str::from_utf8(&self.utf8) {
                        Ok(s) => {
                            if let Some(ch) = s.chars().next() {
                                self.print(ch);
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
            State::Charset(set) => {
                self.line_sets[set] = b == b'0';
                self.state = State::Ground;
            }
            State::IgnoreOne => self.state = State::Ground,
            State::Esc => {
                self.state = State::Ground;
                match b {
                    b'[' => {
                        self.params.clear();
                        self.state = State::Csi;
                    }
                    b']' => {
                        self.payload.clear();
                        self.state = State::Osc
                    }
                    b'(' | b')' => self.state = State::Charset((b - b'(') as usize),
                    b'*' | b'+' | b'%' | b'#' => self.state = State::IgnoreOne,
                    b'P' => {
                        self.payload.clear();
                        self.sixel.reset();
                        self.state = State::Dcs
                    }
                    b'_' => {
                        self.payload.clear();
                        self.state = State::Apc
                    }
                    b'7' => self.saved_cursor = self.cursor(),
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
                    b'c' => self.reset(),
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
                    if self.payload.len() <= OSC_LIMIT {
                        self.osc(replies);
                    }
                    self.state = State::Ground;
                } else if b == 0x1b {
                    self.state = State::OscEsc;
                } else if self.payload.len() <= OSC_LIMIT {
                    self.payload.push(b);
                }
            }
            State::OscEsc => {
                if b == 92 && self.payload.len() <= OSC_LIMIT {
                    self.osc(replies)
                }
                self.state = if b == b'\\' {
                    State::Ground
                } else {
                    State::Osc
                }
            }
            State::Dcs => self.state = State::DcsEsc,
            State::DcsEsc => {
                if b == b'\\' && self.payload.len() <= crate::graphics::LIMIT {
                    self.sixel.draw(&mut self.grid, &self.payload);
                }
                self.state = if b == b'\\' {
                    State::Ground
                } else {
                    State::Dcs
                }
            }
            State::Apc => self.state = State::ApcEsc,
            State::ApcEsc => {
                if b == b'\\' && self.payload.len() <= APC_LIMIT {
                    let payload = std::mem::take(&mut self.payload);
                    self.apc(&payload, replies);
                    self.payload = payload;
                }
                self.state = if b == b'\\' {
                    State::Ground
                } else {
                    State::Apc
                }
            }
        }
    }
    fn apc(&mut self, data: &[u8], replies: &mut Vec<u8>) {
        let mut kitty = std::mem::take(&mut self.grid.kitty);
        self.grid.hold_removed = self.synchronized;
        let count = self.grid.images.len() + kitty.virtual_count();
        kitty.handle(&mut self.grid, data, replies);
        self.removed_image |= self.grid.images.len() + kitty.virtual_count() < count;
        self.grid.kitty = kitty;
    }
    fn osc(&mut self, replies: &mut Vec<u8>) {
        use std::io::Write;
        let Ok(s) = std::str::from_utf8(&self.payload) else {
            return;
        };
        let Some((cmd, rest)) = s.split_once(';') else {
            return;
        };
        match cmd {
            "0" | "2" => {
                let title: String = rest
                    .chars()
                    .filter(|&c| !c.is_control())
                    .take(256)
                    .collect();
                self.pending_title = Some(title);
                return;
            }
            "52" => {
                if self.osc52 != Osc52Mode::Write {
                    return;
                }
                let Some((_, data)) = rest.split_once(';') else {
                    return;
                };
                if data == "?" {
                    return;
                }
                let decoded = if data.bytes().any(|b| b.is_ascii_whitespace()) {
                    let compact: Vec<u8> =
                        data.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
                    STANDARD.decode(&compact).ok()
                } else {
                    STANDARD.decode(data.as_bytes()).ok()
                };
                if let Some(bytes) = decoded
                    && let Ok(text) = String::from_utf8(bytes)
                {
                    self.pending_clipboard = Some(text);
                }
                return;
            }
            _ => {}
        }
        let Some(key) = s.strip_suffix(";?") else {
            return;
        };
        let color = match key {
            "10" => self.palette.fg,
            "11" => self.palette.bg,
            "12" => self.palette.cursor,
            _ => {
                let Some(index) = key.strip_prefix("4;").and_then(|n| n.parse().ok()) else {
                    return;
                };
                self.palette.resolve(Color::indexed(index), true)
            }
        };
        let (r, g, b) = color;
        let _ = write!(
            replies,
            "\x1b]{key};rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}\x1b\\"
        );
    }
    fn cursor(&self) -> SavedCursor {
        SavedCursor {
            x: self.grid.cursor_x,
            y: self.grid.cursor_y,
            style: self.style,
            sets: self.line_sets,
            active: self.active_set,
            wrap: self.grid.wrap_pending,
            origin: self.grid.origin,
        }
    }
    fn restore_cursor(&mut self) {
        let c = self.saved_cursor;
        self.grid.cursor_x = c.x.min(self.grid.cols - 1);
        self.grid.cursor_y = c.y.min(self.grid.rows - 1);
        self.style = c.style;
        self.grid.erase_bg = c.style.bg;
        self.line_sets = c.sets;
        self.active_set = c.active;
        self.grid.origin = c.origin;
        self.grid.wrap_pending = c.wrap && self.grid.cursor_x == self.grid.cols - 1;
    }
    fn csi(&mut self, code: u8, replies: &mut Vec<u8>) {
        if code == b'u' && matches!(self.params.first(), Some(b'?' | b'>' | b'<' | b'=')) {
            let mut nums = self.params[1..]
                .split(|&x| x == b';')
                .map(|v| std::str::from_utf8(v).ok()?.parse::<u8>().ok());
            let n = nums.next().flatten();
            let g = &mut self.grid;
            match self.params[0] {
                b'?' => {
                    replies.extend_from_slice(format!("\x1b[?{}u", g.keyboard_flags).as_bytes())
                }
                b'<' => {
                    for _ in 0..n.unwrap_or(1).max(1) {
                        g.keyboard_flags = g.keyboard_stack.pop().unwrap_or_default()
                    }
                }
                b'>' => {
                    if g.keyboard_stack.is_full() {
                        g.keyboard_stack.remove(0);
                    }
                    g.keyboard_stack.push(g.keyboard_flags);
                    g.keyboard_flags = n.unwrap_or(0) & 1;
                }
                _ => {
                    let flags = n.unwrap_or(0) & 1;
                    match nums.next().flatten() {
                        Some(2) => g.keyboard_flags |= flags,
                        Some(3) => g.keyboard_flags &= !flags,
                        _ => g.keyboard_flags = flags,
                    }
                }
            }
            return;
        }
        let private = self.params.first() == Some(&b'?');
        let raw = if private {
            &self.params[1..]
        } else {
            &self.params[..]
        };
        if raw.first() == Some(&b'>') {
            match code {
                b'c' => replies.extend_from_slice(b"\x1b[>0;1;0c"),
                b'q' => replies.extend_from_slice(b"\x1bP>|kitanitty 0.1.0\x1b\\"),
                _ => {}
            }
            return;
        }
        if private && code == b'p' && raw.ends_with(b"$") {
            if let Ok(mode) = std::str::from_utf8(&raw[..raw.len() - 1])
                .unwrap_or("")
                .parse::<usize>()
            {
                let status = match mode {
                    2026 => {
                        if self.synchronized {
                            1
                        } else {
                            2
                        }
                    }
                    1004 => {
                        if self.focus_events {
                            1
                        } else {
                            2
                        }
                    }
                    2004 => {
                        if self.bracketed_paste {
                            1
                        } else {
                            2
                        }
                    }
                    _ => 0,
                };
                replies.extend_from_slice(format!("\x1b[?{mode};{status}$y").as_bytes());
            }
            return;
        }
        if private && !matches!(code, b'h' | b'l') {
            return;
        }
        if code == b'q' && raw.ends_with(b" ") {
            self.grid.cursor_shape = raw
                .first()
                .copied()
                .unwrap_or(0)
                .saturating_sub(b'0')
                .min(6);
            return;
        }
        if !raw
            .iter()
            .all(|b| b.is_ascii_digit() || matches!(b, b';' | b':'))
        {
            return;
        }
        let mut values = ArrayVec::<usize, 32>::new();
        let parse = |part: &[u8]| {
            std::str::from_utf8(part)
                .ok()
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(0) as usize
        };
        for group in raw.split(|b| *b == b';') {
            let mut parts = group.split(|b| *b == b':');
            let v = parse(parts.next().unwrap_or_default());
            if v == 4 && group.contains(&b':') {
                let _ = values.try_push(if parts.next() == Some(&b"0"[..]) {
                    24
                } else {
                    4
                });
            } else if matches!(v, 38 | 48 | 58) && group.contains(&b':') {
                let sub: ArrayVec<&[u8], 8> = parts.collect();
                let _ = values.try_push(v);
                match sub.first().copied().map(parse) {
                    Some(2) if sub.len() >= 5 => {
                        let _ = values.try_push(2);
                        for p in &sub[2..5] {
                            let _ = values.try_push(parse(p));
                        }
                    }
                    Some(2) if sub.len() == 4 => {
                        let _ = values.try_push(2);
                        for p in &sub[1..4] {
                            let _ = values.try_push(parse(p));
                        }
                    }
                    Some(5) if sub.len() >= 2 => {
                        let _ = values.try_push(5);
                        let _ = values.try_push(parse(sub[1]));
                    }
                    _ => {}
                }
            } else {
                let _ = values.try_push(v);
                for sub in parts.filter(|part| !part.is_empty()) {
                    let _ = values.try_push(parse(sub));
                }
            }
        }
        self.run_csi(code, private, &values, replies);
    }
    fn run_csi(&mut self, code: u8, private: bool, values: &[usize], replies: &mut Vec<u8>) {
        if matches!(
            code,
            b'A'..=b'H'
                | b'J'
                | b'K'
                | b'd'
                | b'f'
                | b'r'
                | b'u'
                | b'X'
                | b'P'
                | b'@'
                | b'L'
                | b'M'
        ) {
            self.grid.wrap_pending = false;
        }
        let n = |i: usize, default: usize| {
            values
                .get(i)
                .copied()
                .filter(|v| *v != 0)
                .unwrap_or(default)
        };
        let top = if self.grid.origin {
            self.grid.scroll_top
        } else {
            0
        };
        let bottom = if self.grid.origin {
            self.grid.scroll_bottom
        } else {
            self.grid.rows - 1
        };
        match code {
            b'b' => {
                if let Some(ch) = self.last {
                    for _ in 0..n(0, 1) {
                        self.print(ch)
                    }
                }
            }
            b'h' | b'l' if !private && n(0, 0) == 4 => self.insert = code == b'h',

            b'A' => self.grid.cursor_y = self.grid.cursor_y.saturating_sub(n(0, 1)).max(top),
            b'B' => self.grid.cursor_y = (self.grid.cursor_y + n(0, 1)).min(bottom),
            b'C' => self.grid.cursor_x = (self.grid.cursor_x + n(0, 1)).min(self.grid.cols - 1),
            b'D' => self.grid.cursor_x = self.grid.cursor_x.saturating_sub(n(0, 1)),
            b'E' => {
                self.grid.cursor_y = (self.grid.cursor_y + n(0, 1)).min(bottom);
                self.grid.cursor_x = 0;
            }
            b'F' => {
                self.grid.cursor_y = self.grid.cursor_y.saturating_sub(n(0, 1)).max(top);
                self.grid.cursor_x = 0;
            }
            b'G' | b'`' => self.grid.cursor_x = n(0, 1).saturating_sub(1).min(self.grid.cols - 1),
            b'H' | b'f' => {
                self.grid.cursor_y = (top + n(0, 1) - 1).min(bottom);
                self.grid.cursor_x = n(1, 1).saturating_sub(1).min(self.grid.cols - 1);
            }
            b'd' => self.grid.cursor_y = (top + n(0, 1) - 1).min(bottom),
            b'J' => self.grid.erase_display(n(0, 0)),
            b'K' => self.grid.erase_line(n(0, 0)),
            b'@' => self.grid.insert_chars(n(0, 1)),
            b'P' => self.grid.delete_chars(n(0, 1)),
            b'X' => {
                let x = self.grid.cursor_x;
                let count = n(0, 1).min(self.grid.cols - x);
                self.grid.erase_chars(x..x + count, self.style.bg);
                self.grid.has_text |= self.style.bg != Color::DEFAULT;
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
                    self.grid.cursor_y = if self.grid.origin { top } else { 0 };
                }
            }
            b'm' => {
                self.sgr(values);
                self.grid.erase_bg = self.style.bg
            }
            b's' => self.saved_cursor = self.cursor(),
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
            b't' if n(0, 0) == 16 => replies.extend_from_slice(
                format!("\x1b[6;{};{}t", self.grid.cell_h, self.grid.cell_w).as_bytes(),
            ),
            b't' if n(0, 0) == 18 => replies.extend_from_slice(
                format!("\x1b[8;{};{}t", self.grid.rows, self.grid.cols).as_bytes(),
            ),
            b't' if n(0, 0) == 14 => replies.extend_from_slice(
                format!(
                    "\x1b[4;{};{}t",
                    self.grid.rows * self.grid.cell_h,
                    self.grid.cols * self.grid.cell_w
                )
                .as_bytes(),
            ),
            b'c' => replies.extend_from_slice(b"\x1b[?1;2;4c"),
            b'h' | b'l' if private => {
                let enabled = code == b'h';
                for &value in values {
                    self.mode(value, enabled);
                }
            }
            _ => {}
        }
    }
    fn mode(&mut self, value: usize, enabled: bool) {
        match value {
            1 => self.app_cursor = enabled,
            6 => {
                self.grid.origin = enabled;
                self.grid.cursor_x = 0;
                self.grid.cursor_y = if enabled { self.grid.scroll_top } else { 0 };
            }
            7 => {
                self.grid.autowrap = enabled;
                self.grid.wrap_pending = false;
            }
            25 => self.grid.cursor_visible = enabled,
            47 | 1047 | 1049 => {
                if enabled && self.alternate.is_none() {
                    let primary = self.cursor();
                    let mut alt = Grid::new(self.grid.cols, self.grid.rows, 0);
                    alt.set_cell_size(self.grid.cell_w, self.grid.cell_h);
                    std::mem::swap(&mut alt, &mut self.grid);
                    self.grid.erase_bg = self.style.bg;
                    self.alternate = Some((alt, primary, std::mem::take(&mut self.saved_cursor)));
                } else if !enabled
                    && let Some((mut original, primary, saved)) = self.alternate.take()
                {
                    std::mem::swap(&mut original, &mut self.grid);
                    self.saved_cursor = primary;
                    self.restore_cursor();
                    self.saved_cursor = saved;
                }
            }
            1000 | 1002 | 1003 => self.mouse_mode = if enabled { value as u16 } else { 0 },
            1004 => self.focus_events = enabled,
            1006 => self.mouse_sgr = enabled,
            2004 => self.bracketed_paste = enabled,
            2026 => {
                if enabled && !self.synchronized {
                    self.sync_since = Some(Instant::now());
                }
                self.synchronized = enabled;
            }
            _ => {}
        }
    }
    fn sgr(&mut self, values: &[usize]) {
        let mut i = 0;
        while i < values.len() {
            match values[i] {
                0 => self.style = Style::default(),
                1 => self.style.set(BOLD, true),
                2 => self.style.set(DIM, true),
                3 => self.style.set(ITALIC, true),
                8 => self.style.set(HIDDEN, true),
                9 => self.style.set(STRIKE, true),
                23 => self.style.set(ITALIC, false),
                28 => self.style.set(HIDDEN, false),
                29 => self.style.set(STRIKE, false),
                4 => self.style.set(UNDERLINE, true),
                7 => self.style.set(INVERSE, true),
                22 => {
                    self.style.set(BOLD, false);
                    self.style.set(DIM, false)
                }
                24 => self.style.set(UNDERLINE, false),
                27 => self.style.set(INVERSE, false),
                30..=37 => self.style.fg = Color::indexed((values[i] - 30) as u8),
                40..=47 => self.style.bg = Color::indexed((values[i] - 40) as u8),
                90..=97 => self.style.fg = Color::indexed((values[i] - 90 + 8) as u8),
                100..=107 => self.style.bg = Color::indexed((values[i] - 100 + 8) as u8),
                39 => self.style.fg = Color::DEFAULT,
                49 => self.style.bg = Color::DEFAULT,
                59 => self.style.ul = Color::DEFAULT,
                38 | 48 | 58 => {
                    let target = values[i];
                    let color = match values.get(i + 1) {
                        Some(5) if i + 2 < values.len() => {
                            i += 2;
                            Some(Color::indexed(values[i].min(255) as u8))
                        }
                        Some(2) if i + 4 < values.len() => {
                            let c = Color::rgb(
                                values[i + 2].min(255) as u8,
                                values[i + 3].min(255) as u8,
                                values[i + 4].min(255) as u8,
                            );
                            i += 4;
                            Some(c)
                        }
                        // Cut short: there is nothing useful behind it.
                        Some(2 | 5) | None => return,
                        Some(_) => {
                            i += 1;
                            None
                        }
                    };
                    if let Some(color) = color {
                        if target == 38 {
                            self.style.fg = color;
                        } else if target == 48 {
                            self.style.bg = color;
                        } else {
                            self.style.ul = color;
                        }
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

/// Length of the printable ASCII that `bytes` start with.
#[inline(always)]
fn printable(bytes: &[u8]) -> usize {
    let mut n = 0;
    for chunk in bytes.as_chunks::<16>().0 {
        // The top bit is set below 0x20 (borrow), at 0x7f (carry) and from 0x80.
        let mut bad = 0u8;
        for b in chunk {
            bad |= b.wrapping_sub(0x20) | b.wrapping_add(1) | b;
        }
        if bad & 0x80 != 0 {
            break;
        }
        n += 16;
    }
    let rest = bytes[n..].iter().take(16);
    n + rest.take_while(|b| (0x20..=0x7e).contains(*b)).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alternate_screen_restores_text() {
        let mut t = Terminal::new(8, 2, 3);
        let mut r = vec![];
        t.feed(b"main\x1b[?1049halt\x1b[?1049l", &mut r);
        assert!(t.grid.cells[0][0].text().as_str() == "m");
    }
    #[test]
    fn truecolor_and_cursor_report() {
        let mut t = Terminal::new(8, 2, 0);
        let mut r = vec![];
        t.feed(b"\x1b[38;2;1;2;3mX\x1b[6n", &mut r);
        assert_eq!(t.grid.cells[0][0].style().fg, Color::rgb(1, 2, 3));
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
        assert_eq!(t.grid.cells[0][0].text().as_str(), "界");
        assert_eq!(t.grid.cells[0][1].width(), 0);
        assert_eq!(t.grid.cells[0][2].text().as_str(), "�");
        assert_eq!(t.grid.cells[0][3].text().as_str(), "X");
    }
    #[test]
    fn cursor_position_cancels_pending_wrap() {
        let mut t = Terminal::new(2, 2, 0);
        t.feed(b"ab\x1b[1;1HX", &mut vec![]);
        assert_eq!(t.grid.cells[0][0].text().as_str(), "X");
        assert_eq!(t.grid.cells[0][1].text().as_str(), "b");
    }
}

#[cfg(test)]
mod tui_tests {
    use super::*;
    #[test]
    fn synchronized_update_expires() {
        let mut t = Terminal::new(8, 2, 0);
        assert_eq!(t.expire_sync(Instant::now()), None);
        t.feed(b"\x1b[?2026hX", &mut vec![]);
        let now = Instant::now();
        assert!(t.expire_sync(now).is_some_and(|left| left <= SYNC_TIMEOUT));
        // Repeating the start does not extend the deadline.
        t.feed(b"\x1b[?2026h", &mut vec![]);
        assert_eq!(t.expire_sync(now + SYNC_TIMEOUT), None);
        assert!(!t.synchronized);
        // The mode works again afterwards.
        t.feed(b"\x1b[?2026l\x1b[?2026h", &mut vec![]);
        assert!(t.synchronized && t.expire_sync(Instant::now()).is_some());
    }
    #[test]
    fn ris_restores_initial_state() {
        let mut t = Terminal::new(20, 5, 10);
        t.feed(
            b"old\r\n\n\n\n\n\n\x1b[?1049h\x1b[?1;6;1003;1004;1006;2004;2026h\x1b[?25;7l",
            &mut vec![],
        );
        t.feed(b"\x1b[2;3r\x1b[4h\x1b(0\x1b[3 q\x1b[>1u\x1b[41mtext\x1b_Ga=t,i=1,f=24,s=1,v=1,q=2;AAAA\x1b\\", &mut vec![]);
        t.set_cell_size(9, 18);
        t.feed(b"\x1bcq", &mut vec![]);
        let g = &t.grid;
        assert!(!t.synchronized && !t.app_cursor && !t.bracketed_paste && !t.focus_events);
        assert!(!t.mouse_sgr && t.mouse_mode == 0 && t.on_primary());
        assert!(g.cursor_visible && g.autowrap && !g.origin && g.cursor_shape == 0);
        assert_eq!((g.scroll_top, g.scroll_bottom, g.keyboard_flags), (0, 4, 0));
        assert_eq!((g.cell_w, g.cell_h, g.cursor_x, g.cursor_y), (9, 18, 1, 0));
        assert_eq!(g.cells[0][0].text().as_str(), "q");
        assert_eq!(g.cells[0][0].style(), Style::default());
        assert!((0..g.scrollback.len()).any(|i| g.scrollback.text(i) == "old"));
    }
    /// Results must not depend on where reads split the stream.
    #[test]
    fn split_reads_do_not_change_the_result() {
        let mut stream = "日本語 mixed│text\r\n\x1b[31m赤\x1b[0m é\u{301}😀"
            .as_bytes()
            .to_vec();
        stream.extend(
            b"\xe6\x97\xff\xc0ok\x1b_Ga=T,f=24,s=1,v=1,i=1;/wAA\x1b\\\x1b_Gbad\x1b\\end\xe3\x81",
        );
        stream.extend(b"\x82\x1b_Ga=T,f=24,s=1,v=1;AP8A\x1b\\");
        let mut whole = Terminal::new(14, 4, 3);
        let mut expected = vec![];
        whole.feed(&stream, &mut expected);
        for step in 1..stream.len() {
            let mut t = Terminal::new(14, 4, 3);
            let mut r = vec![];
            stream.chunks(step).for_each(|c| t.feed(c, &mut r));
            assert_eq!(t.grid.cells, whole.grid.cells, "step {step}");
            assert_eq!(t.grid.images.len(), whole.grid.images.len());
            assert_eq!(r, expected);
        }
    }
    /// The fast paths for complete sequences have to agree with the byte-wise state machine.
    #[test]
    fn random_streams_do_not_depend_on_reads() {
        let tokens = [
            "a",
            "hello world",
            "The quick brown fox jumps over it",
            "漢字かな",
            "│─┼",
            "é",
            "\u{301}",
            "\u{200d}",
            "😀",
            "\u{fe0f}",
            "\u{3000}",
            "\r\n",
            "\n",
            "\r",
            "\x08",
            "\t",
            "\x0b",
            "\x07",
            "\x7f",
            "\x1b[m",
            "\x1b[0m",
            "\x1b[1;31m",
            "\x1b[38;2;1;2;3m",
            "\x1b[48;5;200m",
            "\x1b[38;2;1;2m",
            "\x1b[38;5m",
            "\x1b[38;7;1m",
            "\x1b[99999;1m",
            "\x1b[4:3;58:2::9:8:7m",
            "\x1b[7;9;2;3;8m",
            "\x1b[27;29;22;23;28m",
            "\x1b[39;49m",
            "\x1b[H",
            "\x1b[3;5H",
            "\x1b[;7H",
            "\x1b[99;99H",
            "\x1b[A",
            "\x1b[2B",
            "\x1b[3C",
            "\x1b[4D",
            "\x1b[E",
            "\x1b[2F",
            "\x1b[5G",
            "\x1b[2d",
            "\x1b[70000C",
            "\x1b[J",
            "\x1b[1J",
            "\x1b[2J",
            "\x1b[K",
            "\x1b[1K",
            "\x1b[2K",
            "\x1b[3X",
            "\x1b[2P",
            "\x1b[2@",
            "\x1b[L",
            "\x1b[2M",
            "\x1b[S",
            "\x1b[2T",
            "\x1b[2;4r",
            "\x1b[r",
            "\x1b[3b",
            "\x1b[?7l",
            "\x1b[?7h",
            "\x1b[?6h",
            "\x1b[?6l",
            "\x1b[4h",
            "\x1b[4l",
            "\x1b[?1049h",
            "\x1b[?1049l",
            "\x1b7",
            "\x1b8",
            "\x1b[s",
            "\x1b[u",
            "\x1bM",
            "\x1b(0",
            "\x1b(B",
            "\x1b[6n",
            "\x1b[!p",
            "\x1b[?2026h",
            "\x1b[?2026l",
            "\x1b[1:2m",
            "\x1b[",
            "\x1b",
        ];
        let invalid: [&[u8]; 6] = [
            b"\xff",
            b"\xe3\x81",
            b"\xc0\x80",
            b"\xed\xa0\x80",
            b"\xf4\x90\x80\x80",
            b"\x80",
        ];
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let mut rand = |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 20) as usize % n
        };
        for _ in 0..1500 {
            let (cols, rows) = (1 + rand(40), 1 + rand(6));
            let mut stream = Vec::new();
            for _ in 0..rand(120) {
                match rand(tokens.len() + invalid.len()).checked_sub(tokens.len()) {
                    Some(i) => stream.extend_from_slice(invalid[i]),
                    None => stream.extend_from_slice(tokens[rand(tokens.len())].as_bytes()),
                }
            }
            let run = |step: usize| {
                let mut t = Terminal::new(cols, rows, 10);
                let mut replies = vec![];
                stream.chunks(step).for_each(|c| t.feed(c, &mut replies));
                let g = &t.grid;
                let history = (0..g.scrollback.len()).map(|i| g.scrollback.text(i));
                let cursor = (g.cursor_x, g.cursor_y, g.wrap_pending);
                (
                    history.collect::<Vec<_>>(),
                    cursor,
                    replies,
                    t.style,
                    t.grid.cells,
                )
            };
            let whole = run(usize::MAX);
            for step in [1, 7] {
                let text = String::from_utf8_lossy(&stream);
                assert!(run(step) == whole, "{cols}x{rows} step {step} {text:?}");
            }
        }
    }
    #[test]
    fn status_bar_and_partial_scroll() {
        let mut t = Terminal::new(6, 4, 0);
        t.feed(b"\x1b[?1049h\x1b[4;1H\x1b[7mstatus\x1b[0m\x1b[1;3r\x1b[?6h\x1b[2;1H\x1b(0lq\x1b[3bk\x1b(B\x1b[3;1H\x1b[44m\n",&mut vec![]);
        let line = |y: usize| {
            t.grid.cells[y]
                .iter()
                .map(|c| c.text().to_string())
                .collect::<String>()
        };
        assert_eq!(line(0), "┌────┐");
        assert_eq!(line(3), "status");
        assert_eq!(
            t.grid.cells[3][0].style().colors(),
            ((16, 18, 23), (220, 220, 220))
        );
        assert_eq!(t.grid.cells[2][0].style().bg, Color::indexed(4));
    }
    #[test]
    fn probes_leave_cursor_and_attributes_intact() {
        let mut t = Terminal::new(8, 4, 0);
        let mut r = vec![];
        t.feed(
            b"\x1b[2;3H\x1b[38:2::17:18:19;4:3m\x1b[?u\x1b[>q\x1b[>4;2m\x1b[?2026$p\x1b]11;?\x1b",
            &mut r,
        );
        t.feed(b"\\\x1b[5n\x1b[6 qX", &mut r);
        assert_eq!(
            r,
            b"\x1b[?0u\x1bP>|kitanitty 0.1.0\x1b\\\x1b[?2026;2$y\x1b]11;rgb:1010/1212/1717\x1b\\\x1b[0n"
        );
        assert_eq!(t.grid.cursor_shape, 6);
        let c = &t.grid.cells[1][2];
        assert_eq!(c.text().as_str(), "X");
        assert_eq!(c.style().fg, Color::rgb(17, 18, 19));
        assert!(c.style().has(UNDERLINE) && !c.style().has(ITALIC));
    }
    #[test]
    fn erase_and_no_wrap() {
        let mut t = Terminal::new(4, 2, 0);
        t.feed(
            b"\x1b[?7labcdE\x1b[2;1Hwxyz\x1b[2;2H\x1b[45m\x1b[1J",
            &mut vec![],
        );
        assert_eq!(t.grid.cells[1][2].text().as_str(), "y");
        assert_eq!(t.grid.cells[1][1].style().bg, Color::indexed(5));
        assert_eq!(t.grid.scrollback.len(), 0);
    }
}

#[test]
fn continuous_image_stream() {
    let mut t = Terminal::new(8, 2, 0);
    let mut replies = vec![];
    let stream = b"\x1b[?2026hA\x1b[?2026l\x1b[?2026hB";
    let (used, changed) = t.feed_frame(stream, &mut replies);
    assert!(changed == Update::FrameEnd && !t.synchronized);
    assert_eq!(t.grid.cursor_x, 1);
    t.feed(&stream[used..], &mut replies);
    assert!(t.synchronized);
    assert_eq!(t.grid.cursor_x, 2);
    t.feed(b"\x1b[?2026l", &mut replies);
    let image = b"\x1b_Ga=T,f=24,s=2,v=1,i=1,m=1;/wAA\x1b\\\x1b_Gm=0;AP8A\x1b\\";
    for (i, byte) in image.iter().enumerate() {
        let (_, changed) = t.feed_frame(std::slice::from_ref(byte), &mut replies);
        assert_eq!(changed == Update::Pending, i + 1 == image.len());
    }
    assert_eq!(t.grid.images.len(), 1);
}

#[cfg(test)]
#[test]
fn osc_title_clipboard_palette_and_focus_mode() {
    let mut t = Terminal::new(20, 4, 10);
    t.palette.bg = (1, 2, 3);
    t.palette.fg = (4, 5, 6);
    t.palette.cursor = (7, 8, 9);
    t.palette.ansi[1] = (10, 20, 30);

    let mut replies = Vec::new();
    t.feed(b"\x1b]2;hello\x07world\x07", &mut replies);
    assert_eq!(t.pending_title.take().as_deref(), Some("hello"));

    // Control characters are stripped from window titles.
    t.feed(b"\x1b]0;tab\x09title\x1b\\", &mut replies);
    assert_eq!(t.pending_title.take().as_deref(), Some("tabtitle"));

    // OSC 52 write decodes base64; read query is ignored.
    t.feed(b"\x1b]52;c;?\x07", &mut replies);
    assert!(t.pending_clipboard.is_none());
    t.feed(b"\x1b]52;c;aGVsbG8=\x1b\\", &mut replies);
    assert_eq!(t.pending_clipboard.take().as_deref(), Some("hello"));

    t.osc52 = Osc52Mode::Off;
    t.feed(b"\x1b]52;c;aGVsbG8=\x07", &mut replies);
    assert!(t.pending_clipboard.is_none());

    // OSC 10/11/12/4;? reflect custom palette.
    replies.clear();
    t.feed(
        b"\x1b]10;?\x07\x1b]11;?\x07\x1b]12;?\x07\x1b]4;1;?\x07",
        &mut replies,
    );
    let rep = String::from_utf8(replies).unwrap();
    assert!(rep.contains("\x1b]10;rgb:0404/0505/0606\x1b\\"));
    assert!(rep.contains("\x1b]11;rgb:0101/0202/0303\x1b\\"));
    assert!(rep.contains("\x1b]12;rgb:0707/0808/0909\x1b\\"));
    assert!(rep.contains("\x1b]4;1;rgb:0a0a/1414/1e1e\x1b\\"));

    // DECSET 1004 focus events + DECRQM query.
    let mut focus_rep = Vec::new();
    t.feed(b"\x1b[?1004h\x1b[?1004$p", &mut focus_rep);
    assert!(t.focus_events);
    assert_eq!(focus_rep, b"\x1b[?1004;1$y");
    focus_rep.clear();
    t.feed(b"\x1b[?1004l\x1b[?1004$p", &mut focus_rep);
    assert!(!t.focus_events);
    assert_eq!(focus_rep, b"\x1b[?1004;2$y");

    // Dynamic cell size reflected in CSI 16t and CSI 14t.
    t.set_cell_size(12, 24);
    let mut size_rep = Vec::new();
    t.feed(b"\x1b[16t\x1b[14t", &mut size_rep);
    assert_eq!(size_rep, b"\x1b[6;24;12t\x1b[4;96;240t");
}

#[test]
fn kitty_keyboard_stack_and_screens() {
    let mut t = Terminal::new(8, 2, 0);
    let mut r = vec![];
    t.feed(b"\x1b[?u", &mut r);
    assert_eq!(r, b"\x1b[?0u");
    r.clear();
    // Push flags=1, then update with mode 3 (clear) and mode 2 (or).
    t.feed(b"\x1b[>1u\x1b[?u", &mut r);
    assert_eq!(r, b"\x1b[?1u");
    r.clear();
    t.feed(b"\x1b[=1;3u\x1b[?u\x1b[=1;2u\x1b[?u", &mut r);
    assert_eq!(r, b"\x1b[?0u\x1b[?1u");
    r.clear();
    // Alternate screen has independent keyboard state and stack.
    t.feed(
        b"\x1b[?1049h\x1b[?u\x1b[>1u\x1b[>0u\x1b[?u\x1b[<1u\x1b[?u",
        &mut r,
    );
    assert_eq!(r, b"\x1b[?0u\x1b[?0u\x1b[?1u");
    r.clear();
    t.feed(b"\x1b[?1049l\x1b[?u", &mut r);
    assert_eq!(r, b"\x1b[?1u");
    r.clear();
    // Pop restores previous flags, popping empty stack returns 0.
    t.feed(b"\x1b[<u\x1b[?u\x1b[<5u\x1b[?u", &mut r);
    assert_eq!(r, b"\x1b[?0u\x1b[?0u");
    // Pushing past stack capacity (16) drops oldest without panicking.
    for i in 0..20 {
        let seq = format!("\x1b[>{}u", i & 1);
        t.feed(seq.as_bytes(), &mut r);
    }
    assert_eq!(t.grid.keyboard_stack.len(), 16);
}

#[cfg(test)]
#[test]
fn sgr_underline_color_and_reset() {
    let mut t = Terminal::new(8, 2, 0);
    let mut r = vec![];
    t.feed(
        b"\x1b[58;5;7mA\x1b[58;2;1;2;3mB\x1b[58:5:9mC\x1b[58:2::10:20:30mD\x1b[58:2:0:40:50:60mE\x1b[58:2:70:80:90mF\x1b[59mG\x1b[58;5;4;0mH",
        &mut r,
    );
    assert_eq!(t.grid.cells[0][0].style().ul, Color::indexed(7));
    assert_eq!(t.grid.cells[0][1].style().ul, Color::rgb(1, 2, 3));
    assert_eq!(t.grid.cells[0][2].style().ul, Color::indexed(9));
    assert_eq!(t.grid.cells[0][3].style().ul, Color::rgb(10, 20, 30));
    assert_eq!(t.grid.cells[0][4].style().ul, Color::rgb(40, 50, 60));
    assert_eq!(t.grid.cells[0][5].style().ul, Color::rgb(70, 80, 90));
    assert_eq!(t.grid.cells[0][6].style().ul, Color::DEFAULT);
    assert_eq!(t.grid.cells[0][7].style().ul, Color::DEFAULT);
}
