//! Kitty graphics payloads that arrive as a file or shared memory object instead of PTY data.
//!
//! Everything is read with `pread` rather than mapped: a client that truncates the object while
//! it is being read then causes a short read, not a SIGBUS in the terminal.
use crate::graphics::*;
use std::{
    fs::File,
    os::unix::fs::{FileExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

pub struct Transfer {
    file: File,
    offset: u64,
    len: usize,
    // Temporary files are removed once read, as the protocol asks.
    remove: Option<PathBuf>,
}
impl Drop for Transfer {
    fn drop(&mut self) {
        if let Some(path) = self.remove.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(target_os = "linux")]
fn open_shm(name: &str) -> Option<File> {
    use std::os::fd::FromRawFd;
    if name.trim_start_matches('/').contains('/') {
        return None;
    }
    let name = std::ffi::CString::new(name).ok()?;
    // SAFETY: name is NUL-terminated, and the new descriptor is owned by the returned File.
    unsafe {
        let fd = libc::shm_open(name.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC, 0);
        if fd < 0 {
            return None;
        }
        // The terminal owns the object from here on. The open descriptor keeps the data.
        libc::shm_unlink(name.as_ptr());
        Some(File::from_raw_fd(fd))
    }
}
// Shared memory descriptors cannot be read with pread on macOS. Clients fall back to t=d.
#[cfg(not(target_os = "linux"))]
fn open_shm(_: &str) -> Option<File> {
    None
}

/// Resolve symlinks first, so that a link cannot lead to a device or a kernel file.
fn open_file(name: &str) -> Option<(File, PathBuf)> {
    if !name.starts_with('/') {
        return None;
    }
    let path = std::fs::canonicalize(name).ok()?;
    let denied = ["/proc", "/sys", "/dev"]
        .iter()
        .any(|d| path.starts_with(d));
    if denied && !path.starts_with("/dev/shm") {
        return None;
    }
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY)
        .open(&path)
        .ok()?;
    Some((file, path))
}

fn is_temporary(path: &Path) -> bool {
    let named = path
        .to_str()
        .is_some_and(|p| p.contains("tty-graphics-protocol"));
    let tmp = std::fs::canonicalize(std::env::temp_dir()).ok();
    named
        && (path.starts_with("/tmp")
            || path.starts_with("/dev/shm")
            || tmp.is_some_and(|t| path.starts_with(t)))
}

impl Transfer {
    /// `medium` is the value of the `t` key; `size` 0 means everything after `offset`.
    pub fn open(medium: u8, name: &[u8], offset: usize, size: usize) -> Option<Self> {
        let name = std::str::from_utf8(name).ok()?;
        let (file, remove) = match medium {
            b's' => (open_shm(name)?, None),
            b'f' => (open_file(name)?.0, None),
            b't' => {
                let (file, path) = open_file(name)?;
                let temporary = is_temporary(&path);
                (file, temporary.then_some(path))
            }
            _ => return None,
        };
        let meta = file.metadata().ok()?;
        let available = usize::try_from(meta.len()).ok()?.checked_sub(offset)?;
        if !meta.is_file() || size > available {
            return None;
        }
        Some(Self {
            file,
            offset: offset as u64,
            len: if size == 0 { available } else { size },
            remove,
        })
    }

    pub fn read_all(&self) -> Option<Vec<u8>> {
        if self.len > LIMIT {
            return None;
        }
        let mut buf = take_buffer_dirty(self.len);
        self.file.read_exact_at(&mut buf, self.offset).ok()?;
        Some(buf)
    }

    /// Read raw pixels as RGBA, and tell whether all of them are opaque.
    pub fn read_pixels(&self, w: usize, h: usize, rgb: bool) -> Option<(Vec<u8>, bool)> {
        let channels = if rgb { 3 } else { 4 };
        if self.len < size(w, h)? / 4 * channels {
            return None;
        }
        decode_chunks(w * h, |first, dst| {
            let at = self.offset + (first * channels) as u64;
            if !rgb {
                return self.file.read_exact_at(dst, at).is_ok();
            }
            let mut tmp = [0u8; CHUNK_PIXELS * 3];
            let tmp = &mut tmp[..dst.len() / 4 * 3];
            let ok = self.file.read_exact_at(tmp, at).is_ok();
            expand_rgb(tmp, dst);
            ok
        })
        .map(|(px, opaque)| (px, rgb || opaque))
    }
}

/// Pixels per parallel chunk: 64 KiB of output, which stays in the L2 cache. Divisible by 12 so
/// that chunks of RGB and RGBA data both start on a base64 quantum.
const CHUNK_PIXELS: usize = 16_380;

/// Fill an RGBA buffer in parallel. `f(first_pixel, dst)` returns false on bad input.
fn decode_chunks(
    pixels: usize,
    f: impl Fn(usize, &mut [u8]) -> bool + Sync,
) -> Option<(Vec<u8>, bool)> {
    let mut out = take_buffer_dirty(pixels * 4);
    let chunks: Vec<_> = out.chunks_mut(CHUNK_PIXELS * 4).map(Mutex::new).collect();
    let (good, opaque) = (AtomicBool::new(true), AtomicBool::new(true));
    let finished = parallel_for(chunks.len(), &|i| {
        let mut dst = chunks[i].lock().unwrap();
        if !f(i * CHUNK_PIXELS, &mut dst) {
            good.store(false, Ordering::Relaxed);
        } else if opaque.load(Ordering::Relaxed) && !all_opaque(&dst) {
            opaque.store(false, Ordering::Relaxed);
        }
    });
    drop(chunks);
    if !finished || !good.into_inner() {
        return_buffer(out);
        return None;
    }
    Some((out, opaque.into_inner()))
}

/// Decode base64 raw pixels straight to RGBA, in parallel for large images.
pub fn decode_base64_pixels(b64: &[u8], w: usize, h: usize, rgb: bool) -> Option<(Vec<u8>, bool)> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let channels = if rgb { 3 } else { 4 };
    let raw_len = size(w, h)? / 4 * channels;
    if b64.len() != raw_len.div_ceil(3) * 4 {
        return None;
    }
    decode_chunks(w * h, |first, dst| {
        let len = dst.len() / 4 * channels;
        let start = first * channels / 3 * 4;
        let src = &b64[start..start + len.div_ceil(3) * 4];
        if !rgb && len % 3 == 0 {
            return STANDARD.decode_slice(src, dst) == Ok(len);
        }
        // The decoder may need room for the padding of the last quantum.
        let mut tmp = [0u8; CHUNK_PIXELS * 4 + 3];
        let ok = STANDARD.decode_slice(src, &mut tmp) == Ok(len);
        if rgb {
            expand_rgb(&tmp[..len], dst);
        } else {
            dst.copy_from_slice(&tmp[..len]);
        }
        ok
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};

    fn noise(len: usize) -> Vec<u8> {
        let mut x = 0x9e37_79b9u32;
        (0..len)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 24) as u8
            })
            .collect()
    }
    fn rgba(raw: &[u8], rgb: bool) -> Vec<u8> {
        if !rgb {
            return raw.to_vec();
        }
        raw.chunks(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect()
    }

    #[test]
    fn parallel_base64_matches_reference() {
        for (w, h) in [(1, 1), (2, 1), (5, 1), (127, 129), (1023, 65), (640, 480)] {
            for rgb in [true, false] {
                let raw = noise(w * h * if rgb { 3 } else { 4 });
                let b64 = STANDARD.encode(&raw);
                let (px, opaque) = decode_base64_pixels(b64.as_bytes(), w, h, rgb).unwrap();
                assert!(px == rgba(&raw, rgb), "{w}x{h} rgb={rgb}");
                assert_eq!(opaque, px.chunks(4).all(|p| p[3] == 255));
                assert!(decode_base64_pixels(&b64.as_bytes()[1..], w, h, rgb).is_none());
                let mut bad = b64.into_bytes();
                *bad.last_mut().unwrap() = b'!';
                assert!(decode_base64_pixels(&bad, w, h, rgb).is_none());
            }
        }
    }

    #[test]
    fn files_are_read_and_only_marked_temporaries_removed() {
        let dir = std::env::temp_dir();
        let raw = noise(640 * 200 * 3 + 7);
        for (name, medium, kept) in [
            ("plain", b'f', true),
            ("plain", b't', true),
            ("tty-graphics-protocol", b'f', true),
            ("tty-graphics-protocol", b't', false),
        ] {
            let path = dir.join(format!("kt-{}-{name}", std::process::id()));
            std::fs::write(&path, &raw).unwrap();
            let bytes = path.to_str().unwrap().as_bytes();
            let t = Transfer::open(medium, bytes, 7, 0).unwrap();
            assert!(t.read_pixels(640, 200, true).unwrap().0 == rgba(&raw[7..], true));
            assert!(t.read_pixels(640, 201, true).is_none());
            assert!(t.read_all().unwrap() == raw[7..]);
            drop(t);
            assert_eq!(path.exists(), kept, "{name} {}", medium as char);
            assert!(!kept || Transfer::open(medium, bytes, 0, raw.len() + 1).is_none());
            let _ = std::fs::remove_file(path);
        }
    }

    #[test]
    fn special_files_are_refused() {
        let link = std::env::temp_dir().join(format!("kt-link-{}", std::process::id()));
        std::os::unix::fs::symlink("/dev/zero", &link).unwrap();
        for name in [
            "/dev/zero",
            "/proc/self/environ",
            "/tmp",
            "relative",
            "/none",
            link.to_str().unwrap(),
        ] {
            assert!(
                Transfer::open(b'f', name.as_bytes(), 0, 0).is_none(),
                "{name}"
            );
        }
        assert!(Transfer::open(b's', b"/../etc/passwd", 0, 0).is_none());
        std::fs::remove_file(link).unwrap();
    }
}
