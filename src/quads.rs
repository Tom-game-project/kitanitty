//! Rectangles of the text layers: backgrounds, glyphs and decorations.
//!
//! Each one is a 16-byte `Quad`. They stay in GPU buffers, only changed ones are sent again, and
//! the vertex shader turns every instance into four corners. The shaders are GLSL 1.20, so any
//! driver with OpenGL 2.1 and the instancing extensions will do. Others get the corners from
//! `Quad::vertices` through the fixed pipeline, with the same picture.
use std::{
    ffi::{CStr, c_char, c_int, c_void},
    mem::{offset_of, size_of},
    ptr,
};

/// Positions are quarter pixels, which keeps italics smooth and reaches 8191 pixels.
pub const SUBPIXEL: f32 = 4.;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quad {
    /// Position and size in pixels times SUBPIXEL.
    pub x: i16,
    pub y: i16,
    w: i16,
    h: i16,
    /// Top left corner in the glyph atlas. The size there is the size on screen.
    u: i16,
    v: i16,
    rgb: [u8; 3],
    /// For glyphs, how far the top edge is moved right, in the unit of `x`. Otherwise one of the
    /// constants below.
    kind: u8,
}
const SOLID: u8 = 255;
/// Right- and left-pointing triangles, as in Powerline separators.
pub const TRIANGLE_RIGHT: u8 = 254;
pub const TRIANGLE_LEFT: u8 = 253;
const MAX_SLANT: u8 = 250;

impl Quad {
    #[inline(always)]
    pub fn solid(x: f32, y: f32, w: f32, h: f32, rgb: [u8; 3]) -> Self {
        Self::shape(x, y, w, h, rgb, SOLID)
    }
    #[inline(always)]
    pub fn shape(x: f32, y: f32, w: f32, h: f32, rgb: [u8; 3], kind: u8) -> Self {
        // No round(): it is a libm call on x86-64, and everything is a multiple of half a pixel.
        let to = |v: f32| (v * SUBPIXEL) as i16;
        Self {
            x: to(x),
            y: to(y),
            w: to(w),
            h: to(h),
            u: 0,
            v: 0,
            rgb,
            kind,
        }
    }
    fn glyph(left: i32, top: i32, size: (i32, i32), uv: (i32, i32)) -> Self {
        let (w, h) = (size.0 as f32, size.1 as f32);
        Self {
            u: uv.0 as i16,
            v: uv.1 as i16,
            ..Self::shape(left as f32, top as f32, w, h, [0; 3], 0)
        }
    }
    /// The fields as little-endian words.
    fn words(self) -> [u64; 2] {
        // SAFETY: `Quad` is `repr(C)`, 16 bytes of integers without padding.
        unsafe { std::mem::transmute::<Self, [u64; 2]>(self) }.map(u64::from_le)
    }
    #[inline(always)]
    fn from_words(words: [u64; 2]) -> Self {
        // SAFETY: as above, and every bit pattern is valid.
        unsafe { std::mem::transmute::<[u64; 2], Self>(words.map(u64::to_le)) }
    }
    /// How far italics lean at the top of a glyph of height `h`.
    pub fn slant(h: f32) -> u8 {
        ((h * 0.18 * SUBPIXEL + 0.5) as u8).min(MAX_SLANT)
    }
    /// What the vertex shader does: top left, top right, bottom right, bottom left.
    pub fn vertices(&self) -> [Vertex; 4] {
        let [r, g, b] = self.rgb;
        std::array::from_fn(|i| {
            let (right, bottom) = (matches!(i, 1 | 2), i >= 2);
            let mut x = self.x + if right { self.w } else { 0 };
            let mut y = self.y + if bottom { self.h } else { 0 };
            match self.kind {
                SOLID => {}
                TRIANGLE_RIGHT | TRIANGLE_LEFT => {
                    if right == (self.kind == TRIANGLE_RIGHT) {
                        y = self.y + self.h / 2;
                    }
                }
                slant if !bottom => x += i16::from(slant),
                _ => {}
            }
            let texels = |v: i16| v / SUBPIXEL as i16;
            Vertex {
                x,
                y,
                u: self.u + if right { texels(self.w) } else { 0 },
                v: self.v + if bottom { texels(self.h) } else { 0 },
                rgba: [r, g, b, 255],
            }
        })
    }
}
/// A glyph ready to be placed: a `Quad` relative to the pen position, as two words. They stay in
/// registers, because assembling a quad from its fields in memory stalls on store forwarding.
#[derive(Clone, Copy, Default)]
pub struct Glyph {
    /// Position and size.
    place: u64,
    /// Atlas position, state in place of the color, and the slant for italics.
    look: u64,
}
const BLANK: u64 = 1 << 32;
const VISIBLE: u64 = 2 << 32;
impl Glyph {
    pub const BLANK: Self = Self {
        place: 0,
        look: BLANK,
    };
    pub fn new(left: i32, top: i32, size: (i32, i32), uv: (i32, i32)) -> Self {
        let mut quad = Quad::glyph(left, top, size, uv);
        quad.kind = Quad::slant(size.1 as f32);
        let [place, look] = quad.words();
        Self {
            place,
            look: look | VISIBLE,
        }
    }
    /// False for the default value, which stands for a glyph that was not loaded yet.
    #[inline(always)]
    pub fn known(self) -> bool {
        self.look != 0
    }
    #[inline(always)]
    pub fn visible(self) -> bool {
        self.look & VISIBLE != 0
    }
    /// The quad for a pen at `x`, `y`, in the unit of quads.
    #[inline(always)]
    pub fn at(self, x: i32, y: i32, italic: bool, rgb: u32) -> Quad {
        let x = (self.place as u32).wrapping_add(x as u32) & 0xffff;
        let y = ((self.place >> 16) as u32).wrapping_add(y as u32) << 16;
        let slant = if italic { self.look >> 56 << 56 } else { 0 };
        let place = self.place >> 32 << 32 | u64::from(x | y);
        let look = self.look & 0xffff_ffff | u64::from(rgb) << 32 | slant;
        Quad::from_words([place, look])
    }
}
/// Color as `Glyph::at` takes it.
#[inline(always)]
pub fn pack_rgb([r, g, b]: [u8; 3]) -> u32 {
    u32::from_le_bytes([r, g, b, 0])
}

/// Append without going through the stack: that stalls on store forwarding.
#[inline(always)]
pub fn push(quads: &mut Vec<Quad>, quad: Quad) {
    quads.reserve(1);
    let len = quads.len();
    // SAFETY: the element past `len` is within the capacity and initialized before set_len.
    unsafe {
        quads.as_mut_ptr().add(len).write(quad);
        quads.set_len(len + 1);
    }
}

/// Layers in drawing order.
pub const BACKGROUND: usize = 0;
pub const GLYPHS: usize = 1;
pub const DECORATION: usize = 2;

/// Range of every layer that changed since the last upload.
#[derive(Clone, Copy)]
pub struct Dirty {
    start: [usize; 3],
    end: [usize; 3],
}
impl Default for Dirty {
    fn default() -> Self {
        Self {
            start: [usize::MAX; 3],
            end: [0; 3],
        }
    }
}
impl Dirty {
    pub fn add(&mut self, start: [usize; 3], end: [usize; 3]) {
        for i in 0..3 {
            if start[i] < end[i] {
                self.start[i] = self.start[i].min(start[i]);
                self.end[i] = self.end[i].max(end[i]);
            }
        }
    }
}

macro_rules! gl_functions {
    ($($field:ident: fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Gl { $($field: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }
        impl Gl {
            /// None if the driver lacks any of them. Needs a current context.
            fn load() -> Option<Self> {
                Some(Self { $($field: {
                    let address = load(concat!("gl", stringify!($field)))?;
                    // SAFETY: the driver returned this address for a function of this type.
                    unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(address) }
                },)* })
            }
        }
    };
}
gl_functions! {
    CreateShader: fn(u32) -> u32;
    ShaderSource: fn(u32, c_int, *const *const c_char, *const c_int);
    CompileShader: fn(u32);
    CreateProgram: fn() -> u32;
    AttachShader: fn(u32, u32);
    DeleteShader: fn(u32);
    BindAttribLocation: fn(u32, u32, *const c_char);
    LinkProgram: fn(u32);
    GetProgramiv: fn(u32, u32, *mut c_int);
    DeleteProgram: fn(u32);
    UseProgram: fn(u32);
    GetUniformLocation: fn(u32, *const c_char) -> c_int;
    Uniform2f: fn(c_int, f32, f32);
    GenBuffers: fn(c_int, *mut u32);
    DeleteBuffers: fn(c_int, *const u32);
    BindBuffer: fn(u32, u32);
    BufferData: fn(u32, isize, *const c_void, u32);
    BufferSubData: fn(u32, isize, isize, *const c_void);
    EnableVertexAttribArray: fn(u32);
    DisableVertexAttribArray: fn(u32);
    VertexAttribPointer: fn(u32, c_int, u32, u8, c_int, *const c_void);
    VertexAttribDivisor: fn(u32, u32);
    DrawArraysInstanced: fn(u32, c_int, c_int, c_int);
}
unsafe extern "C" {
    fn SDL_GL_GetProcAddress(name: *const c_char) -> *mut c_void;
    fn SDL_GL_ExtensionSupported(name: *const c_char) -> c_int;
}
unsafe extern "C" {
    fn glGetString(name: u32) -> *const c_char;
    fn glEnableClientState(array: u32);
    fn glDisableClientState(array: u32);
    fn glVertexPointer(size: c_int, ty: u32, stride: c_int, ptr: *const c_void);
    fn glColorPointer(size: c_int, ty: u32, stride: c_int, ptr: *const c_void);
    fn glTexCoordPointer(size: c_int, ty: u32, stride: c_int, ptr: *const c_void);
    fn glDrawArrays(mode: u32, first: c_int, count: c_int);
    fn glMatrixMode(mode: u32);
    fn glLoadIdentity();
    fn glPushMatrix();
    fn glPopMatrix();
    fn glScalef(x: f32, y: f32, z: f32);
}
/// OpenGL 2.1 drivers have instancing under the names of the extensions.
fn load(name: &str) -> Option<*mut c_void> {
    ["", "ARB"].iter().find_map(|suffix| {
        let name = format!("{name}{suffix}\0");
        // SAFETY: name is NUL-terminated.
        let address = unsafe { SDL_GL_GetProcAddress(name.as_ptr().cast()) };
        (!address.is_null()).then_some(address)
    })
}
/// GLX returns an address for any name, so support has to be asked for separately.
fn supported() -> bool {
    // SAFETY: the context is current; GL_VERSION is a static string.
    unsafe {
        let version = glGetString(0x1f02);
        if version.is_null() {
            return false;
        }
        let version = CStr::from_ptr(version).to_string_lossy();
        let number = version.split([' ', '-']).next().unwrap_or_default();
        let mut parts = number.split('.').map(|n| n.parse::<u32>().unwrap_or(0));
        let version = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        version >= (3, 3)
            || version >= (2, 1)
                && [c"GL_ARB_draw_instanced", c"GL_ARB_instanced_arrays"]
                    .iter()
                    .all(|e| SDL_GL_ExtensionSupported(e.as_ptr()) != 0)
    }
}

const VERTEX: &CStr = c"#version 120
attribute vec2 corner;
attribute vec4 rect;
attribute vec2 origin;
attribute vec4 color;
uniform vec2 scale;
varying vec2 texel;
varying vec4 paint;
void main() {
    float kind = floor(color.a * 255.0 + 0.5);
    vec2 at = corner * rect.zw;
    if (kind < 252.0)
        at.x += (1.0 - corner.y) * kind;
    else if (kind == 254.0)
        at.y = mix(at.y, rect.w * 0.5, corner.x);
    else if (kind == 253.0)
        at.y = mix(rect.w * 0.5, at.y, corner.x);
    texel = (origin + corner * rect.zw * 0.25) / 2048.0;
    paint = vec4(color.rgb, kind < 252.0 ? 0.0 : 1.0);
    vec2 p = (rect.xy + at) * scale;
    gl_Position = vec4(p.x - 1.0, 1.0 - p.y, 0.0, 1.0);
}
";
const FRAGMENT: &CStr = c"#version 120
uniform sampler2D atlas;
varying vec2 texel;
varying vec4 paint;
void main() {
    gl_FragColor = vec4(paint.rgb, paint.a > 0.5 ? 1.0 : texture2D(atlas, texel).a);
}
";

const ARRAY_BUFFER: u32 = 0x8892;
const SHORT: u32 = 0x1402;
const UNSIGNED_BYTE: u32 = 0x1401;

/// GPU side of the text layers. Must be dropped while the context is current.
pub struct Instancer {
    gl: Gl,
    program: u32,
    scale: c_int,
    corners: u32,
    buffers: [u32; 3],
    /// Quads that fit into each buffer.
    capacity: [usize; 3],
}
impl Instancer {
    /// None if the driver cannot do it. Needs a current context.
    pub fn new() -> Option<Self> {
        if !supported() {
            return None;
        }
        let gl = Gl::load()?;
        // SAFETY: the context is current, and all pointers are valid for the calls.
        unsafe {
            let program = (gl.CreateProgram)();
            for (kind, source) in [(0x8b31, VERTEX), (0x8b30, FRAGMENT)] {
                let shader = (gl.CreateShader)(kind);
                (gl.ShaderSource)(shader, 1, &source.as_ptr(), ptr::null());
                (gl.CompileShader)(shader);
                (gl.AttachShader)(program, shader);
                (gl.DeleteShader)(shader);
            }
            for (i, name) in [c"corner", c"rect", c"origin", c"color"].iter().enumerate() {
                (gl.BindAttribLocation)(program, i as u32, name.as_ptr());
            }
            (gl.LinkProgram)(program);
            let mut linked = 0;
            (gl.GetProgramiv)(program, 0x8b82, &mut linked);
            if linked == 0 {
                (gl.DeleteProgram)(program);
                return None;
            }
            let scale = (gl.GetUniformLocation)(program, c"scale".as_ptr());
            let mut names = [0; 4];
            (gl.GenBuffers)(4, names.as_mut_ptr());
            let [corners, buffers @ ..] = names;
            let strip = [0f32, 0., 1., 0., 0., 1., 1., 1.];
            (gl.BindBuffer)(ARRAY_BUFFER, corners);
            (gl.BufferData)(ARRAY_BUFFER, 32, strip.as_ptr().cast(), 0x88e4);
            (gl.VertexAttribPointer)(0, 2, 0x1406, 0, 0, ptr::null());
            (gl.BindBuffer)(ARRAY_BUFFER, 0);
            for i in 0..4 {
                (gl.EnableVertexAttribArray)(i);
                (gl.VertexAttribDivisor)(i, u32::from(i > 0));
            }
            Some(Self {
                gl,
                program,
                scale,
                corners,
                buffers,
                capacity: [0; 3],
            })
        }
    }
    /// Bring the buffers in line with `layers`, of which only `dirty` changed.
    pub fn upload(&mut self, layers: [&[Quad]; 3], dirty: Dirty) {
        const SIZE: usize = size_of::<Quad>();
        for (i, quads) in layers.into_iter().enumerate() {
            let (start, end) = (dirty.start[i], dirty.end[i].min(quads.len()));
            if start >= end {
                continue;
            }
            // SAFETY: the ranges lie within `quads` and within the buffer of `capacity` quads.
            unsafe {
                (self.gl.BindBuffer)(ARRAY_BUFFER, self.buffers[i]);
                let grow = quads.len() > self.capacity[i];
                if grow {
                    self.capacity[i] = quads.len().next_power_of_two().max(1024);
                }
                // New storage instead of waiting for the GPU to finish with the old one.
                let all = start == 0 && end == quads.len();
                let (start, end) = if grow || all {
                    let bytes = (self.capacity[i] * SIZE) as isize;
                    (self.gl.BufferData)(ARRAY_BUFFER, bytes, ptr::null(), 0x88e0);
                    (0, quads.len())
                } else {
                    (start, end)
                };
                (self.gl.BufferSubData)(
                    ARRAY_BUFFER,
                    (start * SIZE) as isize,
                    ((end - start) * SIZE) as isize,
                    quads[start..end].as_ptr().cast(),
                );
                (self.gl.BindBuffer)(ARRAY_BUFFER, 0);
            }
        }
    }
    /// Draw a contiguous range of quads of a layer on a window of `size` pixels. Glyphs come from the
    /// texture that is bound.
    pub fn draw(&self, layer: usize, range: std::ops::Range<usize>, size: (c_int, c_int)) {
        const STRIDE: c_int = size_of::<Quad>() as c_int;
        // SAFETY: upload() has put the requested quads into the buffer; offsets are those of `Quad`.
        unsafe {
            (self.gl.UseProgram)(self.program);
            (self.gl.Uniform2f)(
                self.scale,
                2. / (size.0 as f32 * SUBPIXEL),
                2. / (size.1 as f32 * SUBPIXEL),
            );
            (self.gl.BindBuffer)(ARRAY_BUFFER, self.buffers[layer]);
            for (i, n, ty, normalized, offset) in [
                (1, 4, SHORT, 0, offset_of!(Quad, x)),
                (2, 2, SHORT, 0, offset_of!(Quad, u)),
                (3, 4, UNSIGNED_BYTE, 1, offset_of!(Quad, rgb)),
            ] {
                let offset = ptr::without_provenance(range.start * size_of::<Quad>() + offset);
                (self.gl.VertexAttribPointer)(i, n, ty, normalized, STRIDE, offset);
            }
            (self.gl.BindBuffer)(ARRAY_BUFFER, 0);
            (self.gl.DrawArraysInstanced)(5, 0, 4, range.len() as c_int);
            (self.gl.UseProgram)(0);
        }
    }
}
impl Drop for Instancer {
    fn drop(&mut self) {
        // SAFETY: these names belong to this object.
        unsafe {
            // Attribute 0 would otherwise replace the positions of the fixed pipeline.
            for i in 0..4 {
                (self.gl.VertexAttribDivisor)(i, 0);
                (self.gl.DisableVertexAttribArray)(i);
            }
            (self.gl.DeleteBuffers)(3, self.buffers.as_ptr());
            (self.gl.DeleteBuffers)(1, &self.corners);
            (self.gl.DeleteProgram)(self.program);
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Vertex {
    x: i16,
    y: i16,
    u: i16,
    v: i16,
    rgba: [u8; 4],
}
/// Draw quads through the fixed pipeline, textured if GL_TEXTURE_2D is on.
///
/// # Safety
/// Needs a current context, with the modelview matrix selected and no array buffer bound.
pub unsafe fn draw_vertices(verts: &[Vertex], atlas: f32) {
    const STRIDE: c_int = size_of::<Vertex>() as c_int;
    let base = verts.as_ptr().cast::<u8>();
    unsafe {
        for array in [0x8074, 0x8078, 0x8076] {
            glEnableClientState(array);
        }
        // Vertices hold quarter pixels and texels.
        glPushMatrix();
        glScalef(1. / SUBPIXEL, 1. / SUBPIXEL, 1.);
        glMatrixMode(0x1702);
        glLoadIdentity();
        glScalef(1. / atlas, 1. / atlas, 1.);
        glVertexPointer(2, SHORT, STRIDE, base.cast());
        glTexCoordPointer(2, SHORT, STRIDE, base.add(offset_of!(Vertex, u)).cast());
        let color = base.add(offset_of!(Vertex, rgba)).cast();
        glColorPointer(4, UNSIGNED_BYTE, STRIDE, color);
        glDrawArrays(7, 0, verts.len() as c_int);
        glLoadIdentity();
        glMatrixMode(0x1700);
        glPopMatrix();
        for array in [0x8076, 0x8078, 0x8074] {
            glDisableClientState(array);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quads_are_small_and_expand_to_corners() {
        assert_eq!((size_of::<Quad>(), offset_of!(Quad, kind)), (16, 15));
        let corners = |q: Quad| q.vertices().map(|v| (v.x, v.y));
        let rgb = [1, 2, 3];
        let solid = Quad::solid(10., 20., 5.5, 8., rgb);
        assert_eq!(corners(solid), [(40, 80), (62, 80), (62, 112), (40, 112)]);
        let right = Quad::shape(0., 0., 10., 20., rgb, TRIANGLE_RIGHT);
        assert_eq!(corners(right), [(0, 0), (40, 40), (40, 40), (0, 80)]);
        let left = Quad::shape(0., 0., 10., 20., rgb, TRIANGLE_LEFT);
        assert_eq!(corners(left), [(0, 40), (40, 0), (40, 80), (0, 40)]);
        let glyph = Glyph::new(-1, -8, (7, 10), (100, 200)).at(8, 40, true, pack_rgb(rgb));
        assert_eq!(corners(glyph), [(11, 8), (39, 8), (32, 48), (4, 48)]);
        let v = glyph.vertices()[2];
        assert_eq!((v.u, v.v, v.rgba), (107, 210, [1, 2, 3, 255]));
        // The tallest glyphs must not run into the other kinds.
        assert!(Quad::slant(2000.) <= MAX_SLANT);
    }
    #[test]
    fn dirty_ranges_merge() {
        let mut d = Dirty::default();
        d.add([5, 9, 0], [7, 9, 0]);
        d.add([1, 9, 3], [2, 12, 4]);
        assert_eq!((d.start, d.end), ([1, 9, 3], [7, 12, 4]));
    }
}
