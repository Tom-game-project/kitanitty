//! Damage for a swapped window. The back buffer may hold a frame several swaps old.
//! Remember what was actually drawn, independently of the PTY's skipped snapshots.
use crate::grid::Grid;
use std::ops::Range;

#[derive(Default)]
struct Frame {
    stamps: Vec<u64>,
    cursor: Option<(usize, usize, u8)>,
}

#[derive(Default)]
pub struct History {
    frames: [Frame; 4],
    next: usize,
}

impl History {
    pub fn invalidate(&mut self) {
        for frame in &mut self.frames {
            frame.stamps.clear();
        }
    }

    /// Return the changed band, or None for a full repaint.
    pub fn record(&mut self, grid: &Grid, age: usize) -> Option<Range<usize>> {
        let n = self.frames.len();
        let cursor =
            grid.cursor_visible
                .then_some((grid.cursor_x, grid.cursor_y, grid.cursor_shape));
        let band = (1..=n)
            .contains(&age)
            .then(|| &self.frames[(self.next + n - age) % n])
            .filter(|old| old.stamps.len() == grid.rows)
            .map(|old| {
                let equal = |(stamp, row): &(&u64, &crate::grid::Row)| **stamp == row.stamp;
                let rows = || old.stamps.iter().zip(&grid.cells);
                let mut first = rows().take_while(equal).count();
                let mut end = if first == grid.rows {
                    0
                } else {
                    grid.rows - rows().rev().take_while(equal).count()
                };
                if cursor != old.cursor {
                    for (_, y, _) in cursor.into_iter().chain(old.cursor) {
                        first = first.min(y);
                        end = end.max(y + 1);
                    }
                }
                first.min(end)..end
            });
        let slot = &mut self.frames[self.next];
        slot.stamps.clear();
        slot.stamps.extend(grid.cells.iter().map(|r| r.stamp));
        slot.cursor = cursor;
        self.next = (self.next + 1) % n;
        band
    }
}

#[derive(Clone, Copy)]
pub enum Backend {
    Unknown,
    #[cfg(target_os = "linux")]
    Egl,
    #[cfg(target_os = "linux")]
    Glx,
}
#[cfg(target_os = "macos")]
impl Backend {
    pub fn current() -> Self {
        Self::Unknown
    }
    pub fn age(self) -> usize {
        0
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::Backend;
    use std::ffi::{CStr, c_char, c_ulong, c_void};
    type Handle = *mut c_void;
    #[link(name = "EGL")]
    unsafe extern "C" {
        fn eglGetCurrentDisplay() -> Handle;
        fn eglGetCurrentSurface(which: i32) -> Handle;
        fn eglQueryString(display: Handle, name: i32) -> *const c_char;
        fn eglQuerySurface(display: Handle, surface: Handle, attr: i32, value: *mut i32) -> u32;
    }
    #[link(name = "GL")]
    unsafe extern "C" {
        fn glXGetCurrentDisplay() -> Handle;
        fn glXGetCurrentContext() -> Handle;
        fn glXGetCurrentDrawable() -> c_ulong;
        fn glXQueryContext(display: Handle, ctx: Handle, attr: i32, value: *mut i32) -> i32;
        fn glXQueryExtensionsString(display: Handle, screen: i32) -> *const c_char;
        fn glXQueryDrawable(display: Handle, drawable: c_ulong, attr: i32, value: *mut u32);
    }
    impl Backend {
        pub fn current() -> Self {
            // SAFETY: called on the SDL context thread; both APIs return null if not current.
            unsafe {
                let egl = eglGetCurrentDisplay();
                if !egl.is_null() {
                    let ptr = eglQueryString(egl, 0x3055); // EGL_EXTENSIONS
                    if !ptr.is_null()
                        && CStr::from_ptr(ptr)
                            .to_bytes()
                            .split(|b| *b == b' ')
                            .any(|s| matches!(s, b"EGL_EXT_buffer_age" | b"EGL_KHR_partial_update"))
                    {
                        return Self::Egl;
                    }
                }
                let glx = glXGetCurrentDisplay();
                let mut screen = 0;
                if !glx.is_null()
                    && glXQueryContext(glx, glXGetCurrentContext(), 0x800c, &mut screen) == 0
                {
                    let ptr = glXQueryExtensionsString(glx, screen);
                    if !ptr.is_null()
                        && CStr::from_ptr(ptr)
                            .to_bytes()
                            .split(|b| *b == b' ')
                            .any(|s| s == b"GLX_EXT_buffer_age")
                    {
                        return Self::Glx;
                    }
                }
            }
            Self::Unknown
        }
        pub fn age(self) -> usize {
            // SAFETY: use only the advertised query for the current drawable, before drawing.
            unsafe {
                match self {
                    Self::Unknown => 0,
                    Self::Egl => {
                        let mut age = 0;
                        if eglQuerySurface(
                            eglGetCurrentDisplay(),
                            eglGetCurrentSurface(0x3059),
                            0x313d,
                            &mut age,
                        ) == 0
                        {
                            return 0;
                        }
                        age as usize
                    }
                    Self::Glx => {
                        let mut age = 0;
                        glXQueryDrawable(
                            glXGetCurrentDisplay(),
                            glXGetCurrentDrawable(),
                            0x20f4,
                            &mut age,
                        );
                        age as usize
                    }
                }
            }
        }
    }
}

#[test]
fn back_buffer_history() {
    let mut h = History::default();
    let mut g = Grid::new(12, 10, 0);
    assert_eq!(h.record(&g, 0), None);
    g.cursor_y = 3;
    assert_eq!(h.record(&g, 1), Some(0..4));
    g.cursor_y = 7;
    assert_eq!(h.record(&g, 2), Some(0..8));
    g.put('x', Default::default());
    assert_eq!(h.record(&g, 3), Some(0..8));
    assert_eq!(h.record(&g, 2), Some(7..8));
    assert_eq!(h.record(&g, 1), Some(0..0));
    assert_eq!(h.record(&g, 5), None);
    h.invalidate();
    assert_eq!(h.record(&g, 1), None);
}
