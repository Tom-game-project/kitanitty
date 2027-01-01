//! Fast path for the PNG images that matter: 8 bits, RGB or RGBA, not interlaced.
//!
//! Undoing the filters needs the pixel to the left and the row above, so rows cannot be done
//! independently. Instead the picture is cut into columns, one per thread, and each follows the
//! column to its left one row behind.
use crate::{
    graphics::{
        all_opaque, expand_rgb, parallel_for, return_buffer, size, take_buffer_dirty, worker_count,
    },
    inflate,
};
use std::{
    borrow::Cow,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

/// Pixels from which on several threads are worth it, and the least width of a column.
const PARALLEL: usize = 128 << 10;
const COLUMN: usize = 200;

/// Width, height, and whether there is no alpha channel, if this is such an image.
pub fn header(raw: &[u8]) -> Option<(usize, usize, bool)> {
    if raw.len() < 33 || &raw[..8] != b"\x89PNG\r\n\x1a\n" || &raw[12..16] != b"IHDR" {
        return None;
    }
    let number = |at: usize| u32::from_be_bytes(raw[at..at + 4].try_into().unwrap()) as usize;
    let (w, h) = (number(16), number(20));
    let &[8, color @ (2 | 6), 0, 0, 0] = &raw[24..29] else {
        return None;
    };
    size(w, h)?;
    (number(8) == 13).then_some((w, h, color == 2))
}

/// The compressed data. None if anything is damaged or unusual.
fn data(raw: &[u8]) -> Option<Cow<'_, [u8]>> {
    let mut parts = Vec::new();
    let mut rest = raw.get(8..)?;
    loop {
        let len = u32::from_be_bytes(rest.get(..4)?.try_into().unwrap()) as usize;
        let checked = rest.get(4..len.checked_add(8)?)?;
        let crc = rest.get(len + 8..len + 12)?;
        rest = &rest[len + 12..];
        let (kind, body) = checked.split_at(4);
        match kind {
            b"IEND" => break,
            b"IHDR" | b"IDAT" => {
                let mut sum = flate2::Crc::new();
                sum.update(checked);
                if sum.sum().to_be_bytes() != crc {
                    return None;
                }
                if kind == b"IDAT" {
                    parts.push(body);
                }
            }
            // Ancillary chunks do not matter here. An animation has to be handled elsewhere.
            _ if kind[0] & 32 == 0 || kind == b"acTL" => return None,
            _ => {}
        }
    }
    if let [one] = parts[..] {
        return Some(Cow::Borrowed(one));
    }
    let mut all = take_buffer_dirty(parts.iter().map(|p| p.len()).sum());
    all.clear();
    parts.iter().for_each(|p| all.extend_from_slice(p));
    Some(Cow::Owned(all))
}

/// Pixels as RGBA, and whether all of them are opaque. None if this is not such an image after
/// all, or damaged.
pub fn decode(raw: &[u8]) -> Option<(Vec<u8>, bool)> {
    let (w, h, rgb) = header(raw)?;
    let stride = 1 + w * if rgb { 3 } else { 4 };
    let packed = data(raw)?;
    let mut filtered = take_buffer_dirty(stride * h);
    let good = inflate::zlib(&packed, &mut filtered);
    if let Cow::Owned(buffer) = packed {
        return_buffer(buffer);
    }
    let result = good.then(|| unfilter(&filtered, w, h, rgb)).flatten();
    return_buffer(filtered);
    result
}

fn unfilter(filtered: &[u8], w: usize, h: usize, rgb: bool) -> Option<(Vec<u8>, bool)> {
    let columns = if w * h < PARALLEL {
        1
    } else {
        (w / COLUMN).clamp(1, worker_count() / 2 + 1)
    };
    unfilter_with(filtered, w, h, rgb, columns)
}

fn unfilter_with(
    filtered: &[u8],
    w: usize,
    h: usize,
    rgb: bool,
    columns: usize,
) -> Option<(Vec<u8>, bool)> {
    struct Shared(*mut [u8; 4]);
    // SAFETY: threads write different columns, and read others only after they announced them.
    unsafe impl Sync for Shared {}
    impl Shared {
        /// # Safety
        /// The range is within the image, and no other thread writes to it.
        unsafe fn pixels(&self, from: usize, len: usize) -> &[[u8; 4]] {
            unsafe { std::slice::from_raw_parts(self.0.add(from), len) }
        }
        /// # Safety
        /// The range is within the image, and no other thread uses it.
        #[allow(clippy::mut_from_ref)]
        unsafe fn pixels_mut(&self, from: usize, len: usize) -> &mut [[u8; 4]] {
            unsafe { std::slice::from_raw_parts_mut(self.0.add(from), len) }
        }
    }
    let channels = if rgb { 3 } else { 4 };
    let stride = 1 + w * channels;
    assert!(filtered.len() == stride * h && columns <= w);
    if filtered.iter().step_by(stride).any(|filter| *filter > 4) {
        return None;
    }
    let mut out = take_buffer_dirty(w * h * 4);
    let shared = Shared(out.as_chunks_mut::<4>().0.as_mut_ptr());
    let finished: Vec<_> = (0..columns).map(|_| AtomicUsize::new(0)).collect();
    let opaque = AtomicBool::new(true);
    let blank = vec![[0u8; 4]; w.div_ceil(columns) + 1];
    let edge = |i: usize| w * i / columns;
    // A column only waits for those before it, which were started earlier.
    let ok = parallel_for(columns, &|i| {
        let (x0, x1) = (edge(i), edge(i + 1));
        let mut clear = true;
        let wait = |rows: usize| {
            let mut spins = 0;
            while i > 0 && finished[i - 1].load(Ordering::Acquire) < rows {
                spins += 1;
                if spins < 2000 {
                    std::hint::spin_loop();
                } else {
                    std::thread::yield_now();
                }
            }
        };
        // SAFETY of all uses: this column of these rows belongs to this thread, and `wait` made
        // sure that the pixel to the left is finished.
        let row = |y: usize| unsafe { shared.pixels_mut(y * w + x0, x1 - x0) };
        let pixel = |x: usize, y: usize| unsafe { shared.pixels(y * w + x, 1)[0] };
        let beside = |y: usize| if x0 > 0 { pixel(x0 - 1, y) } else { [0; 4] };
        let filter = |y: usize| filtered[y * stride];
        // Channels do not affect each other, so RGB may compute nonsense for alpha.
        let alpha = if rgb { 255 } else { 0 };
        let mut y = 0;
        while y < h {
            let together = if y + 4 <= h && (y..y + 4).all(|y| filter(y) == 4) {
                4
            } else {
                1
            };
            wait(y + together);
            for y in y..y + together {
                let source = &filtered[y * stride + 1..][x0 * channels..x1 * channels];
                if rgb {
                    expand_rgb(source, row(y).as_flattened_mut());
                } else {
                    row(y).as_flattened_mut().copy_from_slice(source);
                }
            }
            let (above, corner) = if y > 0 {
                (&*row(y - 1), beside(y - 1))
            } else {
                (&blank[..x1 - x0], [0; 4])
            };
            let to = row(y);
            let left = beside(y);
            match filter(y) {
                1 => sub(to, left, alpha),
                2 => {
                    for (to, above) in to.iter_mut().zip(above) {
                        let sum = |c: usize| to[c].wrapping_add(above[c]);
                        *to = [sum(0), sum(1), sum(2), sum(3) | alpha];
                    }
                }
                3 => average(to, above, left, alpha),
                4 if together == 4 => {
                    let rows = [to, row(y + 1), row(y + 2), row(y + 3)];
                    let left = std::array::from_fn(|i| beside(y + i));
                    paeth_rows(rows, above, left, corner, alpha);
                }
                4 => paeth(to, above, left, corner, alpha),
                _ => {}
            }
            clear = clear && (rgb || (y..y + together).all(|y| all_opaque(row(y).as_flattened())));
            y += together;
            finished[i].store(y, Ordering::Release);
        }
        if !clear {
            opaque.store(false, Ordering::Relaxed);
        }
    });
    if !ok {
        return_buffer(out);
        return None;
    }
    Some((out, opaque.into_inner()))
}

#[cfg(target_arch = "x86_64")]
mod rows {
    use std::arch::x86_64::*;

    fn load(p: [u8; 4]) -> __m128i {
        // SAFETY: SSE2 is part of x86-64.
        unsafe { _mm_cvtsi32_si128(i32::from_le_bytes(p)) }
    }
    fn mask(alpha: u8) -> __m128i {
        // SAFETY: as above.
        unsafe { _mm_set1_epi32(i32::from_le_bytes([0, 0, 0, alpha])) }
    }

    pub fn sub(to: &mut [[u8; 4]], left: [u8; 4], alpha: u8) {
        let (blocks, rest) = to.as_chunks_mut::<4>();
        // SAFETY: SSE2 is part of x86-64, and every block has 16 bytes.
        unsafe {
            let mut left = _mm_shuffle_epi32::<0>(load(left));
            for block in blocks {
                let mut v = _mm_loadu_si128(block.as_ptr().cast());
                v = _mm_add_epi8(v, _mm_slli_si128::<4>(v));
                v = _mm_add_epi8(v, _mm_slli_si128::<8>(v));
                v = _mm_or_si128(_mm_add_epi8(v, left), mask(alpha));
                _mm_storeu_si128(block.as_mut_ptr().cast(), v);
                left = _mm_shuffle_epi32::<0xff>(v);
            }
            for to in rest {
                left = _mm_or_si128(_mm_add_epi8(load(*to), left), mask(alpha));
                *to = _mm_cvtsi128_si32(left).to_le_bytes();
            }
        }
    }

    pub fn average(to: &mut [[u8; 4]], above: &[[u8; 4]], left: [u8; 4], alpha: u8) {
        // SAFETY: SSE2 is part of x86-64.
        unsafe {
            let (mut left, one, alpha) = (load(left), _mm_set1_epi8(1), mask(alpha));
            for (to, above) in to.iter_mut().zip(above) {
                let above = load(*above);
                // The instruction rounds up.
                let odd = _mm_and_si128(_mm_xor_si128(left, above), one);
                let half = _mm_sub_epi8(_mm_avg_epu8(left, above), odd);
                left = _mm_or_si128(_mm_add_epi8(load(*to), half), alpha);
                *to = _mm_cvtsi128_si32(left).to_le_bytes();
            }
        }
    }

    pub fn paeth(to: &mut [[u8; 4]], above: &[[u8; 4]], left: [u8; 4], corner: [u8; 4], alpha: u8) {
        // SAFETY: SSE2 is part of x86-64.
        unsafe {
            let zero = _mm_setzero_si128();
            let wide = |p: [u8; 4]| _mm_unpacklo_epi8(load(p), zero);
            let abs = |v: __m128i| _mm_max_epi16(v, _mm_sub_epi16(zero, v));
            let pick = |mask: __m128i, a: __m128i, b: __m128i| {
                _mm_or_si128(_mm_and_si128(mask, a), _mm_andnot_si128(mask, b))
            };
            let alpha = wide([0, 0, 0, alpha]);
            let (mut a, mut c) = (wide(left), wide(corner));
            for (to, above) in to.iter_mut().zip(above) {
                let b = wide(*above);
                let (pa, pb) = (_mm_sub_epi16(b, c), _mm_sub_epi16(a, c));
                let pc = abs(_mm_add_epi16(pa, pb));
                let (pa, pb) = (abs(pa), abs(pb));
                let least = _mm_min_epi16(pc, _mm_min_epi16(pa, pb));
                let nearest = pick(
                    _mm_cmpeq_epi16(least, pa),
                    a,
                    pick(_mm_cmpeq_epi16(least, pb), b, c),
                );
                a = _mm_or_si128(_mm_add_epi8(wide(*to), nearest), alpha);
                c = b;
                *to = _mm_cvtsi128_si32(_mm_packus_epi16(a, a)).to_le_bytes();
            }
        }
    }

    /// Row `i` has its first `4 - i` pixels done. Goes on until the first row is complete, which
    /// leaves `i` pixels to do in row `i`.
    ///
    /// # Safety
    /// All rows have the same length of at least 4.
    #[target_feature(enable = "avx2")]
    pub unsafe fn paeth_wave(rows: [&mut [[u8; 4]]; 4], above: &[[u8; 4]], alpha: u8) {
        let rows = rows.map(|r| r.as_mut_ptr());
        // SAFETY: row `i` is accessed from pixel 3 - i to above.len() - 1 - i.
        unsafe {
            let get = |t: usize| {
                let at = |i: usize| rows[i].add(t - i).cast::<i32>().read_unaligned();
                _mm256_cvtepu8_epi16(_mm_setr_epi32(at(0), at(1), at(2), at(3)))
            };
            let alpha = _mm256_set1_epi64x(i64::from(alpha) << 48);
            let first = |p: [u8; 4]| _mm256_castsi128_si256(_mm_cvtepu8_epi16(load(p)));
            // One row down: what was to the left is above now.
            let down = |v: __m256i, top: [u8; 4]| {
                _mm256_blend_epi32::<3>(_mm256_permute4x64_epi64::<0b10_01_00_00>(v), first(top))
            };
            let mut a = get(3);
            let corner = |i: usize| rows[i].add(2 - i).cast::<i32>().read_unaligned();
            let c = _mm_setr_epi32(
                i32::from_le_bytes(above[3]),
                corner(0),
                corner(1),
                corner(2),
            );
            let mut c = _mm256_cvtepu8_epi16(c);
            for (t, top) in above.iter().enumerate().skip(4) {
                let b = down(a, *top);
                let (pa, pb) = (_mm256_sub_epi16(b, c), _mm256_sub_epi16(a, c));
                let pc = _mm256_abs_epi16(_mm256_add_epi16(pa, pb));
                let (pa, pb) = (_mm256_abs_epi16(pa), _mm256_abs_epi16(pb));
                let least = _mm256_min_epi16(pc, _mm256_min_epi16(pa, pb));
                let nearest = _mm256_blendv_epi8(
                    _mm256_blendv_epi8(c, b, _mm256_cmpeq_epi16(least, pb)),
                    a,
                    _mm256_cmpeq_epi16(least, pa),
                );
                a = _mm256_or_si256(_mm256_add_epi8(get(t), nearest), alpha);
                c = b;
                let bytes = _mm256_packus_epi16(a, a);
                let (low, high) = (
                    _mm256_castsi256_si128(bytes),
                    _mm256_extracti128_si256::<1>(bytes),
                );
                let put = |i: usize, v: i32| rows[i].add(t - i).cast::<i32>().write_unaligned(v);
                put(0, _mm_cvtsi128_si32(low));
                put(1, _mm_extract_epi32::<1>(low));
                put(2, _mm_cvtsi128_si32(high));
                put(3, _mm_extract_epi32::<1>(high));
            }
        }
    }
}

/// Four rows of this kind in a row. Each pixel has to wait for the one to its left, which leaves
/// most of the processor idle. So do four at a time, each row one pixel behind the one above.
fn paeth_rows(
    rows: [&mut [[u8; 4]]; 4],
    above: &[[u8; 4]],
    left: [[u8; 4]; 4],
    corner: [u8; 4],
    alpha: u8,
) {
    let [r0, r1, r2, r3] = rows;
    let n = above.len();
    let corners = [corner, left[0], left[1], left[2]];
    #[cfg(target_arch = "x86_64")]
    if n >= 8 && std::is_x86_feature_detected!("avx2") {
        // The left and right ends, where not all four rows have a pixel, one by one.
        let end = |to: &mut [[u8; 4]], above: &[[u8; 4]], i: usize, from: usize, until: usize| {
            let (left, corner) = match from {
                0 => (left[i], corners[i]),
                _ => (to[from - 1], above[from - 1]),
            };
            paeth(
                &mut to[from..until],
                &above[from..until],
                left,
                corner,
                alpha,
            );
        };
        end(r0, above, 0, 0, 4);
        end(r1, r0, 1, 0, 3);
        end(r2, r1, 2, 0, 2);
        end(r3, r2, 3, 0, 1);
        // SAFETY: the processor has the feature, and all rows have the same length.
        unsafe { rows::paeth_wave([&mut *r0, &mut *r1, &mut *r2, &mut *r3], above, alpha) };
        end(r1, r0, 1, n - 1, n);
        end(r2, r1, 2, n - 2, n);
        end(r3, r2, 3, n - 3, n);
        return;
    }
    let _ = n;
    paeth(r0, above, left[0], corners[0], alpha);
    paeth(r1, r0, left[1], corners[1], alpha);
    paeth(r2, r1, left[2], corners[2], alpha);
    paeth(r3, r2, left[3], corners[3], alpha);
}

#[cfg(not(target_arch = "x86_64"))]
mod rows {
    fn each(
        to: &mut [[u8; 4]],
        above: &[[u8; 4]],
        mut left: [u8; 4],
        mut corner: [u8; 4],
        alpha: u8,
        guess: impl Fn(u8, u8, u8) -> u8,
    ) {
        for (to, above) in to.iter_mut().zip(above) {
            for c in 0..4 {
                to[c] = to[c].wrapping_add(guess(left[c], above[c], corner[c]));
            }
            to[3] |= alpha;
            (left, corner) = (*to, *above);
        }
    }
    pub fn sub(to: &mut [[u8; 4]], mut left: [u8; 4], alpha: u8) {
        for to in to {
            for c in 0..4 {
                to[c] = to[c].wrapping_add(left[c]);
            }
            to[3] |= alpha;
            left = *to;
        }
    }
    pub fn average(to: &mut [[u8; 4]], above: &[[u8; 4]], left: [u8; 4], alpha: u8) {
        each(to, above, left, [0; 4], alpha, |a, b, _| a.midpoint(b));
    }
    pub fn paeth(to: &mut [[u8; 4]], above: &[[u8; 4]], left: [u8; 4], corner: [u8; 4], alpha: u8) {
        each(to, above, left, corner, alpha, |a, b, c| {
            let p = i32::from(a) + i32::from(b) - i32::from(c);
            let [pa, pb, pc] = [a, b, c].map(|v| (p - i32::from(v)).abs());
            if pa <= pb && pa <= pc {
                a
            } else if pb <= pc {
                b
            } else {
                c
            }
        });
    }
}
use rows::{average, paeth, sub};

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(w: usize, h: usize, rgb: bool, filter: png::Filter, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
        enc.set_color(if rgb {
            png::ColorType::Rgb
        } else {
            png::ColorType::Rgba
        });
        enc.set_filter(filter);
        enc.write_header()
            .unwrap()
            .write_image_data(pixels)
            .unwrap();
        out
    }

    #[test]
    fn every_filter_and_size_gives_the_original() {
        use png::Filter::*;
        let mut x = 0x9e37_79b9u32;
        for (w, h) in [(1, 1), (3, 2), (5, 9), (130, 40), (1023, 131)] {
            for (rgb, solid) in [(true, true), (false, false), (false, true)] {
                let channels = if rgb { 3 } else { 4 };
                let mut pixels: Vec<u8> = (0..w * h * channels)
                    .map(|i| {
                        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        (i / 7) as u8 ^ (x >> [24, 29, 31][i / 999 % 3]) as u8
                    })
                    .collect();
                if solid && !rgb {
                    pixels.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
                }
                let expected: Vec<u8> = (pixels.chunks(channels))
                    .flat_map(|p| [p[0], p[1], p[2], if rgb { 255 } else { p[3] }])
                    .collect();
                for filter in [NoFilter, Sub, Up, Avg, Paeth, Adaptive] {
                    let file = encode(w, h, rgb, filter, &pixels);
                    let (out, opaque) = decode(&file).unwrap();
                    assert!(out == expected, "{w}x{h} {rgb} {filter:?}");
                    assert_eq!(opaque, expected.chunks(4).all(|p| p[3] == 255));
                    let mut filtered = vec![0; (1 + w * channels) * h];
                    assert!(inflate::zlib(&data(&file).unwrap(), &mut filtered));
                    for columns in 1..=w.min(5) {
                        let (out, _) = unfilter_with(&filtered, w, h, rgb, columns).unwrap();
                        assert!(out == expected, "{w}x{h} {filter:?} {columns}");
                    }
                }
            }
        }
    }

    #[test]
    fn large_images_use_several_threads_by_themselves() {
        let pixels: Vec<u8> = (0..640 * 480 * 3usize)
            .map(|i| (i * i / 977) as u8)
            .collect();
        let (out, opaque) = decode(&encode(640, 480, true, png::Filter::Paeth, &pixels)).unwrap();
        assert!(
            opaque
                && out
                    .chunks(4)
                    .eq(pixels.chunks(3).map(|p| [p[0], p[1], p[2], 255]))
        );
    }

    #[test]
    fn damaged_files_are_refused() {
        let good = encode(40, 30, true, png::Filter::Adaptive, &[9; 3600]);
        assert!(decode(&good).is_some());
        for i in 8..good.len() - 12 {
            let mut bad = good.clone();
            bad[i] ^= 4;
            assert!(decode(&bad).is_none(), "{i}");
            assert!(decode(&good[..i]).is_none());
        }
    }
}
