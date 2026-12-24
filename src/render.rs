#![cfg(any(target_os = "linux", target_os = "macos"))]
use crate::grid::{Color, Grid};
use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_int, c_void},
    ptr,
};

#[link(name = "SDL2")]
unsafe extern "C" {
    fn SDL_Init(flags: u32) -> c_int;
    fn SDL_Quit();
    fn SDL_CreateWindow(
        title: *const c_char,
        x: c_int,
        y: c_int,
        w: c_int,
        h: c_int,
        flags: u32,
    ) -> *mut c_void;
    fn SDL_DestroyWindow(window: *mut c_void);
    fn SDL_GL_CreateContext(window: *mut c_void) -> *mut c_void;
    fn SDL_GL_DeleteContext(context: *mut c_void);
    fn SDL_GL_SwapWindow(window: *mut c_void);
    fn SDL_GL_SetSwapInterval(interval: c_int) -> c_int;
    fn SDL_PollEvent(event: *mut u8) -> c_int;
    fn SDL_GetError() -> *const c_char;
    fn SDL_StartTextInput();
}
#[cfg_attr(target_os = "linux", link(name = "GL"))]
#[cfg_attr(target_os = "macos", link(name = "OpenGL", kind = "framework"))]
unsafe extern "C" {
    fn glViewport(x: c_int, y: c_int, w: c_int, h: c_int);
    fn glMatrixMode(mode: u32);
    fn glLoadIdentity();
    fn glOrtho(l: f64, r: f64, b: f64, t: f64, n: f64, f: f64);
    fn glClearColor(r: f32, g: f32, b: f32, a: f32);
    fn glClear(mask: u32);
    fn glEnable(cap: u32);
    fn glDisable(cap: u32);
    fn glBlendFunc(src: u32, dst: u32);
    fn glBegin(mode: u32);
    fn glEnd();
    fn glColor4ub(r: u8, g: u8, b: u8, a: u8);
    fn glVertex2f(x: f32, y: f32);
    fn glTexCoord2f(s: f32, t: f32);
    fn glGenTextures(n: c_int, textures: *mut u32);
    fn glBindTexture(target: u32, texture: u32);
    fn glTexParameteri(target: u32, parameter: u32, value: c_int);
    fn glTexImage2D(
        target: u32,
        level: c_int,
        internal: c_int,
        w: c_int,
        h: c_int,
        border: c_int,
        format: u32,
        ty: u32,
        data: *const c_void,
    );
    fn glTexSubImage2D(
        target: u32,
        level: c_int,
        x: c_int,
        y: c_int,
        w: c_int,
        h: c_int,
        format: u32,
        ty: u32,
        data: *const c_void,
    );
    fn glPixelStorei(parameter: u32, value: c_int);
    fn glDeleteTextures(n: c_int, textures: *const u32);
}
#[repr(C)]
struct FtGeneric {
    data: *mut c_void,
    finalizer: *mut c_void,
}
#[repr(C)]
struct FtBBox {
    x_min: isize,
    y_min: isize,
    x_max: isize,
    y_max: isize,
}
#[repr(C)]
struct FtFace {
    num_faces: isize,
    face_index: isize,
    face_flags: isize,
    style_flags: isize,
    num_glyphs: isize,
    family_name: *mut c_char,
    style_name: *mut c_char,
    num_fixed_sizes: c_int,
    available_sizes: *mut c_void,
    num_charmaps: c_int,
    charmaps: *mut c_void,
    generic: FtGeneric,
    bbox: FtBBox,
    units_per_em: u16,
    ascender: i16,
    descender: i16,
    height: i16,
    max_advance_width: i16,
    max_advance_height: i16,
    underline_position: i16,
    underline_thickness: i16,
    glyph: *mut FtSlot,
}
#[repr(C)]
struct FtBitmap {
    rows: u32,
    width: u32,
    pitch: c_int,
    buffer: *const u8,
    num_grays: u16,
    pixel_mode: u8,
    palette_mode: u8,
    palette: *mut c_void,
}
#[repr(C)]
struct FtSlot {
    library: *mut c_void,
    face: *mut FtFace,
    next: *mut FtSlot,
    glyph_index: u32,
    generic: FtGeneric,
    metrics: [isize; 8],
    linear_hori_advance: isize,
    linear_vert_advance: isize,
    advance: [isize; 2],
    format: u32,
    bitmap: FtBitmap,
    bitmap_left: c_int,
    bitmap_top: c_int,
}
#[link(name = "freetype")]
unsafe extern "C" {
    fn FT_Init_FreeType(library: *mut *mut c_void) -> c_int;
    fn FT_Done_FreeType(library: *mut c_void) -> c_int;
    fn FT_New_Face(
        library: *mut c_void,
        path: *const c_char,
        index: isize,
        face: *mut *mut FtFace,
    ) -> c_int;
    fn FT_Done_Face(face: *mut FtFace) -> c_int;
    fn FT_Set_Pixel_Sizes(face: *mut FtFace, width: u32, height: u32) -> c_int;
    fn FT_Load_Char(face: *mut FtFace, code: usize, flags: c_int) -> c_int;
}

#[derive(Clone, Copy)]
struct Glyph {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    left: f32,
    top: f32,
}
pub enum Event {
    Quit,
    Resize(i32, i32),
    Input(Vec<u8>),
    Arrow(u8),
    Mouse {
        x: i32,
        y: i32,
        button: u8,
        down: bool,
    },
}
pub struct Renderer {
    window: *mut c_void,
    context: *mut c_void,
    library: *mut c_void,
    face: *mut FtFace,
    texture: u32,
    glyphs: HashMap<char, Glyph>,
    atlas_x: i32,
    atlas_y: i32,
    atlas_row_h: i32,
    pub width: i32,
    pub height: i32,
    pub cell_w: i32,
    pub cell_h: i32,
}
impl Renderer {
    pub fn new() -> Result<Self, String> {
        // SAFETY: SDL, OpenGL, and FreeType calls are made on this thread with valid handles.
        unsafe {
            if SDL_Init(0x20) != 0 {
                return Err(error());
            }
            let width = 960;
            let height = 600;
            let window = SDL_CreateWindow(
                c"kitanitty".as_ptr(),
                100,
                100,
                width,
                height,
                0x02 | 0x20 | 0x2000,
            );
            if window.is_null() {
                return Err(error());
            }
            let context = SDL_GL_CreateContext(window);
            if context.is_null() {
                return Err(error());
            }
            SDL_GL_SetSwapInterval(0);
            SDL_StartTextInput();
            let mut library = ptr::null_mut();
            if FT_Init_FreeType(&mut library) != 0 {
                return Err("FreeType initialization failed".into());
            }
            let path = std::env::var("KITANITTY_FONT").unwrap_or_else(|_| {
                if cfg!(target_os = "macos") {
                    "/System/Library/Fonts/Menlo.ttc".into()
                } else {
                    "/usr/share/fonts/noto/NotoSansMono-Regular.ttf".into()
                }
            });
            let path = CString::new(path).map_err(|e| e.to_string())?;
            let mut face = ptr::null_mut();
            if FT_New_Face(library, path.as_ptr(), 0, &mut face) != 0 {
                return Err(format!("cannot load font: {}", path.to_string_lossy()));
            }
            FT_Set_Pixel_Sizes(face, 0, 16);
            let mut texture = 0;
            glGenTextures(1, &mut texture);
            glBindTexture(0x0de1, texture);
            glTexParameteri(0x0de1, 0x2801, 0x2601);
            glTexParameteri(0x0de1, 0x2800, 0x2601);
            glPixelStorei(0x0cf5, 1);
            glTexImage2D(
                0x0de1,
                0,
                0x1906,
                1024,
                1024,
                0,
                0x1906,
                0x1401,
                ptr::null(),
            );
            glEnable(0x0be2);
            glBlendFunc(0x0302, 0x0303);
            Ok(Self {
                window,
                context,
                library,
                face,
                texture,
                glyphs: HashMap::new(),
                atlas_x: 0,
                atlas_y: 0,
                atlas_row_h: 0,
                width,
                height,
                cell_w: 10,
                cell_h: 20,
            })
        }
    }
    pub fn poll(&self) -> Vec<Event> {
        let mut out = Vec::new();
        let mut raw = [0u64; 8];
        // SAFETY: SDL_PollEvent writes at most SDL_Event's 56 bytes into 64 aligned bytes.
        unsafe {
            while SDL_PollEvent(raw.as_mut_ptr().cast()) != 0 {
                let bytes = std::slice::from_raw_parts(raw.as_ptr().cast::<u8>(), 64);
                let kind = u32::from_ne_bytes(bytes[0..4].try_into().unwrap());
                match kind {
                    0x100 => out.push(Event::Quit),
                    0x200 if bytes[12] == 5 || bytes[12] == 6 => {
                        let w = i32::from_ne_bytes(bytes[16..20].try_into().unwrap());
                        let h = i32::from_ne_bytes(bytes[20..24].try_into().unwrap());
                        out.push(Event::Resize(w, h));
                    }
                    0x303 => {
                        let len = bytes[12..44].iter().position(|b| *b == 0).unwrap_or(32);
                        if len > 0 {
                            out.push(Event::Input(bytes[12..12 + len].to_vec()));
                        }
                    }
                    0x401 | 0x402 => {
                        out.push(Event::Mouse {
                            x: i32::from_ne_bytes(bytes[20..24].try_into().unwrap()),
                            y: i32::from_ne_bytes(bytes[24..28].try_into().unwrap()),
                            button: bytes[16],
                            down: kind == 0x401,
                        });
                    }
                    0x300 => {
                        let key = i32::from_ne_bytes(bytes[20..24].try_into().unwrap());
                        let modifiers = u16::from_ne_bytes(bytes[24..26].try_into().unwrap());
                        if modifiers & 0x00c0 != 0 && (b'a' as i32..=b'z' as i32).contains(&key) {
                            out.push(Event::Input(vec![(key as u8 - b'a') + 1]));
                            continue;
                        }
                        let arrow = match key {
                            1073741906 => Some(b'A'),
                            1073741905 => Some(b'B'),
                            1073741903 => Some(b'C'),
                            1073741904 => Some(b'D'),
                            _ => None,
                        };
                        if let Some(arrow) = arrow {
                            out.push(Event::Arrow(arrow));
                            continue;
                        }
                        let seq: &[u8] = match key {
                            13 => b"\r",
                            8 => b"\x7f",
                            9 => b"\t",
                            27 => b"\x1b",
                            _ => b"",
                        };
                        if !seq.is_empty() {
                            out.push(Event::Input(seq.to_vec()));
                        }
                    }
                    _ => {}
                }
            }
        }
        out
    }
    fn glyph(&mut self, ch: char) -> Option<Glyph> {
        if let Some(g) = self.glyphs.get(&ch) {
            return Some(*g);
        }
        // SAFETY: face is valid, and FreeType owns bitmap data until the next glyph load.
        unsafe {
            if FT_Load_Char(self.face, ch as usize, 4) != 0 {
                return None;
            }
            let slot = &*(*self.face).glyph;
            let bitmap = &slot.bitmap;
            let w = bitmap.width as i32;
            let h = bitmap.rows as i32;
            if w == 0 || h == 0 {
                return None;
            }
            if self.atlas_x + w + 1 >= 1024 {
                self.atlas_x = 0;
                self.atlas_y += self.atlas_row_h + 1;
                self.atlas_row_h = 0;
            }
            if self.atlas_y + h + 1 >= 1024 {
                return None;
            }
            let mut pixels = vec![0u8; (w * h) as usize];
            for row in 0..h {
                let src = bitmap.buffer.offset((row * bitmap.pitch) as isize);
                ptr::copy_nonoverlapping(
                    src,
                    pixels.as_mut_ptr().add((row * w) as usize),
                    w as usize,
                );
            }
            glBindTexture(0x0de1, self.texture);
            glTexSubImage2D(
                0x0de1,
                0,
                self.atlas_x,
                self.atlas_y,
                w,
                h,
                0x1906,
                0x1401,
                pixels.as_ptr().cast(),
            );
            let glyph = Glyph {
                x: self.atlas_x as f32,
                y: self.atlas_y as f32,
                w: w as f32,
                h: h as f32,
                left: slot.bitmap_left as f32,
                top: slot.bitmap_top as f32,
            };
            self.atlas_x += w + 1;
            self.atlas_row_h = self.atlas_row_h.max(h);
            self.glyphs.insert(ch, glyph);
            Some(glyph)
        }
    }
    pub fn draw(&mut self, grid: &Grid) {
        // SAFETY: valid current GL context on this thread.
        unsafe {
            glViewport(0, 0, self.width, self.height);
            glMatrixMode(0x1701);
            glLoadIdentity();
            glOrtho(0.0, self.width as f64, self.height as f64, 0.0, -1.0, 1.0);
            glMatrixMode(0x1700);
            glLoadIdentity();
            glClearColor(0.06, 0.07, 0.09, 1.0);
            glClear(0x4000);
            glDisable(0x0de1);
            glBegin(7);
            for (y, row) in grid.cells.iter().enumerate() {
                for (x, cell) in row.iter().enumerate() {
                    let color = if cell.style.inverse {
                        cell.style.fg
                    } else {
                        cell.style.bg
                    };
                    if color != Color::Default {
                        let (r, g, b) = rgb(color, false);
                        glColor4ub(r, g, b, 255);
                        quad(
                            x as f32 * self.cell_w as f32,
                            y as f32 * self.cell_h as f32,
                            self.cell_w as f32,
                            self.cell_h as f32,
                        );
                    }
                }
            }
            glEnd();
            for row in &grid.cells {
                for cell in row {
                    for ch in cell.text.chars() {
                        self.glyph(ch);
                    }
                }
            }
            glEnable(0x0de1);
            glBindTexture(0x0de1, self.texture);
            glBegin(7);
            for (y, row) in grid.cells.iter().enumerate() {
                for (x, cell) in row.iter().enumerate() {
                    if cell.width == 0 {
                        continue;
                    }
                    let color = if cell.style.inverse {
                        cell.style.bg
                    } else {
                        cell.style.fg
                    };
                    let (r, g, b) = rgb(color, true);
                    glColor4ub(r, g, b, 255);
                    for ch in cell.text.chars() {
                        if let Some(&glyph) = self.glyphs.get(&ch) {
                            let px = x as f32 * self.cell_w as f32 + glyph.left;
                            let py = y as f32 * self.cell_h as f32 + 16.0 - glyph.top;
                            textured_quad(px, py, glyph);
                            if cell.style.bold {
                                textured_quad(px + 1.0, py, glyph);
                            }
                        }
                    }
                }
            }
            glEnd();
            glDisable(0x0de1);
            glBegin(7);
            for (y, row) in grid.cells.iter().enumerate() {
                for (x, cell) in row.iter().enumerate() {
                    if cell.style.underline {
                        let color = if cell.style.inverse {
                            cell.style.bg
                        } else {
                            cell.style.fg
                        };
                        let (r, g, b) = rgb(color, true);
                        glColor4ub(r, g, b, 255);
                        quad(
                            x as f32 * self.cell_w as f32,
                            (y as f32 + 1.0) * self.cell_h as f32 - 3.0,
                            self.cell_w as f32,
                            1.0,
                        );
                    }
                }
            }
            glEnd();
            if grid.cursor_visible {
                glColor4ub(230, 230, 230, 255);
                glBegin(7);
                quad(
                    grid.cursor_x as f32 * self.cell_w as f32,
                    (grid.cursor_y as f32 + 1.0) * self.cell_h as f32 - 2.0,
                    self.cell_w as f32,
                    2.0,
                );
                glEnd();
            }
            SDL_GL_SwapWindow(self.window);
        }
    }
}
fn rgb(color: Color, foreground: bool) -> (u8, u8, u8) {
    match color {
        Color::Default => {
            if foreground {
                (220, 220, 220)
            } else {
                (16, 18, 23)
            }
        }
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Indexed(n) => {
            const BASIC: [(u8, u8, u8); 16] = [
                (0, 0, 0),
                (205, 49, 49),
                (13, 188, 121),
                (229, 229, 16),
                (36, 114, 200),
                (188, 63, 188),
                (17, 168, 205),
                (229, 229, 229),
                (102, 102, 102),
                (241, 76, 76),
                (35, 209, 139),
                (245, 245, 67),
                (59, 142, 234),
                (214, 112, 214),
                (41, 184, 219),
                (255, 255, 255),
            ];
            if n < 16 {
                BASIC[n as usize]
            } else if n < 232 {
                let k = n - 16;
                let v = |c: u8| if c == 0 { 0 } else { 55 + 40 * c };
                (v(k / 36), v(k / 6 % 6), v(k % 6))
            } else {
                let v = 8 + 10 * (n - 232);
                (v, v, v)
            }
        }
    }
}
unsafe fn quad(x: f32, y: f32, w: f32, h: f32) {
    unsafe {
        glVertex2f(x, y);
        glVertex2f(x + w, y);
        glVertex2f(x + w, y + h);
        glVertex2f(x, y + h);
    }
}
unsafe fn textured_quad(x: f32, y: f32, g: Glyph) {
    unsafe {
        let s = g.x / 1024.0;
        let t = g.y / 1024.0;
        let u = (g.x + g.w) / 1024.0;
        let v = (g.y + g.h) / 1024.0;
        glTexCoord2f(s, t);
        glVertex2f(x, y);
        glTexCoord2f(u, t);
        glVertex2f(x + g.w, y);
        glTexCoord2f(u, v);
        glVertex2f(x + g.w, y + g.h);
        glTexCoord2f(s, v);
        glVertex2f(x, y + g.h);
    }
}
unsafe fn error() -> String {
    unsafe {
        CStr::from_ptr(SDL_GetError())
            .to_string_lossy()
            .into_owned()
    }
}
impl Drop for Renderer {
    fn drop(&mut self) {
        unsafe {
            glDeleteTextures(1, &self.texture);
            FT_Done_Face(self.face);
            FT_Done_FreeType(self.library);
            SDL_GL_DeleteContext(self.context);
            SDL_DestroyWindow(self.window);
            SDL_Quit();
        }
    }
}
