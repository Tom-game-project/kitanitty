use crate::{graphics::*, grid::Grid};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Condvar, Mutex},
};

#[inline(always)]
fn parse_num(s: &[u8], i: &mut usize) -> Option<usize> {
    let mut n = 0usize;
    let bytes = s;
    let mut pos = *i;
    while pos < bytes.len() {
        let d = bytes[pos].wrapping_sub(b'0');
        if d > 9 {
            break;
        }
        n = n * 10 + d as usize;
        if n > 65535 {
            return None;
        }
        pos += 1;
    }
    *i = pos;
    Some(n)
}

// Lightweight measurement pass used only when raster dimensions are omitted or undersized.
fn measure(s: &[u8]) -> Option<(usize, usize)> {
    let (mut x, mut y, mut w, mut h, mut declared) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut work = 0usize;
    let mut i = 0;
    while i < s.len() {
        let b = s[i];
        i += 1;
        if (63..=126).contains(&b) {
            work += 1;
            x += 1;
            if work > LIMIT || x > 8192 || y >= 8192 {
                return None;
            }
            w = w.max(x);
            h = h.max(y + 6);
            continue;
        }
        match b {
            b'$' => x = 0,
            b'-' => {
                x = 0;
                y += 6;
            }
            b'!' => {
                let count = parse_num(s, &mut i)?.max(1);
                let ch = *s.get(i)?;
                i += 1;
                if (63..=126).contains(&ch) {
                    work += count;
                    x += count;
                    if work > LIMIT || x > 8192 || y >= 8192 {
                        return None;
                    }
                    w = w.max(x);
                    h = h.max(y + 6);
                }
            }
            b'#' => {
                let _ = parse_num(s, &mut i)?;
                while i < s.len() && s[i] == b';' {
                    i += 1;
                    let _ = parse_num(s, &mut i)?;
                }
            }
            b'"' => {
                let mut a = [0; 5];
                for v in &mut a {
                    *v = parse_num(s, &mut i)?;
                    if i >= s.len() || s[i] != b';' {
                        break;
                    }
                    i += 1;
                }
                w = w.max(a[2]);
                declared = a[3];
            }
            _ => {}
        }
    }
    Some((w, if declared > 0 { declared } else { h }))
}

fn decode_band_slice(
    s: &[u8],
    pixels: &mut [[u8; 4]],
    w: usize,
    band_rows: usize,
    palette: &[[u8; 4]; 256],
    col: [u8; 4],
) -> Option<(usize, usize)> {
    #[cfg(target_arch = "x86_64")]
    if band_rows >= 6 && std::is_x86_feature_detected!("avx2") {
        // SAFETY: the processor has the feature.
        return unsafe { decode_band_avx2(s, pixels, w, palette, col) };
    }
    decode_band(s, pixels, w, band_rows, palette, col)
}

fn decode_band(
    s: &[u8],
    pixels: &mut [[u8; 4]],
    w: usize,
    band_rows: usize,
    palette: &[[u8; 4]; 256],
    mut col: [u8; 4],
) -> Option<(usize, usize)> {
    let mut x = 0usize;
    let mut max_w = 0usize;
    let mut work = 0usize;
    let mut i = 0usize;
    let full_band = band_rows >= 6;

    if full_band {
        let (row0, rest) = pixels.split_at_mut(w);
        let (row1, rest) = rest.split_at_mut(w);
        let (row2, rest) = rest.split_at_mut(w);
        let (row3, rest) = rest.split_at_mut(w);
        let (row4, rest) = rest.split_at_mut(w);
        let row5 = &mut rest[..w];

        while i < s.len() {
            let b = s[i];
            i += 1;
            if b.wrapping_sub(63) <= 63 {
                let start_x = x;
                let mut mask = b - 63;
                loop {
                    if x >= w {
                        return None;
                    }
                    if mask != 0 {
                        if mask & 1 != 0 {
                            row0[x] = col;
                        }
                        if mask & 2 != 0 {
                            row1[x] = col;
                        }
                        if mask & 4 != 0 {
                            row2[x] = col;
                        }
                        if mask & 8 != 0 {
                            row3[x] = col;
                        }
                        if mask & 16 != 0 {
                            row4[x] = col;
                        }
                        if mask & 32 != 0 {
                            row5[x] = col;
                        }
                    }
                    x += 1;
                    if i >= s.len() {
                        break;
                    }
                    let next = s[i];
                    if next.wrapping_sub(63) > 63 {
                        break;
                    }
                    i += 1;
                    mask = next - 63;
                }
                work += x - start_x;
                if x > max_w {
                    max_w = x;
                }
                continue;
            }
            match b {
                b'!' => {
                    let count = parse_num(s, &mut i)?.max(1);
                    let ch = *s.get(i)?;
                    i += 1;
                    if ch.wrapping_sub(63) > 63 {
                        continue;
                    }
                    work += count;
                    let end = x + count;
                    if end > w {
                        return None;
                    }
                    let mask = ch - 63;
                    if mask != 0 {
                        if mask == 63 {
                            row0[x..end].fill(col);
                            row1[x..end].fill(col);
                            row2[x..end].fill(col);
                            row3[x..end].fill(col);
                            row4[x..end].fill(col);
                            row5[x..end].fill(col);
                        } else {
                            if mask & 1 != 0 {
                                row0[x..end].fill(col);
                            }
                            if mask & 2 != 0 {
                                row1[x..end].fill(col);
                            }
                            if mask & 4 != 0 {
                                row2[x..end].fill(col);
                            }
                            if mask & 8 != 0 {
                                row3[x..end].fill(col);
                            }
                            if mask & 16 != 0 {
                                row4[x..end].fill(col);
                            }
                            if mask & 32 != 0 {
                                row5[x..end].fill(col);
                            }
                        }
                    }
                    x = end;
                    if x > max_w {
                        max_w = x;
                    }
                }
                b'#' => {
                    let idx = parse_num(s, &mut i)? & 255;
                    col = palette[idx];
                }
                b'$' => x = 0,
                _ => {}
            }
        }
        return Some((max_w, work));
    }

    let row_mask = (1u8 << band_rows.min(6)) - 1;
    while i < s.len() {
        let b = s[i];
        i += 1;
        if b.wrapping_sub(63) <= 63 {
            let start_x = x;
            let mut mask = b - 63;
            loop {
                if x >= w {
                    return None;
                }
                let mut m = mask & row_mask;
                while m != 0 {
                    let bit = m.trailing_zeros() as usize;
                    m &= m - 1;
                    pixels[bit * w + x] = col;
                }
                x += 1;
                if i >= s.len() {
                    break;
                }
                let next = s[i];
                if next.wrapping_sub(63) > 63 {
                    break;
                }
                i += 1;
                mask = next - 63;
            }
            work += x - start_x;
            if x > max_w {
                max_w = x;
            }
            continue;
        }
        match b {
            b'!' => {
                let count = parse_num(s, &mut i)?.max(1);
                let ch = *s.get(i)?;
                i += 1;
                if ch.wrapping_sub(63) > 63 {
                    continue;
                }
                work += count;
                if x + count > w {
                    return None;
                }
                let mut m = (ch - 63) & row_mask;
                while m != 0 {
                    let bit = m.trailing_zeros() as usize;
                    m &= m - 1;
                    let base = bit * w + x;
                    pixels[base..base + count].fill(col);
                }
                x += count;
                if x > max_w {
                    max_w = x;
                }
            }
            b'#' => {
                let idx = parse_num(s, &mut i)? & 255;
                col = palette[idx];
            }
            b'$' => x = 0,
            _ => {}
        }
    }
    Some((max_w, work))
}

/// `decode_band` for six rows. Dithered pictures consist of short runs of unpredictable
/// sixels, so this looks at eight of them at once instead of branching on every bit.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn decode_band_avx2(
    s: &[u8],
    pixels: &mut [[u8; 4]],
    w: usize,
    palette: &[[u8; 4]; 256],
    mut col: [u8; 4],
) -> Option<(usize, usize)> {
    use std::arch::x86_64::*;
    /// Runs are mostly short. Two overlapping writes cover any length between one and two
    /// registers.
    #[target_feature(enable = "avx2")]
    fn fill(to: &mut [[u8; 4]], col: [u8; 4]) {
        let color = _mm256_set1_epi32(i32::from_ne_bytes(col));
        let n = to.len();
        let start = to.as_mut_ptr();
        // SAFETY: every write ends within the `n` pixels.
        unsafe {
            if n >= 8 {
                let mut at = 0;
                while at + 8 <= n {
                    _mm256_storeu_si256(start.add(at).cast(), color);
                    at += 8;
                }
                _mm256_storeu_si256(start.add(n - 8).cast(), color);
            } else if n >= 4 {
                let color = _mm256_castsi256_si128(color);
                _mm_storeu_si128(start.cast(), color);
                _mm_storeu_si128(start.add(n - 4).cast(), color);
            } else {
                to.iter_mut().for_each(|px| *px = col);
            }
        }
    }
    let pixels = &mut pixels[..w * 6];
    let (mut x, mut max_w, mut work, mut i) = (0usize, 0usize, 0usize, 0usize);
    while i < s.len() {
        let b = s[i];
        if b.wrapping_sub(63) <= 63 {
            if x + 8 <= w && i + 8 <= s.len() {
                // SAFETY: eight more characters, and eight more pixels in each of the six rows.
                unsafe {
                    let text = _mm_loadl_epi64(s.as_ptr().add(i).cast());
                    let bits = _mm_sub_epi8(text, _mm_set1_epi8(63));
                    let is_data = _mm_cmpeq_epi8(_mm_min_epu8(bits, _mm_set1_epi8(63)), bits);
                    let n = (_mm_movemask_epi8(is_data) as u8).trailing_ones() as usize;
                    // Only the sixels before the first other character.
                    let keep = _mm_cvtsi64_si128((u64::MAX >> (64 - 8 * n)) as i64);
                    let bits = _mm256_cvtepu8_epi32(_mm_and_si128(bits, keep));
                    let color = _mm256_castsi256_ps(_mm256_set1_epi32(i32::from_ne_bytes(col)));
                    let mut row = pixels.as_mut_ptr().add(x).cast::<f32>();
                    // Moves the bit of each row to the sign, which selects the color.
                    let mut select = _mm256_slli_epi32::<31>(bits);
                    let mut left = bits;
                    for _ in 0..6 {
                        let old = _mm256_loadu_ps(row);
                        let new = _mm256_blendv_ps(old, color, _mm256_castsi256_ps(select));
                        _mm256_storeu_ps(row, new);
                        row = row.wrapping_add(w);
                        left = _mm256_srli_epi32::<1>(left);
                        select = _mm256_slli_epi32::<31>(left);
                    }
                    (x, i, work) = (x + n, i + n, work + n);
                }
            } else {
                if x >= w {
                    return None;
                }
                let bits = b - 63;
                for y in 0..6 {
                    if bits >> y & 1 != 0 {
                        pixels[y * w + x] = col;
                    }
                }
                (x, i, work) = (x + 1, i + 1, work + 1);
            }
            max_w = max_w.max(x);
            continue;
        }
        i += 1;
        match b {
            b'!' => {
                let count = parse_num(s, &mut i)?.max(1);
                let ch = *s.get(i)?;
                i += 1;
                if ch.wrapping_sub(63) > 63 {
                    continue;
                }
                work += count;
                let end = x + count;
                if end > w {
                    return None;
                }
                let mut bits = ch - 63;
                while bits != 0 {
                    let y = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    fill(&mut pixels[y * w + x..y * w + end], col);
                }
                x = end;
                max_w = max_w.max(x);
            }
            b'#' => {
                let idx = parse_num(s, &mut i)? & 255;
                col = palette[idx];
            }
            b'$' => x = 0,
            _ => {}
        }
    }
    Some((max_w, work))
}

/// Selected colour after `s`, given the one selected before it.
fn last_color(s: &[u8], palette: &[[u8; 4]; 256], col: [u8; 4]) -> [u8; 4] {
    memchr::memrchr(b'#', s)
        .and_then(|hash| parse_num(s, &mut (hash + 1)))
        .map_or(col, |idx| palette[idx & 255])
}

/// Decode consecutive bands into `dst`, whose rows start at the first band. Rows past the
/// declared image height are missing from `dst`; their data is validated but not drawn.
fn decode_bands(
    s: &[u8],
    dst: &mut [[u8; 4]],
    w: usize,
    palette: &[[u8; 4]; 256],
    mut col: [u8; 4],
    transparent: bool,
) -> Option<Decoded> {
    // Initialize the background here so that it lands in this worker's cache.
    dst.fill([0, 0, 0, if transparent { 0 } else { 255 }]);
    let (mut max_w, mut work) = (0, 0);
    let mut rows = &mut dst[..];
    for band in memchr::memchr_iter(b'-', s)
        .chain(std::iter::once(s.len()))
        .scan(0, |start, end| {
            let band = &s[*start..end];
            *start = end + 1;
            Some(band)
        })
    {
        let (px, rest) = rows.split_at_mut(rows.len().min(w * 6));
        rows = rest;
        let (bw, bwork) = decode_band_slice(band, px, w, px.len() / w, palette, col)?;
        max_w = max_w.max(bw);
        work += bwork;
        col = last_color(band, palette, col);
    }
    let opaque = !transparent || all_opaque(dst.as_flattened());
    Some((max_w, work, opaque))
}

fn decode_parallel(
    body: &[u8],
    pixels: &mut [[u8; 4]],
    w: usize,
    h: usize,
    head: &Header,
    transparent: bool,
) -> Option<bool> {
    let mut ends: Vec<usize> = memchr::memchr_iter(b'-', body).collect();
    // A terminal '-' does not start another band.
    if ends.last().is_none_or(|&e| e + 1 < body.len()) {
        ends.push(body.len());
    }
    if ends.len() * 6 >= 8192 + 6 {
        return None;
    }
    let final_h = if head.declared_h > 0 {
        head.declared_h
    } else {
        ends.len() * 6
    };
    if final_h != h {
        return None;
    }
    // More chunks than workers, since bands differ in cost.
    let per_chunk = ends.len().div_ceil(worker_count() * 2);
    let mut parts = Vec::new();
    let mut rows = pixels;
    let (mut start, mut col) = (0, head.col);
    for chunk in ends.chunks(per_chunk) {
        let end = chunk[chunk.len() - 1];
        let s = &body[start..end];
        let (dst, rest) = rows.split_at_mut(rows.len().min(chunk.len() * 6 * w));
        rows = rest;
        parts.push(Mutex::new((s, dst, col, None)));
        col = last_color(s, &head.palette, col);
        start = end + 1;
    }
    let ok = parallel_for(parts.len(), &|i| {
        let mut part = parts[i].lock().unwrap();
        let (s, dst, col, out) = &mut *part;
        *out = decode_bands(s, dst, w, &head.palette, *col, transparent);
    });
    if !ok {
        return None;
    }
    let (mut max_w, mut work, mut opaque) = (head.max_w, 0, !transparent || rows.is_empty());
    for part in parts {
        let (pw, pwork, po) = part.into_inner().ok()?.3?;
        max_w = max_w.max(pw);
        work += pwork;
        opaque &= po;
    }
    rows.fill([0, 0, 0, if transparent { 0 } else { 255 }]);
    (work <= LIMIT && max_w == w).then_some(opaque)
}

/// Raster attributes and palette definitions before the first pixel.
struct Header {
    palette: [[u8; 4]; 256],
    col: [u8; 4],
    max_w: usize,
    declared_h: usize,
    body: usize,
}

/// `#n` selects a colour and `#n;kind;a;b;c` also defines it. `i` is just past the '#'.
fn color(s: &[u8], i: &mut usize, palette: &mut [[u8; 4]; 256]) -> Option<([u8; 4], bool)> {
    let idx = parse_num(s, i)? & 255;
    let defines = s.get(*i) == Some(&b';');
    if defines {
        *i += 1;
        let kind = parse_num(s, i)?;
        let mut p = [0usize; 3];
        for v in &mut p {
            if s.get(*i) != Some(&b';') {
                break;
            }
            *i += 1;
            *v = parse_num(s, i)?;
        }
        let pct = |v: usize| ((v.min(100) * 255 + 50) / 100) as u8;
        match kind {
            1 => palette[idx] = hls(p[0], p[1], p[2]),
            2 => palette[idx] = [pct(p[0]), pct(p[1]), pct(p[2]), 255],
            _ => {}
        }
    }
    Some((palette[idx], defines))
}

/// DEC HLS: hue 0 is blue, 120 red and 240 green.
fn hls(h: usize, l: usize, s: usize) -> [u8; 4] {
    let (l, s) = (l.min(100) as f32 / 100., s.min(100) as f32 / 100.);
    let hue = ((h + 240) % 360) as f32 / 60.;
    let c = (1. - (2. * l - 1.).abs()) * s;
    let x = c * (1. - (hue % 2. - 1.).abs());
    let (r, g, b) = match hue as u8 {
        0 => (c, x, 0.),
        1 => (x, c, 0.),
        2 => (0., c, x),
        3 => (0., x, c),
        4 => (x, 0., c),
        _ => (c, 0., x),
    };
    let to = |v: f32| ((v + l - c / 2.) * 255.).round() as u8;
    [to(r), to(g), to(b), 255]
}

fn header(s: &[u8]) -> Option<Header> {
    let mut palette = [[255u8; 4]; 256];
    palette[0] = [0, 0, 0, 255];
    let mut head = Header {
        col: palette[0],
        palette,
        max_w: 0,
        declared_h: 0,
        body: 0,
    };
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            b'"' => {
                i += 1;
                let mut a = [0; 5];
                for v in &mut a {
                    *v = parse_num(s, &mut i)?;
                    if i >= s.len() || s[i] != b';' {
                        break;
                    }
                    i += 1;
                }
                head.max_w = head.max_w.max(a[2]);
                head.declared_h = a[3];
            }
            b'#' => {
                let mut next = i + 1;
                let (col, defines) = color(s, &mut next, &mut head.palette)?;
                if !defines {
                    break;
                }
                head.col = col;
                i = next;
            }
            b' ' | b'\n' | b'\r' | b'\t' => i += 1,
            _ => break,
        }
    }
    head.body = i;
    Some(head)
}

fn decode_into(s: &[u8], w: usize, h: usize, transparent: bool) -> Option<(Vec<u8>, bool)> {
    let len = size(w, h)?;
    let mut head = header(s)?;

    // Parallelize both buffer init and band decoding for large streams without mid-stream palette changes.
    let body = &s[head.body..];
    if body.len() >= 65536 && h >= 48 && memchr::memchr(b';', body).is_none() {
        let mut rgba = take_buffer_dirty(len);
        let pixels = rgba.as_chunks_mut::<4>().0;
        if let Some(opaque) = decode_parallel(body, pixels, w, h, &head, transparent) {
            return Some((rgba, opaque));
        }
        return_buffer(rgba);
        return None;
    }

    let (mut col, mut max_w, mut declared_h, mut i) =
        (head.col, head.max_w, head.declared_h, head.body);
    let mut rgba = take_buffer_zeroed(len);
    let pixels = rgba.as_chunks_mut::<4>().0;
    if !transparent {
        pixels.fill([0, 0, 0, 255]);
    }

    let mut x = 0usize;
    let mut y = 0usize;
    let mut work = 0usize;
    let mut max_h = 0usize;

    // Cache the six row base offsets for the current 6-pixel band.
    let mut r0 = 0usize;
    let mut r1 = w;
    let mut r2 = w * 2;
    let mut r3 = w * 3;
    let mut r4 = w * 4;
    let mut r5 = w * 5;
    let mut full_band = h >= 6;

    while i < s.len() {
        let b = s[i];
        i += 1;
        // Hot path: single sixel data byte (63..=126).
        if b.wrapping_sub(63) <= 63 {
            let start_x = x;
            let mut mask = b - 63;
            if y >= 8192 {
                return_buffer(rgba);
                return None;
            }
            loop {
                if x >= w {
                    return_buffer(rgba);
                    return None;
                }
                if mask != 0 {
                    if full_band {
                        if mask & 1 != 0 {
                            pixels[r0 + x] = col;
                        }
                        if mask & 2 != 0 {
                            pixels[r1 + x] = col;
                        }
                        if mask & 4 != 0 {
                            pixels[r2 + x] = col;
                        }
                        if mask & 8 != 0 {
                            pixels[r3 + x] = col;
                        }
                        if mask & 16 != 0 {
                            pixels[r4 + x] = col;
                        }
                        if mask & 32 != 0 {
                            pixels[r5 + x] = col;
                        }
                    } else {
                        let avail = h.saturating_sub(y);
                        let mut m = mask & ((1u8 << avail.min(6)) - 1);
                        while m != 0 {
                            let bit = m.trailing_zeros() as usize;
                            m &= m - 1;
                            pixels[(y + bit) * w + x] = col;
                        }
                    }
                }
                x += 1;
                if i >= s.len() {
                    break;
                }
                let next = s[i];
                if next.wrapping_sub(63) > 63 {
                    break;
                }
                i += 1;
                mask = next - 63;
            }
            work += x - start_x;
            if work > LIMIT {
                return_buffer(rgba);
                return None;
            }
            if x > max_w {
                max_w = x;
            }
            if y + 6 > max_h {
                max_h = y + 6;
            }
            continue;
        }
        match b {
            b'!' => {
                let count = parse_num(s, &mut i)?.max(1);
                let ch = *s.get(i)?;
                i += 1;
                if ch.wrapping_sub(63) > 63 {
                    continue;
                }
                work += count;
                if work > LIMIT || x + count > w || y >= 8192 {
                    return_buffer(rgba);
                    return None;
                }
                let mask = ch - 63;
                if mask != 0 {
                    if full_band {
                        if mask == 63 {
                            pixels[r0 + x..r0 + x + count].fill(col);
                            pixels[r1 + x..r1 + x + count].fill(col);
                            pixels[r2 + x..r2 + x + count].fill(col);
                            pixels[r3 + x..r3 + x + count].fill(col);
                            pixels[r4 + x..r4 + x + count].fill(col);
                            pixels[r5 + x..r5 + x + count].fill(col);
                        } else {
                            if mask & 1 != 0 {
                                pixels[r0 + x..r0 + x + count].fill(col);
                            }
                            if mask & 2 != 0 {
                                pixels[r1 + x..r1 + x + count].fill(col);
                            }
                            if mask & 4 != 0 {
                                pixels[r2 + x..r2 + x + count].fill(col);
                            }
                            if mask & 8 != 0 {
                                pixels[r3 + x..r3 + x + count].fill(col);
                            }
                            if mask & 16 != 0 {
                                pixels[r4 + x..r4 + x + count].fill(col);
                            }
                            if mask & 32 != 0 {
                                pixels[r5 + x..r5 + x + count].fill(col);
                            }
                        }
                    } else {
                        let avail = h.saturating_sub(y);
                        let mut m = mask & ((1u8 << avail.min(6)) - 1);
                        while m != 0 {
                            let bit = m.trailing_zeros() as usize;
                            m &= m - 1;
                            let base = (y + bit) * w + x;
                            pixels[base..base + count].fill(col);
                        }
                    }
                }
                x += count;
                if x > max_w {
                    max_w = x;
                }
                if y + 6 > max_h {
                    max_h = y + 6;
                }
            }
            b'#' => col = color(s, &mut i, &mut head.palette)?.0,
            b'$' => x = 0,
            b'-' => {
                x = 0;
                y += 6;
                r0 = y * w;
                r1 = r0 + w;
                r2 = r1 + w;
                r3 = r2 + w;
                r4 = r3 + w;
                r5 = r4 + w;
                full_band = y + 6 <= h;
            }
            b'"' => {
                let mut a = [0; 5];
                for v in &mut a {
                    *v = parse_num(s, &mut i)?;
                    if i >= s.len() || s[i] != b';' {
                        break;
                    }
                    i += 1;
                }
                max_w = max_w.max(a[2]);
                declared_h = a[3];
            }
            _ => {}
        }
    }
    let final_h = if declared_h > 0 { declared_h } else { max_h };
    if (max_w, final_h) != (w, h) {
        return_buffer(rgba);
        return None;
    }
    Some((rgba, !transparent))
}

fn raster(s: &[u8]) -> Option<(usize, usize)> {
    let mut i = 1;
    if s.first() != Some(&b'"') {
        return None;
    }
    for _ in 0..2 {
        parse_num(s, &mut i)?;
        if s.get(i) != Some(&b';') {
            return None;
        }
        i += 1;
    }
    let w = parse_num(s, &mut i)?;
    if s.get(i) != Some(&b';') {
        return None;
    }
    i += 1;
    let h = parse_num(s, &mut i)?;
    (w != 0 && h != 0).then_some((w, h))
}

/// Split a DCS payload into its parameters and Sixel data.
fn split(data: &[u8]) -> Option<(bool, &[u8])> {
    let q = memchr::memchr(b'q', data)?;
    if !data[..q].iter().all(|b| b.is_ascii_digit() || *b == b';') {
        return None;
    }
    let transparent = data[..q].split(|&b| b == b';').nth(1) == Some(&b"1"[..]);
    Some((transparent, &data[q + 1..]))
}

pub fn draw(grid: &mut Grid, data: &[u8]) -> Option<()> {
    let (transparent, s) = split(data)?;
    // Most producers declare the raster dimensions. Fall back to
    // measurement for omitted dimensions or a raster wider than advertised.
    let declared = raster(s);
    let (w, h) = declared.or_else(|| measure(s))?;
    let (w, h, rgba, opaque) = decode_into(s, w, h, transparent)
        .map(|(rgba, opaque)| (w, h, rgba, opaque))
        .or_else(|| {
            declared?;
            let measured = measure(s)?;
            if measured == (w, h) {
                return None;
            }
            let (rgba, opaque) = decode_into(s, measured.0, measured.1, transparent)?;
            Some((measured.0, measured.1, rgba, opaque))
        })?;
    place(grid, Image::new_rgba(w, h, rgba, opaque)?);
    Some(())
}

fn place(grid: &mut Grid, image: Arc<Image>) {
    let (w, h) = (image.w, image.h);
    grid.place(Placement {
        image,
        x: grid.cursor_x as i32,
        y: grid.cursor_y as i32,
        w,
        h,
        src: FULL_SRC,
        id: 0,
        pid: 0,
        z: 0,
        removed: None,
    });
    let cell_h = grid.cell_h.max(1);
    for _ in 1..h.div_ceil(cell_h) {
        grid.linefeed()
    }
}

/// Bytes of complete bands to collect before handing them to a worker.
const STREAM_CHUNK: usize = 32 << 10;
/// Smallest piece for one worker. Small enough to spread a single read over several workers.
const STREAM_PIECE: usize = 12 << 10;

/// Width used, pixels written, and whether all rows are opaque.
type Decoded = (usize, usize, bool);

/// Output shared with the workers. Each job writes its own rows only.
struct Canvas {
    ptr: *mut [u8; 4],
    buf: Mutex<Vec<u8>>,
    // Unfinished jobs, and the combined (width, work, opaque) or None after a failure.
    state: Mutex<(usize, Option<Decoded>)>,
    cv: Condvar,
}
// SAFETY: `ptr` points into `buf`, which is neither resized nor moved out of before all jobs
// finished, and jobs receive disjoint row ranges.
unsafe impl Send for Canvas {}
unsafe impl Sync for Canvas {}
impl Canvas {
    fn finish(&self, part: Option<Decoded>) {
        let mut state = self.state.lock().unwrap();
        state.0 -= 1;
        state.1 = match (state.1, part) {
            (Some(a), Some(b)) => Some((a.0.max(b.0), a.1.saturating_add(b.1), a.2 && b.2)),
            _ => None,
        };
        if state.0 == 0 {
            self.cv.notify_all();
        }
    }
}
struct Active {
    canvas: Arc<Canvas>,
    palette: Arc<[[u8; 4]; 256]>,
    w: usize,
    h: usize,
    transparent: bool,
    col: [u8; 4],
    // Payload offset and row of the first band not handed out yet.
    next: usize,
    row: usize,
}
impl Active {
    /// Hand out all bands up to `end` in pieces. The calling thread takes the last one if `last`.
    fn dispatch_all(&mut self, payload: &[u8], end: usize, last: bool) -> bool {
        while end - self.next > STREAM_PIECE
            && let Some(cut) = memchr::memchr(b'-', &payload[self.next + STREAM_PIECE..end])
        {
            if !self.dispatch(payload, self.next + STREAM_PIECE + cut, false) {
                return false;
            }
        }
        self.next >= end || self.dispatch(payload, end, last)
    }
    /// Hand out `payload[self.next..end]`, a run of whole bands. False if it needs `draw`.
    fn dispatch(&mut self, payload: &[u8], end: usize, inline: bool) -> bool {
        let s = &payload[self.next..end];
        // Palette or raster changes in the middle need sequential decoding.
        if memchr::memchr(b';', s).is_some() {
            return false;
        }
        let rows = (memchr::memchr_iter(b'-', s).count() + 1) * 6;
        let y0 = self.row.min(self.h);
        let y1 = (self.row + rows).min(self.h);
        let (canvas, palette) = (Arc::clone(&self.canvas), Arc::clone(&self.palette));
        let (w, transparent, col) = (self.w, self.transparent, self.col);
        self.col = last_color(s, &self.palette, col);
        self.next = end + 1;
        self.row += rows;
        canvas.state.lock().unwrap().0 += 1;
        let run = move |s: &[u8]| {
            let part = catch_unwind(AssertUnwindSafe(|| {
                // SAFETY: rows y0..y1 lie inside the canvas, belong to this job alone, and the
                // Arc keeps the canvas alive.
                let dst = unsafe {
                    std::slice::from_raw_parts_mut(canvas.ptr.add(y0 * w), (y1 - y0) * w)
                };
                decode_bands(s, dst, w, &palette, col, transparent)
            }));
            canvas.finish(part.ok().flatten());
        };
        if inline {
            run(s);
        } else {
            let mut owned = take_buffer_dirty(s.len());
            owned.copy_from_slice(s);
            spawn_decode(move || {
                run(&owned);
                return_buffer(owned);
            });
        }
        true
    }
}

/// Decodes bands while the rest of the image is still in transit. This is only a head start:
/// whenever the data is unusual, the complete payload goes through `draw` instead.
#[derive(Default)]
pub struct Stream {
    active: Option<Active>,
    rejected: bool,
}
impl Stream {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    /// Look at the payload received so far.
    pub fn feed(&mut self, payload: &[u8]) {
        if self.rejected || payload.len() < STREAM_CHUNK {
            return;
        }
        if self.active.is_none() {
            self.active = Self::start(payload);
            if self.active.is_none() {
                self.rejected = true;
                return;
            }
        }
        let Some(active) = &mut self.active else {
            return;
        };
        if payload.len() < active.next + STREAM_CHUNK {
            return;
        }
        if let Some(end) = memchr::memrchr(b'-', &payload[active.next..]) {
            let end = active.next + end;
            if !active.dispatch_all(payload, end, false) {
                self.reset();
                self.rejected = true;
            }
        }
    }
    fn start(payload: &[u8]) -> Option<Active> {
        let (transparent, s) = split(payload)?;
        let (w, h) = raster(s)?;
        let head = header(s)?;
        // The header must be complete, not cut off by the end of this read.
        if h < 48 || head.body + 64 > s.len() || (head.max_w, head.declared_h) != (w, h) {
            return None;
        }
        let mut buf = take_buffer_dirty(size(w, h)?);
        Some(Active {
            canvas: Arc::new(Canvas {
                ptr: buf.as_mut_ptr().cast(),
                buf: Mutex::new(buf),
                state: Mutex::new((0, Some((w, 0, true)))),
                cv: Condvar::new(),
            }),
            palette: Arc::new(head.palette),
            w,
            h,
            transparent,
            col: head.col,
            next: payload.len() - s.len() + head.body,
            row: 0,
        })
    }
    /// The payload is complete: place the image.
    pub fn draw(&mut self, grid: &mut Grid, payload: &[u8]) -> Option<()> {
        let active = self.active.take();
        self.reset();
        if let Some(image) = active.and_then(|a| Self::finish(a, payload)) {
            place(grid, image);
            return Some(());
        }
        draw(grid, payload)
    }
    fn finish(mut active: Active, payload: &[u8]) -> Option<Arc<Image>> {
        let tail_ok = active.dispatch_all(payload, payload.len(), true);
        let canvas = &active.canvas;
        while canvas.state.lock().unwrap().0 > 0 && run_queued_job() {}
        let mut state = canvas.state.lock().unwrap();
        while state.0 > 0 {
            state = canvas.cv.wait(state).unwrap();
        }
        let result = state.1;
        drop(state);
        let mut buf = std::mem::take(&mut *canvas.buf.lock().unwrap());
        let (w, h) = (active.w, active.h);
        let Some((max_w, work, mut opaque)) = result.filter(|_| tail_ok) else {
            return_buffer(buf);
            return None;
        };
        if max_w != w || work > LIMIT || active.row >= 8192 + 6 {
            return_buffer(buf);
            return None;
        }
        if active.row < h {
            let alpha = if active.transparent { 0 } else { 255 };
            buf.as_chunks_mut::<4>().0[active.row * w..].fill([0, 0, 0, alpha]);
            opaque &= !active.transparent;
        }
        Image::new_rgba(w, h, buf, opaque)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// `bands` full-width bands with `h` declared rows.
    fn banded(w: usize, h: usize, bands: usize) -> Vec<u8> {
        let mut s = format!("0;1q\"1;1;{w};{h}#0;2;100;0;0#1;2;0;100;0");
        for band in 0..bands {
            s += &format!("#{}", band % 2);
            s.extend((0..w).map(|x| (63 + ((x * 7 + band) % 64) as u8) as char));
            s.push('-');
        }
        s.into_bytes()
    }
    fn streamed(data: &[u8], step: usize) -> Grid {
        let mut g = Grid::new(80, 20, 0);
        let mut stream = Stream::default();
        for end in (step..data.len()).step_by(step) {
            stream.feed(&data[..end]);
        }
        stream.draw(&mut g, data);
        g
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn vectors_and_plain_code_agree() {
        if !std::is_x86_feature_detected!("avx2") {
            return;
        }
        let mut seed = 0x9e37_79b9u32;
        let mut random = |below: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 12) % below
        };
        let mut palette = [[0; 4]; 256];
        for (i, color) in palette.iter_mut().enumerate() {
            *color = [i as u8, (i * 7) as u8, (i * 31) as u8, 255];
        }
        let (mut good, mut bad) = (0, 0);
        for _ in 0..4000 {
            let w = 1 + random(60) as usize;
            let mut s = Vec::new();
            for _ in 0..random(12) {
                match random(8) {
                    0 => s.extend(format!("#{}", random(300)).bytes()),
                    1 | 2 => s.push(b'$'),
                    3 | 4 => {
                        let ch = 62 + random(66) as u8;
                        s.extend(format!("!{}", random(w as u32 / 2 + 2)).bytes());
                        s.push(ch);
                    }
                    5 => s.push(random(256) as u8),
                    _ => (0..random(20)).for_each(|_| s.push(63 + random(64) as u8)),
                }
            }
            let mut plain = vec![[1, 2, 3, 4]; w * 6 + 5];
            let mut vectors = plain.clone();
            let expected = decode_band(&s, &mut plain, w, 6, &palette, [9; 4]);
            // SAFETY: the processor has the feature.
            let result = unsafe { decode_band_avx2(&s, &mut vectors, w, &palette, [9; 4]) };
            assert_eq!(result, expected, "{w} {:?}", s.escape_ascii().to_string());
            if expected.is_some() {
                assert!(plain == vectors, "{w} {:?}", s.escape_ascii().to_string());
                good += 1;
            } else {
                bad += 1;
            }
        }
        assert!(good > 1000 && bad > 100, "{good} {bad}");
    }

    /// More bands than declared rows used to index past the image, and the unwinding
    /// thread freed buffers that other workers were still writing.
    #[test]
    fn more_bands_than_declared_height_is_clipped() {
        for (h, bands) in [(48, 200), (800, 169), (900, 176), (1051, 200), (1199, 200)] {
            let data = banded(400, h, bands);
            assert!(data.len() > 65536);
            let mut g = Grid::new(80, 20, 0);
            draw(&mut g, &data).unwrap();
            let im = &g.images[0].image;
            assert_eq!((im.w, im.h), (400, h));
            // An extra palette definition forces the sequential decoder.
            let mut seq = data.clone();
            seq.extend(b"#0;2;100;0;0");
            let mut expected = Grid::new(80, 20, 0);
            draw(&mut expected, &seq).unwrap();
            assert!(im.pixels() == expected.images[0].image.pixels());
            assert!(streamed(&data, 13_000).images[0].image.pixels() == im.pixels());
        }
    }
    #[test]
    fn streaming_matches_complete_decode() {
        let plain = banded(600, 300, 50);
        let short = banded(600, 400, 50);
        // Falls back: palette change in the middle, and data wider than declared.
        let mut palette = banded(600, 300, 25);
        palette.extend(b"#1;2;0;0;100");
        palette.extend(&banded(600, 300, 25)[40..]);
        let mut wide = banded(600, 300, 49);
        wide.extend(vec![b'~'; 700]);
        for data in [plain, short, palette, wide] {
            let mut whole = Grid::new(80, 20, 0);
            draw(&mut whole, &data);
            for step in [997, 13_000, 40_000] {
                let g = streamed(&data, step);
                assert_eq!(g.images.len(), whole.images.len());
                for (a, b) in g.images.iter().zip(&whole.images) {
                    assert_eq!((a.w, a.h), (b.w, b.h));
                    assert_eq!(a.image.is_opaque(), b.image.is_opaque());
                    assert!(a.image.pixels() == b.image.pixels());
                }
            }
        }
    }
    #[test]
    fn hls_palette() {
        for (def, rgb) in [
            ("0;50;100", [0, 0, 255]),
            ("120;50;100", [255, 0, 0]),
            ("240;50;100", [0, 255, 0]),
            ("77;100;0", [255, 255, 255]),
        ] {
            let mut g = Grid::new(5, 3, 0);
            draw(&mut g, format!("0;1q#1;1;{def}~").as_bytes()).unwrap();
            assert_eq!(g.images[0].image.pixels().unwrap()[..3], rgb);
        }
    }
    #[test]
    fn palette_repeat_scroll() {
        let mut g = Grid::new(5, 3, 0);
        draw(&mut g, b"0;1q#2;2;100;0;0!3@").unwrap();
        let p = &g.images[0];
        assert_eq!(p.w, 3);
        assert_eq!(
            &p.image.pixels().unwrap()[8..16],
            &[255, 0, 0, 255, 0, 0, 0, 0]
        );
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
            assert_eq!(im.pixels().unwrap(), [0, 255, 0, 255].repeat(6));
        }
    }
    #[test]
    fn oversized() {
        assert!(draw(&mut Grid::new(1, 1, 0), b"q!99999~").is_none());
    }
    #[test]
    fn parallel_matches_single_thread_decode() {
        // Large enough (> 64 KiB body, >= 48px high) to trigger parallel band decoding.
        let mut s = String::from("0;1q\"1;1;400;120#0;2;100;0;0#1;2;0;100;0#2;2;0;0;100");
        for band in 0..20 {
            for pass in 0..3 {
                s.push_str(&format!("#{}", (band + pass) % 3));
                for x in 0..400 {
                    let ch = (63 + ((x + band * 7 + pass * 13) % 64) as u8) as char;
                    s.push(ch);
                }
                if pass < 2 {
                    s.push('$');
                }
            }
            s.push('-');
        }
        let mut g_par = Grid::new(60, 20, 0);
        draw(&mut g_par, s.as_bytes()).unwrap();
        // Force single-thread fallback by inserting a no-op mid-stream palette definition (contains ';').
        let mut s_seq = s.clone();
        s_seq.push_str("#0;2;100;0;0");
        let mut g_seq = Grid::new(60, 20, 0);
        draw(&mut g_seq, s_seq.as_bytes()).unwrap();
        assert_eq!(
            g_par.images[0].image.pixels().unwrap(),
            g_seq.images[0].image.pixels().unwrap()
        );
    }
    #[test]
    fn parallel_detects_opaque_and_transparent() {
        // Every pixel painted ('~' = all 6 bits set) -> auto-detected as opaque even with P2=1.
        let mut big = String::from("0;1q\"1;1;600;120#0;2;100;0;0");
        for _ in 0..20 {
            for pass in 0..6 {
                big.push_str("#0");
                for _ in 0..600 {
                    big.push('~');
                }
                if pass < 5 {
                    big.push('$');
                }
            }
            big.push('-');
        }
        assert!(big.len() > 65536);
        let mut g1 = Grid::new(80, 20, 0);
        draw(&mut g1, big.as_bytes()).unwrap();
        assert!(g1.images[0].image.opaque);

        // Leave transparent holes ('?') -> stays non-opaque.
        let holes = big.replace('~', "?");
        let mut g2 = Grid::new(80, 20, 0);
        draw(&mut g2, holes.as_bytes()).unwrap();
        assert!(!g2.images[0].image.opaque);
    }
}
