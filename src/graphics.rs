use std::{
    collections::VecDeque,
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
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
// repeated allocator/mmap page-fault churn across multi-tile frames.
static PIXEL_POOL: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());
const POOL_MIN: usize = 32 << 10;
const POOL_MAX_BUF: usize = 16 << 20;
const POOL_MAX_ITEMS: usize = 64;

pub fn take_buffer_dirty(len: usize) -> Vec<u8> {
    if (POOL_MIN..=POOL_MAX_BUF).contains(&len)
        && let Ok(mut pool) = PIXEL_POOL.lock()
        && let Some(pos) = pool
            .iter()
            .position(|v| v.capacity() >= len && v.capacity() <= len.saturating_mul(2))
    {
        let mut buf = pool.swap_remove(pos);
        if buf.len() >= len {
            buf.truncate(len);
        } else {
            buf.resize(len, 0);
        }
        return buf;
    }
    vec![0u8; len]
}

pub fn take_buffer_zeroed(len: usize) -> Vec<u8> {
    if (POOL_MIN..=POOL_MAX_BUF).contains(&len)
        && let Ok(mut pool) = PIXEL_POOL.lock()
        && let Some(pos) = pool
            .iter()
            .position(|v| v.capacity() >= len && v.capacity() <= len.saturating_mul(2))
    {
        let mut buf = pool.swap_remove(pos);
        buf.clear();
        buf.resize(len, 0);
        return buf;
    }
    vec![0u8; len]
}

pub fn return_buffer(buf: Vec<u8>) {
    if buf.capacity() < POOL_MIN || buf.capacity() > POOL_MAX_BUF {
        return;
    }
    if let Ok(mut pool) = PIXEL_POOL.lock()
        && pool.len() < POOL_MAX_ITEMS
    {
        pool.push(buf);
    }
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
                            job();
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

pub fn spawn_batch(jobs: impl IntoIterator<Item = Job>) {
    let pool = worker_pool();
    let mut q = pool.queue.lock().unwrap();
    let before = q.len();
    q.extend(jobs);
    if q.len() > before {
        pool.wake.notify_all();
    }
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
}
impl Drop for Image {
    fn drop(&mut self) {
        if let Some(Some(buf)) = self.storage.take() {
            return_buffer(buf);
        }
    }
}
impl Image {
    pub fn is_ready(&self) -> bool {
        self.storage.get().is_some()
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
        decode: impl FnOnce() -> Option<Vec<u8>> + Send + 'static,
    ) -> Option<Arc<Self>> {
        let _ = size(w, h)?;
        static NEXT: AtomicU64 = AtomicU64::new(1);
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
        });
        let target = Arc::clone(&img);
        spawn_decode(move || {
            let expected = target.byte_len();
            let res = decode().filter(|v| v.len() == expected);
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
        static NEXT: AtomicU64 = AtomicU64::new(1);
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
impl crate::grid::Grid {
    pub fn place(&mut self, p: Placement) {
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
