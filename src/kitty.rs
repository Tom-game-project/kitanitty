use crate::{
    graphics::*,
    grid::{Color, Grid, Row},
    transfer::{Transfer, decode_base64_pixels},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    collections::{HashMap, VecDeque},
    io::{Cursor, Read, Write},
    sync::Arc,
};

#[cfg(test)]
pub const PLACEHOLDER: char = '\u{10eeee}';
pub const PLACEHOLDER_BYTES: &[u8] = &[0xf4, 0x8e, 0xbb, 0xae];
pub const MAX_VIRTUAL: usize = 1024;

// Kitty graphics protocol Unicode placeholder diacritics (rowcolumn-diacritics.txt).
#[rustfmt::skip]
const DIACRITICS: [char; 297] = [
    '\u{305}', '\u{30d}', '\u{30e}', '\u{310}', '\u{312}', '\u{33d}', '\u{33e}', '\u{33f}', '\u{346}', '\u{34a}',
    '\u{34b}', '\u{34c}', '\u{350}', '\u{351}', '\u{352}', '\u{357}', '\u{35b}', '\u{363}', '\u{364}', '\u{365}',
    '\u{366}', '\u{367}', '\u{368}', '\u{369}', '\u{36a}', '\u{36b}', '\u{36c}', '\u{36d}', '\u{36e}', '\u{36f}',
    '\u{483}', '\u{484}', '\u{485}', '\u{486}', '\u{487}', '\u{592}', '\u{593}', '\u{594}', '\u{595}', '\u{597}',
    '\u{598}', '\u{599}', '\u{59c}', '\u{59d}', '\u{59e}', '\u{59f}', '\u{5a0}', '\u{5a1}', '\u{5a8}', '\u{5a9}',
    '\u{5ab}', '\u{5ac}', '\u{5af}', '\u{5c4}', '\u{610}', '\u{611}', '\u{612}', '\u{613}', '\u{614}', '\u{615}',
    '\u{616}', '\u{617}', '\u{657}', '\u{658}', '\u{659}', '\u{65a}', '\u{65b}', '\u{65d}', '\u{65e}', '\u{6d6}',
    '\u{6d7}', '\u{6d8}', '\u{6d9}', '\u{6da}', '\u{6db}', '\u{6dc}', '\u{6df}', '\u{6e0}', '\u{6e1}', '\u{6e2}',
    '\u{6e4}', '\u{6e7}', '\u{6e8}', '\u{6eb}', '\u{6ec}', '\u{730}', '\u{732}', '\u{733}', '\u{735}', '\u{736}',
    '\u{73a}', '\u{73d}', '\u{73f}', '\u{740}', '\u{741}', '\u{743}', '\u{745}', '\u{747}', '\u{749}', '\u{74a}',
    '\u{7eb}', '\u{7ec}', '\u{7ed}', '\u{7ee}', '\u{7ef}', '\u{7f0}', '\u{7f1}', '\u{7f3}', '\u{816}', '\u{817}',
    '\u{818}', '\u{819}', '\u{81b}', '\u{81c}', '\u{81d}', '\u{81e}', '\u{81f}', '\u{820}', '\u{821}', '\u{822}',
    '\u{823}', '\u{825}', '\u{826}', '\u{827}', '\u{829}', '\u{82a}', '\u{82b}', '\u{82c}', '\u{82d}', '\u{951}',
    '\u{953}', '\u{954}', '\u{f82}', '\u{f83}', '\u{f86}', '\u{f87}', '\u{135d}', '\u{135e}', '\u{135f}', '\u{17dd}',
    '\u{193a}', '\u{1a17}', '\u{1a75}', '\u{1a76}', '\u{1a77}', '\u{1a78}', '\u{1a79}', '\u{1a7a}', '\u{1a7b}', '\u{1a7c}',
    '\u{1b6b}', '\u{1b6d}', '\u{1b6e}', '\u{1b6f}', '\u{1b70}', '\u{1b71}', '\u{1b72}', '\u{1b73}', '\u{1cd0}', '\u{1cd1}',
    '\u{1cd2}', '\u{1cda}', '\u{1cdb}', '\u{1ce0}', '\u{1dc0}', '\u{1dc1}', '\u{1dc3}', '\u{1dc4}', '\u{1dc5}', '\u{1dc6}',
    '\u{1dc7}', '\u{1dc8}', '\u{1dc9}', '\u{1dcb}', '\u{1dcc}', '\u{1dd1}', '\u{1dd2}', '\u{1dd3}', '\u{1dd4}', '\u{1dd5}',
    '\u{1dd6}', '\u{1dd7}', '\u{1dd8}', '\u{1dd9}', '\u{1dda}', '\u{1ddb}', '\u{1ddc}', '\u{1ddd}', '\u{1dde}', '\u{1ddf}',
    '\u{1de0}', '\u{1de1}', '\u{1de2}', '\u{1de3}', '\u{1de4}', '\u{1de5}', '\u{1de6}', '\u{1dfe}', '\u{20d0}', '\u{20d1}',
    '\u{20d4}', '\u{20d5}', '\u{20d6}', '\u{20d7}', '\u{20db}', '\u{20dc}', '\u{20e1}', '\u{20e7}', '\u{20e9}', '\u{20f0}',
    '\u{2cef}', '\u{2cf0}', '\u{2cf1}', '\u{2de0}', '\u{2de1}', '\u{2de2}', '\u{2de3}', '\u{2de4}', '\u{2de5}', '\u{2de6}',
    '\u{2de7}', '\u{2de8}', '\u{2de9}', '\u{2dea}', '\u{2deb}', '\u{2dec}', '\u{2ded}', '\u{2dee}', '\u{2def}', '\u{2df0}',
    '\u{2df1}', '\u{2df2}', '\u{2df3}', '\u{2df4}', '\u{2df5}', '\u{2df6}', '\u{2df7}', '\u{2df8}', '\u{2df9}', '\u{2dfa}',
    '\u{2dfb}', '\u{2dfc}', '\u{2dfd}', '\u{2dfe}', '\u{2dff}', '\u{a66f}', '\u{a67c}', '\u{a67d}', '\u{a6f0}', '\u{a6f1}',
    '\u{a8e0}', '\u{a8e1}', '\u{a8e2}', '\u{a8e3}', '\u{a8e4}', '\u{a8e5}', '\u{a8e6}', '\u{a8e7}', '\u{a8e8}', '\u{a8e9}',
    '\u{a8ea}', '\u{a8eb}', '\u{a8ec}', '\u{a8ed}', '\u{a8ee}', '\u{a8ef}', '\u{a8f0}', '\u{a8f1}', '\u{aab0}', '\u{aab2}',
    '\u{aab3}', '\u{aab7}', '\u{aab8}', '\u{aabe}', '\u{aabf}', '\u{aac1}', '\u{fe20}', '\u{fe21}', '\u{fe22}', '\u{fe23}',
    '\u{fe24}', '\u{fe25}', '\u{fe26}', '\u{10a0f}', '\u{10a38}', '\u{1d185}', '\u{1d186}', '\u{1d187}', '\u{1d188}', '\u{1d189}',
    '\u{1d1aa}', '\u{1d1ab}', '\u{1d1ac}', '\u{1d1ad}', '\u{1d242}', '\u{1d243}', '\u{1d244}',
];

#[cfg(test)]
pub fn diacritic_char(index: usize) -> char {
    DIACRITICS[index]
}

fn diacritic_index(ch: char) -> Option<usize> {
    DIACRITICS.binary_search(&ch).ok()
}

fn color_id(color: Color) -> u32 {
    match color {
        Color::Default => 0,
        Color::Indexed(n) => u32::from(n),
        Color::Rgb(r, g, b) => (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b),
    }
}

#[derive(Clone, Debug)]
struct VirtualPlacement {
    image: Arc<Image>,
    cols: usize,
    rows: usize,
    src: [f32; 4],
    z: i32,
}

#[derive(Default, Debug)]
pub struct Kitty {
    stored: HashMap<u32, Arc<Image>>,
    virtuals: HashMap<(u32, u32), VirtualPlacement>,
    pending: Option<Command>,
    encoded: Vec<u8>,
}
#[derive(Debug, Default)]
struct Command {
    action: u8,
    format: u32,
    id: u32,
    pid: u32,
    z: i32,
    w: usize,
    h: usize,
    x: usize,
    y: usize,
    crop_w: usize,
    crop_h: usize,
    cols: usize,
    rows: usize,
    more: bool,
    quiet: u32,
    delete: u8,
    compressed: bool,
    keep: bool,
    unicode: bool,
    // Value of the `t` key, 0 when absent.
    medium: u8,
    size: usize,
    offset: usize,
}
impl Command {
    /// Uncompressed pixels: (width, height, is RGB).
    fn raw_pixels(&self) -> Option<(usize, usize, bool)> {
        (!self.compressed && matches!(self.format, 0 | 24 | 32)).then_some((
            self.w,
            self.h,
            self.format == 24,
        ))
    }
}
fn crop(image: &Image, c: &Command) -> Option<(usize, usize, [f32; 4])> {
    if c.x >= image.w || c.y >= image.h {
        return None;
    }
    let avail_w = image.w - c.x;
    let avail_h = image.h - c.y;
    let cw = if c.crop_w == 0 {
        avail_w
    } else {
        c.crop_w.min(avail_w)
    };
    let ch = if c.crop_h == 0 {
        avail_h
    } else {
        c.crop_h.min(avail_h)
    };
    if cw == 0 || ch == 0 {
        return None;
    }
    let u0 = c.x as f32 / image.w as f32;
    let v0 = c.y as f32 / image.h as f32;
    let u1 = (c.x + cw) as f32 / image.w as f32;
    let v1 = (c.y + ch) as f32 / image.h as f32;
    Some((cw, ch, [u0, v0, u1, v1]))
}

// Fast PNG IHDR peek for 8-bit RGB (color_type=2) or RGBA (color_type=6).
fn png_fast_ihdr(raw: &[u8]) -> Option<(usize, usize, bool)> {
    if raw.len() < 33 || &raw[0..8] != b"\x89PNG\r\n\x1a\n" || &raw[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(raw[16..20].try_into().ok()?) as usize;
    let h = u32::from_be_bytes(raw[20..24].try_into().ok()?) as usize;
    let bit_depth = raw[24];
    let color_type = raw[25];
    if bit_depth != 8 || !matches!(color_type, 2 | 6) {
        return None;
    }
    let _ = size(w, h)?;
    Some((w, h, color_type == 2))
}

fn png_fast_ihdr_b64(encoded: &[u8]) -> Option<(usize, usize, bool)> {
    if encoded.len() < 44 {
        return None;
    }
    let mut hdr = [0u8; 36];
    let n = STANDARD.decode_slice(&encoded[..44], &mut hdr).ok()?;
    png_fast_ihdr(&hdr[..n])
}

fn decode_png_fast_rgba(raw: &[u8], w: usize, h: usize, rgb: bool) -> Option<Vec<u8>> {
    let channels = if rgb { 3 } else { 4 };
    let expected = w * h * channels;
    let mut d = png::Decoder::new(Cursor::new(raw));
    d.set_transformations(png::Transformations::IDENTITY);
    let mut reader = d.read_info().ok()?;
    if reader.info().width as usize != w || reader.info().height as usize != h {
        return None;
    }
    let buf_size = reader.output_buffer_size()?;
    if buf_size != expected {
        return None;
    }
    if !rgb {
        let mut out = take_buffer_dirty(buf_size);
        let info = reader.next_frame(&mut out).ok()?;
        out.truncate(info.buffer_size());
        if out.len() != expected || info.color_type.samples() != channels {
            return_buffer(out);
            return None;
        }
        return Some(out);
    }
    let mut packed = take_buffer_dirty(expected);
    let ok = reader
        .next_frame(&mut packed)
        .is_ok_and(|info| info.buffer_size() == expected && info.color_type.samples() == 3);
    let rgba = ok.then(|| expand(&packed));
    return_buffer(packed);
    rgba
}

fn expand(rgb: &[u8]) -> Vec<u8> {
    let mut rgba = take_buffer_dirty(rgb.len() / 3 * 4);
    expand_rgb(rgb, &mut rgba);
    rgba
}

fn decode_b64_to_buf(encoded: &[u8]) -> Option<Vec<u8>> {
    let cap = encoded.len() / 4 * 3 + 4;
    let mut raw = take_buffer_dirty(cap);
    raw.clear();
    if STANDARD.decode_vec(encoded, &mut raw).is_err() {
        return_buffer(raw);
        return None;
    }
    Some(raw)
}

fn decode_sync(c: &Command, encoded: &[u8]) -> Option<Arc<Image>> {
    if let Some((w, h, rgb)) = c.raw_pixels()
        && w * h >= EXPAND_PIXELS
    {
        let (px, opaque) = decode_base64_pixels(encoded, w, h, rgb)?;
        return Image::new_rgba(w, h, px, opaque);
    }
    decode_bytes(c, decode_b64_to_buf(encoded)?)
}

/// From this size on, RGB is expanded here instead of on the window thread during upload.
const EXPAND_PIXELS: usize = 16 << 10;

fn load_transfer(c: &Command, encoded: &[u8]) -> Option<Arc<Image>> {
    let name = STANDARD.decode(encoded).ok()?;
    let source = Transfer::open(c.medium, &name, c.offset, c.size)?;
    if let Some((w, h, rgb)) = c.raw_pixels() {
        let (px, opaque) = source.read_pixels(w, h, rgb)?;
        return Image::new_rgba(w, h, px, opaque);
    }
    decode_bytes(c, source.read_all()?)
}

fn decode_bytes(c: &Command, mut raw: Vec<u8>) -> Option<Arc<Image>> {
    if c.compressed {
        let hint = match c.format {
            24 => c.w.saturating_mul(c.h).saturating_mul(3),
            0 | 32 => c.w.saturating_mul(c.h).saturating_mul(4),
            _ => raw.len().saturating_mul(3),
        }
        .min(LIMIT);
        let mut dst = take_buffer_dirty(hint);
        dst.clear();
        let ok = flate2::read::ZlibDecoder::new(&raw[..])
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut dst)
            .is_ok();
        return_buffer(raw);
        if !ok || dst.len() > LIMIT {
            return_buffer(dst);
            return None;
        }
        raw = dst;
    }
    let (mut w, mut h) = (c.w, c.h);
    let channels = match c.format {
        100 => {
            let mut d = png::Decoder::new(Cursor::new(raw.as_slice()));
            if png_fast_ihdr(&raw).is_some() {
                d.set_transformations(png::Transformations::IDENTITY);
            } else {
                d.set_transformations(png::Transformations::normalize_to_color8());
            }
            let mut reader = d.read_info().ok()?;
            w = reader.info().width as usize;
            h = reader.info().height as usize;
            let len = size(w, h)?;
            let buf_size = reader.output_buffer_size()?.min(len);
            let mut out = take_buffer_dirty(buf_size);
            let info = reader.next_frame(&mut out).ok()?;
            out.truncate(info.buffer_size());
            return_buffer(raw);
            raw = out;
            info.color_type.samples()
        }
        24 => 3,
        0 | 32 => 4,
        _ => {
            return_buffer(raw);
            return None;
        }
    };
    let len = size(w, h)?;
    if raw.len() != len / 4 * channels {
        return_buffer(raw);
        return None;
    }
    if channels == 3 && w * h >= EXPAND_PIXELS {
        let rgba = expand(&raw);
        return_buffer(raw);
        return Image::new_rgba(w, h, rgba, true);
    }
    if matches!(channels, 3 | 4) {
        return Image::new(w, h, raw);
    }
    let mut rgba = take_buffer_dirty(len);
    rgba.clear();
    for p in raw.chunks_exact(channels) {
        rgba.extend_from_slice(&match *p {
            [g] => [g, g, g, 255],
            [g, a] => [g, g, g, a],
            _ => {
                return_buffer(raw);
                return_buffer(rgba);
                return None;
            }
        });
    }
    return_buffer(raw);
    Image::new(w, h, rgba)
}
/// The base64 payload as a buffer of its own, for a background job.
fn take_payload(owned: Option<&mut Vec<u8>>, inline: &[u8]) -> Vec<u8> {
    if let Some(buf) = owned {
        return std::mem::take(buf);
    }
    let mut copy = take_buffer_dirty(inline.len());
    copy.copy_from_slice(inline);
    copy
}
impl Kitty {
    pub fn receiving(&self) -> bool {
        self.pending.is_some()
    }
    pub fn virtual_count(&self) -> usize {
        self.virtuals.len()
    }
    pub fn handle(&mut self, g: &mut Grid, data: &[u8], reply: &mut Vec<u8>) -> Option<()> {
        let mut pieces = data.strip_prefix(b"G")?.splitn(2, |&b| b == b';');
        let header = std::str::from_utf8(pieces.next()?).ok()?;
        let body = pieces.next().unwrap_or_default();
        let mut buf = std::mem::take(&mut self.encoded);
        let was_pending = self.pending.is_some();
        let mut c = self.pending.take().unwrap_or_default();
        if !was_pending || header.contains("a=") {
            c = Command::default();
            buf.clear();
        }
        c.more = false;
        for part in header.split(',').filter(|s| !s.is_empty()) {
            let Some((k, v)) = part.split_once('=') else {
                return_buffer(buf);
                return None;
            };
            let n = || v.parse::<u32>().ok();
            match k {
                "a" => c.action = *v.as_bytes().first()?,
                "d" => c.delete = *v.as_bytes().first()?,
                "t" => c.medium = *v.as_bytes().first()?,
                "S" => c.size = n()? as usize,
                "O" => c.offset = n()? as usize,
                "o" => c.compressed = v == "z",
                "m" => c.more = v == "1",
                "C" => c.keep = v == "1",
                "U" => c.unicode = v == "1",
                "f" => c.format = n()?,
                "q" => c.quiet = n()?,
                "i" => c.id = n()?,
                "z" => c.z = v.parse().ok()?,
                "p" => c.pid = n()?,
                "s" => c.w = n()? as usize,
                "v" => c.h = n()? as usize,
                "x" => c.x = n()? as usize,
                "y" => c.y = n()? as usize,
                "w" => c.crop_w = n()? as usize,
                "h" => c.crop_h = n()? as usize,
                "c" => c.cols = n()?.min(65535) as usize,
                "r" => c.rows = n()?.min(65535) as usize,
                _ => {}
            }
        }
        if buf.len() + body.len() > LIMIT * 4 / 3 + 4 {
            return_buffer(buf);
            return None;
        }
        if c.more {
            if buf.is_empty() && buf.capacity() < 128 << 10 {
                // Pre-size from the buffer pool to avoid repeated reallocs on chunked frames.
                let expected = c
                    .raw_pixels()
                    .and_then(|(w, h, rgb)| Some(size(w, h)? / 3 * if rgb { 3 } else { 4 } + 4));
                let mut pooled = take_buffer_dirty(expected.unwrap_or(0).max(256 << 10));
                pooled.clear();
                buf = pooled;
            }
            buf.extend_from_slice(body);
            self.pending = Some(c);
            self.encoded = buf;
            return Some(());
        }
        let ok = if buf.is_empty() {
            self.apply(g, &c, None, body).is_some()
        } else {
            buf.extend_from_slice(body);
            let res = self.apply(g, &c, Some(&mut buf), &[]).is_some();
            if buf.capacity() <= 2 << 20 {
                buf.clear();
                self.encoded = buf;
            } else {
                return_buffer(buf);
            }
            res
        };
        if c.id != 0 && c.action != b'd' && (c.quiet == 0 || (!ok && c.quiet == 1)) {
            let _ = write!(
                reply,
                "\x1b_Gi={};{}\x1b\\",
                c.id,
                if ok { "OK" } else { "EINVAL:invalid image" }
            );
        }
        Some(())
    }
    fn apply(
        &mut self,
        g: &mut Grid,
        c: &Command,
        owned: Option<&mut Vec<u8>>,
        inline: &[u8],
    ) -> Option<()> {
        if c.action == b'd' {
            match c.delete {
                0 | b'a' | b'A' => {
                    g.remove_images(|p| p.id != 0);
                    self.virtuals.clear();
                    if c.delete == b'A' {
                        self.stored.clear()
                    }
                }
                b'i' | b'I' => {
                    g.remove_images(|p| p.id == c.id && (c.pid == 0 || p.pid == c.pid));
                    self.virtuals
                        .retain(|&(id, pid), _| id != c.id || (c.pid != 0 && pid != c.pid));
                    if c.delete == b'I'
                        && !g.images.iter().any(|p| p.id == c.id && p.removed.is_none())
                        && !self.virtuals.keys().any(|&(id, _)| id == c.id)
                    {
                        self.stored.remove(&c.id);
                    }
                }
                _ => {}
            }
            return Some(());
        }
        let image = match c.action {
            b'p' => self.stored.get(&c.id)?.clone(),
            0 | b't' | b'T' | b'q' => {
                let slice = owned.as_deref().map_or(inline, Vec::as_slice);
                // Offload base64 + PNG/zlib + RGBA expansion for quiet frames across worker threads.
                let background = c.quiet == 2 && c.action != b'q' && slice.len() >= 1024;
                let png = if background && !c.compressed && c.format == 100 {
                    png_fast_ihdr_b64(slice)
                } else {
                    None
                };
                let sized = (c.w, c.h, c.format == 24);
                let im = if !matches!(c.medium, 0 | b'd') {
                    load_transfer(c, slice)?
                } else if let Some((w, h, rgb)) = png {
                    let b64 = take_payload(owned, inline);
                    Image::new_async(w, h, false, rgb, move || {
                        let raw = decode_b64_to_buf(&b64);
                        return_buffer(b64);
                        let raw = raw?;
                        let res = decode_png_fast_rgba(&raw, w, h, rgb);
                        return_buffer(raw);
                        res.map(|px| {
                            let opaque = rgb || all_opaque(&px);
                            (px, opaque)
                        })
                    })?
                } else if background && matches!(c.format, 0 | 24 | 32) && size(c.w, c.h).is_some()
                {
                    let (w, h, rgb) = sized;
                    let compressed = c.compressed;
                    let b64 = take_payload(owned, inline);
                    Image::new_async(w, h, false, rgb, move || {
                        if !compressed {
                            let px = decode_base64_pixels(&b64, w, h, rgb);
                            return_buffer(b64);
                            return px;
                        }
                        let raw = decode_b64_to_buf(&b64);
                        return_buffer(b64);
                        let raw = raw?;
                        let expected = w * h * if rgb { 3 } else { 4 };
                        let mut out = take_buffer_dirty(expected);
                        let mut z = flate2::read::ZlibDecoder::new(&raw[..]);
                        // Exactly the expected length, followed by the end of the stream.
                        let ok =
                            z.read_exact(&mut out).is_ok() && matches!(z.read(&mut [0u8]), Ok(0));
                        return_buffer(raw);
                        if !ok {
                            return_buffer(out);
                            return None;
                        }
                        if !rgb {
                            let opaque = all_opaque(&out);
                            return Some((out, opaque));
                        }
                        let rgba = expand(&out);
                        return_buffer(out);
                        Some((rgba, true))
                    })?
                } else {
                    decode_sync(c, slice)?
                };
                if c.action == b'q' {
                    return Some(());
                }
                if c.id != 0 {
                    self.stored.remove(&c.id);
                    self.virtuals.retain(|&(id, _), _| id != c.id);
                    // Sending an ID again replaces the image together with its placements.
                    g.remove_images(|p| p.id == c.id);
                    if self.stored.len() >= 4096
                        || self.stored.values().map(|i| i.byte_len()).sum::<usize>() + im.byte_len()
                            > LIMIT * 2
                    {
                        return None;
                    }
                    self.stored.insert(c.id, im.clone());
                }
                if !matches!(c.action, b'T') {
                    return Some(());
                }
                im
            }
            _ => return None,
        };
        let Some((cw, ch, src)) = crop(&image, c) else {
            if c.unicode && c.id != 0 {
                self.virtuals.remove(&(c.id, c.pid));
            }
            return Some(());
        };
        let cw_cell = g.cell_w.max(1);
        let ch_cell = g.cell_h.max(1);
        if c.unicode {
            if c.id == 0 {
                return None;
            }
            let (cols, rows) = match (c.cols, c.rows) {
                (0, 0) => (cw.div_ceil(cw_cell).max(1), ch.div_ceil(ch_cell).max(1)),
                (cols, 0) => (cols, (cols * cw_cell * ch).div_ceil(cw * ch_cell).max(1)),
                (0, rows) => ((rows * ch_cell * cw).div_ceil(ch * cw_cell).max(1), rows),
                (cols, rows) => (cols, rows),
            };
            let key = (c.id, c.pid);
            if !self.virtuals.contains_key(&key) && self.virtuals.len() >= MAX_VIRTUAL {
                return None;
            }
            self.virtuals.insert(
                key,
                VirtualPlacement {
                    image,
                    cols,
                    rows,
                    src,
                    z: c.z,
                },
            );
            return Some(());
        }
        let (w, h) = match (c.cols, c.rows) {
            (0, 0) => (cw, ch),
            (cols, 0) => (cols * cw_cell, (cols * cw_cell * ch).div_ceil(cw).max(1)),
            (0, rows) => ((rows * ch_cell * cw).div_ceil(ch).max(1), rows * ch_cell),
            (cols, rows) => (cols * cw_cell, rows * ch_cell),
        };
        g.place(Placement {
            image,
            x: g.cursor_x as i32,
            y: g.cursor_y as i32,
            w,
            h,
            src,
            id: if c.id == 0 { ANONYMOUS } else { c.id },
            pid: c.pid,
            z: c.z,
            removed: None,
        });
        if !c.keep {
            for _ in 1..h.div_ceil(ch_cell).min(g.rows + 1) {
                g.linefeed()
            }
            g.cursor_x = (g.cursor_x + w.div_ceil(cw_cell)).min(g.cols - 1);
        }
        Some(())
    }
    fn lookup_virtual(&self, id: u32, pid: u32) -> Option<(u32, &VirtualPlacement)> {
        if pid != 0 {
            return self.virtuals.get(&(id, pid)).map(|vp| (pid, vp));
        }
        if let Some(vp) = self.virtuals.get(&(id, 0)) {
            return Some((0, vp));
        }
        self.virtuals
            .iter()
            .filter(|&(&(vid, _), _)| vid == id)
            .min_by_key(|&(&(_, vpid), _)| vpid)
            .map(|(&(_, vpid), vp)| (vpid, vp))
    }
    pub fn resolve_virtual(
        &self,
        cells: &VecDeque<Row>,
        cell_w: usize,
        cell_h: usize,
        out: &mut Vec<Placement>,
    ) {
        if self.virtuals.is_empty() {
            return;
        }
        let cw_cell = cell_w.max(1);
        let ch_cell = cell_h.max(1);
        struct Run<'a> {
            id: u32,
            pid: u32,
            x: usize,
            y: usize,
            cols: usize,
            rows: usize,
            col0: usize,
            row0: usize,
            vp: &'a VirtualPlacement,
        }
        let emit = |r: Run<'_>, out: &mut Vec<Placement>| {
            let [vu0, vv0, vu1, vv1] = r.vp.src;
            let u0 = vu0 + (vu1 - vu0) * (r.col0 as f32 / r.vp.cols as f32);
            let u1 = vu0 + (vu1 - vu0) * ((r.col0 + r.cols) as f32 / r.vp.cols as f32);
            let v0 = vv0 + (vv1 - vv0) * (r.row0 as f32 / r.vp.rows as f32);
            let v1 = vv0 + (vv1 - vv0) * ((r.row0 + r.rows) as f32 / r.vp.rows as f32);
            out.push(Placement {
                image: r.vp.image.clone(),
                x: r.x as i32,
                y: r.y as i32,
                w: r.cols * cw_cell,
                h: r.rows * ch_cell,
                src: [u0, v0, u1, v1],
                id: r.id,
                pid: r.pid,
                z: r.vp.z,
                removed: None,
            });
        };
        let mut active: Vec<Run<'_>> = Vec::new();
        let mut row_runs: Vec<Run<'_>> = Vec::new();
        for (y, line) in cells.iter().enumerate() {
            row_runs.clear();
            let mut prev: Option<(u32, u32, usize, usize, u8)> = None;
            for (x, cell) in line.iter().enumerate() {
                let bytes = cell.text.as_bytes();
                if bytes.len() < 4
                    || &bytes[..4] != PLACEHOLDER_BYTES
                    || cell.style.fg == Color::Default
                {
                    prev = None;
                    continue;
                }
                let low_id = color_id(cell.style.fg);
                let pid_raw = color_id(cell.style.ul);
                // Fast path: bare placeholder inheriting row, col+1, msb from left neighbor.
                if bytes.len() == 4
                    && let Some((pl, pp, pr, pc, pm)) = prev
                    && pl == low_id
                    && pp == pid_raw
                {
                    let col = pc + 1;
                    prev = Some((low_id, pid_raw, pr, col, pm));
                    if let Some(last) = row_runs.last_mut()
                        && last.row0 == pr
                        && last.x + last.cols == x
                        && last.col0 + last.cols == col
                        && col < last.vp.cols
                    {
                        last.cols += 1;
                        continue;
                    }
                    let id = low_id | (u32::from(pm) << 24);
                    if id != 0
                        && let Some((pid, vp)) = self.lookup_virtual(id, pid_raw)
                        && pr < vp.rows
                        && col < vp.cols
                    {
                        row_runs.push(Run {
                            id,
                            pid,
                            x,
                            y,
                            cols: 1,
                            rows: 1,
                            col0: col,
                            row0: pr,
                            vp,
                        });
                    }
                    continue;
                }
                let mut chars = cell.text[4..].chars();
                let mut diacs = [None; 3];
                let mut valid = true;
                for slot in &mut diacs {
                    let Some(ch) = chars.next() else {
                        break;
                    };
                    if let Some(idx) = diacritic_index(ch) {
                        *slot = Some(idx);
                    } else {
                        valid = false;
                        break;
                    }
                }
                if !valid || chars.next().is_some() {
                    prev = None;
                    continue;
                }
                let (row, col, msb) = match diacs {
                    [Some(r), Some(c), m] => {
                        let Some(m) = m.unwrap_or(0).try_into().ok() else {
                            prev = None;
                            continue;
                        };
                        (r, c, m)
                    }
                    [Some(r), None, None] => {
                        if let Some((pl, pp, pr, pc, pm)) = prev
                            && pl == low_id
                            && pp == pid_raw
                            && pr == r
                        {
                            (r, pc + 1, pm)
                        } else {
                            (r, 0, 0)
                        }
                    }
                    [None, None, None] => {
                        if let Some((pl, pp, pr, pc, pm)) = prev
                            && pl == low_id
                            && pp == pid_raw
                        {
                            (pr, pc + 1, pm)
                        } else {
                            (0, 0, 0)
                        }
                    }
                    _ => {
                        prev = None;
                        continue;
                    }
                };
                prev = Some((low_id, pid_raw, row, col, msb));
                let id = low_id | (u32::from(msb) << 24);
                if id == 0 {
                    continue;
                }
                let Some((pid, vp)) = self.lookup_virtual(id, pid_raw) else {
                    continue;
                };
                if row >= vp.rows || col >= vp.cols {
                    continue;
                }
                if let Some(last) = row_runs.last_mut()
                    && last.id == id
                    && last.pid == pid
                    && last.row0 == row
                    && last.x + last.cols == x
                    && last.col0 + last.cols == col
                {
                    last.cols += 1;
                } else {
                    row_runs.push(Run {
                        id,
                        pid,
                        x,
                        y,
                        cols: 1,
                        rows: 1,
                        col0: col,
                        row0: row,
                        vp,
                    });
                }
            }
            let mut next_active = Vec::with_capacity(row_runs.len());
            for run in row_runs.drain(..) {
                if let Some(pos) = active.iter().position(|a| {
                    a.id == run.id
                        && a.pid == run.pid
                        && a.x == run.x
                        && a.cols == run.cols
                        && a.col0 == run.col0
                        && a.row0 + a.rows == run.row0
                        && a.y + a.rows == run.y
                }) {
                    let mut merged = active.swap_remove(pos);
                    merged.rows += 1;
                    next_active.push(merged);
                } else {
                    next_active.push(run);
                }
            }
            for done in active.drain(..) {
                emit(done, out);
            }
            active = next_active;
        }
        for done in active {
            emit(done, out);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::Terminal;

    fn frame(keys: &str, raw: &[u8]) -> Vec<u8> {
        crate::render::perf::kitty_chunks(&format!("a=T,C=1,{keys}"), raw)
    }

    /// Video streams must not leave hidden frames behind, whatever IDs they use.
    #[test]
    fn repeated_frames_do_not_accumulate() {
        let rgb = vec![9u8; 200 * 100 * 3];
        let rgba = [7, 7, 7, 255].repeat(200 * 100);
        for (keys, raw) in [
            ("f=24", &rgb),
            ("f=24,i=5", &rgb),
            ("f=24,i=5,p=1", &rgb),
            ("f=24,q=2", &rgb),
            ("f=24,q=2,i=5", &rgb),
            ("f=32", &rgba),
            ("f=32,q=2,i=5", &rgba),
        ] {
            let mut t = Terminal::new(40, 20, 0);
            for _ in 0..50 {
                t.feed(b"\x1b[H", &mut vec![]);
                t.feed(&frame(&format!("s=200,v=100,{keys}"), raw), &mut vec![]);
                assert!(t.grid.images.last().unwrap().image.pixels().is_some());
            }
            // An undecoded RGBA frame may keep its predecessor for one more frame.
            assert!(t.grid.images.len() <= 2, "{keys}: {}", t.grid.images.len());
        }
        // Transparent or uncovered anonymous images stay visible.
        let mut t = Terminal::new(40, 20, 0);
        for _ in 0..3 {
            t.feed(b"\x1b[H", &mut vec![]);
            t.feed(&frame("s=1,v=1,f=32", &[1, 2, 3, 4]), &mut vec![]);
        }
        assert_eq!(t.grid.images.len(), 3);
        t.feed(b"\x1b[3;3H", &mut vec![]);
        t.feed(&frame("s=200,v=100,f=24", &rgb), &mut vec![]);
        assert_eq!(t.grid.images.len(), 4);
    }

    #[test]
    fn large_raw_images_match_for_every_path() {
        let (w, h) = (331usize, 97usize);
        for (format, channels) in [(24, 3), (32, 4)] {
            let raw: Vec<u8> = (0..w * h * channels)
                .map(|i| ((i * 31) >> 3) as u8)
                .collect();
            let expected: Vec<u8> = raw
                .chunks(channels)
                .flat_map(|p| [p[0], p[1], p[2], *p.get(3).unwrap_or(&255)])
                .collect();
            for quiet in ["", ",q=2"] {
                let mut t = Terminal::new(40, 20, 0);
                let mut r = vec![];
                let keys = format!("s={w},v={h},i=1,f={format}{quiet}");
                t.feed(&frame(&keys, &raw), &mut r);
                assert_eq!(r.is_empty(), !quiet.is_empty());
                assert!(t.grid.images[0].image.pixels().unwrap() == expected);
                // Wrong length: rejected, or decoded to nothing in the background.
                t.feed(&frame(&keys, &raw[3..]), &mut r);
                assert_eq!(
                    String::from_utf8_lossy(&r).contains("EINVAL"),
                    quiet.is_empty()
                );
            }
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn shared_memory_transfer() {
        let (w, h) = (300usize, 200usize);
        let rgb: Vec<u8> = (0..w * h * 3).map(|i| (i / 7) as u8).collect();
        let name = format!("/kt-shm-{}", std::process::id());
        let object = std::path::PathBuf::from(format!("/dev/shm{name}"));
        let send = |t: &mut Terminal, keys: &str, data: &[u8]| {
            std::fs::write(&object, data).unwrap();
            let mut r = vec![];
            let seq = format!("\x1b_G{keys},t=s;{}\x1b\\", STANDARD.encode(&name));
            // A 1080p frame needs about 8 MiB through the PTY; this needs a few dozen bytes.
            assert!(seq.len() < 100);
            t.feed(seq.as_bytes(), &mut r);
            assert!(!object.exists(), "the terminal must unlink the object");
            String::from_utf8(r).unwrap()
        };
        let mut t = Terminal::new(40, 20, 0);
        // Support probe as sent by clients.
        assert_eq!(
            send(&mut t, "a=q,i=3,s=1,v=1,f=24", &[1, 2, 3]),
            "\x1b_Gi=3;OK\x1b\\"
        );
        // Objects are often larger than the image, because their size is page aligned.
        let mut padded = rgb.clone();
        padded.resize(w * h * 3 + 4096, 0);
        let keys = format!("a=T,i=4,s={w},v={h},f=24,C=1");
        assert!(send(&mut t, &keys, &padded).contains(";OK"));
        let px = t.grid.images[0].image.pixels().unwrap();
        assert!(
            px.chunks(4)
                .zip(rgb.chunks(3))
                .all(|(a, b)| a[..3] == *b && a[3] == 255)
        );
        // Too short, and compressed.
        assert!(send(&mut t, &keys, &rgb[1..]).contains("EINVAL"));
        let mut z = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::fast());
        z.write_all(&rgb).unwrap();
        let z = z.finish().unwrap();
        let sized = format!("{keys},o=z,S={}", z.len());
        padded = z;
        padded.resize(padded.len() + 999, 0);
        assert!(send(&mut t, &sized, &padded).contains(";OK"));
        assert_eq!(t.grid.images.len(), 1);
    }

    #[test]
    fn buffer_pool_is_bounded() {
        for i in 0..40 {
            return_buffer(vec![0; (8 << 20) + (i << 20)]);
        }
        assert!(crate::graphics::pooled_bytes() <= POOL_MAX_BYTES);
    }
    #[test]
    fn chunks_place_delete() {
        let mut t = Terminal::new(10, 4, 0);
        let mut r = vec![];
        for b in b"\x1b_Ga=t,i=3,f=24,s=2,v=1,m=1,q=2;/wAA\x1b\\\x1b_Gm=0;AP8A\x1b\\\x1b_Ga=p,i=3,p=1,C=1,q=2\x1b\\"{t.feed(&[*b],&mut r)}
        assert!(r.is_empty());
        assert_eq!(
            t.grid.images[0].image.pixels().unwrap(),
            [255, 0, 0, 0, 255, 0]
        );
        t.feed(b"\x1b_Ga=d,d=I,i=3\x1b\\", &mut r);
        assert!(t.grid.images.is_empty());
        assert!(t.grid.kitty.stored.is_empty());
    }
    #[test]
    fn rgba_query() {
        let mut t = Terminal::new(5, 5, 0);
        let mut r = vec![];
        t.feed(b"\x1b_Ga=q,i=5,s=1,v=1;AQIDBA==\x1b\\", &mut r);
        assert_eq!(r, b"\x1b_Gi=5;OK\x1b\\");
        assert!(t.grid.images.is_empty());
    }

    #[test]
    fn png_tile_replacement_and_alternate_screen() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let mut png = vec![];
        {
            let mut enc = png::Encoder::new(&mut png, 2, 1);
            enc.set_color(png::ColorType::Rgb);
            enc.write_header()
                .unwrap()
                .write_image_data(&[1, 2, 3, 4, 5, 6])
                .unwrap();
        }
        let mut t = Terminal::new(8, 4, 0);
        let mut r = vec![];
        t.feed(b"\x1b[?1049h\x1b[?2026h", &mut r);
        for id in [1, 2] {
            let seq = format!(
                "\x1b_Ga=t,t=d,f=100,i={id},q=2,m=0;{}\x1b\\\x1b7\x1b[2;3H\x1b_Ga=p,i={id},p=1,C=1,q=2\x1b\\\x1b8",
                STANDARD.encode(&png)
            );
            t.feed(seq.as_bytes(), &mut r);
        }
        assert!(t.synchronized);
        assert_eq!(t.grid.images.len(), 2);
        t.feed(b"\x1b_Ga=d,d=I,i=1,q=2\x1b\\\x1b[?2026l", &mut r);
        assert!(!t.synchronized);
        t.grid.settle_removed(std::time::Instant::now());
        assert_eq!(t.grid.images.len(), 1);
        let p = &t.grid.images[0];
        assert_eq!((p.x, p.y, p.id), (2, 1, 2));
        assert_eq!(p.image.pixels().unwrap(), [1, 2, 3, 4, 5, 6]);
        t.feed(b"\x1b[?1049l", &mut r);
        assert!(r.is_empty() && t.grid.images.is_empty() && t.grid.kitty.stored.is_empty());
    }

    #[test]
    fn diacritics_are_zero_width_and_placeholder_is_single_width() {
        use unicode_width::UnicodeWidthChar;
        assert_eq!(UnicodeWidthChar::width(PLACEHOLDER), Some(1));
        for ch in DIACRITICS {
            assert_eq!(
                UnicodeWidthChar::width(ch).unwrap_or(0),
                0,
                "U+{:04X} must be zero width",
                ch as u32
            );
        }
    }

    #[test]
    fn crop_source_rect_clamping_and_empty() {
        let mut t = Terminal::new(10, 4, 0);
        let mut r = vec![];
        // 2x1 RGB: red (255,0,0), green (0,255,0)
        t.feed(
            b"\x1b_Ga=T,f=24,i=10,s=2,v=1,x=1,y=0,w=1,h=1,c=1,r=1,C=1,q=2;/wAAAP8A\x1b\\",
            &mut r,
        );
        assert_eq!(t.grid.images.len(), 1);
        assert_eq!(t.grid.images[0].src, [0.5, 0.0, 1.0, 1.0]);
        // Clamped width past image edge.
        t.feed(
            b"\x1b_Ga=p,i=10,p=2,x=1,y=0,w=99,h=99,c=1,r=1,C=1,q=2\x1b\\",
            &mut r,
        );
        assert_eq!(t.grid.images.len(), 2);
        assert_eq!(t.grid.images[1].src, [0.5, 0.0, 1.0, 1.0]);
        // Out of bounds produces empty region (no placement added).
        t.feed(
            b"\x1b_Ga=p,i=10,p=3,x=2,y=0,w=1,h=1,c=1,r=1,C=1,q=2\x1b\\",
            &mut r,
        );
        assert_eq!(t.grid.images.len(), 2);
    }

    #[test]
    fn virtual_placement_lifecycle_and_limit() {
        let mut t = Terminal::new(10, 4, 0);
        let mut r = vec![];
        t.feed(b"\x1b[2;3H", &mut r);
        t.feed(
            b"\x1b_Ga=t,f=24,i=7,s=2,v=1,q=2;/wAAAP8A\x1b\\\x1b_Ga=p,U=1,i=7,p=1,c=2,r=1,q=2\x1b\\",
            &mut r,
        );
        // Virtual placement does not touch direct placements or cursor.
        assert!(t.grid.images.is_empty());
        assert_eq!((t.grid.cursor_x, t.grid.cursor_y), (2, 1));
        assert_eq!(t.grid.kitty.virtual_count(), 1);
        t.feed(b"\x1b_Ga=p,U=1,i=7,p=2,c=1,r=1,q=2\x1b\\", &mut r);
        assert_eq!(t.grid.kitty.virtual_count(), 2);
        // Deleting one placement keeps the other and the stored image.
        t.feed(b"\x1b_Ga=d,d=I,i=7,p=1,q=2\x1b\\", &mut r);
        assert_eq!(t.grid.kitty.virtual_count(), 1);
        assert!(t.grid.kitty.stored.contains_key(&7));
        // Retransmitting the same ID frees old virtual placements.
        t.feed(b"\x1b_Ga=t,f=24,i=7,s=1,v=1,q=2;/wAA\x1b\\", &mut r);
        assert_eq!(t.grid.kitty.virtual_count(), 0);
        assert!(t.grid.kitty.stored.contains_key(&7));
        // Alternate screen keeps virtual placements isolated and frees them on exit.
        t.feed(b"\x1b_Ga=p,U=1,i=7,p=1,c=1,r=1,q=2\x1b\\", &mut r);
        t.feed(
            b"\x1b[?1049h\x1b_Ga=T,U=1,f=24,i=8,p=1,s=1,v=1,c=1,r=1,q=2;AP8A\x1b\\",
            &mut r,
        );
        assert_eq!(t.grid.kitty.virtual_count(), 1);
        t.feed(b"\x1b[?1049l", &mut r);
        assert_eq!(t.grid.kitty.virtual_count(), 1);
        assert!(t.grid.kitty.stored.contains_key(&7));
        assert!(!t.grid.kitty.stored.contains_key(&8));
        // Deleting remaining placement with d=I frees the stored image.
        t.feed(b"\x1b_Ga=d,d=I,i=7,p=1,q=2\x1b\\", &mut r);
        assert_eq!(t.grid.kitty.virtual_count(), 0);
        assert!(t.grid.kitty.stored.is_empty());
        // Virtual placement limit rejects new keys past MAX_VIRTUAL while allowing replacement.
        t.feed(b"\x1b_Ga=t,f=24,i=9,s=1,v=1,q=2;/wAA\x1b\\", &mut r);
        for p in 1..=(MAX_VIRTUAL as u32) {
            let seq = format!("\x1b_Ga=p,U=1,i=9,p={p},c=1,r=1,q=2\x1b\\");
            t.feed(seq.as_bytes(), &mut r);
        }
        assert_eq!(t.grid.kitty.virtual_count(), MAX_VIRTUAL);
        let overflow = format!("\x1b_Ga=p,U=1,i=9,p={},c=1,r=1\x1b\\", MAX_VIRTUAL + 1);
        t.feed(overflow.as_bytes(), &mut r);
        assert!(String::from_utf8_lossy(&r).contains("EINVAL"));
        assert_eq!(t.grid.kitty.virtual_count(), MAX_VIRTUAL);
        r.clear();
        t.feed(b"\x1b_Ga=p,U=1,i=9,p=1,c=2,r=2\x1b\\", &mut r);
        assert_eq!(r, b"\x1b_Gi=9;OK\x1b\\");
    }

    #[test]
    fn unicode_placeholders_resolve_coalesce_scroll_overwrite_split() {
        let mut t = Terminal::new(8, 4, 0);
        let mut r = vec![];
        // 32-bit image ID with non-zero MSB (0x42 = 66).
        let id: u32 = 0x4201_0203;
        let b64 = STANDARD.encode([255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
        let setup = format!(
            "\x1b_Ga=t,f=24,i={id},s=2,v=2,q=2;{b64}\x1b\\\x1b_Ga=p,U=1,i={id},p=1,c=4,r=2,q=2\x1b\\"
        );
        t.feed(setup.as_bytes(), &mut r);

        // Emit 4x2 placeholders in left pane (cols 0..4), divider at col 4, text in cols 5..8.
        // Row 0 writes explicit row, col, MSB diacritics on every cell (like docview.nvim).
        // Row 1 writes diacritics on col 0 and omits them on cols 1..3, and omits underline color.
        let mut row0 = String::from("\x1b[1;1H\x1b[38;2;1;2;3m\x1b[58;5;1m");
        for col in 0..4 {
            row0.push(PLACEHOLDER);
            row0.push(diacritic_char(0));
            row0.push(diacritic_char(col));
            row0.push(diacritic_char(0x42));
        }
        row0.push_str("\x1b[0m│abc");
        let row1 = format!(
            "\x1b[2;1H\x1b[38;2;1;2;3m\x1b[59m{PLACEHOLDER}{}{}{}{PLACEHOLDER}{PLACEHOLDER}{PLACEHOLDER}\x1b[0m│def",
            diacritic_char(1),
            diacritic_char(0),
            diacritic_char(0x42),
        );
        t.feed(row0.as_bytes(), &mut r);
        t.feed(row1.as_bytes(), &mut r);

        // Contiguous 4x2 block coalesces into a single Placement covering cols 0..4, rows 0..2.
        let snap = t.grid.visible_snapshot();
        assert_eq!(snap.images.len(), 1);
        let p = &snap.images[0];
        assert_eq!((p.x, p.y, p.w, p.h, p.id, p.pid), (0, 0, 40, 40, id, 1));
        assert_eq!(p.src, [0.0, 0.0, 1.0, 1.0]);

        // Overwrite cell (1, 0) with 'X' -> row 0 splits into col 0 (1x1) and cols 2..4 (2x1),
        // while row 1 stays cols 0..4 (4x1).
        t.feed(b"\x1b[1;2HX", &mut r);
        let snap = t.grid.visible_snapshot();
        assert_eq!(snap.images.len(), 3);
        assert!(
            snap.images
                .iter()
                .any(|p| (p.x, p.y, p.w, p.h) == (0, 0, 10, 20) && p.src == [0.0, 0.0, 0.25, 0.5])
        );
        assert!(
            snap.images
                .iter()
                .any(|p| (p.x, p.y, p.w, p.h) == (2, 0, 20, 20) && p.src == [0.5, 0.0, 1.0, 0.5])
        );
        assert!(
            snap.images
                .iter()
                .any(|p| (p.x, p.y, p.w, p.h) == (0, 1, 40, 20) && p.src == [0.0, 0.5, 1.0, 1.0])
        );

        // Scroll up 1 row: row 1 moves to y=0 with bottom half UV.
        t.grid.scroll_up(1);
        let snap = t.grid.visible_snapshot();
        assert_eq!(snap.images.len(), 1);
        assert_eq!(
            (
                snap.images[0].x,
                snap.images[0].y,
                snap.images[0].w,
                snap.images[0].h
            ),
            (0, 0, 40, 20)
        );
        assert_eq!(snap.images[0].src, [0.0, 0.5, 1.0, 1.0]);

        // Delete image -> snapshot has no placements even though placeholder text remains.
        t.feed(format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\").as_bytes(), &mut r);
        assert!(t.grid.visible_snapshot().images.is_empty());
    }

    #[test]
    fn async_large_png_matches_pixels() {
        // Large enough PNG (>= 1024 base64 bytes) with q=2 to exercise parallel async worker decode.
        let (w, h) = (128usize, 64usize);
        let mut rgb = vec![0u8; w * h * 3];
        let mut x: u32 = 0x9e37_79b9;
        for b in &mut rgb {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            *b = (x >> 24) as u8;
        }
        let mut png = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png, w as u32, h as u32);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().unwrap().write_image_data(&rgb).unwrap();
        }
        let b64 = STANDARD.encode(&png);
        assert!(b64.len() >= 1024);
        let mut t = Terminal::new(20, 10, 0);
        let mut r = vec![];
        let mut chunks = b64.as_bytes().chunks(4096).peekable();
        let mut first = true;
        while let Some(chunk) = chunks.next() {
            let more = u8::from(chunks.peek().is_some());
            let mut seq = if first {
                first = false;
                format!("\x1b_Ga=T,t=d,f=100,i=42,p=1,C=1,q=2,m={more};").into_bytes()
            } else {
                format!("\x1b_Gm={more};").into_bytes()
            };
            seq.extend_from_slice(chunk);
            seq.extend_from_slice(b"\x1b\\");
            t.feed(&seq, &mut r);
        }
        assert!(r.is_empty());
        assert_eq!(t.grid.images.len(), 1);
        let im = &t.grid.images[0].image;
        assert!(im.opaque && !im.rgb);
        let px = im.pixels().unwrap();
        assert_eq!(px.len(), w * h * 4);
        for (dst, src) in px.as_chunks::<4>().0.iter().zip(rgb.as_chunks::<3>().0) {
            assert_eq!(*dst, [src[0], src[1], src[2], 255]);
        }
    }

    #[test]
    fn unsupported_medium_replies_einval() {
        let mut t = Terminal::new(8, 2, 0);
        let mut r = vec![];
        t.feed(b"\x1b_Ga=q,t=s,i=99,s=1,v=1;L3NobQ==\x1b\\", &mut r);
        assert!(String::from_utf8_lossy(&r).contains("i=99;EINVAL"));
        r.clear();
        t.feed(b"\x1b_Ga=t,t=f,i=100,s=1,v=1;L3RtcC9h\x1b\\", &mut r);
        assert!(String::from_utf8_lossy(&r).contains("i=100;EINVAL"));
    }

    #[test]
    fn async_zlib_rgb_matches_pixels() {
        use flate2::{Compression, write::ZlibEncoder};
        let (w, h) = (64usize, 32usize);
        let mut rgb = vec![0u8; w * h * 3];
        let mut x: u32 = 0x1234_5678;
        for b in &mut rgb {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            *b = (x >> 24) as u8;
        }
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
        enc.write_all(&rgb).unwrap();
        let compressed = enc.finish().unwrap();
        let b64 = STANDARD.encode(&compressed);
        assert!(b64.len() >= 1024);
        let mut t = Terminal::new(20, 10, 0);
        let mut r = vec![];
        let seq = format!("\x1b_Ga=T,t=d,f=24,o=z,s={w},v={h},i=55,p=1,C=1,q=2;{b64}\x1b\\");
        t.feed(seq.as_bytes(), &mut r);
        assert!(r.is_empty());
        let im = &t.grid.images[0].image;
        assert!(im.opaque && !im.rgb);
        let px = im.pixels().unwrap();
        for (dst, src) in px.as_chunks::<4>().0.iter().zip(rgb.as_chunks::<3>().0) {
            assert_eq!(*dst, [src[0], src[1], src[2], 255]);
        }
    }

    #[test]
    fn tmux_style_overwritten_placeholders_and_sixel() {
        let mut t = Terminal::new(16, 4, 0);
        let mut r = vec![];
        // Emulate tmux's cell redraw sequence using BS/CUP while building U+10EEEE + diacritics.
        let b64 = STANDARD.encode([255, 0, 0, 0, 255, 0]);
        let seq = format!(
            "\x1b_Ga=t,f=24,i=42,s=2,v=1,q=2;{b64}\x1b\\\x1b_Ga=p,U=1,i=42,p=1,c=2,r=1,C=1,q=2\x1b\\\
            \x1b[1;1H\x1b[38;2;0;0;42m{PLACEHOLDER}\x1b[H{PLACEHOLDER}{}\x1b[H{PLACEHOLDER}{}{}\
            {PLACEHOLDER}\x08{PLACEHOLDER}{}\x08{PLACEHOLDER}{}{}\x1b[0m",
            diacritic_char(0),
            diacritic_char(0),
            diacritic_char(0),
            diacritic_char(0),
            diacritic_char(0),
            diacritic_char(1),
        );
        t.feed(seq.as_bytes(), &mut r);
        let snap = t.grid.visible_snapshot();
        assert_eq!(snap.images.len(), 1);
        assert_eq!(
            (snap.images[0].x, snap.images[0].y, snap.images[0].w),
            (0, 0, 20)
        );
    }
}
