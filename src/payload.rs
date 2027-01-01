//! Base64 data of Kitty graphics, decoded piece by piece while it arrives.
//!
//! Four characters are three bytes, so for RGB they are one pixel. Large RGB images are turned
//! into RGBA right here, which leaves nothing to do once the last piece is there.
use crate::graphics::{all_opaque, return_buffer, take_buffer_dirty};
use base64::{Engine, engine::general_purpose::STANDARD};

/// Decoding writes up to this much beyond the result.
const SLACK: usize = 32;

#[derive(Default, Debug)]
pub struct Payload {
    out: Vec<u8>,
    len: usize,
    /// Length of the result if it is known, so that there is no need to grow.
    expected: Option<usize>,
    /// RGB becomes RGBA.
    pixels: bool,
    /// Characters of a group that is not complete yet.
    carry: [u8; 4],
    carried: usize,
    padded: bool,
    /// RGBA that is checked for transparency while it is in the cache. Bytes checked so far.
    checked: Option<usize>,
    transparent: bool,
    bad: bool,
}
impl Drop for Payload {
    fn drop(&mut self) {
        return_buffer(std::mem::take(&mut self.out));
    }
}
impl Payload {
    /// For RGB that becomes RGBA of `expected` bytes.
    pub fn rgb(expected: usize) -> Self {
        let mut payload = Self::known(expected, None);
        payload.pixels = true;
        payload
    }
    /// For RGBA of this many bytes.
    pub fn rgba(expected: usize) -> Self {
        Self::known(expected, Some(0))
    }
    fn known(expected: usize, checked: Option<usize>) -> Self {
        let mut payload = Self::bytes(expected);
        payload.expected = Some(expected);
        payload.checked = checked;
        payload
    }
    /// For anything else, of roughly this size.
    pub fn bytes(guess: usize) -> Self {
        let mut payload = Self::default();
        if guess > 0 {
            payload.out = take_buffer_dirty(guess + SLACK);
        }
        payload
    }
    /// Bytes decoded so far.
    pub fn len(&self) -> usize {
        self.len
    }
    /// Decode the next piece. `more` tells whether others will follow.
    pub fn push(&mut self, mut piece: &[u8], more: bool) {
        if self.carried > 0 {
            let n = piece.len().min(4 - self.carried);
            self.carry[self.carried..][..n].copy_from_slice(&piece[..n]);
            self.carried += n;
            piece = &piece[n..];
            if self.carried < 4 {
                return;
            }
            self.carried = 0;
            let group = self.carry;
            self.groups(&group, more);
        }
        let (groups, rest) = piece.split_at(piece.len() / 4 * 4);
        self.groups(groups, more);
        self.carry[..rest.len()].copy_from_slice(rest);
        self.carried = rest.len();
    }
    fn groups(&mut self, groups: &[u8], more: bool) {
        if groups.is_empty() || self.bad {
            return;
        }
        let grown = groups.len() / 4 * if self.pixels { 4 } else { 3 };
        // Nothing may follow padding, or exceed a known length by more than the padding.
        if self.padded || self.expected.is_some_and(|e| self.len + grown > e + 2) {
            self.bad = true;
            return;
        }
        let needed = self.len + grown + SLACK;
        if needed > self.out.len() {
            let least = if more { 192 << 10 } else { 0 };
            let mut larger = take_buffer_dirty(needed.max(self.len * 2).max(least));
            larger[..self.len].copy_from_slice(&self.out[..self.len]);
            return_buffer(std::mem::replace(&mut self.out, larger));
        }
        let to = &mut self.out[self.len..];
        let written = if self.pixels {
            decode_rgb(groups, to)
        } else {
            decode(groups, to)
        };
        match written {
            Some(n) => {
                self.len += n;
                self.padded = n < grown;
                if let Some(from) = self.checked.filter(|_| !self.transparent) {
                    let to = self.len / 4 * 4;
                    self.transparent = !all_opaque(&self.out[from..to]);
                    self.checked = Some(to);
                }
            }
            None => self.bad = true,
        }
    }
    /// The decoded data, and whether these are opaque pixels as far as is known. None if it was
    /// not valid base64 or not of the expected length.
    pub fn finish(mut self) -> Option<(Vec<u8>, bool)> {
        if self.bad || self.carried > 0 || self.expected.is_some_and(|e| e != self.len) {
            return None;
        }
        let mut out = std::mem::take(&mut self.out);
        out.truncate(self.len);
        let opaque = self.pixels || (self.checked.is_some() && !self.transparent);
        Some((out, opaque))
    }
}

/// Decode whole groups, of which only the last may have padding. `to` has room for `SLACK` more
/// bytes than the result. Returns the length of the result.
fn decode(from: &[u8], to: &mut [u8]) -> Option<usize> {
    let done = fast::<false>(from, to);
    let rest = &from[done..];
    let start = done / 4 * 3;
    let n = STANDARD.decode_slice(rest, &mut to[start..]).ok()?;
    Some(start + n)
}

/// The same for RGB to RGBA.
fn decode_rgb(from: &[u8], to: &mut [u8]) -> Option<usize> {
    let done = fast::<true>(from, to);
    let groups = from[done..].as_chunks::<4>().0;
    for (group, to) in groups.iter().zip(to[done..].as_chunks_mut::<4>().0) {
        let mut rgb = [0; 3];
        if STANDARD.decode_slice(group, &mut rgb) != Ok(3) {
            return None;
        }
        to.copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }
    Some(from.len())
}

/// Decodes as much as it can and returns how many characters that were. Stops before anything
/// unusual, and leaves it to others.
fn fast<const RGBA: bool>(from: &[u8], to: &mut [u8]) -> usize {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        // SAFETY: the processor has the feature.
        return unsafe { avx2::<RGBA>(from, to) };
    }
    let _ = (from, to);
    0
}

/// After Wojciech Muła and Daniel Lemire, "Faster Base64 Encoding and Decoding using AVX2
/// Instructions".
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn avx2<const RGBA: bool>(from: &[u8], to: &mut [u8]) -> usize {
    use std::arch::x86_64::*;
    let twice = |a: [i8; 16]| {
        // SAFETY: the array has 16 bytes.
        _mm256_broadcastsi128_si256(unsafe { _mm_loadu_si128(a.as_ptr().cast()) })
    };
    // Every character has a bit in common in both tables if it is not valid.
    let low_table = twice([
        0x15, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x13, 0x1a, 0x1b, 0x1b, 0x1b,
        0x1a,
    ]);
    let high_table = twice([
        0x10, 0x10, 0x01, 0x02, 0x04, 0x08, 0x04, 0x08, 0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x10,
        0x10,
    ]);
    let offsets = twice([0, 16, 19, 4, -65, -65, -71, -71, 0, 0, 0, 0, 0, 0, 0, 0]);
    let order = if RGBA {
        twice([2, 1, 0, -1, 6, 5, 4, -1, 10, 9, 8, -1, 14, 13, 12, -1])
    } else {
        twice([2, 1, 0, 6, 5, 4, 10, 9, 8, 14, 13, 12, -1, -1, -1, -1])
    };
    let together = _mm256_setr_epi32(0, 1, 2, 4, 5, 6, 7, 7);
    let alpha = _mm256_set1_epi32(0xff00_0000u32 as i32);
    let slash = _mm256_set1_epi8(0x2f);
    let size = if RGBA { 32 } else { 24 };
    let blocks = from.len() / 32;
    for i in 0..blocks {
        if i * size + 32 > to.len() {
            return i * 32;
        }
        // SAFETY: both blocks were checked to be within the slices.
        unsafe {
            let text = _mm256_loadu_si256(from.as_ptr().add(i * 32).cast());
            let high = _mm256_and_si256(_mm256_srli_epi32::<4>(text), slash);
            let low = _mm256_and_si256(text, slash);
            let wrong = _mm256_and_si256(
                _mm256_shuffle_epi8(low_table, low),
                _mm256_shuffle_epi8(high_table, high),
            );
            if _mm256_testz_si256(wrong, wrong) == 0 {
                return i * 32;
            }
            let is_slash = _mm256_cmpeq_epi8(text, slash);
            let offset = _mm256_shuffle_epi8(offsets, _mm256_add_epi8(is_slash, high));
            let sixes = _mm256_add_epi8(text, offset);
            let twelves = _mm256_maddubs_epi16(sixes, _mm256_set1_epi32(0x0140_0140));
            let groups = _mm256_madd_epi16(twelves, _mm256_set1_epi32(0x0001_1000));
            let mut bytes = _mm256_shuffle_epi8(groups, order);
            bytes = if RGBA {
                _mm256_or_si256(bytes, alpha)
            } else {
                _mm256_permutevar8x32_epi32(bytes, together)
            };
            _mm256_storeu_si256(to.as_mut_ptr().add(i * size).cast(), bytes);
        }
    }
    blocks * 32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(len: usize) -> Vec<u8> {
        let mut x = 0x9e37_79b9u32;
        (0..len)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 24) as u8
            })
            .collect()
    }
    fn receive(mut payload: Payload, text: &[u8], piece: usize) -> Option<Vec<u8>> {
        for part in text.chunks(piece) {
            payload.push(part, true);
        }
        Some(payload.finish()?.0)
    }

    #[test]
    fn pieces_of_any_size_give_the_original() {
        for len in (0..200).chain([4000, 300_000]) {
            let raw = noise(len);
            let text = STANDARD.encode(&raw).into_bytes();
            let rgba: Vec<u8> = (raw.chunks(3))
                .flat_map(|p| [p[0], *p.get(1).unwrap_or(&0), *p.get(2).unwrap_or(&0), 255])
                .collect();
            for piece in [1, 3, 4, 7, 64, 4096, usize::MAX] {
                let get = |payload| receive(payload, &text, piece);
                assert!(get(Payload::bytes(0)).unwrap() == raw, "{len} {piece}");
                assert!(get(Payload::rgba(len)).unwrap() == raw);
                assert!(get(Payload::rgba(len + 1)).is_none());
                assert!(len == 0 || get(Payload::rgba(len - 1)).is_none());
                let pixels = get(Payload::rgb(rgba.len()));
                assert_eq!(pixels.is_some(), len % 3 == 0, "{len} {piece}");
                assert!(pixels.is_none_or(|p| p == rgba));
            }
        }
    }

    #[test]
    fn transparency_is_noticed_in_any_piece() {
        for transparent in [None, Some(0), Some(77), Some(4999)] {
            let mut raw = [9, 9, 9, 255].repeat(5000);
            if let Some(i) = transparent {
                raw[i * 4 + 3] = 254;
            }
            let text = STANDARD.encode(&raw).into_bytes();
            for piece in [5, 4096, usize::MAX] {
                let mut payload = Payload::rgba(raw.len());
                text.chunks(piece).for_each(|p| payload.push(p, true));
                let (out, opaque) = payload.finish().unwrap();
                assert!(out == raw && opaque == transparent.is_none());
            }
        }
    }

    #[test]
    fn exactly_the_strings_that_the_library_accepts_are_valid() {
        let good = STANDARD.encode(noise(100)).into_bytes();
        for at in [0, 1, 31, 32, 50, 95, 127, good.len() - 2, good.len() - 1] {
            for byte in 0..=255 {
                let mut text = good.clone();
                text[at] = byte;
                let expected = STANDARD.decode(&text).ok();
                assert_eq!(receive(Payload::bytes(0), &text, 1000), expected);
                assert_eq!(receive(Payload::bytes(0), &text, 5), expected);
            }
        }
        for text in ["QQ==QQ==", "QUI=QUJD", "QQ", "QR==", "QUJD=", "===="] {
            assert!(receive(Payload::bytes(0), text.as_bytes(), 4).is_none());
        }
    }
}
