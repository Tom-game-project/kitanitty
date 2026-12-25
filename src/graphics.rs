use std::{
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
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

pub fn all_opaque(rgba: &[u8]) -> bool {
    // Checked per block, so an image with early transparency exits quickly.
    rgba.chunks(4096).all(|block| {
        block
            .as_chunks::<4>()
            .0
            .iter()
            .fold(255, |acc, px| acc & px[3])
            == 255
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
}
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
