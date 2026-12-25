use crate::grid::Grid;
use std::{
    ffi::{CStr, CString, c_char, c_void},
    ops::Range,
};

#[link(name = "SDL2")]
unsafe extern "C" {
    fn SDL_GetClipboardText() -> *mut c_char;
    fn SDL_SetClipboardText(text: *const c_char) -> i32;
    fn SDL_free(ptr: *mut c_void);
}

pub fn set(text: &str) -> bool {
    let Ok(text) = CString::new(text) else {
        return false;
    };
    // SAFETY: SDL copies the live NUL-terminated string on the window thread.
    unsafe { SDL_SetClipboardText(text.as_ptr()) == 0 }
}
pub fn get() -> Option<String> {
    // SAFETY: SDL returns an allocated C string to release with SDL_free.
    unsafe {
        let p = SDL_GetClipboardText();
        if p.is_null() {
            return None;
        }
        let text = CStr::from_ptr(p).to_string_lossy().into_owned();
        SDL_free(p.cast());
        Some(text)
    }
}

pub fn paste(text: &str, bracketed: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 12);
    if text.is_empty() {
        return out;
    }
    if bracketed {
        out.extend_from_slice(b"\x1b[200~")
    }
    let mut bytes = text.bytes().peekable();
    while let Some(b) = bytes.next() {
        match b {
            // Clipboard content must not be able to end a bracketed paste early.
            0x1b if bracketed => continue,
            b'\r' | b'\n' => {
                if b == b'\r' && bytes.peek() == Some(&b'\n') {
                    bytes.next();
                }
                out.push(if bracketed { b'\n' } else { b'\r' });
            }
            _ => out.push(b),
        }
    }
    if bracketed {
        out.extend_from_slice(b"\x1b[201~")
    }
    out
}

// Row-major coordinates. Both endpoints are inclusive.
pub type Point = (usize, usize);
#[derive(Default)]
pub struct Selection {
    anchor: Point,
    end: Point,
    pub dragging: bool,
    active: bool,
}
impl Selection {
    pub fn start(&mut self, point: Point) {
        *self = Self {
            anchor: point,
            end: point,
            dragging: true,
            active: false,
        }
    }
    pub fn update(&mut self, point: Point) -> bool {
        let changed = self.end != point;
        self.end = point;
        self.active |= changed;
        changed
    }
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn clear(&mut self) -> bool {
        let active = self.active;
        *self = Self::default();
        active
    }
    pub fn range(&self, g: &Grid, row: usize) -> Option<Range<usize>> {
        let (first, left) = self.anchor.min(self.end);
        let (last, right) = self.anchor.max(self.end);
        if !self.active || !(first..=last).contains(&row) {
            return None;
        }
        let mut start = if row == first { left } else { 0 };
        let mut end = if row == last { right + 1 } else { g.cols };
        let cells = &g.cells[row];
        if cells[start].width == 0 {
            start = start.saturating_sub(1)
        }
        if cells[end - 1].width == 2 {
            end = (end + 1).min(g.cols)
        }
        Some(start..end)
    }
    pub fn text(&self, g: &Grid) -> String {
        let mut result = String::new();
        for y in 0..g.rows {
            let Some(range) = self.range(g, y) else {
                continue;
            };
            let row = &g.cells[y];
            let mut padding = 0;
            for cell in &row[range] {
                if cell.width == 0 {
                    continue;
                }
                if cell.text.is_empty() {
                    padding += 1;
                    continue;
                }
                result.extend(std::iter::repeat_n(' ', padding));
                padding = 0;
                result.push_str(cell.text.as_str());
            }
            if y < self.anchor.0.max(self.end.0) && !row[g.cols - 1].wrapped {
                result.push('\n')
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copy_reverse_wide_and_wrapped() {
        let mut t = crate::terminal::Terminal::new(4, 4, 0);
        t.feed("界\u{301}abc\r\n  d".as_bytes(), &mut vec![]);
        let mut s = Selection::default();
        s.start((2, 3));
        s.update((0, 1));
        assert_eq!(s.text(&t.grid), "界\u{301}abc\n  d");
    }
    #[test]
    fn paste_modes() {
        assert_eq!(paste("a\r\nb\nc", false), b"a\rb\rc");
        assert_eq!(
            paste("界\r\n\x1b[201~", true),
            "\x1b[200~界\n[201~\x1b[201~".as_bytes()
        );
        assert!(paste("", true).is_empty());
    }
}
