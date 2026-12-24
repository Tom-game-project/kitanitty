use crate::{graphics::*, grid::Grid};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    collections::HashMap,
    io::{Cursor, Read, Write},
    sync::Arc,
};

#[derive(Default, Debug)]
pub struct Kitty {
    stored: HashMap<u32, Arc<Image>>,
    pending: Option<Command>,
    encoded: Vec<u8>,
}
#[derive(Debug, Default)]
struct Command {
    action: u8,
    format: u32,
    id: u32,
    pid: u32,
    w: usize,
    h: usize,
    cols: usize,
    rows: usize,
    more: bool,
    quiet: u32,
    delete: u8,
    compressed: bool,
    keep: bool,
}
fn decode(c: &Command, encoded: &[u8]) -> Option<Arc<Image>> {
    let mut raw = STANDARD.decode(encoded).ok()?;
    if c.compressed {
        let mut dst = Vec::new();
        flate2::read::ZlibDecoder::new(&raw[..])
            .take(LIMIT as u64 + 1)
            .read_to_end(&mut dst)
            .ok()?;
        if dst.len() > LIMIT {
            return None;
        }
        raw = dst;
    }
    let (mut w, mut h) = (c.w, c.h);
    let channels = match c.format {
        100 => {
            let mut d = png::Decoder::new(Cursor::new(raw));
            d.set_transformations(png::Transformations::normalize_to_color8());
            let mut reader = d.read_info().ok()?;
            w = reader.info().width as usize;
            h = reader.info().height as usize;
            let len = size(w, h)?;
            raw = vec![0; reader.output_buffer_size()?.min(len)];
            let info = reader.next_frame(&mut raw).ok()?;
            raw.truncate(info.buffer_size());
            info.color_type.samples()
        }
        24 => 3,
        0 | 32 => 4,
        _ => return None,
    };
    let len = size(w, h)?;
    if raw.len() != len / 4 * channels {
        return None;
    }
    if matches!(channels, 3 | 4) {
        return Image::new(w, h, raw);
    }
    let mut rgba = Vec::with_capacity(len);
    for p in raw.chunks_exact(channels) {
        rgba.extend_from_slice(&match *p {
            [g] => [g, g, g, 255],
            [g, a] => [g, g, g, a],
            _ => return None,
        });
    }
    Image::new(w, h, rgba)
}
impl Kitty {
    pub fn receiving(&self) -> bool {
        self.pending.is_some()
    }
    pub fn handle(&mut self, g: &mut Grid, data: &[u8], reply: &mut Vec<u8>) -> Option<()> {
        let mut pieces = data.strip_prefix(b"G")?.splitn(2, |&b| b == b';');
        let header = std::str::from_utf8(pieces.next()?).ok()?;
        let body = pieces.next().unwrap_or_default();
        let mut buf = std::mem::take(&mut self.encoded);
        let mut c = self.pending.take().unwrap_or_default();
        if header.contains("a=") {
            c = Command::default();
            buf.clear()
        }
        c.more = false;
        for part in header.split(',').filter(|s| !s.is_empty()) {
            let (k, v) = part.split_once('=')?;
            let n = || v.parse::<u32>().ok();
            match k {
                "a" => c.action = *v.as_bytes().first()?,
                "d" => c.delete = *v.as_bytes().first()?,
                "t" if v != "d" => return None,
                "o" => c.compressed = v == "z",
                "m" => c.more = v == "1",
                "C" => c.keep = v == "1",
                "f" => c.format = n()?,
                "q" => c.quiet = n()?,
                "i" => c.id = n()?,
                "p" => c.pid = n()?,
                "s" => c.w = n()? as usize,
                "v" => c.h = n()? as usize,
                "c" => c.cols = n()?.min(65535) as usize,
                "r" => c.rows = n()?.min(65535) as usize,
                _ => {}
            }
        }
        if buf.len() + body.len() > LIMIT * 4 / 3 + 4 {
            return None;
        }
        if c.more {
            buf.extend_from_slice(body);
            self.pending = Some(c);
            self.encoded = buf;
            return Some(());
        }
        let encoded = if buf.is_empty() {
            body
        } else {
            buf.extend_from_slice(body);
            &buf
        };
        let ok = self.apply(g, &c, encoded).is_some();
        if buf.capacity() <= 2 << 20 {
            buf.clear();
            self.encoded = buf;
        }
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
    fn apply(&mut self, g: &mut Grid, c: &Command, buf: &[u8]) -> Option<()> {
        if c.action == b'd' {
            match c.delete {
                0 | b'a' | b'A' => {
                    g.images.retain(|p| p.id == 0);
                    if c.delete == b'A' {
                        self.stored.clear()
                    }
                }
                b'i' | b'I' => {
                    g.images
                        .retain(|p| p.id != c.id || (c.pid != 0 && p.pid != c.pid));
                    if c.delete == b'I' && !g.images.iter().any(|p| p.id == c.id) {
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
                let im = decode(c, buf)?;
                if c.action == b'q' {
                    return Some(());
                }
                if c.id != 0 {
                    self.stored.remove(&c.id);
                    if self.stored.len() >= 4096
                        || self.stored.values().map(|i| i.pixels.len()).sum::<usize>()
                            + im.pixels.len()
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
        let w = if c.cols == 0 { image.w } else { c.cols * CW };
        let h = if c.rows == 0 { image.h } else { c.rows * CH };
        g.place(Placement {
            image,
            x: g.cursor_x as i32,
            y: g.cursor_y as i32,
            w,
            h,
            id: if c.id == 0 { u32::MAX } else { c.id },
            pid: c.pid,
        });
        if !c.keep {
            for _ in 1..h.div_ceil(CH).min(g.rows + 1) {
                g.linefeed()
            }
            g.cursor_x = (g.cursor_x + w.div_ceil(CW)).min(g.cols - 1);
        }
        Some(())
    }
}
#[cfg(test)]
mod tests {
    use crate::terminal::Terminal;
    #[test]
    fn chunks_place_delete() {
        let mut t = Terminal::new(10, 4, 0);
        let mut r = vec![];
        for b in b"\x1b_Ga=t,i=3,f=24,s=2,v=1,m=1,q=2;/wAA\x1b\\\x1b_Gm=0;AP8A\x1b\\\x1b_Ga=p,i=3,p=1,C=1,q=2\x1b\\"{t.feed(&[*b],&mut r)}
        assert!(r.is_empty());
        assert_eq!(t.grid.images[0].image.pixels, [255, 0, 0, 0, 255, 0]);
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
        assert_eq!(t.grid.images.len(), 1);
        let p = &t.grid.images[0];
        assert_eq!((p.x, p.y, p.id), (2, 1, 2));
        assert_eq!(p.image.pixels, [1, 2, 3, 4, 5, 6]);
        t.feed(b"\x1b[?1049l", &mut r);
        assert!(r.is_empty() && t.grid.images.is_empty() && t.grid.kitty.stored.is_empty());
    }
}
