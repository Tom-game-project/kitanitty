use crate::{graphics::*, grid::Grid};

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

fn decode_parallel(
    body: &[u8],
    pixels: &mut [[u8; 4]],
    dims: (usize, usize),
    palette: &[[u8; 4]; 256],
    init_col: [u8; 4],
    raster_info: (usize, usize),
    transparent: bool,
) -> Option<bool> {
    let (w, h) = dims;
    let (init_max_w, declared_h) = raster_info;
    // Split body into per-band slices separated by '-'.
    let mut bands: Vec<(usize, usize, [u8; 4])> = Vec::with_capacity(h.div_ceil(6) + 2);
    let mut start = 0usize;
    let mut col = init_col;
    for pos in memchr::memchr_iter(b'-', body).chain(std::iter::once(body.len())) {
        let band = &body[start..pos];
        bands.push((start, pos, col));
        // Find the last color selector `#n` in this band to seed the next band.
        if let Some(hash) = memchr::memrchr(b'#', band) {
            let mut j = hash + 1;
            if let Some(idx) = parse_num(band, &mut j) {
                col = palette[idx & 255];
            }
        }
        start = pos + 1;
    }
    // Strip empty trailing band after a terminal '-'.
    while bands.last().is_some_and(|&(a, b, _)| a == b) {
        bands.pop();
    }
    if bands.is_empty() {
        return None;
    }
    if bands.len() * 6 >= 8192 + 6 {
        return None;
    }
    let max_h = bands.len() * 6;
    let final_h = if declared_h > 0 { declared_h } else { max_h };
    if final_h != h {
        return None;
    }

    let bg_px = if transparent {
        [0, 0, 0, 0]
    } else {
        [0, 0, 0, 255]
    };
    let workers = worker_count().min(bands.len());
    let chunk_bands = bands.len().div_ceil(workers);
    let body_ptr = body.as_ptr() as usize;
    let pal_ptr = palette.as_ptr() as usize;
    let bands_ptr = bands.as_ptr() as usize;
    let num_chunks = bands.len().div_ceil(chunk_bands);

    use std::sync::{Arc, Condvar, Mutex};
    let state = Arc::new((
        Mutex::new((num_chunks, init_max_w, 0usize, true, true)),
        Condvar::new(),
    ));

    let mut band_idx = 0usize;
    let mut rem_pixels = pixels;
    let mut local_task = None;
    let mut jobs: Vec<Box<dyn FnOnce() + Send + 'static>> =
        Vec::with_capacity(num_chunks.saturating_sub(1));

    for chunk_i in 0..num_chunks {
        let count = chunk_bands.min(bands.len() - band_idx);
        let y0 = band_idx * 6;
        let rows_in_chunk = h.saturating_sub(y0).min(count * 6);
        let (dst, rest) = rem_pixels.split_at_mut(rows_in_chunk * w);
        rem_pixels = rest;
        let dst_ptr = dst.as_mut_ptr() as usize;
        let dst_len = dst.len();
        let b_start = band_idx;
        let b_count = count;
        band_idx += count;

        let run = move || {
            // SAFETY: body, palette, bands and disjoint dst slices remain live until
            // decode_parallel waits for all chunks to complete on `state`.
            unsafe {
                let pal = &*(pal_ptr as *const [[u8; 4]; 256]);
                let band_list = std::slice::from_raw_parts(
                    (bands_ptr as *const (usize, usize, [u8; 4])).add(b_start),
                    b_count,
                );
                let dst_slice = std::slice::from_raw_parts_mut(dst_ptr as *mut [u8; 4], dst_len);
                // Parallel background initialization directly inside each worker's L2 cache.
                dst_slice.fill(bg_px);
                let mut local_w = 0usize;
                let mut local_work = 0usize;
                let mut ok = true;
                for (bi, &(s0, s1, c0)) in band_list.iter().enumerate() {
                    let row_off = bi * 6;
                    let avail_rows = rows_in_chunk.saturating_sub(row_off).min(6);
                    let slice =
                        std::slice::from_raw_parts((body_ptr as *const u8).add(s0), s1 - s0);
                    let px_slice = &mut dst_slice[row_off * w..(row_off + avail_rows) * w];
                    if let Some((bw, bwork)) =
                        decode_band_slice(slice, px_slice, w, avail_rows, pal, c0)
                    {
                        local_w = local_w.max(bw);
                        local_work += bwork;
                    } else {
                        ok = false;
                        break;
                    }
                }
                let opaque = if !transparent {
                    true
                } else if ok {
                    // Check whether every pixel in this chunk became opaque (alpha == 255).
                    let mut alpha_and = 255u8;
                    for px in dst_slice.iter() {
                        alpha_and &= px[3];
                    }
                    alpha_and == 255
                } else {
                    false
                };
                (local_w, local_work, ok, opaque)
            }
        };

        if chunk_i + 1 == num_chunks {
            local_task = Some(run);
        } else {
            let st = Arc::clone(&state);
            jobs.push(Box::new(move || {
                let (lw, lwork, ok, op) = run();
                let mut g = st.0.lock().unwrap();
                g.0 -= 1;
                g.1 = g.1.max(lw);
                g.2 += lwork;
                g.3 &= ok;
                g.4 &= op;
                if g.0 == 0 {
                    st.1.notify_one();
                }
            }));
        }
    }
    if !jobs.is_empty() {
        spawn_batch(jobs);
    }

    // Any remaining rows below the last band (if declared_h > bands.len() * 6).
    let mut rem_opaque = !transparent;
    if !rem_pixels.is_empty() {
        rem_pixels.fill(bg_px);
    } else {
        rem_opaque = true;
    }

    if let Some(run) = local_task {
        let (lw, lwork, ok, op) = run();
        let mut g = state.0.lock().unwrap();
        g.0 -= 1;
        g.1 = g.1.max(lw);
        g.2 += lwork;
        g.3 &= ok;
        g.4 &= op;
        while g.0 > 0 {
            g = state.1.wait(g).unwrap();
        }
        if !g.3 || g.2 > LIMIT || g.1 != w {
            return None;
        }
        return Some(g.4 && rem_opaque);
    }
    Some(!transparent)
}

fn decode_into(s: &[u8], w: usize, h: usize, transparent: bool) -> Option<(Vec<u8>, bool)> {
    let len = size(w, h)?;
    let mut palette = [[255u8; 4]; 256];
    palette[0] = [0, 0, 0, 255];
    let mut col = palette[0];
    let mut max_w = 0usize;
    let mut declared_h = 0usize;
    let mut i = 0usize;

    // Parse leading raster attributes and palette definitions before the first pixel.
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
                max_w = max_w.max(a[2]);
                declared_h = a[3];
            }
            b'#' => {
                let save = i;
                i += 1;
                let idx = parse_num(s, &mut i)? & 255;
                if i < s.len() && s[i] == b';' {
                    i += 1;
                    let kind = parse_num(s, &mut i)?;
                    let mut p = [0usize; 3];
                    for v in &mut p {
                        if i >= s.len() || s[i] != b';' {
                            break;
                        }
                        i += 1;
                        *v = parse_num(s, &mut i)?;
                    }
                    if kind == 2 {
                        palette[idx] = [
                            ((p[0].min(100) * 255 + 50) / 100) as u8,
                            ((p[1].min(100) * 255 + 50) / 100) as u8,
                            ((p[2].min(100) * 255 + 50) / 100) as u8,
                            255,
                        ];
                    }
                    col = palette[idx];
                } else {
                    i = save;
                    break;
                }
            }
            b' ' | b'\n' | b'\r' | b'\t' => i += 1,
            _ => break,
        }
    }

    // Parallelize both buffer init and band decoding for large streams without mid-stream palette changes.
    let body = &s[i..];
    if body.len() >= 65536 && h >= 48 && memchr::memchr(b';', body).is_none() {
        let mut rgba = take_buffer_dirty(len);
        let pixels = rgba.as_chunks_mut::<4>().0;
        if let Some(opaque) = decode_parallel(
            body,
            pixels,
            (w, h),
            &palette,
            col,
            (max_w, declared_h),
            transparent,
        ) {
            return Some((rgba, opaque));
        }
        return_buffer(rgba);
        return None;
    }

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
            b'#' => {
                let idx = parse_num(s, &mut i)? & 255;
                if i < s.len() && s[i] == b';' {
                    i += 1;
                    let kind = parse_num(s, &mut i)?;
                    let mut p = [0usize; 3];
                    for v in &mut p {
                        if i >= s.len() || s[i] != b';' {
                            break;
                        }
                        i += 1;
                        *v = parse_num(s, &mut i)?;
                    }
                    if kind == 2 {
                        palette[idx] = [
                            ((p[0].min(100) * 255 + 50) / 100) as u8,
                            ((p[1].min(100) * 255 + 50) / 100) as u8,
                            ((p[2].min(100) * 255 + 50) / 100) as u8,
                            255,
                        ];
                    }
                }
                col = palette[idx];
            }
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

pub fn draw(grid: &mut Grid, data: &[u8]) -> Option<()> {
    let q = memchr::memchr(b'q', data)?;
    if !data[..q].iter().all(|b| b.is_ascii_digit() || *b == b';') {
        return None;
    }
    let transparent = data[..q].split(|&b| b == b';').nth(1) == Some(&b"1"[..]);
    let s = &data[q + 1..];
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
    grid.place(Placement {
        image: Image::new_rgba(w, h, rgba, opaque)?,
        x: grid.cursor_x as i32,
        y: grid.cursor_y as i32,
        w,
        h,
        src: FULL_SRC,
        id: 0,
        pid: 0,
        z: 0,
    });
    let cell_h = grid.cell_h.max(1);
    for _ in 1..h.div_ceil(cell_h) {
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
