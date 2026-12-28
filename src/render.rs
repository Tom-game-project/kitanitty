#![cfg(any(target_os = "linux", target_os = "macos"))]
use crate::grid::Grid;
use crate::quads::*;
use std::{
    collections::{HashMap, HashSet},
    ffi::{CStr, CString, c_char, c_int, c_void},
    ptr,
};

#[repr(C)]
struct SdlRect {
    x: c_int,
    y: c_int,
    w: c_int,
    h: c_int,
}

const ATLAS_SIZE: i32 = 2048;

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
    fn SDL_SetWindowTitle(window: *mut c_void, title: *const c_char);
    fn SDL_GetWindowSize(window: *mut c_void, w: *mut c_int, h: *mut c_int);
    fn SDL_GL_GetDrawableSize(window: *mut c_void, w: *mut c_int, h: *mut c_int);
    fn SDL_GL_CreateContext(window: *mut c_void) -> *mut c_void;
    fn SDL_GL_DeleteContext(context: *mut c_void);
    fn SDL_GL_SwapWindow(window: *mut c_void);
    fn SDL_GL_SetSwapInterval(interval: c_int) -> c_int;
    fn SDL_PollEvent(event: *mut u8) -> c_int;
    fn SDL_WaitEventTimeout(event: *mut u8, timeout: c_int) -> c_int;
    fn SDL_RegisterEvents(numevents: c_int) -> u32;
    fn SDL_PushEvent(event: *mut u8) -> c_int;
    fn SDL_GetError() -> *const c_char;
    fn SDL_StartTextInput();
    fn SDL_SetTextInputRect(rect: *const SdlRect);
    fn SDL_GetModState() -> c_int;
    fn SDL_GetMouseState(x: *mut i32, y: *mut i32) -> u32;
    #[cfg(test)]
    fn SDL_GetWindowID(window: *mut c_void) -> u32;
}

pub fn push_wake_event(event_type: u32) {
    if event_type == u32::MAX {
        return;
    }
    let mut raw = [0u64; 8];
    raw[0] = u64::from(event_type);
    // SAFETY: SDL_PushEvent is thread-safe and reads the 56-byte SDL_Event struct.
    unsafe {
        let _ = SDL_PushEvent(raw.as_mut_ptr().cast());
    }
}
#[cfg_attr(target_os = "linux", link(name = "GL"))]
#[cfg_attr(target_os = "macos", link(name = "OpenGL", kind = "framework"))]
unsafe extern "C" {
    fn glScissor(x: i32, y: i32, w: i32, h: i32);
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
    // Atlas position in texels.
    u0: i16,
    v0: i16,
    w: f32,
    h: f32,
    left: f32,
    top: f32,
}
/// Text geometry of a frame, row after row.
#[derive(Default)]
struct Geometry {
    bg: Vec<Quad>,
    glyphs: Vec<Quad>,
    deco: Vec<Quad>,
}
impl Geometry {
    fn layers(&self) -> [&[Quad]; 3] {
        [&self.bg, &self.glyphs, &self.deco]
    }
    fn lens(&self) -> [usize; 3] {
        [self.bg.len(), self.glyphs.len(), self.deco.len()]
    }
    fn truncate(&mut self, to: [usize; 3]) {
        self.bg.truncate(to[0]);
        self.glyphs.truncate(to[1]);
        self.deco.truncate(to[2]);
    }
    /// Put `with` in place of `start..end`.
    fn replace(&mut self, start: [usize; 3], end: [usize; 3], with: &Self) {
        for (i, (old, new)) in [
            (&mut self.bg, &with.bg),
            (&mut self.glyphs, &with.glyphs),
            (&mut self.deco, &with.deco),
        ]
        .into_iter()
        .enumerate()
        {
            if new.len() == end[i] - start[i] {
                old[start[i]..end[i]].copy_from_slice(new);
            } else {
                old.splice(start[i]..end[i], new.iter().copied());
            }
        }
    }
    /// Append `from[start..end]`, moved down by `shift` pixels.
    fn copy(&mut self, from: &Self, start: [usize; 3], end: [usize; 3], shift: f32) {
        let [bg, glyphs, deco] = self.lens();
        self.bg.extend_from_slice(&from.bg[start[0]..end[0]]);
        self.glyphs
            .extend_from_slice(&from.glyphs[start[1]..end[1]]);
        self.deco.extend_from_slice(&from.deco[start[2]..end[2]]);
        if shift != 0. {
            let quarters = (shift * SUBPIXEL) as i16;
            for q in (self.bg[bg..].iter_mut())
                .chain(&mut self.glyphs[glyphs..])
                .chain(&mut self.deco[deco..])
            {
                q.y += quarters;
            }
        }
    }
}
/// Where a row's vertices are in the `Geometry` of the last frame.
#[derive(Clone, Copy)]
struct RowSpan {
    stamp: u64,
    start: [usize; 3],
    end: [usize; 3],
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
    Expose,
    Resize,
    ScrollPage(isize),
    Focus(bool),
    Input(Vec<u8>),

    Mouse {
        x: i32,
        y: i32,
        code: u8,
        down: bool,
        shift: bool,
        clicks: u8,
    },
}
struct Texture {
    name: u32,
    size: (usize, usize),
}
/// Clipped bounds of opaque tiles. Only merge when the union really is a
/// rectangle. An L-shaped overlap must never hide pixels in its empty corner.
#[derive(Clone, Copy)]
struct Cover {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
impl Cover {
    fn contains(self, other: Self) -> bool {
        self.left <= other.left
            && self.top <= other.top
            && self.right >= other.right
            && self.bottom >= other.bottom
    }
    fn merge(self, other: Self) -> Option<Self> {
        let vertical = self.left == other.left
            && self.right == other.right
            && self.top <= other.bottom
            && other.top <= self.bottom;
        let horizontal = self.top == other.top
            && self.bottom == other.bottom
            && self.left <= other.right
            && other.left <= self.right;
        (vertical || horizontal).then_some(Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        })
    }
}
/// Limit the extra work for fragmented panes. The exact-match set still handles
/// arbitrarily many identical bounds.
#[derive(Default)]
struct Covers(arrayvec::ArrayVec<Cover, 32>);
impl Covers {
    fn hides(&self, r: Cover) -> bool {
        self.0.iter().any(|c| c.contains(r))
    }
    fn add(&mut self, mut r: Cover) {
        let mut i = 0;
        while i < self.0.len() {
            if r.contains(self.0[i]) {
                self.0.swap_remove(i);
            } else if let Some(union) = r.merge(self.0[i]) {
                self.0.swap_remove(i);
                r = union;
                i = 0;
            } else {
                i += 1;
            }
        }
        let _ = self.0.try_push(r);
    }
}
#[derive(Default)]
struct ImageBatch {
    covered: HashSet<(i32, i32, usize, usize)>,
    visible: Vec<usize>,
    live: HashSet<u64>,
    retired: Vec<Texture>,
    upload: Vec<[u8; 4]>,
    layer_mask: u8,
    full_opaque: bool,
    full_front_opaque: bool,
}
impl ImageBatch {
    fn prepare(
        &mut self,
        grid: &Grid,
        width: i32,
        height: i32,
        padding: i32,
        cell_w: i32,
        cell_h: i32,
    ) {
        self.covered.clear();
        self.live.clear();
        self.visible.clear();
        self.layer_mask = 0;
        self.full_opaque = false;
        self.full_front_opaque = false;
        if grid.images.is_empty() {
            return;
        }
        self.visible.extend(0..grid.images.len());
        self.visible.sort_unstable_by_key(|&i| {
            let p = &grid.images[i];
            std::cmp::Reverse((p.z, p.removed.is_none(), p.id, i))
        });
        let mut covers = Covers::default();
        self.visible.retain(|&index| {
            let p = &grid.images[index];
            let x = padding + p.x * cell_w;
            let y = padding + p.y * cell_h;
            let rect = (x, y, p.w, p.h);
            if x >= width
                || y >= height
                || x + p.w as i32 <= 0
                || y + p.h as i32 <= 0
                || self.covered.contains(&rect)
                || p.image.failed()
            {
                return false;
            }
            let bounds = Cover {
                left: x.max(0),
                top: y.max(0),
                right: (x + p.w as i32).min(width),
                bottom: (y + p.h as i32).min(height),
            };
            if covers.hides(bounds) {
                return false;
            }
            let plane = if p.z < -(1 << 30) {
                0
            } else if p.z < 0 {
                1
            } else {
                2
            };
            self.layer_mask |= 1 << plane;
            // A pending decode may fail. Only confirmed pixels can hide another tile.
            if p.image.is_ready() && !p.image.failed() && p.image.is_opaque() {
                covers.add(bounds);
                let full = covers.hides(Cover {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: height,
                });
                self.full_opaque |= full;
                self.full_front_opaque |= full && plane == 2;
                self.covered.insert(rect);
            }
            self.live.insert(p.image.key);
            true
        });
    }
}
#[test]
fn tiled_cover_keeps_holes_and_transparency() {
    use crate::graphics::{Image, Placement};
    let mut grid = Grid::new(10, 10, 0);
    let tile = |id, x, y, w, h| Placement {
        image: Image::new(1, 1, vec![0, 0, 0]).unwrap(),
        x,
        y,
        w,
        h,
        src: [0., 0., 1., 1.],
        id,
        pid: 1,
        z: 0,
        removed: None,
    };
    grid.images = vec![
        tile(1, 0, 0, 100, 100),
        tile(2, -1, 0, 60, 100),
        tile(3, 5, 0, 50, 50),
        tile(4, 5, 5, 50, 50),
    ];
    let mut b = ImageBatch::default();
    b.prepare(&grid, 100, 100, 0, 10, 10);
    assert_eq!(b.visible, [3, 2, 1]);
    assert!(b.full_front_opaque);
    assert!(!b.live.contains(&grid.images[0].image.key));
    grid.images[3].w = 49;
    b.prepare(&grid, 100, 100, 0, 10, 10);
    assert_eq!(b.visible, [3, 2, 1, 0]);
    grid.images[3].w = 50;
    grid.images[3].image = Image::new(1, 1, vec![0, 0, 0, 120]).unwrap();
    b.prepare(&grid, 100, 100, 0, 10, 10);
    assert_eq!(b.visible, [3, 2, 1, 0]);
    grid.images.pop();
    b.prepare(&grid, 100, 100, 0, 10, 10);
    assert_eq!(b.visible, [2, 1, 0]);
}

pub struct Renderer {
    history: crate::damage::History,
    backend: crate::damage::Backend,
    // Conservative maximum glyph overhang, in rows, since the last font reset.
    bleed: usize,
    suppress_text: bool,
    pub selection: crate::clipboard::Selection,
    pub palette: crate::config::Palette,
    font_size: u32,
    padding_logical: i32,
    pub padding: i32,
    /// Configured vsync, the current swap interval, and the images of the last shown frame.
    vsync: bool,
    interval: c_int,
    shown: Vec<(u64, i32, i32, usize, usize)>,
    scale_x: f32,
    scale_y: f32,
    baseline: f32,
    wake_event: u32,
    last_ime_rect: (i32, i32, i32, i32),
    window: *mut c_void,
    context: *mut c_void,
    library: *mut c_void,
    face: *mut FtFace,
    fallbacks: Vec<*mut FtFace>,
    images: HashMap<u64, Texture>,
    batch: ImageBatch,
    // Rows drawn last, and their vertices. Both are reused until a row's stamp changes.
    rows: Vec<RowSpan>,
    geometry: Geometry,
    // Previous contents while a frame is assembled.
    old_rows: Vec<RowSpan>,
    old_geometry: Geometry,
    middle: Geometry,
    /// Part of the geometry that the GPU does not have yet.
    dirty: Dirty,
    instancer: Option<Instancer>,
    /// Vertices for drivers without instancing.
    expanded: Vec<Vertex>,
    #[cfg(test)]
    rebuilt_rows: usize,
    #[cfg(test)]
    glyph_loads: usize,
    atlas_full: bool,
    texture: u32,
    glyphs: HashMap<char, Option<Glyph>>,
    ascii_glyphs: [Option<Glyph>; 128],
    ascii_loaded: [bool; 128],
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
    #[cfg(test)]
    pub fn new() -> Result<Self, String> {
        Self::from_config(&crate::config::Config::default())
    }
    pub fn from_config(config: &crate::config::Config) -> Result<Self, String> {
        // SAFETY: SDL, OpenGL, and FreeType calls are made on this thread with valid handles.
        unsafe {
            if SDL_Init(0x20) != 0 {
                return Err(error());
            }
            let req_w = config.width.max(160);
            let req_h = config.height.max(100);
            let window = SDL_CreateWindow(
                c"kitanitty".as_ptr(),
                100,
                100,
                req_w,
                req_h,
                0x02 | 0x20 | 0x2000,
            );
            if window.is_null() {
                return Err(error());
            }
            let context = SDL_GL_CreateContext(window);
            if context.is_null() {
                return Err(error());
            }
            SDL_GL_SetSwapInterval(if config.vsync { 1 } else { 0 });
            SDL_StartTextInput();
            let wake_event = SDL_RegisterEvents(1);

            let (mut win_w, mut win_h) = (req_w, req_h);
            let (mut draw_w, mut draw_h) = (req_w, req_h);
            SDL_GetWindowSize(window, &mut win_w, &mut win_h);
            SDL_GL_GetDrawableSize(window, &mut draw_w, &mut draw_h);
            if draw_w <= 0 || draw_h <= 0 {
                draw_w = req_w;
                draw_h = req_h;
            }
            let scale_x = (draw_w as f32 / win_w.max(1) as f32).max(1.0);
            let scale_y = (draw_h as f32 / win_h.max(1) as f32).max(1.0);

            let mut library = ptr::null_mut();
            if FT_Init_FreeType(&mut library) != 0 {
                return Err("FreeType initialization failed".into());
            }
            let path = config.font.clone().unwrap_or_else(|| {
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
            let mut fallbacks = Vec::new();
            let builtin_paths: &[&str] = if cfg!(target_os = "macos") {
                &[
                    "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
                    "/System/Library/Fonts/Apple Symbols.ttf",
                ]
            } else {
                &[
                    "/usr/share/fonts/OTF/ipag.ttf",
                    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
                    "/usr/share/fonts/Adwaita/AdwaitaMono-Regular.ttf",
                    "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf",
                ]
            };
            for file in config
                .font_fallbacks
                .iter()
                .map(String::as_str)
                .chain(builtin_paths.iter().copied())
            {
                let Ok(name) = CString::new(file) else {
                    continue;
                };
                let mut fallback = ptr::null_mut();
                if FT_New_Face(library, name.as_ptr(), 0, &mut fallback) == 0 {
                    fallbacks.push(fallback);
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
                ATLAS_SIZE,
                ATLAS_SIZE,
                0,
                0x1906,
                0x1401,
                ptr::null(),
            );
            glPixelStorei(0x0cf5, 4);
            glEnable(0x0be2);
            glBlendFunc(0x0302, 0x0303);
            let mut renderer = Self {
                history: Default::default(),
                backend: crate::damage::Backend::current(),
                bleed: 1,
                suppress_text: false,
                window,
                context,
                library,
                face,
                selection: Default::default(),
                palette: config.palette,
                font_size: config.font_size,
                padding_logical: config.padding,
                vsync: config.vsync,
                interval: c_int::from(config.vsync),
                shown: Vec::new(),
                padding: (config.padding as f32 * scale_x).round() as i32,
                scale_x,
                scale_y,
                baseline: config.font_size as f32 * scale_y,
                wake_event,
                last_ime_rect: (0, 0, 0, 0),
                fallbacks,
                images: HashMap::new(),
                batch: ImageBatch::default(),
                rows: Vec::new(),
                geometry: Geometry::default(),
                old_rows: Vec::new(),
                old_geometry: Geometry::default(),
                middle: Geometry::default(),
                dirty: Dirty::default(),
                instancer: Instancer::new(),
                expanded: Vec::new(),
                #[cfg(test)]
                rebuilt_rows: 0,
                #[cfg(test)]
                glyph_loads: 0,
                atlas_full: false,
                texture,
                glyphs: HashMap::new(),
                ascii_glyphs: [None; 128],
                ascii_loaded: [false; 128],
                atlas_x: 0,
                atlas_y: 0,
                atlas_row_h: 0,
                width: draw_w,
                height: draw_h,
                cell_w: crate::graphics::CW as i32,
                cell_h: crate::graphics::CH as i32,
            };
            renderer.apply_font_metrics();
            Ok(renderer)
        }
    }
    fn apply_font_metrics(&mut self) {
        let pixel_size = (self.font_size as f32 * self.scale_y)
            .round()
            .clamp(6.0, 256.0) as u32;
        // SAFETY: face and fallback faces are owned by this Renderer on the main thread.
        unsafe {
            FT_Set_Pixel_Sizes(self.face, 0, pixel_size);
            self.fallbacks.retain(|&fb| {
                if FT_Set_Pixel_Sizes(fb, 0, pixel_size) == 0 {
                    true
                } else {
                    FT_Done_Face(fb);
                    false
                }
            });
            let mut cell_w = ((pixel_size as f32 * 0.625).round() as i32).max(1);
            if FT_Load_Char(self.face, '0' as usize, 0) == 0 {
                let adv = ((*(*self.face).glyph).advance[0] + 32) >> 6;
                if adv > 0 {
                    cell_w = adv as i32;
                }
            }
            let upem = (*self.face).units_per_em;
            let (cell_h, baseline) = if upem > 0 {
                let scale = pixel_size as f32 / f32::from(upem);
                let asc = (f32::from((*self.face).ascender) * scale).ceil();
                let desc = (f32::from(-(*self.face).descender) * scale).ceil().max(0.0);
                let h_raw = (f32::from((*self.face).height) * scale)
                    .ceil()
                    .max(asc + desc);
                let cell_h = (h_raw as i32).max(pixel_size as i32).max(1);
                let pad_top = ((cell_h as f32 - (asc + desc)) * 0.5).max(0.0);
                (cell_h, (asc + pad_top).round())
            } else {
                (
                    ((pixel_size as f32 * 1.25).round() as i32).max(1),
                    pixel_size as f32,
                )
            };
            self.cell_w = cell_w;
            self.cell_h = cell_h;
            self.baseline = baseline;
            self.padding = (self.padding_logical as f32 * self.scale_x).round() as i32;
        }
        self.reset_glyphs();
    }
    fn reset_glyphs(&mut self) {
        self.history.invalidate();
        self.bleed = 1;
        self.rows.clear();
        self.atlas_full = false;
        self.glyphs.clear();
        self.ascii_glyphs = [None; 128];
        self.ascii_loaded = [false; 128];
        self.atlas_x = 0;
        self.atlas_y = 0;
        self.atlas_row_h = 0;
    }
    pub fn refresh_drawable_size(&mut self) -> bool {
        let (mut win_w, mut win_h) = (0, 0);
        let (mut draw_w, mut draw_h) = (0, 0);
        // SAFETY: window is valid on the main thread.
        unsafe {
            SDL_GetWindowSize(self.window, &mut win_w, &mut win_h);
            SDL_GL_GetDrawableSize(self.window, &mut draw_w, &mut draw_h);
        }
        if draw_w <= 0 || draw_h <= 0 {
            return false;
        }
        let next_sx = (draw_w as f32 / win_w.max(1) as f32).max(1.0);
        let next_sy = (draw_h as f32 / win_h.max(1) as f32).max(1.0);
        let dpi_changed =
            (next_sx - self.scale_x).abs() > 0.01 || (next_sy - self.scale_y).abs() > 0.01;
        let size_changed = draw_w != self.width || draw_h != self.height;
        if size_changed {
            self.history.invalidate();
        }
        self.width = draw_w;
        self.height = draw_h;
        self.scale_x = next_sx;
        self.scale_y = next_sy;
        if dpi_changed {
            self.apply_font_metrics();
        }
        size_changed || dpi_changed
    }
    pub fn grid_dims(&self) -> (usize, usize) {
        let cols = ((self.width - 2 * self.padding) / self.cell_w).max(1) as usize;
        let rows = ((self.height - 2 * self.padding) / self.cell_h).max(1) as usize;
        (cols, rows)
    }
    pub fn cell_at(&self, px: i32, py: i32, cols: usize, rows: usize) -> (usize, usize) {
        let col =
            ((px - self.padding) / self.cell_w).clamp(0, cols.saturating_sub(1) as i32) as usize;
        let row =
            ((py - self.padding) / self.cell_h).clamp(0, rows.saturating_sub(1) as i32) as usize;
        (row, col)
    }
    pub fn wake_event(&self) -> u32 {
        self.wake_event
    }
    pub fn set_title(&self, title: &str) {
        let text = if title.is_empty() { "kitanitty" } else { title };
        if let Ok(cstr) = CString::new(text) {
            // SAFETY: window is owned by this Renderer on the main thread.
            unsafe { SDL_SetWindowTitle(self.window, cstr.as_ptr()) }
        }
    }
    pub fn update_ime_rect(&mut self, grid: &Grid) {
        let lx = ((self.padding + grid.cursor_x as i32 * self.cell_w) as f32 / self.scale_x).round()
            as i32;
        let ly = ((self.padding + grid.cursor_y as i32 * self.cell_h) as f32 / self.scale_y).round()
            as i32;
        let lw = (self.cell_w as f32 / self.scale_x).round().max(1.0) as i32;
        let lh = (self.cell_h as f32 / self.scale_y).round().max(1.0) as i32;
        let rect = (lx, ly, lw, lh);
        if rect != self.last_ime_rect {
            self.last_ime_rect = rect;
            let sdl_rect = SdlRect {
                x: lx,
                y: ly,
                w: lw,
                h: lh,
            };
            // SAFETY: called on the main SDL thread with a valid stack SdlRect.
            unsafe { SDL_SetTextInputRect(&sdl_rect) }
        }
    }
    fn decode_key_or_text(
        suppress_text: &mut bool,
        bytes: &[u8],
        app: bool,
        extended: bool,
        allow_scroll_keys: bool,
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
                let shift = modifiers & 3 != 0;
                let ctrl = modifiers & 0xc0 != 0;
                let alt = modifiers & 0x300 != 0;
                if allow_scroll_keys && shift && !ctrl && !alt {
                    let scan = key - (1 << 30);
                    if scan == 75 {
                        out.push(Event::ScrollPage(1));
                        return true;
                    }
                    if scan == 78 {
                        out.push(Event::ScrollPage(-1));
                        return true;
                    }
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
    fn handle_sdl_event(
        &mut self,
        bytes: &[u8],
        app: bool,
        extended: bool,
        allow_scroll_keys: bool,
        out: &mut Vec<Event>,
    ) {
        if Self::decode_key_or_text(
            &mut self.suppress_text,
            bytes,
            app,
            extended,
            allow_scroll_keys,
            out,
        ) {
            return;
        }
        let kind = u32::from_ne_bytes(bytes[0..4].try_into().unwrap());
        if kind == self.wake_event {
            return;
        }
        match kind {
            0x100 => out.push(Event::Quit),
            0x200 => match bytes[12] {
                3 => {
                    self.history.invalidate();
                    out.push(Event::Expose)
                }
                5 | 6 => out.push(Event::Resize),
                12 => out.push(Event::Focus(true)),
                13 => out.push(Event::Focus(false)),
                _ => {}
            },
            0x401 | 0x402 => {
                let code = match bytes[16] {
                    1..=3 => bytes[16] - 1,
                    _ => return,
                };
                let lx = i32::from_ne_bytes(bytes[20..24].try_into().unwrap());
                let ly = i32::from_ne_bytes(bytes[24..28].try_into().unwrap());
                let clicks = if kind == 0x401 { bytes[18].max(1) } else { 1 };
                // SAFETY: SDL_GetModState is valid on the main thread.
                let shift = unsafe { SDL_GetModState() & 3 != 0 };
                out.push(Event::Mouse {
                    shift,
                    x: (lx as f32 * self.scale_x).round() as i32,
                    y: (ly as f32 * self.scale_y).round() as i32,
                    code,
                    down: kind == 0x401,
                    clicks,
                });
            }
            0x400 => {
                let buttons = u32::from_ne_bytes(bytes[16..20].try_into().unwrap());
                let lx = i32::from_ne_bytes(bytes[20..24].try_into().unwrap());
                let ly = i32::from_ne_bytes(bytes[24..28].try_into().unwrap());
                // SAFETY: SDL_GetModState is valid on the main thread.
                let shift = unsafe { SDL_GetModState() & 3 != 0 };
                out.push(Event::Mouse {
                    shift,
                    x: (lx as f32 * self.scale_x).round() as i32,
                    y: (ly as f32 * self.scale_y).round() as i32,
                    code: 32 + (buttons & 7).trailing_zeros().min(3) as u8,
                    down: true,
                    clicks: 1,
                });
            }
            0x403 => {
                let mut lx = 0;
                let mut ly = 0;
                // SAFETY: called on the main SDL thread with writable pointers.
                let shift = unsafe {
                    SDL_GetMouseState(&mut lx, &mut ly);
                    SDL_GetModState() & 3 != 0
                };
                let wheel = i32::from_ne_bytes(bytes[20..24].try_into().unwrap());
                if wheel != 0 {
                    out.push(Event::Mouse {
                        shift,
                        x: (lx as f32 * self.scale_x).round() as i32,
                        y: (ly as f32 * self.scale_y).round() as i32,
                        code: if wheel > 0 { 64 } else { 65 },
                        down: true,
                        clicks: 1,
                    })
                }
            }
            _ => {}
        }
    }
    #[cfg(test)]
    pub fn poll(&mut self, app: bool, extended: bool) -> Vec<Event> {
        self.poll_wait(app, extended, false, 0)
    }
    pub fn poll_wait(
        &mut self,
        app: bool,
        extended: bool,
        allow_scroll_keys: bool,
        wait_ms: i32,
    ) -> Vec<Event> {
        let mut out = Vec::new();
        let mut raw = [0u64; 8];
        // SAFETY: SDL_WaitEventTimeout / SDL_PollEvent write at most 56 bytes into 64 aligned bytes.
        unsafe {
            if wait_ms > 0 && SDL_WaitEventTimeout(raw.as_mut_ptr().cast(), wait_ms) != 0 {
                let bytes = std::slice::from_raw_parts(raw.as_ptr().cast::<u8>(), 64);
                self.handle_sdl_event(bytes, app, extended, allow_scroll_keys, &mut out);
            }
            while SDL_PollEvent(raw.as_mut_ptr().cast()) != 0 {
                let bytes = std::slice::from_raw_parts(raw.as_ptr().cast::<u8>(), 64);
                self.handle_sdl_event(bytes, app, extended, allow_scroll_keys, &mut out);
            }
        }
        out
    }
    #[inline]
    fn glyph(&mut self, ch: char) -> Option<Glyph> {
        let code = ch as usize;
        if code < 128 {
            if self.ascii_loaded[code] {
                return self.ascii_glyphs[code];
            }
            let g = self.load_glyph(ch);
            self.ascii_loaded[code] = true;
            self.ascii_glyphs[code] = g;
            return g;
        }
        if let Some(g) = self.glyphs.get(&ch) {
            return *g;
        }
        // Remember blank glyphs as well: loading U+3000 for every cell and frame is slow.
        let g = self.load_glyph(ch);
        self.glyphs.insert(ch, g);
        g
    }
    fn load_glyph(&mut self, ch: char) -> Option<Glyph> {
        #[cfg(test)]
        {
            self.glyph_loads += 1;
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
                || w >= ATLAS_SIZE
                || h >= ATLAS_SIZE
            {
                return None;
            }
            if self.atlas_x + w + 1 >= ATLAS_SIZE {
                self.atlas_x = 0;
                self.atlas_y += self.atlas_row_h + 1;
                self.atlas_row_h = 0;
            }
            if self.atlas_y + h + 1 >= ATLAS_SIZE {
                self.atlas_full = true;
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
            glPixelStorei(0x0cf5, 1);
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
            glPixelStorei(0x0cf5, 4);
            let glyph = Glyph {
                u0: self.atlas_x as i16,
                v0: self.atlas_y as i16,
                w: w as f32,
                h: h as f32,
                left: slot.bitmap_left as f32,
                top: slot.bitmap_top as f32,
            };
            let top = self.baseline - glyph.top;
            let over = (-top).max(top + glyph.h - self.cell_h as f32);
            self.bleed = self.bleed.max((over / self.cell_h as f32).ceil() as usize);
            self.atlas_x += w + 1;
            self.atlas_row_h = self.atlas_row_h.max(h);
            Some(glyph)
        }
    }
    fn prepare_images(&mut self, grid: &Grid) {
        let batch = &mut self.batch;
        batch.prepare(
            grid,
            self.width,
            self.height,
            self.padding,
            self.cell_w,
            self.cell_h,
        );
        // Reuse only within this paint. No spare GPU storage survives a frame.
        for (_, tex) in self.images.extract_if(|key, _| !batch.live.contains(key)) {
            batch.retired.push(tex);
        }
    }
    fn upload_image(
        images: &mut HashMap<u64, Texture>,
        retired: &mut Vec<Texture>,
        upload: &mut Vec<[u8; 4]>,
        im: &crate::graphics::Image,
    ) -> Option<u32> {
        if let Some(tex) = images.get(&im.key) {
            return Some(tex.name);
        }
        let raw_pixels = im.pixels()?;
        let size = (im.w, im.h);
        // SAFETY: caller owns the current GL context and raw_pixels matches im dimensions.
        unsafe {
            // Packed RGB makes the driver convert on this thread, several times slower than
            // RGBA. Decoders already expand anything large.
            let format = 0x1908;
            let pixels = if im.rgb {
                upload.resize(im.w * im.h, [0; 4]);
                crate::graphics::expand_rgb(raw_pixels, upload.as_flattened_mut());
                upload.as_ptr().cast()
            } else {
                raw_pixels.as_ptr().cast()
            };
            let tex = if let Some(i) = retired.iter().rposition(|t| t.size == size) {
                let tex = retired.swap_remove(i);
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
                tex
            } else {
                let mut name = 0;
                glGenTextures(1, &mut name);
                glBindTexture(0x0de1, name);
                for param in [0x2800, 0x2801] {
                    glTexParameteri(0x0de1, param, 0x2600)
                }
                glTexImage2D(
                    0x0de1,
                    0,
                    0x8058,
                    im.w as i32,
                    im.h as i32,
                    0,
                    format,
                    0x1401,
                    pixels,
                );
                Texture { name, size }
            };
            let name = tex.name;
            images.insert(im.key, tex);
            Some(name)
        }
    }
    fn draw_images(&mut self, grid: &Grid, layer: u8) {
        let batch = &mut self.batch;
        let has_layer = (batch.layer_mask & (1 << layer)) != 0;
        if !has_layer && !(layer == 2 && !batch.retired.is_empty()) {
            return;
        }
        // SAFETY: this thread owns the current context. Image::new validates pixel lengths.
        unsafe {
            if has_layer {
                glEnable(0x0de1);
                glColor4ub(255, 255, 255, 255);
                // Overlap GPU uploads with remaining async worker decodes:
                // upload already-decoded tiles first before blocking on any in-flight tile.
                for &index in batch.visible.iter().rev() {
                    let p = &grid.images[index];
                    let plane = if p.z < -(1 << 30) {
                        0
                    } else if p.z < 0 {
                        1
                    } else {
                        2
                    };
                    if plane == layer
                        && p.image.is_ready()
                        && !self.images.contains_key(&p.image.key)
                    {
                        let _ = Self::upload_image(
                            &mut self.images,
                            &mut batch.retired,
                            &mut batch.upload,
                            &p.image,
                        );
                    }
                }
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
                    let needs_blend = !im.is_opaque();
                    if blending != needs_blend {
                        if needs_blend {
                            glEnable(0x0be2)
                        } else {
                            glDisable(0x0be2)
                        }
                        blending = needs_blend;
                    }
                    let Some(tex_name) = Self::upload_image(
                        &mut self.images,
                        &mut batch.retired,
                        &mut batch.upload,
                        im,
                    ) else {
                        continue;
                    };
                    glBindTexture(0x0de1, tex_name);
                    let [u0, v0, u1, v1] = p.src;
                    let x0 = (self.padding + p.x * self.cell_w) as f32;
                    let y0 = (self.padding + p.y * self.cell_h) as f32;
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
            }
            if layer != 2 {
                return;
            }
            if grid.images.is_empty() || batch.upload.capacity() > 1024 * 1024 {
                batch.upload = Vec::new();
            }
            for tex in batch.retired.drain(..) {
                glDeleteTextures(1, &tex.name)
            }
        }
    }
    pub fn draw(&mut self, grid: &Grid) {
        let age = (grid.images.is_empty()
            && grid.has_text
            && !self.selection.active()
            && !matches!(self.backend, crate::damage::Backend::Unknown))
        .then(|| self.backend.age());
        self.paint_age(grid, age);
        self.pace(grid);
        // SAFETY: this renderer owns the SDL window and current GL context.
        unsafe { SDL_GL_SwapWindow(self.window) }
    }
    /// Without a compositor, a picture swapped in the middle of a scanout is visibly torn. Wait for
    /// the display when images changed; text alone is shown at once to keep typing fast.
    fn pace(&mut self, grid: &Grid) {
        let images = || (grid.images.iter()).map(|p| (p.image.key, p.x, p.y, p.w, p.h));
        let changed = !images().eq(self.shown.iter().copied());
        if changed {
            self.shown.clear();
            self.shown.extend(images());
        }
        let interval = c_int::from(self.vsync || changed);
        if interval != self.interval {
            self.interval = interval;
            // SAFETY: this renderer's GL context is current.
            unsafe { SDL_GL_SetSwapInterval(interval) };
        }
    }
    /// Paint without showing, and read the picture back: width, height, pixels from the bottom up.
    #[cfg(test)]
    pub fn snapshot(&mut self, grid: &Grid) -> (usize, usize, Vec<[u8; 4]>) {
        unsafe extern "C" {
            fn glReadPixels(
                x: i32,
                y: i32,
                w: i32,
                h: i32,
                format: u32,
                ty: u32,
                data: *mut c_void,
            );
        }
        self.paint(grid);
        let (w, h) = (self.width as usize, self.height as usize);
        let mut px = vec![[0u8; 4]; w * h];
        // SAFETY: RGBA8 rows need no padding, and the buffer holds the whole window.
        unsafe {
            glReadPixels(
                0,
                0,
                self.width,
                self.height,
                0x1908,
                0x1401,
                px.as_mut_ptr().cast(),
            )
        };
        (w, h, px)
    }
    /// Bring the geometry in line with the grid. Rows that changed are built straight into their
    /// final place; rows that stayed or scrolled are copied from the previous frame.
    fn update_rows(&mut self, grid: &Grid) {
        let same = |(a, b): &(&RowSpan, &crate::grid::Row)| a.stamp == b.stamp;
        let first = self.rows.iter().zip(&grid.cells).take_while(same).count();
        if first == grid.rows && self.rows.len() == first {
            return;
        }
        // Rows below the last change stay as well, and usually do not even move in memory.
        let below = if self.rows.len() == grid.rows {
            (self.rows.iter().zip(&grid.cells).rev())
                .take_while(same)
                .count()
        } else {
            0
        };
        let last = grid.rows - below;
        let mut out = std::mem::take(&mut self.geometry);
        let mut old = std::mem::take(&mut self.old_geometry);
        // Everything above the first change stays where it is.
        let cut = first.checked_sub(1).map_or([0; 3], |y| self.rows[y].end);
        let tail = if below > 0 {
            self.rows[last].start
        } else {
            out.lens()
        };
        self.old_rows.clear();
        self.old_rows
            .extend_from_slice(&self.rows[..self.rows.len() - below]);
        // Rows move together when a region scrolls: find the distance once.
        let moved = (first..last).find_map(|y| {
            let stamp = grid.cells[y].stamp;
            let mut old = self.old_rows[first..].iter();
            let from = old.position(|r| r.stamp == stamp)?;
            (from + first != y).then_some(from as isize + first as isize - y as isize)
        });
        let stayed = (self.old_rows.iter().zip(&grid.cells))
            .skip(first)
            .any(|p| same(&p));
        if moved.is_some() || stayed {
            if first == 0 && below == 0 {
                std::mem::swap(&mut out, &mut old);
            } else {
                old.truncate([0; 3]);
                old.copy(&out, cut, tail, 0.);
            }
        }
        // With rows below, build next to the geometry and fit the result in. Otherwise overwrite
        // the same memory while it is still cached.
        let mut middle = std::mem::take(&mut self.middle);
        let (target, base) = if below > 0 {
            middle.truncate([0; 3]);
            (&mut middle, cut)
        } else {
            out.truncate(cut);
            (&mut out, [0; 3])
        };
        let at = |g: &Geometry| -> [usize; 3] {
            let lens = g.lens();
            std::array::from_fn(|i| lens[i] + base[i])
        };
        for y in first..last {
            let row = &grid.cells[y];
            let start = at(target);
            let shifted = moved.and_then(|d| y.checked_add_signed(d));
            let found = [Some(y), shifted].into_iter().flatten().find_map(|from| {
                let span = self.old_rows.get(from).filter(|r| r.stamp == row.stamp)?;
                (from >= first).then_some((from, *span))
            });
            if let Some((from, span)) = found {
                let local = |at: [usize; 3]| std::array::from_fn(|i| at[i] - cut[i]);
                let shift = (y as i32 - from as i32) * self.cell_h;
                target.copy(&old, local(span.start), local(span.end), shift as f32);
                if shift != 0 || start != span.start {
                    self.dirty.add(start, at(target));
                }
            } else {
                let py = (self.padding + y as i32 * self.cell_h) as f32;
                self.build_row(row, py, target);
                self.dirty.add(start, at(target));
            }
            let span = RowSpan {
                stamp: row.stamp,
                start,
                end: at(target),
            };
            if y < self.rows.len() {
                self.rows[y] = span;
            } else {
                self.rows.push(span);
            }
        }
        self.rows.truncate(grid.rows);
        if below > 0 {
            let end = at(&middle);
            out.replace(cut, tail, &middle);
            if end != tail {
                for span in &mut self.rows[last..] {
                    for i in 0..3 {
                        span.start[i] = span.start[i] - tail[i] + end[i];
                        span.end[i] = span.end[i] - tail[i] + end[i];
                    }
                }
                let moved = std::array::from_fn(|i| {
                    if end[i] == tail[i] {
                        usize::MAX
                    } else {
                        end[i]
                    }
                });
                self.dirty.add(moved, out.lens());
            }
        }
        self.middle = middle;
        self.geometry = out;
        self.old_geometry = old;
    }
    fn build_row(&mut self, row: &crate::grid::Row, py: f32, out: &mut Geometry) {
        #[cfg(test)]
        {
            self.rebuilt_rows += 1;
        }
        let pad = self.padding as f32;
        let cw = self.cell_w as f32;
        let ch = self.cell_h as f32;
        let baseline = self.baseline;
        let palette = self.palette;
        let mut bg_run: Option<(f32, f32, [u8; 3])> = None;
        for (x, cell) in row.iter().enumerate() {
            let px = pad + x as f32 * cw;
            if cell.style.inverse || cell.style.bg != crate::grid::Color::Default {
                let (r, g, b) = palette.style_colors(cell.style).1;
                let rgb = [r, g, b];
                match &mut bg_run {
                    Some((_, end_x, color)) if *color == rgb => *end_x = px + cw,
                    Some((start_x, end_x, color)) => {
                        push_solid(&mut out.bg, *start_x, py, *end_x - *start_x, ch, *color);
                        bg_run = Some((px, px + cw, rgb));
                    }
                    None => bg_run = Some((px, px + cw, rgb)),
                }
            } else if let Some((start_x, end_x, color)) = bg_run.take() {
                push_solid(&mut out.bg, start_x, py, end_x - start_x, ch, color);
            }

            let bytes = cell.text.as_bytes();
            let is_placeholder = bytes.starts_with(crate::kitty::PLACEHOLDER_BYTES);
            if is_placeholder {
                continue;
            }

            let has_deco = cell.style.underline || cell.style.strike;
            if cell.width == 0 && !has_deco {
                continue;
            }

            let (fg_r, fg_g, fg_b) = palette.style_colors(cell.style).0;
            let fg = [fg_r, fg_g, fg_b];

            if has_deco {
                if cell.style.underline {
                    let (ur, ug, ub) =
                        if cell.style.hidden || cell.style.ul == crate::grid::Color::Default {
                            (fg_r, fg_g, fg_b)
                        } else {
                            palette.resolve(cell.style.ul, true)
                        };
                    push_solid(&mut out.deco, px, py + ch - 3., cw, 1., [ur, ug, ub]);
                }
                if cell.style.strike {
                    push_solid(&mut out.deco, px, py + ch / 2., cw, 1., fg);
                }
            }

            if cell.width == 0 || bytes.is_empty() || bytes == b" " {
                continue;
            }

            if bytes.len() == 1 && bytes[0] < 128 {
                let b = bytes[0] as usize;
                let g = if self.ascii_loaded[b] {
                    self.ascii_glyphs[b]
                } else {
                    self.glyph(bytes[0] as char)
                };
                if let Some(glyph) = g {
                    let gx = px + glyph.left;
                    let gy = py + baseline - glyph.top;
                    push_glyph(&mut out.glyphs, gx, gy, glyph, cell.style.italic, fg);
                    if cell.style.bold {
                        push_glyph(&mut out.glyphs, gx + 1.0, gy, glyph, cell.style.italic, fg);
                    }
                }
                continue;
            }

            if let Some(mask) = lines(cell.text.as_str()) {
                // Align one-pixel pane separators to pixel edges even for odd cell sizes.
                let cx = px + (cw / 2.).floor();
                let cy = py + (ch / 2.).floor();
                match mask {
                    16 => push_solid(&mut out.deco, px, py, cw, ch, fg),
                    17 => push_solid(&mut out.deco, px, py, cw, cy - py, fg),
                    18 => push_solid(&mut out.deco, px, cy, cw, py + ch - cy, fg),
                    19 => push_solid(&mut out.deco, px, py, cx - px, ch, fg),
                    20 => push_solid(&mut out.deco, cx, py, px + cw - cx, ch, fg),
                    21 | 22 => {
                        let kind = if mask == 21 {
                            TRIANGLE_RIGHT
                        } else {
                            TRIANGLE_LEFT
                        };
                        push(&mut out.deco, Quad::shape(px, py, cw, ch, fg, kind));
                    }
                    _ => {
                        if mask & 1 != 0 {
                            push_solid(&mut out.deco, px, cy, cx - px + 1., 1., fg);
                        }
                        if mask & 2 != 0 {
                            push_solid(&mut out.deco, cx, cy, px + cw - cx, 1., fg);
                        }
                        if mask & 4 != 0 {
                            push_solid(&mut out.deco, cx, py, 1., cy - py + 1., fg);
                        }
                        if mask & 8 != 0 {
                            push_solid(&mut out.deco, cx, cy, 1., py + ch - cy, fg);
                        }
                    }
                }
                continue;
            }

            for ch_val in cell.text.chars() {
                if let Some(glyph) = self.glyph(ch_val) {
                    let gx = px + glyph.left;
                    let gy = py + baseline - glyph.top;
                    push_glyph(&mut out.glyphs, gx, gy, glyph, cell.style.italic, fg);
                    if cell.style.bold {
                        push_glyph(&mut out.glyphs, gx + 1.0, gy, glyph, cell.style.italic, fg);
                    }
                }
            }
        }
        if let Some((start_x, end_x, color)) = bg_run {
            push_solid(&mut out.bg, start_x, py, end_x - start_x, ch, color);
        }
    }
    fn prepare_text(&mut self, grid: &Grid) {
        self.update_rows(grid);
        if self.atlas_full {
            // Start over with the glyphs on screen. If even those do not fit, the rest stays blank.
            self.reset_glyphs();
            self.update_rows(grid);
            self.atlas_full = false;
        }

        if let Some(gpu) = &mut self.instancer {
            gpu.upload(self.geometry.layers(), std::mem::take(&mut self.dirty));
        }
    }
    fn draw_text(&mut self, grid: &Grid, rows: std::ops::Range<usize>) {
        self.draw_quads(BACKGROUND, &rows);
        self.draw_images(grid, 1);
        self.draw_quads(GLYPHS, &rows);
        self.draw_quads(DECORATION, &rows);
    }
    fn draw_quads(&mut self, layer: usize, rows: &std::ops::Range<usize>) {
        let range = self.rows[rows.start].start[layer]..self.rows[rows.end - 1].end[layer];
        let quads = &self.geometry.layers()[layer][range.clone()];
        if quads.is_empty() {
            return;
        }
        let textured = layer == GLYPHS;
        // SAFETY: paint has made the window context current on this thread.
        unsafe {
            if textured {
                glBindTexture(0x0de1, self.texture);
            }
            if let Some(gpu) = &self.instancer {
                gpu.draw(layer, range, (self.width, self.height));
            } else {
                self.expanded.clear();
                self.expanded.extend(quads.iter().flat_map(Quad::vertices));
                if textured {
                    glEnable(0x0de1);
                }
                draw_vertices(&self.expanded, ATLAS_SIZE as f32);
                glDisable(0x0de1);
            }
        }
    }
    #[cfg(test)]
    fn paint(&mut self, grid: &Grid) {
        // Tests that read the same back buffer without swapping know its age.
        self.paint_age(grid, Some(1));
    }
    fn paint_age(&mut self, grid: &Grid, age: Option<usize>) {
        // SAFETY: valid current GL context on this thread.
        unsafe {
            glViewport(0, 0, self.width, self.height);
            glMatrixMode(0x1701);
            glLoadIdentity();
            glOrtho(0.0, self.width as f64, self.height as f64, 0.0, -1.0, 1.0);
            glMatrixMode(0x1700);
            glLoadIdentity();
            self.prepare_images(grid);
            let text = grid.has_text && !self.batch.full_front_opaque;
            if text {
                self.prepare_text(grid);
            }
            let mut rows = 0..grid.rows;
            let mut clipped = false;
            if text
                && grid.images.is_empty()
                && !self.selection.active()
                && let Some(age) = age
            {
                if let Some(band) = self.history.record(grid, age) {
                    if band.is_empty() {
                        return;
                    }
                    // Clear overhanging glyphs too, then include neighboring rows that
                    // can draw into the cleared strip. Scissoring prevents double blending.
                    let expand = |band: std::ops::Range<usize>| {
                        band.start.saturating_sub(self.bleed)
                            ..(band.end + self.bleed).min(grid.rows)
                    };
                    let band = expand(band);
                    if band.len() < grid.rows {
                        let top = if band.start == 0 {
                            0
                        } else {
                            self.padding + band.start as i32 * self.cell_h
                        };
                        let end = if band.end == grid.rows {
                            self.height
                        } else {
                            self.padding + band.end as i32 * self.cell_h
                        };
                        glEnable(0x0c11);
                        glScissor(0, self.height - end, self.width, (end - top).max(0));
                        clipped = true;
                        rows = expand(band);
                    }
                }
            } else {
                self.history.invalidate();
            }
            let skip_clear =
                self.batch.full_front_opaque || (self.batch.full_opaque && !grid.has_text);
            if !skip_clear {
                let (br, bg, bb) = self.palette.bg;
                glClearColor(br as f32 / 255., bg as f32 / 255., bb as f32 / 255., 1.);
                glClear(0x4000);
            }
            self.draw_images(grid, 0);
            // Image-only screens skip text batching and cell scans entirely.
            if text {
                self.draw_text(grid, rows);
            } else {
                self.draw_images(grid, 1);
            }
            if grid.cursor_visible && !self.batch.full_front_opaque {
                let x = (self.padding + grid.cursor_x as i32 * self.cell_w) as f32;
                let y = (self.padding + grid.cursor_y as i32 * self.cell_h) as f32;
                let w = self.cell_w as f32;
                let h = self.cell_h as f32;
                let (cr, cg, cb) = self.palette.cursor;
                glBegin(7);
                glColor4ub(cr, cg, cb, 255);
                match grid.cursor_shape {
                    3 | 4 => quad(x, y + h - 2., w, 2.),
                    5 | 6 => quad(x, y, 2., h),
                    _ => {
                        glColor4ub(cr, cg, cb, 150);
                        quad(x, y, w, h)
                    }
                }
                glEnd();
            }
            self.draw_images(grid, 2);
            if clipped {
                glDisable(0x0c11);
            }
            if self.selection.active() {
                let (sr, sg, sb) = self.palette.selection;
                glDisable(0x0de1);
                glColor4ub(sr, sg, sb, 105);
                glBegin(7);
                for y in 0..grid.rows {
                    if let Some(range) = self.selection.range(grid, y) {
                        quad(
                            (self.padding + range.start as i32 * self.cell_w) as f32,
                            (self.padding + y as i32 * self.cell_h) as f32,
                            range.len() as f32 * self.cell_w as f32,
                            self.cell_h as f32,
                        );
                    }
                }
                glEnd();
            }
        }
    }
}
#[inline(always)]
fn push_solid(quads: &mut Vec<Quad>, x: f32, y: f32, w: f32, h: f32, rgb: [u8; 3]) {
    push(quads, Quad::solid(x, y, w, h, rgb));
}
#[inline(always)]
fn push_glyph(quads: &mut Vec<Quad>, x: f32, y: f32, g: Glyph, italic: bool, rgb: [u8; 3]) {
    let slant = if italic { Quad::slant(g.h) } else { 0 };
    push(
        quads,
        Quad::glyph(x, y, (g.w, g.h), (g.u0, g.v0), slant, rgb),
    );
}
unsafe fn quad(x: f32, y: f32, w: f32, h: f32) {
    unsafe {
        glVertex2f(x, y);
        glVertex2f(x + w, y);
        glVertex2f(x + w, y + h);
        glVertex2f(x, y + h);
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
            self.instancer = None;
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
    for mode in ["kitty-direct", "kitty", "sixel"] {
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
            // tuiland asks whether a frame was read (DSR 5) and expects the answer.
            pty.write_all(&replies).unwrap();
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
    let cw = r.cell_w;
    let ch = r.cell_h;
    for x in (cw / 2)..=(3 * cw + cw / 2) {
        assert_eq!(pixel(x, ch / 2), [220, 220, 220, 255])
    }
    for y in (ch / 2)..=(2 * ch + ch / 2) {
        assert_eq!(pixel(cw / 2, y), [220, 220, 220, 255])
    }
    assert_eq!(pixel(cw + 2, 3 * ch + 5), [220, 220, 220, 255]);
    assert_eq!(pixel(4 * cw, 3 * ch + 5), [36, 114, 200, 255]);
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
    t.set_cell_size(r.cell_w as usize, r.cell_h as usize);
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
#[ignore = "Requires SDL offscreen GL"]
fn row_cache_is_minimal_and_exact() {
    unsafe extern "C" {
        fn glReadPixels(x: i32, y: i32, w: i32, h: i32, format: u32, ty: u32, data: *mut c_void);
        fn glReadBuffer(mode: u32);
    }
    let mut r = Renderer::new().unwrap();
    let mut t = crate::terminal::Terminal::new(96, 30, 50);
    let mut snap = Grid::new(96, 30, 0);
    let shot = |r: &mut Renderer, snap: &Grid| {
        r.paint(snap);
        let mut px = vec![0u8; (r.width * r.height * 4) as usize];
        // SAFETY: px holds the whole drawable, read from the buffer just painted.
        unsafe {
            glReadBuffer(0x0405);
            glReadPixels(
                0,
                0,
                r.width,
                r.height,
                0x1908,
                0x1401,
                px.as_mut_ptr().cast(),
            );
        }
        px
    };
    let mut step = |seq: &str, rebuilt: usize| {
        t.feed(seq.as_bytes(), &mut vec![]);
        t.grid.visible_snapshot_into(&mut snap);
        (r.rebuilt_rows, r.glyph_loads) = (0, 0);
        let cached = shot(&mut r, &snap);
        assert_eq!(r.rebuilt_rows, rebuilt, "{seq:?}");
        assert_eq!(r.rebuilt_rows + r.glyph_loads > 0, rebuilt > 0);
        // Nothing loads or builds twice, not even blank glyphs.
        (r.rebuilt_rows, r.glyph_loads) = (0, 0);
        shot(&mut r, &snap);
        assert_eq!((r.rebuilt_rows, r.glyph_loads), (0, 0), "{seq:?}");
        r.rows.clear();
        r.history.invalidate();
        assert!(cached == shot(&mut r, &snap), "{seq:?}");
        // Drivers without instancing show the same picture.
        assert!(r.instancer.take().is_some());
        r.history.invalidate();
        assert!(cached == shot(&mut r, &snap), "fixed pipeline, {seq:?}");
        r.instancer = Instancer::new();
        r.rows.clear();
        r.history.invalidate();
        assert!(cached == shot(&mut r, &snap), "new buffers, {seq:?}");
    };
    let screen: String = (1..=30)
        .map(|y| {
            format!(
                "\x1b[{y};1H\x1b[4{}mrow {y} 漢字\u{3000}\u{a0}│─\x1b[4mu\x1b[0m",
                y % 7
            )
        })
        .collect();
    step(&screen, 30);
    step("\x1b[5;3Hx", 1);
    step("\x1b[5;3H\x1b[?25l", 0);
    step("\x1b[?25h\x1b[5 q", 0);
    step("\x1b[2 q\x1b[1;1H\x1b[3mÄ\u{301}\x1b[0m", 1);
    step("\x1b[30;1H末", 1);
    step("\x1b[H\x1b[2;2H", 0);
    step("\x1b[30;1H\r\nnew", 1);
    step("\r\na\r\nb\r\nc", 3);
    step("\x1b[H\x1bM", 1);
    step("\x1b[5;20r\x1b[20;1H\n\x1b[r", 1);
    step("\x1b[5;20r\x1b[5;1H\x1bM\x1b[r\x1b[2;1Hx\x1b[29;1H漢", 3);
    // Fewer, more and equally many quads in the middle of the screen.
    step("\x1b[9;1H\x1b[K", 1);
    step(
        "\x1b[9;1H\x1b[1;3;4;7mslanted\u{e0b0}\u{e0b2}█▄▌┼\x1b[0m",
        1,
    );
    step("\x1b[9;1Hx\x1b[12;1H\x1b[K\x1b[14;1Hy", 3);
    // An empty screen skips text altogether.
    step("\x1b[2J", 0);

    // Simulate a swap chain: two intervening frames changed the GPU geometry
    // but the next drawable still holds the first frame.
    t.feed(screen.as_bytes(), &mut vec![]);
    t.feed(b"\x1b[14;3H", &mut vec![]);
    shot(&mut r, &t.grid);
    for seq in ["\x1b[12;3Hmore", "\x1b[19;4Htext"] {
        t.feed(seq.as_bytes(), &mut vec![]);
        r.prepare_text(&t.grid);
        r.history.record(&t.grid, 0);
    }
    t.feed(b"\x1b[15;4H!", &mut vec![]);
    r.paint_age(&t.grid, Some(3));
    let partial = shot(&mut r, &t.grid);
    r.history.invalidate();
    assert!(partial == shot(&mut r, &t.grid));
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
        false,
        &mut ext,
    );
    Renderer::decode_key_or_text(&mut suppress, &text_ev(b"P"), false, true, false, &mut ext);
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

#[cfg(test)]
#[test]
#[ignore = "Requires SDL offscreen GL; run with --release -- --ignored --nocapture"]
fn perf_bottlenecks() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::time::{Duration, Instant};
    unsafe extern "C" {
        fn glFinish();
    }

    fn median(mut v: Vec<Duration>) -> Duration {
        v.sort_unstable();
        v[v.len() / 2]
    }

    let mut renderer = Renderer::new().unwrap();

    // --- 1. Synthetic Sixel (960x580, 64-color gradient + runs, like tuiland sixel) ---
    let mut sixel_frames = Vec::new();
    for frame in 0..6usize {
        let mut s = String::with_capacity(400_000);
        s.push_str("\x1b[?2026h\x1b[H\x1bP0;1;0q\"1;1;960;580");
        for i in 0..64 {
            let r = (i * 100 / 63).min(100);
            let g = ((i * 37 + frame * 7) % 101).min(100);
            let b = (100 - r).min(100);
            s.push_str(&format!("#{i};2;{r};{g};{b}"));
        }
        for band in 0..(580 / 6) {
            for pass in 0..4 {
                let c = (band + pass * 16 + frame) % 64;
                s.push_str(&format!("#{c}"));
                let mut x = 0;
                while x < 960 {
                    let run = 4 + ((x + band + pass) % 12);
                    let n = run.min(960 - x);
                    let ch = (63 + ((x + band + pass + frame) % 63) as u8) as char;
                    if n > 3 {
                        s.push_str(&format!("!{n}{ch}"));
                    } else {
                        for _ in 0..n {
                            s.push(ch);
                        }
                    }
                    x += n;
                }
                if pass < 3 {
                    s.push('$');
                }
            }
            s.push('-');
        }
        s.push_str("\x1b\\\x1b[?2026l");
        sixel_frames.push(s.into_bytes());
    }

    // --- 2. Synthetic Kitty PNG 8-tile 960x600 (chunked 4096B, like tuiland kitty-direct) ---
    let mut kitty_png_frames = Vec::new();
    let mut kitty_rgb_frames = Vec::new();
    let mut next_id = 100u32;
    for frame in 0..6usize {
        let mut png_seq = Vec::with_capacity(512_000);
        let mut rgb_seq = Vec::with_capacity(2_600_000);
        png_seq.extend_from_slice(b"\x1b[?2026h");
        rgb_seq.extend_from_slice(b"\x1b[?2026h");
        for tile in 0..8usize {
            let h = if tile == 7 { 40 } else { 80 };
            let w = 960usize;
            let mut rgb = vec![0u8; w * h * 3];
            for y in 0..h {
                for x in 0..w {
                    let idx = (y * w + x) * 3;
                    rgb[idx] = ((x / 4 + frame * 11) & 255) as u8;
                    rgb[idx + 1] = (((tile * 80 + y) / 3) & 255) as u8;
                    rgb[idx + 2] = (((x + y + frame * 17) / 2) & 255) as u8;
                }
            }
            let mut png_bytes = Vec::new();
            {
                let mut enc = png::Encoder::new(&mut png_bytes, w as u32, h as u32);
                enc.set_color(png::ColorType::Rgb);
                enc.set_depth(png::BitDepth::Eight);
                enc.set_compression(png::Compression::Fast);
                enc.write_header().unwrap().write_image_data(&rgb).unwrap();
            }
            let id = next_id;
            next_id += 1;
            let b64 = STANDARD.encode(&png_bytes);
            let mut chunks = b64.as_bytes().chunks(4096).peekable();
            let mut first = true;
            while let Some(chunk) = chunks.next() {
                let more = u8::from(chunks.peek().is_some());
                if first {
                    png_seq.extend_from_slice(
                        format!("\x1b_Ga=t,t=d,f=100,i={id},q=2,m={more};").as_bytes(),
                    );
                    first = false;
                } else {
                    png_seq.extend_from_slice(format!("\x1b_Gm={more};").as_bytes());
                }
                png_seq.extend_from_slice(chunk);
                png_seq.extend_from_slice(b"\x1b\\");
            }
            png_seq.extend_from_slice(
                format!("\x1b[{};1H\x1b_Ga=p,i={id},p=1,C=1,q=2\x1b\\", tile * 4 + 1).as_bytes(),
            );
            if frame > 0 {
                png_seq
                    .extend_from_slice(format!("\x1b_Ga=d,d=I,i={},q=2\x1b\\", id - 8).as_bytes());
            }

            // Raw RGB f=24 variant (single tile per frame for fair comparison).
            if tile == 0 {
                let b64_rgb = STANDARD.encode(&rgb);
                let mut chunks = b64_rgb.as_bytes().chunks(4096).peekable();
                let mut first = true;
                while let Some(chunk) = chunks.next() {
                    let more = u8::from(chunks.peek().is_some());
                    if first {
                        rgb_seq.extend_from_slice(
                            format!("\x1b_Ga=T,t=d,f=24,s={w},v={h},i={id},p=1,C=1,q=2,m={more};")
                                .as_bytes(),
                        );
                        first = false;
                    } else {
                        rgb_seq.extend_from_slice(format!("\x1b_Gm={more};").as_bytes());
                    }
                    rgb_seq.extend_from_slice(chunk);
                    rgb_seq.extend_from_slice(b"\x1b\\");
                }
            }
        }
        png_seq.extend_from_slice(b"\x1b[?2026l");
        rgb_seq.extend_from_slice(b"\x1b[?2026l");
        kitty_png_frames.push(png_seq);
        kitty_rgb_frames.push(rgb_seq);
    }

    let bench_frames = |label: &str, frames: &[Vec<u8>], renderer: &mut Renderer| {
        let mut parse_runs = Vec::new();
        let mut snap_runs = Vec::new();
        let mut paint_runs = Vec::new();
        let mut total_runs = Vec::new();
        let count = frames.len() as u32;
        for run in 0..7 {
            let mut term = crate::terminal::Terminal::new(96, 30, 0);
            let mut snap = Grid::new(96, 30, 0);
            let mut replies = Vec::new();
            let mut t_parse = Duration::ZERO;
            let mut t_snap = Duration::ZERO;
            let mut t_paint = Duration::ZERO;
            for frame in frames {
                let t0 = Instant::now();
                for chunk in frame.chunks(65536) {
                    term.feed(chunk, &mut replies);
                }
                let t1 = Instant::now();
                term.grid.visible_snapshot_into(&mut snap);
                let t2 = Instant::now();
                renderer.paint(&snap);
                // SAFETY: renderer owns the current GL context.
                unsafe { glFinish() }
                let t3 = Instant::now();
                t_parse += t1 - t0;
                t_snap += t2 - t1;
                t_paint += t3 - t2;
            }
            if run > 0 {
                parse_runs.push(t_parse / count);
                snap_runs.push(t_snap / count);
                paint_runs.push(t_paint / count);
                total_runs.push((t_parse + t_snap + t_paint) / count);
            }
        }
        let p = median(parse_runs);
        let s = median(snap_runs);
        let g = median(paint_runs);
        let tot = median(total_runs);
        eprintln!(
            "[PERF] {label:<22} | parse: {:>8.1?} | snap: {:>7.1?} | paint+GL: {:>8.1?} | total: {:>8.1?} ({:.0} FPS)",
            p,
            s,
            g,
            tot,
            1.0 / tot.as_secs_f64()
        );
    };

    bench_frames("sixel_synth (960x580)", &sixel_frames, &mut renderer);
    bench_frames("kitty_png8 (960x600)", &kitty_png_frames, &mut renderer);
    bench_frames("kitty_rgb1 (960x80)", &kitty_rgb_frames, &mut renderer);

    // Optional real capture from KT_FRAMES if present.
    if let Some(dir) = std::env::var_os("KT_FRAMES") {
        let dir = std::path::PathBuf::from(dir);
        for (name, file) in [("kitty_cap", "kitty.frames"), ("sixel_cap", "sixel.frames")] {
            if let Ok(input) = std::fs::read(dir.join(file)) {
                let end = b"\x1b[?2026l";
                let mut frames = Vec::new();
                let mut rest = &input[..];
                while let Some(i) = rest.windows(end.len()).position(|s| s == end) {
                    let (f, tail) = rest.split_at(i + end.len());
                    frames.push(f.to_vec());
                    rest = tail;
                }
                if !frames.is_empty() {
                    bench_frames(name, &frames, &mut renderer);
                }
            }
        }
        // Breakdown of Kitty PNG decode stages on real capture frame 0.
        if let Ok(input) = std::fs::read(dir.join("kitty.frames"))
            && let Some(end) = input.windows(8).position(|w| w == b"\x1b[?2026l")
        {
            let frame0 = &input[..end];
            // Collect per-image base64 payloads from frame 0.
            let mut b64_images: Vec<Vec<u8>> = Vec::new();
            let mut cur = Vec::new();
            let mut rest = frame0;
            while let Some(pos) = rest.windows(3).position(|w| w == b"\x1b_G") {
                rest = &rest[pos + 3..];
                let Some(st) = rest.windows(2).position(|w| w == b"\x1b\\") else {
                    break;
                };
                let apc = &rest[..st];
                rest = &rest[st + 2..];
                let mut parts = apc.splitn(2, |&b| b == b';');
                let hdr = std::str::from_utf8(parts.next().unwrap_or_default()).unwrap_or("");
                let body = parts.next().unwrap_or_default();
                if hdr.contains("a=t") {
                    cur.clear();
                }
                if hdr.contains("a=t") || hdr.contains("m=") {
                    cur.extend_from_slice(body);
                    if !hdr.contains("m=1") && !cur.is_empty() {
                        b64_images.push(std::mem::take(&mut cur));
                    }
                }
            }
            let mut t_b64 = Duration::ZERO;
            let mut t_png = Duration::ZERO;
            let mut png_blobs = Vec::with_capacity(b64_images.len());
            let iters = 20u32;
            for _ in 0..iters {
                png_blobs.clear();
                let t0 = Instant::now();
                for b64 in &b64_images {
                    png_blobs.push(STANDARD.decode(b64).unwrap());
                }
                t_b64 += t0.elapsed();
                let t1 = Instant::now();
                for blob in &png_blobs {
                    let mut d = png::Decoder::new(std::io::Cursor::new(blob.as_slice()));
                    d.set_transformations(png::Transformations::normalize_to_color8());
                    let mut reader = d.read_info().unwrap();
                    let mut out = vec![0u8; reader.output_buffer_size().unwrap()];
                    let _ = reader.next_frame(&mut out).unwrap();
                }
                t_png += t1.elapsed();
            }
            eprintln!(
                "[PERF] kitty_cap_breakdown    | tiles: {} | base64: {:>7.1?} | png: {:>7.1?}",
                b64_images.len(),
                t_b64 / iters,
                t_png / iters
            );
        }
    }

    // --- 3. Unicode placeholder full-screen resolution (96x30 = 2880 cells) ---
    {
        use crate::kitty::{PLACEHOLDER, diacritic_char};
        let mut term = crate::terminal::Terminal::new(96, 30, 0);
        let mut replies = Vec::new();
        let b64 = STANDARD.encode([255, 128, 64]);
        let mut seq = format!(
            "\x1b_Ga=t,f=24,i=5,s=1,v=1,q=2;{b64}\x1b\\\x1b_Ga=p,U=1,i=5,p=1,c=96,r=30,q=2\x1b\\"
        );
        for row in 0..30 {
            seq.push_str(&format!(
                "\x1b[{};1H\x1b[38;5;5;58;5;1m{PLACEHOLDER}{}{}",
                row + 1,
                diacritic_char(row),
                diacritic_char(0)
            ));
            for _ in 1..96 {
                seq.push(PLACEHOLDER);
            }
        }
        term.feed(seq.as_bytes(), &mut replies);
        let mut snap_runs = Vec::new();
        let mut paint_runs = Vec::new();
        for run in 0..21 {
            let t0 = Instant::now();
            let snap = term.grid.visible_snapshot();
            let t1 = Instant::now();
            renderer.paint(&snap);
            // SAFETY: renderer owns the current GL context.
            unsafe { glFinish() }
            let t2 = Instant::now();
            if run > 0 {
                snap_runs.push(t1 - t0);
                paint_runs.push(t2 - t1);
            }
        }
        eprintln!(
            "[PERF] {:<22} | snap+resolve: {:>8.1?} | paint+GL: {:>8.1?}",
            "unicode_ph (96x30)",
            median(snap_runs),
            median(paint_runs)
        );
    }

    // --- 4. Dense TUI text throughput & rendering ---
    {
        let mut plain_stream = Vec::with_capacity(4 * 1024 * 1024);
        let line =
            b"0123456789abcdef ABCDEFGHIJKLMNOPQRSTUVWXYZ kitanitty fast terminal benchmark!\r\n";
        while plain_stream.len() < 4 * 1024 * 1024 {
            plain_stream.extend_from_slice(line);
        }
        let mut sgr_stream = Vec::with_capacity(4 * 1024 * 1024);
        let sgr_line =
            b"\x1b[38;2;255;128;64;48;2;20;24;32mINFO\x1b[0m [kitanitty] rendering frame 12345 ok\r\n";
        while sgr_stream.len() < 4 * 1024 * 1024 {
            sgr_stream.extend_from_slice(sgr_line);
        }
        for (label, stream) in [
            ("vt_plain_4MiB", &plain_stream),
            ("vt_sgr_4MiB", &sgr_stream),
        ] {
            let mut runs = Vec::new();
            for run in 0..7 {
                let mut term = crate::terminal::Terminal::new(96, 30, 1000);
                let mut replies = Vec::new();
                let t0 = Instant::now();
                for chunk in stream.chunks(65536) {
                    term.feed(chunk, &mut replies);
                }
                let dt = t0.elapsed();
                if run > 0 {
                    runs.push(dt);
                }
            }
            let dt = median(runs);
            let mbps = (stream.len() as f64 / (1024.0 * 1024.0)) / dt.as_secs_f64();
            eprintln!(
                "[PERF] {label:<22} | time: {:>8.2?} | throughput: {:>7.1} MiB/s",
                dt, mbps
            );
        }

        // Dense 96x30 colored text screen rendering benchmark.
        let mut term = crate::terminal::Terminal::new(96, 30, 0);
        let mut replies = Vec::new();
        for row in 0..30 {
            let s = format!(
                "\x1b[{};1H\x1b[38;2;{};{};200;48;2;24;28;36m",
                row + 1,
                (row * 8) % 255,
                255 - (row * 7) % 255
            );
            term.feed(s.as_bytes(), &mut replies);
            let body =
                "kitanitty-fast-terminal-0123456789-ABCDEFGHIJKLMNOPQRSTUVWXYZ-box│─┌┐└┘-end!    ";
            term.feed(&body.as_bytes()[..96.min(body.len())], &mut replies);
        }
        let mut snap_runs = Vec::new();
        let mut paint_runs = Vec::new();
        for run in 0..21 {
            let t0 = Instant::now();
            let snap = term.grid.visible_snapshot();
            let t1 = Instant::now();
            renderer.paint(&snap);
            // SAFETY: renderer owns the current GL context.
            unsafe { glFinish() }
            let t2 = Instant::now();
            if run > 0 {
                snap_runs.push(t1 - t0);
                paint_runs.push(t2 - t1);
            }
        }
        let s = median(snap_runs);
        let g = median(paint_runs);
        let tot = s + g;
        eprintln!(
            "[PERF] {:<22} | snap: {:>8.1?} | paint+GL: {:>8.1?} | total: {:>8.1?} ({:.0} FPS)",
            "dense_text (96x30)",
            s,
            g,
            tot,
            1.0 / tot.as_secs_f64()
        );
    }
}

#[cfg(test)]
#[path = "perf.rs"]
pub mod perf;

/// Shows a small unmanaged window on the real display for a moment.
#[cfg(test)]
#[test]
#[ignore = "Requires a real display; set SDL_X11_FORCE_OVERRIDE_REDIRECT=1 to keep the focus"]
fn image_frames_wait_for_the_display() {
    let mut r = Renderer::from_config(&crate::config::Config {
        width: 320,
        height: 200,
        ..Default::default()
    })
    .unwrap();
    let (cols, rows) = r.grid_dims();
    let mut time = |images: bool| {
        let mut t = crate::terminal::Terminal::new(cols, rows, 0);
        let mut start = std::time::Instant::now();
        for i in 0..70u32 {
            if i == 10 {
                start = std::time::Instant::now();
            }
            if images {
                t.feed(
                    b"\x1b[H\x1b_Ga=T,i=1,q=2,f=24,s=1,v=1,c=9,r=5,C=1;AAAA\x1b\\",
                    &mut vec![],
                );
            } else {
                t.feed(format!("\x1b[H{i}").as_bytes(), &mut vec![]);
            }
            r.poll(false, false);
            r.draw(&t.grid);
        }
        start.elapsed().as_secs_f64() * 1000.0 / 60.0
    };
    let (text, image) = (time(false), time(true));
    println!("ms per frame: text {text:.2}, image {image:.2}");
    assert!(image > 4.0 && text < image / 2.0);
}
