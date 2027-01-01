use std::{
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

pub const CW: usize = 10;
pub const CH: usize = 20;
pub const LIMIT: usize = 64 << 20;
pub const FULL_SRC: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

pub fn size(w: usize, h: usize) -> Option<usize> {
    (w > 0 && h > 0 && w <= 8192 && h <= 8192 && w * h <= LIMIT / 4).then(|| w * h * 4)
}

// Reusable buffer pool for image frames and chunk staging (>= 32 KiB) to avoid
// repeated allocator/mmap page-fault churn across multi-tile frames. Bounded by
// total bytes; the oldest buffers go first so a resolution change cannot pin memory.
struct BufferPool {
    items: Vec<Vec<u8>>,
    bytes: usize,
}
static PIXEL_POOL: Mutex<BufferPool> = Mutex::new(BufferPool {
    items: Vec::new(),
    bytes: 0,
});
const POOL_MIN: usize = 32 << 10;
const POOL_MAX_BUF: usize = 64 << 20;
pub const POOL_MAX_BYTES: usize = 128 << 20;

fn take_pooled(len: usize) -> Option<Vec<u8>> {
    if !(POOL_MIN..=POOL_MAX_BUF).contains(&len) {
        return None;
    }
    let mut pool = PIXEL_POOL.lock().ok()?;
    // Newest first: its pages are the most likely to be cached.
    let pos = pool
        .items
        .iter()
        .rposition(|v| v.capacity() >= len && v.capacity() <= len.saturating_mul(2))?;
    let buf = pool.items.remove(pos);
    pool.bytes -= buf.capacity();
    Some(buf)
}

pub fn take_buffer_dirty(len: usize) -> Vec<u8> {
    let Some(mut buf) = take_pooled(len) else {
        return vec![0u8; len];
    };
    buf.resize(len, 0);
    buf
}

pub fn take_buffer_zeroed(len: usize) -> Vec<u8> {
    let Some(mut buf) = take_pooled(len) else {
        return vec![0u8; len];
    };
    buf.clear();
    buf.resize(len, 0);
    buf
}

pub fn return_buffer(buf: Vec<u8>) {
    if !(POOL_MIN..=POOL_MAX_BUF).contains(&buf.capacity()) {
        return;
    }
    let mut evicted = Vec::new();
    if let Ok(mut pool) = PIXEL_POOL.lock() {
        while pool.bytes + buf.capacity() > POOL_MAX_BYTES {
            let old = pool.items.remove(0);
            pool.bytes -= old.capacity();
            evicted.push(old);
        }
        pool.bytes += buf.capacity();
        pool.items.push(buf);
    }
}

#[cfg(test)]
pub fn pooled_bytes() -> usize {
    PIXEL_POOL.lock().unwrap().bytes
}

// Lightweight shared worker pool for parallel image decoding (PNG tiles, Sixel bands).
type Job = Box<dyn FnOnce() + Send + 'static>;

struct WorkerPool {
    workers: usize,
    queue: Mutex<VecDeque<Job>>,
    wake: Condvar,
}

pub fn worker_count() -> usize {
    static WORKERS: OnceLock<usize> = OnceLock::new();
    *WORKERS.get_or_init(|| {
        std::thread::available_parallelism()
            .map_or(4, |n| n.get())
            .clamp(2, 8)
    })
}

fn worker_pool() -> &'static WorkerPool {
    static POOL: OnceLock<&'static WorkerPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let workers = worker_count();
        let pool: &'static WorkerPool = Box::leak(Box::new(WorkerPool {
            workers,
            queue: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
        }));
        for _ in 0..pool.workers {
            let _ = std::thread::Builder::new()
                .name("kt-img".into())
                .spawn(move || {
                    loop {
                        let job = {
                            let mut q = pool.queue.lock().unwrap();
                            while q.is_empty() {
                                q = pool.wake.wait(q).unwrap();
                            }
                            q.pop_front()
                        };
                        if let Some(job) = job {
                            // A panicking job must not shrink the pool.
                            let _ = catch_unwind(AssertUnwindSafe(job));
                        }
                    }
                });
        }
        pool
    })
}

pub fn spawn_decode(job: impl FnOnce() + Send + 'static) {
    let pool = worker_pool();
    let mut q = pool.queue.lock().unwrap();
    q.push_back(Box::new(job));
    pool.wake.notify_one();
}

/// Lend the calling thread to the pool for one queued job, instead of sleeping.
pub fn run_queued_job() -> bool {
    let job = worker_pool().queue.lock().unwrap().pop_front();
    let found = job.is_some();
    if let Some(job) = job {
        let _ = catch_unwind(AssertUnwindSafe(job));
    }
    found
}

struct Batch {
    next: AtomicUsize,
    count: usize,
    func: *const (dyn Fn(usize) + Sync),
    failed: AtomicBool,
    done: Mutex<usize>,
    cv: Condvar,
}
// SAFETY: `func` is Sync, and `parallel_for` keeps it alive while any index is running.
unsafe impl Send for Batch {}
unsafe impl Sync for Batch {}
impl Batch {
    fn work(&self) {
        loop {
            let i = self.next.fetch_add(1, Ordering::Relaxed);
            if i >= self.count {
                return;
            }
            // SAFETY: index i is not counted as done yet, so `parallel_for` is still waiting.
            let func = unsafe { &*self.func };
            if catch_unwind(AssertUnwindSafe(|| func(i))).is_err() {
                self.failed.store(true, Ordering::Relaxed);
            }
            let mut done = self.done.lock().unwrap();
            *done += 1;
            if *done == self.count {
                self.cv.notify_all();
            }
        }
    }
}

/// Run `f(0..count)` on the worker pool and the calling thread. Borrowed data is safe to use:
/// this returns only after every index finished, even when one panics (reported as `false`).
/// The caller claims work itself, so nesting inside a pool job cannot deadlock.
pub fn parallel_for(count: usize, f: &(dyn Fn(usize) + Sync)) -> bool {
    if count == 0 {
        return true;
    }
    let func: *const (dyn Fn(usize) + Sync + '_) = f;
    let batch = Arc::new(Batch {
        next: AtomicUsize::new(0),
        count,
        // SAFETY: only the lifetime is erased. Late helpers never touch `func` once all
        // indices are claimed, and this function outlives every claimed index.
        func: unsafe {
            std::mem::transmute::<
                *const (dyn Fn(usize) + Sync + '_),
                *const (dyn Fn(usize) + Sync + 'static),
            >(func)
        },
        failed: AtomicBool::new(false),
        done: Mutex::new(0),
        cv: Condvar::new(),
    });
    let helpers = worker_count().min(count - 1);
    if helpers > 0 {
        let pool = worker_pool();
        let mut q = pool.queue.lock().unwrap();
        for _ in 0..helpers {
            let batch = Arc::clone(&batch);
            // Ahead of whole-image jobs: someone is waiting for this batch.
            q.push_front(Box::new(move || batch.work()));
        }
        pool.wake.notify_all();
    }
    batch.work();
    let mut done = batch.done.lock().unwrap();
    while *done < count {
        done = batch.cv.wait(done).unwrap();
    }
    !batch.failed.load(Ordering::Relaxed)
}

/// Expand packed RGB to RGBA. `dst` holds exactly four bytes per source pixel.
pub fn expand_rgb(src: &[u8], dst: &mut [u8]) {
    #[cfg(target_arch = "x86_64")]
    let (src, dst) = if src.len() >= 48 && std::is_x86_feature_detected!("ssse3") {
        let blocks = (src.len() / 48).min(dst.len() / 64);
        // SAFETY: SSSE3 was detected above, and both slices contain every block.
        unsafe { expand_blocks(&src[..blocks * 48], &mut dst[..blocks * 64]) };
        (&src[blocks * 48..], &mut dst[blocks * 64..])
    } else {
        (src, dst)
    };
    let dst = dst.as_chunks_mut::<4>().0;
    let n = dst.len().min(src.len() / 3);
    let Some(last) = n.checked_sub(1) else {
        return;
    };
    // Overlapping 4-byte loads: one load, one OR and one store per pixel.
    for (i, px) in dst[..last].iter_mut().enumerate() {
        let word = u32::from_le_bytes(src[i * 3..i * 3 + 4].try_into().unwrap());
        *px = (word | 0xff00_0000).to_le_bytes();
    }
    let tail = &src[last * 3..];
    dst[last] = [tail[0], tail[1], tail[2], 255];
}

// Four shuffles expand 16 pixels. Load the last vector four bytes earlier
// so even an exactly sized input never reads into the next page.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
unsafe fn expand_blocks(src: &[u8], dst: &mut [u8]) {
    use std::arch::x86_64::*;
    let mask = _mm_setr_epi8(0, 1, 2, -1, 3, 4, 5, -1, 6, 7, 8, -1, 9, 10, 11, -1);
    let last = _mm_setr_epi8(4, 5, 6, -1, 7, 8, 9, -1, 10, 11, 12, -1, 13, 14, 15, -1);
    let alpha = _mm_set1_epi32(0xff000000u32 as i32);
    for (rgb, rgba) in src
        .as_chunks::<48>()
        .0
        .iter()
        .zip(dst.as_chunks_mut::<64>().0)
    {
        for (offset, shuffle, out) in [(0, mask, 0), (12, mask, 16), (24, mask, 32), (32, last, 48)]
        {
            // SAFETY: unaligned 16 byte loads and stores end within the fixed-size blocks.
            unsafe {
                let v = _mm_loadu_si128(rgb.as_ptr().add(offset).cast());
                _mm_storeu_si128(
                    rgba.as_mut_ptr().add(out).cast(),
                    _mm_or_si128(_mm_shuffle_epi8(v, shuffle), alpha),
                );
            }
        }
    }
}

#[test]
fn rgb_expansion_blocks_and_tails() {
    let src: Vec<_> = (0..400).map(|i| (i * 53) as u8).collect();
    for len in 0..=393 {
        let mut dst = [42; 540];
        expand_rgb(&src[1..1 + len], &mut dst[3..]);
        for i in 0..len / 3 {
            assert_eq!(dst[3 + i * 4..6 + i * 4], src[1 + i * 3..4 + i * 3]);
            assert_eq!(dst[6 + i * 4], 255);
        }
        assert!(dst[3 + len / 3 * 4..].iter().all(|b| *b == 42));
    }
}

pub fn all_opaque(rgba: &[u8]) -> bool {
    // Checked per block, so an image with early transparency exits quickly.
    rgba.chunks(4096).all(|block| {
        let pixels = block.as_chunks::<4>().0.iter();
        // Whole pixels are much faster to combine than every fourth byte.
        let all = pixels.fold(u32::MAX, |all, px| all & u32::from_ne_bytes(*px));
        all.to_ne_bytes()[3] == 255
    })
}

#[derive(Debug)]
struct PendingSignal {
    done: Mutex<bool>,
    cv: Condvar,
}

#[derive(Debug)]
pub struct Image {
    pub key: u64,
    pub w: usize,
    pub h: usize,
    storage: OnceLock<Option<Vec<u8>>>,
    signal: Option<PendingSignal>,
    pub rgb: bool,
    pub opaque: bool,
    // Set when decoding finds that an RGBA image has no transparency after all.
    found_opaque: AtomicBool,
}
impl Drop for Image {
    fn drop(&mut self) {
        if let Some(Some(buf)) = self.storage.take() {
            return_buffer(buf);
        }
    }
}
static NEXT: AtomicU64 = AtomicU64::new(1);
impl Image {
    pub fn is_ready(&self) -> bool {
        self.storage.get().is_some()
    }
    pub fn is_opaque(&self) -> bool {
        self.opaque || self.found_opaque.load(Ordering::Relaxed)
    }
    /// Decoding finished without producing pixels.
    pub fn failed(&self) -> bool {
        matches!(self.storage.get(), Some(None))
    }
    pub fn byte_len(&self) -> usize {
        self.w * self.h * if self.rgb { 3 } else { 4 }
    }
    pub fn pixels(&self) -> Option<&[u8]> {
        if let Some(opt) = self.storage.get() {
            return opt.as_deref();
        }
        if let Some(sig) = &self.signal {
            let mut done = sig.done.lock().unwrap();
            while !*done {
                done = sig.cv.wait(done).unwrap();
            }
        }
        self.storage.get().and_then(|opt| opt.as_deref())
    }
    pub fn new(w: usize, h: usize, pixels: Vec<u8>) -> Option<Arc<Self>> {
        let len = size(w, h)?;
        let rgb = pixels.len() == len / 4 * 3;
        if !rgb && pixels.len() != len {
            return None;
        }
        Some(Self::from_validated(w, h, pixels, rgb, rgb))
    }
    pub fn new_rgba(w: usize, h: usize, pixels: Vec<u8>, opaque: bool) -> Option<Arc<Self>> {
        let len = size(w, h)?;
        if pixels.len() != len {
            return None;
        }
        Some(Self::from_validated(w, h, pixels, false, opaque))
    }
    pub fn new_async(
        w: usize,
        h: usize,
        rgb: bool,
        opaque: bool,
        // Returns the pixels and whether all of them are opaque.
        decode: impl FnOnce() -> Option<(Vec<u8>, bool)> + Send + 'static,
    ) -> Option<Arc<Self>> {
        let _ = size(w, h)?;
        let img = Arc::new(Self {
            key: NEXT.fetch_add(1, Ordering::Relaxed),
            w,
            h,
            storage: OnceLock::new(),
            signal: Some(PendingSignal {
                done: Mutex::new(false),
                cv: Condvar::new(),
            }),
            rgb,
            opaque,
            found_opaque: AtomicBool::new(false),
        });
        let target = Arc::clone(&img);
        spawn_decode(move || {
            let expected = target.byte_len();
            // A panic must still signal completion: the window thread waits for it.
            let res = catch_unwind(AssertUnwindSafe(decode))
                .ok()
                .flatten()
                .filter(|(v, _)| v.len() == expected);
            if res.as_ref().is_some_and(|r| r.1) {
                target.found_opaque.store(true, Ordering::Relaxed);
            }
            let res = res.map(|r| r.0);
            let _ = target.storage.set(res);
            if let Some(sig) = &target.signal {
                let mut done = sig.done.lock().unwrap();
                *done = true;
                sig.cv.notify_all();
            }
        });
        Some(img)
    }
    fn from_validated(w: usize, h: usize, pixels: Vec<u8>, rgb: bool, opaque: bool) -> Arc<Self> {
        let storage = OnceLock::new();
        let _ = storage.set(Some(pixels));
        Arc::new(Self {
            key: NEXT.fetch_add(1, Ordering::Relaxed),
            w,
            h,
            storage,
            signal: None,
            rgb,
            opaque,
            found_opaque: AtomicBool::new(false),
        })
    }
}
#[derive(Clone, Debug)]
pub struct Placement {
    pub image: Arc<Image>,
    pub x: i32,
    pub y: i32,
    pub w: usize,
    pub h: usize,
    pub src: [f32; 4],
    pub id: u32,
    pub pid: u32,
    pub z: i32,
    /// Set once the image was deleted: how long it may stay on screen without a replacement.
    pub removed: Option<Instant>,
}
/// Longest time a deleted image waits for its replacement.
pub const REMOVAL_HOLD: Duration = Duration::from_secs(1);
/// The same while images keep coming, as in a video or a browser. zellij only draws between two
/// updates of the program, so a busy one can keep the next picture back for seconds.
pub const STREAM_HOLD: Duration = Duration::from_secs(5);
/// ID of Kitty images sent without one. Sixel images use 0.
pub const ANONYMOUS: u32 = u32::MAX;

impl Placement {
    /// `self` hides `old` completely, and nothing can address or reveal `old` separately.
    fn supersedes(&self, old: &Self, cell_w: i32, cell_h: i32) -> bool {
        self.id == old.id
            && matches!(old.id, 0 | ANONYMOUS)
            && self.z >= old.z
            && self.image.is_opaque()
            && !self.image.failed()
            && self.x <= old.x
            && self.y <= old.y
            && self.x * cell_w + self.w as i32 >= old.x * cell_w + old.w as i32
            && self.y * cell_h + self.h as i32 >= old.y * cell_h + old.h as i32
    }
}
impl crate::grid::Grid {
    pub fn place(&mut self, p: Placement) {
        if self.hold_removed {
            self.placed_at = Some(Instant::now());
        }
        let (cw, ch) = (self.cell_w as i32, self.cell_h as i32);
        // Streams without IDs (video players) would otherwise pile up hidden frames. The previous
        // image may have been found opaque only after its asynchronous decode.
        let previous = self.images.last().cloned();
        if let Some(prev) = previous {
            let mut left = self.images.len() - 1;
            self.images.retain(|old| {
                let is_prev = left == 0;
                left = left.saturating_sub(1);
                is_prev || !prev.supersedes(old, cw, ch)
            });
        }
        self.images.retain(|old| !p.supersedes(old, cw, ch));
        self.images.retain(|old| {
            !(old.id == p.id
                && if p.id == 0 {
                    old.x == p.x && old.y == p.y
                } else {
                    p.pid != 0 && p.pid == old.pid
                })
        });
        let mut bytes: usize = self.images.iter().map(|a| a.image.byte_len()).sum();
        while self.images.len() >= 1024 || bytes + p.image.byte_len() > 2 * LIMIT {
            bytes -= self.images.remove(0).image.byte_len();
        }
        self.images.push(p);
    }
    /// Delete images. zellij, when it falls behind, ends a synchronized update after deleting the
    /// old images and sends the new ones in a later update. Showing that would blank the picture,
    /// so within synchronized updates the images are only marked. See `settle_removed`.
    pub fn remove_images(&mut self, gone: impl Fn(&Placement) -> bool) {
        if !self.hold_removed {
            self.images.retain(|p| !gone(p));
            return;
        }
        let now = Instant::now();
        let streaming = (self.placed_at).is_some_and(|t| now.duration_since(t) < STREAM_HOLD);
        let until = now + if streaming { STREAM_HOLD } else { REMOVAL_HOLD };
        for p in self.images.iter_mut().filter(|p| gone(p)) {
            p.removed.get_or_insert(until);
        }
    }
    /// Drop the deleted images that have been replaced or have waited long enough. Text below any
    /// of them means that the program is really done with its pictures: then all go at once.
    pub fn settle_removed(&mut self, now: Instant) {
        if self.images.iter().all(|p| p.removed.is_none()) {
            return;
        }
        let (cw, ch) = (self.cell_w.max(1) as i32, self.cell_h.max(1) as i32);
        let text = self.has_text
            && self.images.iter().filter(|p| p.removed.is_some()).any(|p| {
                let rows = p.y.max(0)..(p.y + (p.h as i32 + ch - 1) / ch).min(self.rows as i32);
                let cols = p.x.max(0)..(p.x + (p.w as i32 + cw - 1) / cw).min(self.cols as i32);
                rows.into_iter().any(|y| {
                    (cols.start..cols.end).any(|x| {
                        let cell = &self.cells[y as usize][x as usize];
                        !cell.is_blank() && !cell.text().trim().is_empty()
                    })
                })
            });
        let area = |p: &Placement| {
            let (x, y) = (p.x * cw, p.y * ch);
            [x, y, x + p.w as i32, y + p.h as i32]
        };
        let live: Vec<(usize, [i32; 4])> = (self.images.iter().enumerate())
            .filter(|(_, p)| p.removed.is_none())
            .map(|(i, p)| (i, area(p)))
            .collect();
        let mut index = 0;
        self.images.retain(|p| {
            let i = index;
            index += 1;
            let Some(until) = p.removed else { return true };
            let a = area(p);
            // Newer images replace it as soon as they touch it, others only if they leave no hole.
            let replaced = live.iter().any(|&(j, b)| {
                if j > i {
                    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
                } else {
                    b[0] <= a[0] && b[1] <= a[1] && b[2] >= a[2] && b[3] >= a[3]
                }
            });
            !text && !replaced && now < until
        });
    }
    /// Time until the first deleted image has to go.
    pub fn removal_due(&self, now: Instant) -> Option<Duration> {
        let first = self.images.iter().filter_map(|p| p.removed).min()?;
        Some(first.saturating_duration_since(now))
    }
    pub fn shift_images(&mut self, top: usize, bottom: usize, delta: i32) {
        let cell_h = self.cell_h.max(1);
        self.images.retain_mut(|p| {
            if p.y <= bottom as i32 && (top == 0 || p.y >= top as i32) {
                p.y += delta;
                return p.y <= bottom as i32 && p.y + p.h.div_ceil(cell_h) as i32 > top as i32;
            }
            true
        });
    }
}
