//! Font selection by name or file, and glyph rasterization.
#![cfg(any(target_os = "linux", target_os = "macos"))]
use crate::config::Config;
use std::{
    collections::BTreeSet,
    ffi::{CStr, CString, c_char, c_int, c_void},
    path::Path,
    ptr,
};

#[repr(C)]
struct FtGeneric {
    data: *mut c_void,
    finalizer: *mut c_void,
}
#[repr(C)]
#[derive(Default)]
struct FtBBox {
    x_min: isize,
    y_min: isize,
    x_max: isize,
    y_max: isize,
}
#[repr(C)]
struct FtMatrix {
    xx: isize,
    xy: isize,
    yx: isize,
    yy: isize,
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
struct FtOutline {
    contours: i16,
    points: i16,
    data: [*mut c_void; 3],
    flags: c_int,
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
    outline: FtOutline,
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
    fn FT_Render_Glyph(slot: *mut FtSlot, mode: c_int) -> c_int;
    fn FT_Outline_Get_CBox(outline: *const FtOutline, bbox: *mut FtBBox);
    fn FT_Outline_Transform(outline: *const FtOutline, matrix: *const FtMatrix);
    fn FT_Outline_Translate(outline: *const FtOutline, x: isize, y: isize);
}
const NO_SCALE: c_int = 1;
const NO_HINTING: c_int = 2;
const RENDER: c_int = 4;
const NO_BITMAP: c_int = 8;
const OUTLINE: u32 = u32::from_be_bytes(*b"outl");

#[repr(C)]
struct FcFontSet {
    len: c_int,
    capacity: c_int,
    fonts: *mut *mut c_void,
}
// Patterns, configurations and character sets are opaque. A null configuration is the current one.
#[link(name = "fontconfig")]
unsafe extern "C" {
    fn FcPatternCreate() -> *mut c_void;
    fn FcPatternDestroy(pattern: *mut c_void);
    fn FcPatternAddString(pattern: *mut c_void, key: *const c_char, value: *const c_char) -> c_int;
    fn FcPatternAddBool(pattern: *mut c_void, key: *const c_char, value: c_int) -> c_int;
    fn FcPatternGetString(
        pattern: *mut c_void,
        key: *const c_char,
        n: c_int,
        value: *mut *const c_char,
    ) -> c_int;
    fn FcPatternGetInteger(
        pattern: *mut c_void,
        key: *const c_char,
        n: c_int,
        value: *mut c_int,
    ) -> c_int;
    fn FcPatternGetBool(
        pattern: *mut c_void,
        key: *const c_char,
        n: c_int,
        value: *mut c_int,
    ) -> c_int;
    fn FcPatternGetCharSet(
        pattern: *mut c_void,
        key: *const c_char,
        n: c_int,
        value: *mut *const c_void,
    ) -> c_int;
    fn FcCharSetHasChar(set: *const c_void, code: u32) -> c_int;
    fn FcNameParse(name: *const c_char) -> *mut c_void;
    fn FcConfigSubstitute(config: *mut c_void, pattern: *mut c_void, kind: c_int) -> c_int;
    fn FcDefaultSubstitute(pattern: *mut c_void);
    fn FcFontMatch(config: *mut c_void, pattern: *mut c_void, result: *mut c_int) -> *mut c_void;
    fn FcFontSort(
        config: *mut c_void,
        pattern: *mut c_void,
        trim: c_int,
        charset: *mut *mut c_void,
        result: *mut c_int,
    ) -> *mut FcFontSet;
    fn FcConfigGetFonts(config: *mut c_void, set: c_int) -> *mut FcFontSet;
    fn FcInit() -> c_int;
    fn FcFontSetDestroy(set: *mut FcFontSet);
}

/// A fontconfig pattern that belongs to someone else.
#[derive(Clone, Copy)]
struct Pattern(*mut c_void);
impl Pattern {
    fn string(self, key: &CStr, n: c_int) -> Option<String> {
        let mut value = ptr::null();
        // SAFETY: the pattern is alive, and its strings end with a zero byte.
        unsafe {
            (FcPatternGetString(self.0, key.as_ptr(), n, &mut value) == 0)
                .then(|| CStr::from_ptr(value).to_string_lossy().into_owned())
        }
    }
    fn families(self) -> impl Iterator<Item = String> {
        (0..).map_while(move |n| self.string(c"family", n))
    }
    fn flag(self, key: &CStr) -> bool {
        let mut value = 0;
        // SAFETY: the pattern is alive.
        unsafe { FcPatternGetBool(self.0, key.as_ptr(), 0, &mut value) == 0 && value != 0 }
    }
    fn has(self, ch: char) -> bool {
        let mut set = ptr::null();
        // SAFETY: the pattern is alive and owns the character set.
        unsafe {
            FcPatternGetCharSet(self.0, c"charset".as_ptr(), 0, &mut set) == 0
                && FcCharSetHasChar(set, ch.into()) != 0
        }
    }
    /// Outlines in one color, without open variation axes: fonts this renderer can show.
    fn usable(self) -> bool {
        self.flag(c"outline") && !self.flag(c"color") && !self.flag(c"variable")
    }
    fn file(self) -> Option<FontFile> {
        let mut index = 0;
        // SAFETY: the pattern is alive.
        unsafe { FcPatternGetInteger(self.0, c"index".as_ptr(), 0, &mut index) };
        Some(FontFile {
            path: self.string(c"file", 0)?,
            // The upper half selects a named instance of a variable font.
            index: (index & 0x7fff_ffff) as isize,
        })
    }
}
/// # Safety
/// `set` is null or a live font set.
unsafe fn patterns<'a>(set: *const FcFontSet) -> impl Iterator<Item = Pattern> + 'a {
    let fonts: &[*mut c_void] = unsafe {
        match set.as_ref() {
            Some(set) if set.len > 0 => std::slice::from_raw_parts(set.fonts, set.len as usize),
            _ => &[],
        }
    };
    fonts.iter().map(|&p| Pattern(p))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FontFile {
    path: String,
    index: isize,
}
fn same_family(a: &str, b: &str) -> bool {
    let plain = |s: &str| s.replace(' ', "").to_lowercase();
    plain(a) == plain(b)
}
/// The file of a font given as a path or a fontconfig name (`Family` or `Family:style=Medium`).
/// The second value names the family used instead when the requested one is not installed.
fn locate(name: &str) -> Option<(FontFile, Option<String>)> {
    if name.contains('/') || Path::new(name).is_file() {
        let path = match (name.strip_prefix("~/"), std::env::var("HOME")) {
            (Some(rest), Ok(home)) => format!("{home}/{rest}"),
            _ => name.into(),
        };
        return Some((FontFile { path, index: 0 }, None));
    }
    // Only the properties are parsed: a hyphen in a family name would start a size.
    let at = name.find(':').unwrap_or(name.len());
    let family = name[..at].trim();
    let c_family = CString::new(family).ok()?;
    let properties = CString::new(&name[at..]).ok()?;
    // SAFETY: both patterns are checked, used on this thread only, and destroyed once.
    unsafe {
        let pattern = match at < name.len() {
            true => FcNameParse(properties.as_ptr()),
            false => FcPatternCreate(),
        };
        if pattern.is_null() {
            return None;
        }
        if !family.is_empty() {
            FcPatternAddString(pattern, c"family".as_ptr(), c_family.as_ptr());
        }
        FcPatternAddString(pattern, c"family".as_ptr(), c"monospace".as_ptr());
        FcPatternAddBool(pattern, c"variable".as_ptr(), 0);
        FcConfigSubstitute(ptr::null_mut(), pattern, 0);
        FcDefaultSubstitute(pattern);
        let mut result = 0;
        let found = FcFontMatch(ptr::null_mut(), pattern, &mut result);
        FcPatternDestroy(pattern);
        if found.is_null() {
            return None;
        }
        let font = Pattern(found);
        let known = family.is_empty()
            || same_family(family, "monospace")
            || font.families().any(|f| same_family(&f, family));
        let other = (!known).then(|| font.string(c"family", 0).unwrap_or_default());
        let file = font.file();
        FcPatternDestroy(found);
        Some((file?, other))
    }
}

/// Families of installed fonts whose letters all have the same width.
pub fn list() -> Vec<String> {
    let mut names = BTreeSet::new();
    // SAFETY: everything is used on this thread only. The font set belongs to fontconfig.
    unsafe {
        let mut library = ptr::null_mut();
        if FcInit() == 0 || FT_Init_FreeType(&mut library) != 0 {
            return Vec::new();
        }
        for set in [0, 1] {
            for font in patterns(FcConfigGetFonts(ptr::null_mut(), set)) {
                let Some(family) = font.string(c"family", 0) else {
                    continue;
                };
                if names.contains(&family) || !font.usable() || !(font.has('i') && font.has('M')) {
                    continue;
                }
                // Fonts with wide icons or CJK do not call themselves monospaced: measure.
                let Some(face) = font.file().and_then(|f| open(library, &f)) else {
                    continue;
                };
                let advance = |ch: char| {
                    (FT_Load_Char(face, ch as usize, NO_SCALE) == 0)
                        .then(|| (*(*face).glyph).advance[0])
                };
                if advance('i').is_some_and(|a| a > 0 && advance('M') == Some(a)) {
                    names.insert(family);
                }
                FT_Done_Face(face);
            }
        }
        FT_Done_FreeType(library);
    }
    names.into_iter().collect()
}

/// # Safety
/// `library` is a live FreeType library used on this thread.
unsafe fn open(library: *mut c_void, file: &FontFile) -> Option<*mut FtFace> {
    let path = CString::new(file.path.as_str()).ok()?;
    let mut face = ptr::null_mut();
    unsafe { (FT_New_Face(library, path.as_ptr(), file.index, &mut face) == 0).then_some(face) }
}

/// Symbols of Nerd Fonts and other private characters. Their size follows no cell grid.
pub fn is_icon(ch: char) -> bool {
    matches!(ch, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'.. | '\u{23fb}'..='\u{23fe}' | '\u{2b58}')
}
/// Powerline separators, which have to touch the cells around them.
fn is_separator(ch: char) -> bool {
    matches!(ch, '\u{e0b0}'..='\u{e0bf}' | '\u{e0d6}' | '\u{e0d7}')
}

#[derive(Clone, Copy, Default)]
pub struct Metrics {
    pub cell_w: i32,
    pub cell_h: i32,
    pub baseline: f32,
}
/// Coverage of a glyph, `left` and `top` relative to the pen on the baseline.
pub struct Raster {
    pub w: i32,
    pub h: i32,
    pub left: i32,
    pub top: i32,
    pub pixels: Vec<u8>,
}
struct Face {
    face: *mut FtFace,
    file: FontFile,
    /// Named by the user, or the main font.
    chosen: bool,
}
pub struct Fonts {
    library: *mut c_void,
    /// The main font comes first.
    faces: Vec<Face>,
    /// All installed fonts, best first. Read when a character is missing for the first time.
    installed: *mut FcFontSet,
    size: u32,
    pub metrics: Metrics,
}
impl Fonts {
    pub fn new(config: &Config) -> Result<Self, String> {
        let mut library = ptr::null_mut();
        // SAFETY: the library is released by Drop, after all faces.
        if unsafe { FT_Init_FreeType(&mut library) } != 0 {
            return Err("FreeType initialization failed".into());
        }
        let mut fonts = Self {
            library,
            faces: Vec::new(),
            installed: ptr::null_mut(),
            size: 0,
            metrics: Metrics::default(),
        };
        if let Some(name) = &config.font {
            let (file, other) = locate(name).ok_or_else(|| format!("cannot find font: {name}"))?;
            if let Some(other) = other {
                eprintln!("kitanitty: font '{name}' is not installed, using '{other}'");
            }
            if !fonts.add(file, true) {
                return Err(format!("cannot load font: {name}"));
            }
        } else {
            let paths: &[&str] = if cfg!(target_os = "macos") {
                &["/System/Library/Fonts/Menlo.ttc"]
            } else {
                &[
                    "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
                    "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf",
                    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
                ]
            };
            let found = paths.iter().any(|path| fonts.add_path(path, true))
                || locate("monospace").is_some_and(|(file, _)| fonts.add(file, true));
            if !found {
                return Err("no monospace font is installed".into());
            }
        }
        for name in &config.font_fallbacks {
            let added = match locate(name) {
                Some((file, None)) => fonts.add(file, true),
                _ => false,
            };
            if !added {
                eprintln!("kitanitty: skipping font-fallback '{name}': not found");
            }
        }
        let paths: &[&str] = if cfg!(target_os = "macos") {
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
        for path in paths {
            fonts.add_path(path, false);
        }
        Ok(fonts)
    }
    fn add_path(&mut self, path: &str, chosen: bool) -> bool {
        let path = path.into();
        self.add(FontFile { path, index: 0 }, chosen)
    }
    fn add(&mut self, file: FontFile, chosen: bool) -> bool {
        // SAFETY: the library is alive. Drop releases the face.
        unsafe {
            let Some(face) = open(self.library, &file) else {
                return false;
            };
            if self.size > 0 && FT_Set_Pixel_Sizes(face, 0, self.size) != 0 {
                FT_Done_Face(face);
                return false;
            }
            self.faces.push(Face { face, file, chosen });
        }
        true
    }
    pub fn set_size(&mut self, size: u32) {
        self.size = size;
        let main = self.faces[0].face;
        // SAFETY: the faces belong to self, and FreeType fills the slot on success.
        unsafe {
            self.faces.retain(|f| {
                let keep = FT_Set_Pixel_Sizes(f.face, 0, size) == 0 || f.face == main;
                if !keep {
                    FT_Done_Face(f.face);
                }
                keep
            });
            let mut cell_w = ((size as f32 * 0.625).round() as i32).max(1);
            if FT_Load_Char(main, '0' as usize, 0) == 0 {
                let adv = ((*(*main).glyph).advance[0] + 32) >> 6;
                if adv > 0 {
                    cell_w = adv as i32;
                }
            }
            let main = &*main;
            let (cell_h, baseline) = if main.units_per_em > 0 {
                let scale = size as f32 / f32::from(main.units_per_em);
                let asc = (f32::from(main.ascender) * scale).ceil();
                let desc = (f32::from(-main.descender) * scale).ceil().max(0.0);
                let h_raw = (f32::from(main.height) * scale).ceil().max(asc + desc);
                let cell_h = (h_raw as i32).max(size as i32).max(1);
                let pad_top = ((cell_h as f32 - (asc + desc)) * 0.5).max(0.0);
                (cell_h, (asc + pad_top).round())
            } else {
                (((size as f32 * 1.25).round() as i32).max(1), size as f32)
            };
            self.metrics = Metrics {
                cell_w,
                cell_h,
                baseline,
            };
        }
    }
    /// The font that shows `ch`: chosen fonts first, then the usual files, then whatever is
    /// installed. Icons come from an installed Nerd Font before other fonts, which use private
    /// characters for unrelated symbols.
    fn face_for(&mut self, ch: char) -> *mut FtFace {
        // SAFETY: the faces belong to self.
        let has = |f: &&Face| unsafe { FT_Get_Char_Index(f.face, ch as usize) != 0 };
        let icon = is_icon(ch);
        if let Some(f) = self.faces.iter().filter(|f| f.chosen || !icon).find(has) {
            return f.face;
        }
        if let Some(face) = self.installed_for(ch, icon) {
            return face;
        }
        let any = self.faces.iter().find(has);
        any.unwrap_or(&self.faces[0]).face
    }
    fn installed_for(&mut self, ch: char, icon: bool) -> Option<*mut FtFace> {
        if self.installed.is_null() {
            self.installed = sort_installed();
        }
        // SAFETY: the set lives until Drop.
        let mut found: Vec<_> = unsafe { patterns(self.installed) }
            .filter(|p| p.has(ch) && p.usable())
            .collect();
        if icon {
            let nerd = |p: &Pattern| p.families().any(|f| f.contains("Nerd Font"));
            // Symbol fonts have just the icons, and no letters.
            found.sort_by_cached_key(|p| (!nerd(p), p.has('M')));
        }
        found.into_iter().find_map(|p| {
            let file = p.file()?;
            let known = self.faces.iter().position(|f| f.file == file);
            let at = known.or_else(|| self.add(file, false).then(|| self.faces.len() - 1))?;
            Some(self.faces[at].face)
        })
    }
    /// Draw `ch`. Icons are kept within `cells` cells, separators fill their cell.
    pub fn raster(&mut self, ch: char, cells: i32) -> Option<Raster> {
        let face = self.face_for(ch);
        // SAFETY: the face belongs to self, and its slot stays valid until the next load.
        unsafe {
            let icon = is_icon(ch);
            let flags = if icon { NO_HINTING } else { RENDER };
            if FT_Load_Char(face, ch as usize, flags | NO_BITMAP) != 0 {
                return None;
            }
            let slot = (*face).glyph;
            if icon {
                if (*slot).format == OUTLINE {
                    self.fit(&(*slot).outline, is_separator(ch), cells);
                }
                if FT_Render_Glyph(slot, 0) != 0 {
                    return None;
                }
            }
            let bitmap = &(*slot).bitmap;
            let (w, h) = (bitmap.width as usize, bitmap.rows as usize);
            if w == 0
                || h == 0
                || bitmap.pixel_mode != 2
                || bitmap.pitch.unsigned_abs() < bitmap.width
            {
                return None;
            }
            let mut pixels = Vec::with_capacity(w * h);
            for row in 0..h as isize {
                let src = bitmap.buffer.offset(row * bitmap.pitch as isize);
                pixels.extend_from_slice(std::slice::from_raw_parts(src, w));
            }
            Some(Raster {
                w: w as i32,
                h: h as i32,
                left: (*slot).bitmap_left,
                top: (*slot).bitmap_top,
                pixels,
            })
        }
    }
    /// Move and scale an icon into its cells.
    ///
    /// # Safety
    /// The outline is the one of a loaded glyph.
    unsafe fn fit(&self, outline: *const FtOutline, fill: bool, cells: i32) {
        let mut b = FtBBox::default();
        // SAFETY: see above.
        unsafe { FT_Outline_Get_CBox(outline, &mut b) };
        let m = self.metrics;
        // One axis, in 1/64 pixels: extent of the icon and of the cells.
        let axis = |min: isize, max: isize, low: f32, high: f32| {
            let size = (max - min).max(1) as f32;
            (min as f32, size, low * 64., (high - low) * 64.)
        };
        let x = axis(b.x_min, b.x_max, 0., (m.cell_w * cells) as f32);
        let y = axis(b.y_min, b.y_max, m.baseline - m.cell_h as f32, m.baseline);
        let shrink = (x.3 / x.1).min(y.3 / y.1).min(1.);
        let place = |(min, size, low, room): (f32, f32, f32, f32)| {
            if fill {
                return (room / size, low - min * room / size);
            }
            let start = min + size * (1. - shrink) / 2.;
            let start = start.clamp(low, low + (room - size * shrink).max(0.));
            (shrink, start - min * shrink)
        };
        let ((sx, dx), (sy, dy)) = (place(x), place(y));
        let matrix = FtMatrix {
            xx: (sx * 65536.) as isize,
            xy: 0,
            yx: 0,
            yy: (sy * 65536.) as isize,
        };
        // SAFETY: see above.
        unsafe {
            FT_Outline_Transform(outline, &matrix);
            FT_Outline_Translate(outline, dx.round() as isize, dy.round() as isize);
        }
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        // SAFETY: self owns all of these, and nothing uses them any more.
        unsafe {
            for f in &self.faces {
                FT_Done_Face(f.face);
            }
            FT_Done_FreeType(self.library);
            if !self.installed.is_null() {
                FcFontSetDestroy(self.installed);
            }
        }
    }
}
fn sort_installed() -> *mut FcFontSet {
    // SAFETY: the pattern is used on this thread only. The caller owns the result, which may be null.
    unsafe {
        let pattern = FcPatternCreate();
        if pattern.is_null() {
            return ptr::null_mut();
        }
        FcPatternAddString(pattern, c"family".as_ptr(), c"monospace".as_ptr());
        // Han characters look different in each language. Without a hint, use Japanese forms.
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
            .into_iter()
            .find_map(|key| std::env::var(key).ok().filter(|v| !v.is_empty()))
            .unwrap_or_default();
        if !["ja", "zh", "ko"].iter().any(|l| locale.starts_with(l)) {
            FcPatternAddString(pattern, c"lang".as_ptr(), c"ja".as_ptr());
        }
        FcConfigSubstitute(ptr::null_mut(), pattern, 0);
        FcDefaultSubstitute(pattern);
        let mut result = 0;
        let set = FcFontSort(ptr::null_mut(), pattern, 0, ptr::null_mut(), &mut result);
        FcPatternDestroy(pattern);
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fonts(font: Option<&str>) -> Fonts {
        let mut fonts = Fonts::new(&Config {
            font: font.map(String::from),
            ..Config::default()
        })
        .unwrap();
        fonts.set_size(16);
        fonts
    }
    /// Left, top, right and bottom edge within the cell.
    fn edges(fonts: &mut Fonts, ch: char, cells: i32) -> [i32; 4] {
        let r = fonts.raster(ch, cells).unwrap();
        let top = fonts.metrics.baseline as i32 - r.top;
        [r.left, top, r.left + r.w, top + r.h]
    }

    #[test]
    fn unknown_fonts_are_reported() {
        // Hyphens belong to the name. The replacement is named, so that the user can be told.
        let (file, other) = locate("No Such-Font 12:style=Bold").unwrap();
        assert!(Path::new(&file.path).is_file() && other.is_some());
        assert_eq!(locate("monospace").unwrap().1, None);
        assert!(same_family(
            "JetBrainsMono Nerd Font",
            "jetbrains mono nerdfont"
        ));
        let config = |font: &str| Config {
            font: Some(font.into()),
            ..Config::default()
        };
        assert!(Fonts::new(&config("/no/such/file.ttf")).is_err());
        assert!(Fonts::new(&config("No Such Font")).is_ok());
    }

    #[test]
    #[ignore = "Requires JetBrainsMono Nerd Font and Symbols Nerd Font"]
    fn nerd_fonts() {
        let name = "JetBrainsMono Nerd Font";
        assert!(list().iter().any(|f| f == name));
        let (medium, other) = locate(&format!("{name}:style=Medium")).unwrap();
        assert!(medium.path.ends_with("-Medium.ttf") && other.is_none());

        // The second font has no icons and borrows them.
        for font in [Some(name), Some("DejaVu Sans Mono"), None] {
            let mut fonts = fonts(font);
            let (w, h) = (fonts.metrics.cell_w, fonts.metrics.cell_h);
            // Branch, folder, Rust, Linux, and a Material Design icon.
            for ch in ['\u{e0a0}', '\u{f07b}', '\u{e7a8}', '\u{f17c}', '\u{f0a7e}'] {
                for cells in [1, 2] {
                    let [left, top, right, bottom] = edges(&mut fonts, ch, cells);
                    let inside = left >= 0 && top >= 0 && right <= w * cells && bottom <= h;
                    assert!(inside, "{font:?} {ch:?} {cells}");
                    assert!(bottom - top > h / 3, "{font:?} {ch:?} {cells}");
                }
            }
            for ch in ['\u{e0b1}', '\u{e0b4}', '\u{e0b6}', '\u{e0bc}'] {
                assert_eq!(edges(&mut fonts, ch, 1), [0, 0, w, h], "{font:?} {ch:?}");
            }
            // Private characters of other fonts must not win over a Nerd Font.
            let face = fonts.face_for('\u{f07b}');
            let file = &fonts.faces.iter().find(|f| f.face == face).unwrap().file;
            assert!(file.path.contains("Nerd"), "{file:?}");
        }
    }
}
