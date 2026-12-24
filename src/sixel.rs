use crate::{graphics::*, grid::Grid};
fn number(s: &mut &[u8]) -> Option<usize> {
    let mut n = 0;
    while let Some(&b @ b'0'..=b'9') = s.first() {
        n = n * 10 + (b - b'0') as usize;
        if n > 65535 {
            return None;
        }
        *s = &s[1..];
    }
    Some(n)
}
// Measure first so images without raster attributes need just one allocation.
fn pass(mut s: &[u8], mut dst: Option<(&mut [u8], usize)>) -> Option<(usize, usize)> {
    let (mut x, mut y, mut w, mut h, mut declared) = (0, 0, 0, 0, 0);
    let mut palette = [[255u8; 4]; 256];
    palette[0] = [0, 0, 0, 255];
    let mut color = 0;
    let mut work = 0usize;
    while let Some((&mut_b, rest)) = s.split_first() {
        s = rest;
        let mut b = mut_b;
        let mut count = 1;
        match b {
            b'$' => {
                x = 0;
                continue;
            }
            b'-' => {
                x = 0;
                y += 6;
                continue;
            }
            b'#' | b'"' => {
                let mut a = [0; 5];
                for v in &mut a {
                    *v = number(&mut s)?;
                    if !s.starts_with(b";") {
                        break;
                    }
                    s = &s[1..];
                }
                if b == b'"' {
                    w = w.max(a[2]);
                    declared = a[3];
                } else {
                    color = a[0] % 256;
                    if a[1] == 2 {
                        for i in 0..3 {
                            palette[color][i] = ((a[i + 2].min(100) * 255 + 50) / 100) as u8;
                        }
                    }
                }
                continue;
            }
            b'!' => {
                count = number(&mut s)?.max(1);
                b = *s.first()?;
                s = &s[1..];
            }
            _ => {}
        }
        if !(63..=126).contains(&b) {
            continue;
        }
        work += count;
        if work > LIMIT || x + count > 8192 || y >= 8192 {
            return None;
        }
        w = w.max(x + count);
        h = h.max(y + 6);
        if let Some((pixels, stride)) = &mut dst {
            if x + count > *stride {
                return None;
            }
            let mut mask = b - 63;
            while mask != 0 {
                let bit = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let i = ((y + bit) * *stride + x) * 4;
                if let Some(line) = pixels.get_mut(i..i + count * 4) {
                    line.as_chunks_mut::<4>().0.fill(palette[color]);
                }
            }
        }
        x += count;
    }
    Some((w, if declared > 0 { declared } else { h }))
}
fn raster(s: &[u8]) -> Option<(usize, usize)> {
    let mut rest = s.strip_prefix(b"\"")?;
    for _ in 0..2 {
        number(&mut rest)?;
        rest = rest.strip_prefix(b";")?;
    }
    let w = number(&mut rest)?;
    rest = rest.strip_prefix(b";")?;
    let h = number(&mut rest)?;
    (w != 0 && h != 0).then_some((w, h))
}

pub fn draw(grid: &mut Grid, data: &[u8]) -> Option<()> {
    let q = data.iter().position(|&b| b == b'q')?;
    if !data[..q].iter().all(|b| b.is_ascii_digit() || *b == b';') {
        return None;
    }
    let transparent = data[..q].split(|&b| b == b';').nth(1) == Some(&b"1"[..]);
    let s = &data[q + 1..];
    // Most producers declare the raster dimensions. Fall back to
    // measurement for omitted dimensions or a raster wider than advertised.
    let declared = raster(s);
    let (w, h) = declared.or_else(|| pass(s, None))?;
    let decode = |w, h| {
        let mut rgba = vec![0; size(w, h)?];
        if !transparent {
            rgba.as_chunks_mut::<4>().0.fill([0, 0, 0, 255]);
        }
        if pass(s, Some((&mut rgba, w)))? != (w, h) {
            return None;
        }
        Some((w, h, rgba))
    };
    let (w, h, rgba) = decode(w, h).or_else(|| {
        declared?;
        let measured = pass(s, None)?;
        if measured == (w, h) {
            return None;
        }
        decode(measured.0, measured.1)
    })?;
    grid.place(Placement {
        image: Image::new(w, h, rgba)?,
        x: grid.cursor_x as i32,
        y: grid.cursor_y as i32,
        w,
        h,
        src: FULL_SRC,
        id: 0,
        pid: 0,
        z: 0,
    });
    for _ in 1..h.div_ceil(CH) {
        grid.linefeed()
    }
    Some(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn palette_repeat_scroll() {
        let mut g = Grid::new(5, 3, 0);
        draw(&mut g, b"0;1q#2;2;100;0;0!3@").unwrap();
        let p = &g.images[0];
        assert_eq!(p.w, 3);
        assert_eq!(&p.image.pixels[8..16], &[255, 0, 0, 255, 0, 0, 0, 0]);
        g.scroll_up(1);
        assert!(g.images.is_empty());
    }
    #[test]
    fn raster_and_fallback_match() {
        let mut g = Grid::new(5, 3, 0);
        for width in [3, 1] {
            let data = format!("0;1q\"1;1;{width};2#1;2;0;100;0!3~");
            draw(&mut g, data.as_bytes()).unwrap();
            let im = &g.images[0].image;
            assert_eq!((im.w, im.h), (3, 2));
            assert_eq!(im.pixels, [0, 255, 0, 255].repeat(6));
        }
    }
    #[test]
    fn oversized() {
        assert!(draw(&mut Grid::new(1, 1, 0), b"q!99999~").is_none());
    }
}
