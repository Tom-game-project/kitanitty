#![cfg(any(target_os = "linux", target_os = "macos"))]
use crate::grid::Grid;
use std::{
    collections::{HashMap, HashSet},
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
    fn SDL_GetModState() -> c_int;
    fn SDL_GetMouseState(x: *mut i32, y: *mut i32) -> u32;
    #[cfg(test)]
    fn SDL_GetWindowID(window: *mut c_void) -> u32;
    #[cfg(test)]
    fn SDL_PushEvent(event: *mut u8) -> c_int;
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
    fn FT_Get_Char_Index(face: *mut FtFace, code: usize) -> u32;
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
fn clipboard_key(key: i32, mods: u16) -> Option<Event> {
    let shift = mods & 3 != 0;
    let ctrl = mods & 0xc0 != 0;
    let alt = mods & 0x300 != 0;
    let gui = mods & 0xc00 != 0;
    if alt
        || if cfg!(target_os = "macos") {
            !gui || ctrl || shift
        } else {
            !ctrl || !shift || gui
        }
    {
        return None;
    }
    match key {
        99 => Some(Event::Copy),
        118 => Some(Event::Paste),
        _ => None,
    }
}
pub enum Event {
    Copy,
    Paste,
    Quit,
    Resize(i32, i32),
    Input(Vec<u8>),

    Mouse {
        x: i32,
        y: i32,
        code: u8,
        down: bool,
        shift: bool,
    },
}
struct Texture {
    name: u32,
    size: (usize, usize),
}
#[derive(Default)]
struct ImageBatch {
    covered: HashSet<(i32, i32, usize, usize)>,
    visible: Vec<usize>,
    live: HashSet<u64>,
    retired: Vec<Texture>,
    upload: Vec<[u8; 4]>,
}
impl ImageBatch {
    fn prepare(&mut self, grid: &Grid, width: i32, height: i32) {
        self.covered.clear();
        self.live.clear();
        self.visible.clear();
        self.visible.extend(0..grid.images.len());
        self.visible.sort_unstable_by_key(|&i| {
            let p = &grid.images[i];
            std::cmp::Reverse((p.z, p.id, i))
        });
        self.visible.retain(|&index| {
            let p = &grid.images[index];
            let x = p.x * crate::graphics::CW as i32;
            let y = p.y * crate::graphics::CH as i32;
            let rect = (x, y, p.w, p.h);
            if x >= width
                || y >= height
                || x + p.w as i32 <= 0
                || y + p.h as i32 <= 0
                || self.covered.contains(&rect)
            {
                return false;
            }
            // A newer RGB tile hides an older tile with the same bounds.
            // Keep both placements so deletion can reveal the older one.
            if p.image.rgb {
                self.covered.insert(rect);
            }
            self.live.insert(p.image.key);
            true
        });
    }
}
pub struct Renderer {
    suppress_text: bool,
    pub selection: crate::clipboard::Selection,
    window: *mut c_void,
    context: *mut c_void,
    library: *mut c_void,
    face: *mut FtFace,
    fallbacks: Vec<*mut FtFace>,
    images: HashMap<u64, Texture>,
    batch: ImageBatch,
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
// Left, right, up and down arms extend exactly to the cell boundaries.
fn lines(text: &str) -> Option<u8> {
    Some(match text {
        "─" => 3,
        "╭" => 10,
        "╮" => 9,
        "╰" => 6,
        "╯" => 5,
        "█" => 16,
        "▀" => 17,
        "▄" => 18,
        "▌" => 19,
        "▐" => 20,
        "\u{e0b0}" => 21,
        "\u{e0b2}" => 22,
        "│" => 12,
        "┌" => 10,
        "┐" => 9,
        "└" => 6,
        "┘" => 5,
        "├" => 14,
        "┤" => 13,
        "┬" => 11,
        "┴" => 7,
        "┼" => 15,
        _ => return None,
    })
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
                    [
                        "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
                        "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf",
                        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                    ]
                    .into_iter()
                    .find(|path| std::path::Path::new(path).is_file())
                    .unwrap_or("/usr/share/fonts/noto/NotoSansMono-Regular.ttf")
                    .into()
                }
            });
            let path = CString::new(path).map_err(|e| e.to_string())?;
            let mut face = ptr::null_mut();
            if FT_New_Face(library, path.as_ptr(), 0, &mut face) != 0 {
                return Err(format!("cannot load font: {}", path.to_string_lossy()));
            }
            FT_Set_Pixel_Sizes(face, 0, 16);
            let mut fallbacks = Vec::new();
            let paths = if cfg!(target_os = "macos") {
                &[
                    "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
                    "/System/Library/Fonts/Apple Symbols.ttf",
                ][..]
            } else {
                &[
                    "/usr/share/fonts/OTF/ipag.ttf",
                    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
                    "/usr/share/fonts/Adwaita/AdwaitaMono-Regular.ttf",
                    "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf",
                ][..]
            };
            for file in paths {
                let name = CString::new(*file).unwrap();
                let mut fallback = ptr::null_mut();
                if FT_New_Face(library, name.as_ptr(), 0, &mut fallback) == 0 {
                    if FT_Set_Pixel_Sizes(fallback, 0, 16) == 0 {
                        fallbacks.push(fallback)
                    } else {
                        FT_Done_Face(fallback);
                    }
                }
            }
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
                suppress_text: false,
                window,
                context,
                library,
                face,
                selection: Default::default(),
                fallbacks,
                images: HashMap::new(),
                batch: ImageBatch::default(),
                texture,
                glyphs: HashMap::new(),
                atlas_x: 0,
                atlas_y: 0,
                atlas_row_h: 0,
                width,
                height,
                cell_w: crate::graphics::CW as i32,
                cell_h: crate::graphics::CH as i32,
            })
        }
    }
    fn decode_key_or_text(
        suppress_text: &mut bool,
        bytes: &[u8],
        app: bool,
        extended: bool,
        out: &mut Vec<Event>,
    ) -> bool {
        let kind = u32::from_ne_bytes(bytes[0..4].try_into().unwrap());
        match kind {
            0x301 | 0x302 => {
                *suppress_text = false;
                true
            }
            0x303 => {
                if std::mem::take(suppress_text) {
                    return true;
                }
                let len = bytes[12..44].iter().position(|b| *b == 0).unwrap_or(32);
                if len > 0 {
                    out.push(Event::Input(bytes[12..12 + len].to_vec()));
                }
                true
            }
            0x300 => {
                *suppress_text = false;
                let key = i32::from_ne_bytes(bytes[20..24].try_into().unwrap());
                let modifiers = u16::from_ne_bytes(bytes[24..26].try_into().unwrap());
                if let Some(action) = clipboard_key(key, modifiers) {
                    *suppress_text = true;
                    if bytes[13] == 0 {
                        out.push(action)
                    }
                    return true;
                }
                if let Some(seq) = crate::keys::encode(key, modifiers, app, extended) {
                    *suppress_text = (32..=126).contains(&key);
                    out.push(Event::Input(seq));
                }
                true
            }
            _ => false,
        }
    }
    pub fn poll(&mut self, app: bool, extended: bool) -> Vec<Event> {
        let mut out = Vec::new();
        let mut raw = [0u64; 8];
        // SAFETY: SDL_PollEvent writes at most SDL_Event's 56 bytes into 64 aligned bytes.
        unsafe {
            while SDL_PollEvent(raw.as_mut_ptr().cast()) != 0 {
                let bytes = std::slice::from_raw_parts(raw.as_ptr().cast::<u8>(), 64);
                if Self::decode_key_or_text(&mut self.suppress_text, bytes, app, extended, &mut out)
                {
                    continue;
                }
                let kind = u32::from_ne_bytes(bytes[0..4].try_into().unwrap());
                match kind {
                    0x100 => out.push(Event::Quit),
                    0x200 if bytes[12] == 5 || bytes[12] == 6 => {
                        let w = i32::from_ne_bytes(bytes[16..20].try_into().unwrap());
                        let h = i32::from_ne_bytes(bytes[20..24].try_into().unwrap());
                        out.push(Event::Resize(w, h));
                    }
                    0x401 | 0x402 => {
                        out.push(Event::Mouse {
                            shift: SDL_GetModState() & 3 != 0,
                            x: i32::from_ne_bytes(bytes[20..24].try_into().unwrap()),
                            y: i32::from_ne_bytes(bytes[24..28].try_into().unwrap()),
                            code: match bytes[16] {
                                1..=3 => bytes[16] - 1,
                                _ => continue,
                            },
                            down: kind == 0x401,
                        });
                    }
                    0x400 => {
                        let buttons = u32::from_ne_bytes(bytes[16..20].try_into().unwrap());
                        out.push(Event::Mouse {
                            shift: SDL_GetModState() & 3 != 0,
                            x: i32::from_ne_bytes(bytes[20..24].try_into().unwrap()),
                            y: i32::from_ne_bytes(bytes[24..28].try_into().unwrap()),
                            code: 32 + (buttons & 7).trailing_zeros().min(3) as u8,
                            down: true,
                        });
                    }
                    0x403 => {
                        let mut x = 0;
                        let mut y = 0;
                        SDL_GetMouseState(&mut x, &mut y);
                        let wheel = i32::from_ne_bytes(bytes[20..24].try_into().unwrap());
                        if wheel != 0 {
                            out.push(Event::Mouse {
                                shift: SDL_GetModState() & 3 != 0,
                                x,
                                y,
                                code: if wheel > 0 { 64 } else { 65 },
                                down: true,
                            })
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
            let face = std::iter::once(self.face)
                .chain(self.fallbacks.iter().copied())
                .find(|&face| FT_Get_Char_Index(face, ch as usize) != 0)
                .unwrap_or(self.face);
            if FT_Load_Char(face, ch as usize, 4 | 8) != 0 {
                return None;
            }
            let slot = &*(*face).glyph;
            let bitmap = &slot.bitmap;
            let w = bitmap.width as i32;
            let h = bitmap.rows as i32;
            if w == 0
                || h == 0
                || bitmap.pixel_mode != 2
                || bitmap.pitch.unsigned_abs() < bitmap.width
                || w >= 1024
                || h >= 1024
            {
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
    fn prepare_images(&mut self, grid: &Grid) {
        let batch = &mut self.batch;
        batch.prepare(grid, self.width, self.height);
        // Reuse only within this paint. No spare GPU storage survives a frame.
        for (_, tex) in self.images.extract_if(|key, _| !batch.live.contains(key)) {
            batch.retired.push(tex);
        }
    }
    fn draw_images(&mut self, grid: &Grid, layer: u8) {
        let batch = &mut self.batch;
        if batch.visible.is_empty() && batch.retired.is_empty() {
            return;
        }
        // SAFETY: this thread owns the current context. Image::new validates pixel lengths.
        unsafe {
            glEnable(0x0de1);
            glColor4ub(255, 255, 255, 255);
            let mut blending = true;
            for &index in batch.visible.iter().rev() {
                let p = &grid.images[index];
                let plane = if p.z < -(1 << 30) {
                    0
                } else if p.z < 0 {
                    1
                } else {
                    2
                };
                if plane != layer {
                    continue;
                }
                let im = &p.image;
                let needs_blend = !im.rgb;
                if blending != needs_blend {
                    if im.rgb {
                        glDisable(0x0be2)
                    } else {
                        glEnable(0x0be2)
                    }
                    blending = needs_blend;
                }
                let tex = self.images.entry(im.key).or_insert_with(|| {
                    let size = (im.w, im.h);
                    // Keep RGB compact in snapshots. Convert one tile at a time for
                    // the driver's native four-byte upload path.
                    let (format, pixels) = if im.rgb && im.w * im.h > 1024 * 1024 {
                        // Large images go directly to GL to bound staging memory.
                        (0x1907, im.pixels.as_ptr().cast())
                    } else if im.rgb {
                        batch.upload.clear();
                        batch.upload.extend(
                            im.pixels
                                .as_chunks::<3>()
                                .0
                                .iter()
                                .map(|&[r, g, b]| [r, g, b, 255]),
                        );
                        (0x1908, batch.upload.as_ptr().cast())
                    } else {
                        (0x1908, im.pixels.as_ptr().cast())
                    };
                    if let Some(i) = batch.retired.iter().rposition(|t| t.size == size) {
                        let tex = batch.retired.swap_remove(i);
                        glBindTexture(0x0de1, tex.name);
                        glTexSubImage2D(
                            0x0de1,
                            0,
                            0,
                            0,
                            im.w as i32,
                            im.h as i32,
                            format,
                            0x1401,
                            pixels,
                        );
                        return tex;
                    }
                    let mut name = 0;
                    glGenTextures(1, &mut name);
                    glBindTexture(0x0de1, name);
                    for param in [0x2800, 0x2801] {
                        glTexParameteri(0x0de1, param, 0x2600)
                    }
                    glTexImage2D(
                        0x0de1,
                        0,
                        0x1908,
                        im.w as i32,
                        im.h as i32,
                        0,
                        format,
                        0x1401,
                        pixels,
                    );
                    Texture { name, size }
                });
                glBindTexture(0x0de1, tex.name);
                let [u0, v0, u1, v1] = p.src;
                let x0 = (p.x * self.cell_w) as f32;
                let y0 = (p.y * self.cell_h) as f32;
                let x1 = x0 + p.w as f32;
                let y1 = y0 + p.h as f32;
                glBegin(7);
                glTexCoord2f(u0, v0);
                glVertex2f(x0, y0);
                glTexCoord2f(u1, v0);
                glVertex2f(x1, y0);
                glTexCoord2f(u1, v1);
                glVertex2f(x1, y1);
                glTexCoord2f(u0, v1);
                glVertex2f(x0, y1);
                glEnd();
            }
            if !blending {
                glEnable(0x0be2)
            }
            glDisable(0x0de1);
            if layer != 2 {
                return;
            }
            if grid.images.is_empty() || batch.upload.capacity() > 1024 * 1024 {
                batch.upload = Vec::new();
            }
            for tex in batch.retired.drain(..) {
                glDeleteTextures(1, &tex.name)
            }
            glDisable(0x0de1);
        }
    }
    pub fn draw(&mut self, grid: &Grid) {
        self.paint(grid);
        // SAFETY: this renderer owns the SDL window and current GL context.
        unsafe { SDL_GL_SwapWindow(self.window) }
    }
    fn draw_text(&mut self, grid: &Grid) {
        // SAFETY: paint has made the window context current on this thread.
        unsafe {
            glDisable(0x0de1);
            glBegin(7);
            for (y, row) in grid.cells.iter().enumerate() {
                for (x, cell) in row.iter().enumerate() {
                    if cell.style.inverse || cell.style.bg != crate::grid::Color::Default {
                        let (r, g, b) = cell.style.colors().1;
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
            self.draw_images(grid, 1);
            for row in &grid.cells {
                for cell in row {
                    if cell.text.starts_with(crate::kitty::PLACEHOLDER)
                        || lines(cell.text.as_str()).is_some()
                        || cell.text.as_str() == " "
                    {
                        continue;
                    }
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
                    if cell.width == 0 || cell.text.starts_with(crate::kitty::PLACEHOLDER) {
                        continue;
                    }
                    let (r, g, b) = cell.style.colors().0;
                    glColor4ub(r, g, b, 255);
                    if lines(cell.text.as_str()).is_some() || cell.text.as_str() == " " {
                        continue;
                    }
                    for ch in cell.text.chars() {
                        if let Some(&glyph) = self.glyphs.get(&ch) {
                            let px = x as f32 * self.cell_w as f32 + glyph.left;
                            let py = y as f32 * self.cell_h as f32 + 16.0 - glyph.top;
                            textured_quad(px, py, glyph, cell.style.italic);
                            if cell.style.bold {
                                textured_quad(px + 1.0, py, glyph, cell.style.italic);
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
                    if cell.text.starts_with(crate::kitty::PLACEHOLDER) {
                        continue;
                    }
                    let (r, g, b) = cell.style.colors().0;
                    let px = (x as i32 * self.cell_w) as f32;
                    let py = (y as i32 * self.cell_h) as f32;
                    let w = self.cell_w as f32;
                    let h = self.cell_h as f32;
                    if cell.style.underline || cell.style.strike {
                        if cell.style.underline {
                            let (ur, ug, ub) = if cell.style.ul == crate::grid::Color::Default {
                                (r, g, b)
                            } else {
                                crate::grid::rgb(cell.style.ul, true)
                            };
                            glColor4ub(ur, ug, ub, 255);
                            quad(px, py + h - 3., w, 1.);
                        }
                        if cell.style.strike {
                            glColor4ub(r, g, b, 255);
                            quad(px, py + h / 2., w, 1.)
                        }
                    }
                    if let Some(mask) = lines(cell.text.as_str()) {
                        glColor4ub(r, g, b, 255);
                        let cx = px + w / 2.;
                        let cy = py + h / 2.;
                        match mask {
                            16 => quad(px, py, w, h),
                            17 => quad(px, py, w, h / 2.),
                            18 => quad(px, cy, w, h / 2.),
                            19 => quad(px, py, w / 2., h),
                            20 => quad(cx, py, w / 2., h),
                            21 | 22 => {
                                let (a, b) = if mask == 21 {
                                    (px, px + w)
                                } else {
                                    (px + w, px)
                                };
                                glVertex2f(a, py);
                                glVertex2f(b, cy);
                                glVertex2f(b, cy);
                                glVertex2f(a, py + h);
                            }
                            _ => {}
                        }
                        if mask >= 16 {
                            continue;
                        }
                        if mask & 1 != 0 {
                            quad(px, cy, w / 2. + 1., 1.)
                        }
                        if mask & 2 != 0 {
                            quad(cx, cy, w / 2., 1.)
                        }
                        if mask & 4 != 0 {
                            quad(cx, py, 1., h / 2. + 1.)
                        }
                        if mask & 8 != 0 {
                            quad(cx, cy, 1., h / 2.)
                        }
                    }
                }
            }
            glEnd();
        }
    }
    fn paint(&mut self, grid: &Grid) {
        // SAFETY: valid current GL context on this thread.
        unsafe {
            glViewport(0, 0, self.width, self.height);
            glMatrixMode(0x1701);
            glLoadIdentity();
            glOrtho(0.0, self.width as f64, self.height as f64, 0.0, -1.0, 1.0);
            glMatrixMode(0x1700);
            glLoadIdentity();
            glClearColor(16. / 255., 18. / 255., 23. / 255., 1.);
            glClear(0x4000);
            self.prepare_images(grid);
            self.draw_images(grid, 0);
            // Image-only screens have no glyphs, text backgrounds or decorations.
            if grid.images.is_empty()
                || grid.cells.iter().flatten().any(|cell| {
                    !cell.text.is_empty() || cell.style != crate::grid::Style::default()
                })
            {
                self.draw_text(grid);
            } else {
                self.draw_images(grid, 1);
            }
            if grid.cursor_visible {
                let x = (grid.cursor_x as i32 * self.cell_w) as f32;
                let y = (grid.cursor_y as i32 * self.cell_h) as f32;
                let w = self.cell_w as f32;
                let h = self.cell_h as f32;
                glBegin(7);
                glColor4ub(230, 230, 230, 255);
                match grid.cursor_shape {
                    3 | 4 => quad(x, y + h - 2., w, 2.),
                    5 | 6 => quad(x, y, 2., h),
                    _ => {
                        glColor4ub(180, 195, 235, 150);
                        quad(x, y, w, h)
                    }
                }
                glEnd();
            }
            self.draw_images(grid, 2);
            glDisable(0x0de1);
            glColor4ub(83, 151, 235, 105);
            glBegin(7);
            for y in 0..grid.rows {
                if let Some(range) = self.selection.range(grid, y) {
                    quad(
                        range.start as f32 * self.cell_w as f32,
                        y as f32 * self.cell_h as f32,
                        range.len() as f32 * self.cell_w as f32,
                        self.cell_h as f32,
                    );
                }
            }
            glEnd();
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
unsafe fn textured_quad(x: f32, y: f32, g: Glyph, italic: bool) {
    let slant = if italic { g.h * 0.18 } else { 0. };
    unsafe {
        let s = g.x / 1024.0;
        let t = g.y / 1024.0;
        let u = (g.x + g.w) / 1024.0;
        let v = (g.y + g.h) / 1024.0;
        glTexCoord2f(s, t);
        glVertex2f(x + slant, y);
        glTexCoord2f(u, t);
        glVertex2f(x + slant + g.w, y);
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
            for t in self.images.values() {
                glDeleteTextures(1, &t.name)
            }
            glDeleteTextures(1, &self.texture);
            for &face in &self.fallbacks {
                FT_Done_Face(face);
            }
            FT_Done_Face(self.face);
            FT_Done_FreeType(self.library);
            SDL_GL_DeleteContext(self.context);
            SDL_DestroyWindow(self.window);
            SDL_Quit();
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "Requires SDL offscreen GL, SHELL=/bin/sh and TUILAND_BIN_DIR"]
fn tuiland_smoke() {
    use std::time::{Duration, Instant};
    unsafe extern "C" {
        fn glReadPixels(
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            format: u32,
            ty: u32,
            data: *mut std::ffi::c_void,
        );
    }
    assert_eq!(std::env::var("SHELL").unwrap(), "/bin/sh");
    let mut renderer = Renderer::new().unwrap();
    for mode in ["kitty-direct", "sixel"] {
        let pty = crate::pty::Pty::spawn(96, 30).unwrap();
        let mut term = crate::terminal::Terminal::new(96, 30, 0);
        let cmd = if std::env::var_os("TUILAND_DRIVER").is_some() {
            format!("exec \"$TUILAND_DRIVER\" {mode}\n")
        } else {
            format!(
                "exec \"$TUILAND_BIN_DIR/tuiland\" --no-gpu -p {mode} \"$TUILAND_BIN_DIR/examples/simple_shm\"\n"
            )
        };
        pty.write_all(cmd.as_bytes()).unwrap();
        let mut buf = [0; 65536];
        let mut frames = 0;
        let mut last = 0;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(8) {
            let mut poll = libc::pollfd {
                fd: pty.master,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: poll and read use the live master and an initialized buffer.
            let len = unsafe {
                if libc::poll(&mut poll, 1, 500) <= 0 {
                    continue;
                }
                libc::read(pty.master, buf.as_mut_ptr().cast(), buf.len())
            };
            if len <= 0 {
                break;
            }
            let mut replies = vec![];
            term.feed(&buf[..len as usize], &mut replies);
            assert!(replies.is_empty());
            if term.synchronized || term.grid.images.is_empty() {
                continue;
            }
            let key = term.grid.images.last().unwrap().image.key;
            if key == last {
                continue;
            }
            last = key;
            renderer.paint(&term.grid);
            let sample = |x| {
                let mut pixel = [0u8; 4];
                // SAFETY: one RGBA8 pixel fits exactly in the destination.
                unsafe { glReadPixels(x, 300, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast()) }
                pixel
            };
            if sample(160)[0].abs_diff(sample(640)[0]) > 60 {
                frames += 1;
            }
            if frames >= 3 {
                pty.write_all(&[28]).unwrap();
                break;
            }
        }
        assert_eq!(
            frames,
            3,
            "{mode}: {:?}",
            term.grid
                .cells
                .iter()
                .map(|row| row.iter().map(|c| c.text.as_str()).collect::<String>())
                .collect::<Vec<_>>()
        );
        term.grid.images.clear();
        renderer.draw(&term.grid);
        assert!(renderer.images.is_empty());
    }
}
#[cfg(test)]
#[test]
#[ignore = "Requires Vim, Neovim, SDL offscreen GL and SHELL=/bin/sh"]
fn editor_smoke() {
    use std::time::{Duration, Instant};
    assert_eq!(std::env::var("SHELL").unwrap(), "/bin/sh");
    let mut renderer = Renderer::new().unwrap();
    for cmd in ["vim -Nu NONE -n -i NONE", "nvim --clean -n -i NONE"] {
        let pty = crate::pty::Pty::spawn(80, 24).unwrap();
        let mut term = crate::terminal::Terminal::new(80, 24, 0);
        let mut buf = [0; 65536];
        pty.write_all(
            format!("exec {cmd} -c 'call setline(1, \"KITA-EDITOR\")' -c vsplit\n").as_bytes(),
        )
        .unwrap();
        let start = Instant::now();
        let mut split = false;
        let mut edited = false;
        let mut exited = false;
        while start.elapsed() < Duration::from_secs(5) {
            let mut poll = libc::pollfd {
                fd: pty.master,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: poll and read use the live master and initialized buffer.
            let n = unsafe {
                if libc::poll(&mut poll, 1, 200) <= 0 {
                    continue;
                }
                libc::read(pty.master, buf.as_mut_ptr().cast(), buf.len())
            };
            if n <= 0 {
                break;
            }
            let mut replies = vec![];
            term.feed(&buf[..n as usize], &mut replies);
            pty.write_all(&replies).unwrap();
            if term.synchronized || !term.grid.cursor_visible {
                continue;
            }
            let line = term.grid.cells[0]
                .iter()
                .map(|c| c.text.as_str())
                .collect::<String>();
            if !split && line.matches("KITA-EDITOR").count() == 2 {
                renderer.draw(&term.grid);
                split = true;
                pty.write_all(b"iXYZ\x1b").unwrap();
            } else if split && !edited && line.contains("XYZKITA-EDITOR") {
                edited = true;
                pty.write_all(b":qa!\r").unwrap();
            } else if edited && !term.bracketed_paste && term.on_primary() {
                exited = true;
                break;
            }
        }
        assert!(
            split && edited && exited,
            "{cmd}: split {split}, edit {edited}, exit {exited}"
        );
    }
}

#[cfg(test)]
#[test]
#[ignore = "Requires SDL offscreen GL"]
fn pane_pixels() {
    unsafe extern "C" {
        fn glReadPixels(x: i32, y: i32, w: i32, h: i32, format: u32, ty: u32, data: *mut c_void);
    }
    let mut r = Renderer::new().unwrap();
    let mut t = crate::terminal::Terminal::new(96, 30, 0);
    t.feed(
        "\x1b[?25l\x1b(0lqqk\x1b(B\r\n│  │\r\n└──┘\r\n\x1b[7m   \x1b[0m\x1b[44m\x1b[K".as_bytes(),
        &mut vec![],
    );
    r.paint(&t.grid);
    let pixel = |x, y| {
        let mut rgba = [0u8; 4];
        // SAFETY: one RGBA8 pixel fits in the four-byte array.
        unsafe {
            glReadPixels(
                x,
                r.height - 1 - y,
                1,
                1,
                0x1908,
                0x1401,
                rgba.as_mut_ptr().cast(),
            )
        }
        rgba
    };
    for x in 5..36 {
        assert_eq!(pixel(x, 10), [220, 220, 220, 255])
    }
    for y in 10..51 {
        assert_eq!(pixel(5, y), [220, 220, 220, 255])
    }
    assert_eq!(pixel(12, 65), [220, 220, 220, 255]);
    assert_eq!(pixel(40, 65), [36, 114, 200, 255]);
}

/// Replay a capture of synchronized output, excluding disk and PTY wait time.
#[test]
#[ignore = "Requires KT_FRAMES with kitty.frames and sixel.frames and an OpenGL context"]
fn image_replay() {
    use std::time::{Duration, Instant};
    unsafe extern "C" {
        fn glFinish();
    }
    let dir = std::path::PathBuf::from(std::env::var_os("KT_FRAMES").unwrap());
    let mut renderer = Renderer::new().unwrap();
    for mode in ["kitty", "sixel"] {
        let input = std::fs::read(dir.join(format!("{mode}.frames"))).unwrap();
        let end = b"\x1b[?2026l";
        let mut frames = vec![];
        let mut rest = &input[..];
        while let Some(i) = rest.windows(end.len()).position(|s| s == end) {
            let (frame, tail) = rest.split_at(i + end.len());
            frames.push(frame);
            rest = tail;
        }
        assert!(!frames.is_empty());
        let mut runs = Vec::new();
        for _ in 0..11 {
            let mut term = crate::terminal::Terminal::new(96, 30, 0);
            let mut replies = vec![];
            let mut parse = Duration::ZERO;
            let mut paint = Duration::ZERO;
            for frame in &frames {
                let start = Instant::now();
                for chunk in frame.chunks(65536) {
                    term.feed(chunk, &mut replies)
                }
                assert!(!term.synchronized && !term.grid.images.is_empty());
                let snapshot = term.grid.visible_snapshot();
                parse += start.elapsed();
                let start = Instant::now();
                renderer.paint(&snapshot);
                // SAFETY: the renderer owns the current GL context.
                unsafe { glFinish() }
                paint += start.elapsed();
            }
            runs.push((parse, paint));
        }
        runs.remove(0);
        runs.sort_by_key(|(a, b)| *a + *b);
        let (parse, paint) = runs[5];
        let count = frames.len() as u32;
        eprintln!(
            "{mode} ({count} frames): parse+snapshot {:?}, paint+finish {:?}, total {:?} per frame",
            parse / count,
            paint / count,
            (parse + paint) / count
        );
    }
}

#[test]
#[ignore = "Requires SDL offscreen GL"]
fn image_replacement_pixels() {
    unsafe extern "C" {
        fn glReadPixels(x: i32, y: i32, w: i32, h: i32, format: u32, ty: u32, data: *mut c_void);
    }
    let mut r = Renderer::new().unwrap();
    let mut t = crate::terminal::Terminal::new(96, 30, 0);
    let mut sample = |seq: &[u8], expected: [u8; 3], count: usize| {
        t.feed(seq, &mut vec![]);
        r.paint(&t.grid);
        assert_eq!(r.images.len(), count);
        let mut pixel = [0u8; 4];
        // SAFETY: read one RGBA8 pixel from the current context.
        unsafe {
            glReadPixels(
                2,
                r.height - 3,
                1,
                1,
                0x1908,
                0x1401,
                pixel.as_mut_ptr().cast(),
            )
        }
        assert_eq!(pixel[..3], expected);
        r.images.values().next().map(|tex| tex.name)
    };
    let first = sample(
        b"\x1b[?25l\x1b_Ga=T,f=24,i=1,s=1,v=1,c=1,r=1,C=1;/wAA\x1b\\",
        [255, 0, 0],
        1,
    );
    let next = sample(
        b"\x1b_Ga=T,f=24,i=2,s=1,v=1,c=1,r=1,C=1;AP8A\x1b\\",
        [0, 255, 0],
        1,
    );
    assert_eq!(first, next);
    // A relay may send the older tile last. It must stay underneath.
    sample(b"\x1b_Ga=p,i=1,c=1,r=1,C=1\x1b\\", [0, 255, 0], 1);
    sample(b"\x1b_Ga=p,i=1,p=7,c=1,r=1,z=1,C=1\x1b\\", [255, 0, 0], 1);
    sample(b"\x1b_Ga=d,d=i,i=1,p=7\x1b\\", [0, 255, 0], 1);
    sample(b"\x1b_Ga=d,d=I,i=2\x1b\\", [255, 0, 0], 1);
    sample(
        b"\x1b_Ga=T,f=32,i=3,s=1,v=1,c=1,r=1,C=1;AAD/AA==\x1b\\",
        [255, 0, 0],
        2,
    );
    sample(b"\x1b_Ga=d,d=A\x1b\\", [16, 18, 23], 0);
}

#[cfg(test)]
#[test]
#[ignore = "Requires SDL offscreen GL"]
fn crop_and_placeholder_pixels() {
    use crate::kitty::{PLACEHOLDER, diacritic_char};
    use base64::{Engine, engine::general_purpose::STANDARD};
    unsafe extern "C" {
        fn glReadPixels(x: i32, y: i32, w: i32, h: i32, format: u32, ty: u32, data: *mut c_void);
    }
    let mut r = Renderer::new().unwrap();
    let mut t = crate::terminal::Terminal::new(96, 30, 0);
    let read_cell = |r: &Renderer, col: i32, row: i32| {
        let mut pixel = [0u8; 4];
        let x = col * r.cell_w + r.cell_w / 2;
        let y = r.height - 1 - (row * r.cell_h + r.cell_h / 2);
        // SAFETY: one RGBA8 pixel fits in the four-byte buffer.
        unsafe { glReadPixels(x, y, 1, 1, 0x1908, 0x1401, pixel.as_mut_ptr().cast()) }
        [pixel[0], pixel[1], pixel[2]]
    };

    // 1. Source cropping: 2x1 RGB [red, green] -> crop right pixel -> only green shown.
    t.feed(
        b"\x1b[?25l\x1b_Ga=T,f=24,i=1,s=2,v=1,x=1,y=0,w=1,h=1,c=1,r=1,C=1,q=2;/wAAAP8A\x1b\\",
        &mut vec![],
    );
    r.paint(&t.grid.visible_snapshot());
    assert_eq!(read_cell(&r, 0, 0), [0, 255, 0]);

    // Out-of-bounds crop draws nothing.
    t.feed(
        b"\x1b_Ga=d,d=i,i=1,q=2\x1b\\\x1b_Ga=p,i=1,x=2,y=0,w=1,h=1,c=1,r=1,C=1,q=2\x1b\\",
        &mut vec![],
    );
    r.paint(&t.grid.visible_snapshot());
    assert_eq!(read_cell(&r, 0, 0), [16, 18, 23]);

    // 2. Virtual placement + Unicode placeholders: 2x2 RGB [red, green; blue, white].
    let b64 = STANDARD.encode([255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
    let seq = format!(
        "\x1b_Ga=t,f=24,i=2,s=2,v=2,q=2;{b64}\x1b\\\x1b_Ga=p,U=1,i=2,p=1,c=2,r=2,q=2\x1b\\\
        \x1b[1;1H\x1b[4;38;5;2;58;5;1m{PLACEHOLDER}{}{}{PLACEHOLDER}\x1b[0m\
        \x1b[2;1H\x1b[38;5;2;58;5;1m{PLACEHOLDER}{}{}{PLACEHOLDER}\x1b[0m",
        diacritic_char(0),
        diacritic_char(0),
        diacritic_char(1),
        diacritic_char(0),
    );
    t.feed(seq.as_bytes(), &mut vec![]);
    r.paint(&t.grid.visible_snapshot());
    assert_eq!(read_cell(&r, 0, 0), [255, 0, 0]);
    assert_eq!(read_cell(&r, 1, 0), [0, 255, 0]);
    assert_eq!(read_cell(&r, 0, 1), [0, 0, 255]);
    assert_eq!(read_cell(&r, 1, 1), [255, 255, 255]);

    // Overwrite top-right cell with an opaque background space -> only that cell changes.
    t.feed(b"\x1b[1;2H\x1b[48;2;12;34;56m \x1b[0m", &mut vec![]);
    r.paint(&t.grid.visible_snapshot());
    assert_eq!(read_cell(&r, 0, 0), [255, 0, 0]);
    assert_eq!(read_cell(&r, 1, 0), [12, 34, 56]);
    assert_eq!(read_cell(&r, 0, 1), [0, 0, 255]);
    assert_eq!(read_cell(&r, 1, 1), [255, 255, 255]);

    // Scroll up 1 row -> bottom row moves to row 0, row 1 becomes default background.
    t.grid.scroll_up(1);
    r.paint(&t.grid.visible_snapshot());
    assert_eq!(read_cell(&r, 0, 0), [0, 0, 255]);
    assert_eq!(read_cell(&r, 1, 0), [255, 255, 255]);
    assert_eq!(read_cell(&r, 0, 1), [16, 18, 23]);

    // Delete image -> placeholder cells draw neither image nor glyph/underline.
    t.feed(b"\x1b_Ga=d,d=I,i=2,q=2\x1b\\", &mut vec![]);
    r.paint(&t.grid.visible_snapshot());
    assert_eq!(read_cell(&r, 0, 0), [16, 18, 23]);
    assert_eq!(read_cell(&r, 1, 0), [16, 18, 23]);

    // 3. Simulated tmux split pane: virtual placement with 32-bit ID in left pane (cols 0..4)
    //    must never bleed across divider (col 4) into right pane text (cols 5..9).
    let id: u32 = 0x4100_0001;
    let red = STANDARD.encode([255, 0, 0]);
    let mut pane = format!(
        "\x1b[2J\x1b_Ga=t,f=24,i={id},s=1,v=1,q=2;{red}\x1b\\\x1b_Ga=p,U=1,i={id},p=1,c=4,r=2,q=2\x1b\\"
    );
    for row in 0..2 {
        pane.push_str(&format!(
            "\x1b[{};1H\x1b[38;2;0;0;1;58;5;1m{PLACEHOLDER}{}{}{}{PLACEHOLDER}{PLACEHOLDER}{PLACEHOLDER}\x1b[0m│\x1b[48;2;0;0;200m    \x1b[0m",
            row + 1,
            diacritic_char(row),
            diacritic_char(0),
            diacritic_char(0x41),
        ));
    }
    t.feed(pane.as_bytes(), &mut vec![]);
    r.paint(&t.grid.visible_snapshot());
    for row in 0..2 {
        for col in 0..4 {
            assert_eq!(read_cell(&r, col, row), [255, 0, 0]);
        }
        // Divider cell at col 4 has default bg on its left edge and white line at center.
        let mut px = [0u8; 4];
        let y = r.height - 1 - (row * r.cell_h + r.cell_h / 2);
        // SAFETY: one RGBA8 pixel fits in px.
        unsafe {
            glReadPixels(
                4 * r.cell_w + 1,
                y,
                1,
                1,
                0x1908,
                0x1401,
                px.as_mut_ptr().cast(),
            )
        }
        assert_eq!(px[..3], [16, 18, 23]);
        assert_eq!(read_cell(&r, 4, row), [220, 220, 220]);
        for col in 5..9 {
            assert_eq!(read_cell(&r, col, row), [0, 0, 200]);
        }
    }
}

#[cfg(test)]
#[test]
fn sdl_key_text_dedup_unit() {
    let key_ev = |sym: i32, mods: u16, repeat: u8| {
        let mut ev = [0u8; 64];
        ev[0..4].copy_from_slice(&0x300u32.to_ne_bytes());
        ev[12] = 1;
        ev[13] = repeat;
        ev[20..24].copy_from_slice(&sym.to_ne_bytes());
        ev[24..26].copy_from_slice(&mods.to_ne_bytes());
        ev
    };
    let text_ev = |text: &[u8]| {
        let mut ev = [0u8; 64];
        ev[0..4].copy_from_slice(&0x303u32.to_ne_bytes());
        ev[12..12 + text.len()].copy_from_slice(text);
        ev
    };
    let mut suppress = false;
    let mut out = Vec::new();
    for ev in [
        key_ev((1 << 30) + 80, 0x100, 0),
        key_ev(b'h' as i32, 0x100, 0),
        text_ev(b"h"),
        key_ev(b'a' as i32, 0, 0),
        text_ev(b"a"),
    ] {
        assert!(Renderer::decode_key_or_text(
            &mut suppress,
            &ev,
            true,
            false,
            &mut out
        ));
    }
    if !cfg!(target_os = "macos") {
        for ev in [
            key_ev(b'c' as i32, 0x41, 0),
            key_ev(b'c' as i32, 0x41, 1),
            text_ev(b"c"),
        ] {
            assert!(Renderer::decode_key_or_text(
                &mut suppress,
                &ev,
                true,
                false,
                &mut out
            ));
        }
    }
    let mut inputs = vec![];
    let mut copies = 0;
    for ev in out {
        match ev {
            Event::Input(b) => inputs.push(b),
            Event::Copy => copies += 1,
            _ => {}
        }
    }
    assert_eq!(
        inputs,
        vec![b"\x1b[1;3D".to_vec(), b"\x1bh".to_vec(), b"a".to_vec()]
    );
    if !cfg!(target_os = "macos") {
        assert_eq!(copies, 1);
    }
    let mut ext = Vec::new();
    Renderer::decode_key_or_text(
        &mut suppress,
        &key_ev(b'p' as i32, 0x101, 0),
        false,
        true,
        &mut ext,
    );
    Renderer::decode_key_or_text(&mut suppress, &text_ev(b"P"), false, true, &mut ext);
    let ext_inputs: Vec<Vec<u8>> = ext
        .into_iter()
        .filter_map(|e| match e {
            Event::Input(b) => Some(b),
            _ => None,
        })
        .collect();
    assert_eq!(ext_inputs, vec![b"\x1b[112;4u".to_vec()]);
}

#[cfg(test)]
#[test]
#[ignore = "Requires SDL offscreen GL and SHELL=/bin/sh"]
fn sdl_key_events_to_pty() {
    use std::time::{Duration, Instant};
    assert_eq!(std::env::var("SHELL").unwrap(), "/bin/sh");
    let mut r = Renderer::new().unwrap();
    // Flush startup window events.
    let _ = r.poll(false, false);
    // SAFETY: r.window is a valid SDL window owned by r.
    let win_id = unsafe { SDL_GetWindowID(r.window) };

    let push_key = |scancode: i32, sym: i32, mods: u16, repeat: u8| {
        let mut raw = [0u64; 8];
        // SAFETY: 64 aligned bytes cover SDL_Event (56 bytes).
        unsafe {
            let ev = std::slice::from_raw_parts_mut(raw.as_mut_ptr().cast::<u8>(), 64);
            ev[0..4].copy_from_slice(&0x300u32.to_ne_bytes());
            ev[8..12].copy_from_slice(&win_id.to_ne_bytes());
            ev[12] = 1; // SDL_PRESSED
            ev[13] = repeat;
            ev[16..20].copy_from_slice(&scancode.to_ne_bytes());
            ev[20..24].copy_from_slice(&sym.to_ne_bytes());
            ev[24..26].copy_from_slice(&mods.to_ne_bytes());
            assert_eq!(SDL_PushEvent(raw.as_mut_ptr().cast()), 1);
        }
    };
    // 1. SDL_KEYDOWN -> SDL_PollEvent -> keys::encode (both xterm and Kitty keyboard protocol).
    push_key(80, (1 << 30) + 80, 0x100, 0);
    push_key(11, b'h' as i32, 0x100, 0);
    let inputs: Vec<Vec<u8>> = r
        .poll(true, false)
        .into_iter()
        .filter_map(|e| match e {
            Event::Input(b) => Some(b),
            _ => None,
        })
        .collect();
    assert_eq!(inputs, vec![b"\x1b[1;3D".to_vec(), b"\x1bh".to_vec()]);

    push_key(19, b'p' as i32, 0x101, 0);
    let ext: Vec<Vec<u8>> = r
        .poll(false, true)
        .into_iter()
        .filter_map(|e| match e {
            Event::Input(b) => Some(b),
            _ => None,
        })
        .collect();
    assert_eq!(ext, vec![b"\x1b[112;4u".to_vec()]);

    // 2. Round-trip encoded SDL key event through a real PTY.
    let pty = crate::pty::Pty::spawn(80, 24).unwrap();
    pty.write_all(b"stty raw -echo; head -c 6 | od -An -tx1; exit\n")
        .unwrap();
    push_key(80, (1 << 30) + 80, 0x100, 0);
    for ev in r.poll(true, false) {
        if let Event::Input(b) = ev {
            pty.write_all(&b).unwrap();
        }
    }
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        let mut pfd = libc::pollfd {
            fd: pty.master,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: poll and read operate on the live PTY master.
        let n = unsafe {
            if libc::poll(&mut pfd, 1, 100) <= 0 {
                continue;
            }
            libc::read(pty.master, buf.as_mut_ptr().cast(), buf.len())
        };
        if n <= 0 {
            break;
        }
        out.extend_from_slice(&buf[..n as usize]);
        if String::from_utf8_lossy(&out).contains("1b 5b 31 3b 33 44") {
            break;
        }
    }
    let text = String::from_utf8_lossy(&out);
    assert!(
        text.contains("1b 5b 31 3b 33 44"),
        "expected ESC[1;3D hex dump from PTY, got: {text:?}"
    );
}
