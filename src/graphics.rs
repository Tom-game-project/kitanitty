use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

pub const CW: usize = 10;
pub const CH: usize = 20;
pub const LIMIT: usize = 64 << 20;
pub const FULL_SRC: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
pub fn size(w: usize, h: usize) -> Option<usize> {
    (w > 0 && h > 0 && w <= 8192 && h <= 8192 && w * h <= LIMIT / 4).then(|| w * h * 4)
}
#[derive(Debug)]
pub struct Image {
    pub key: u64,
    pub w: usize,
    pub h: usize,
    pub pixels: Vec<u8>,
    pub rgb: bool,
}
impl Image {
    pub fn new(w: usize, h: usize, pixels: Vec<u8>) -> Option<Arc<Self>> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let len = size(w, h)?;
        let rgb = pixels.len() == len / 4 * 3;
        if !rgb && pixels.len() != len {
            return None;
        }
        Some(Arc::new(Self {
            key: NEXT.fetch_add(1, Ordering::Relaxed),
            w,
            h,
            pixels,
            rgb,
        }))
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
        let mut bytes: usize = self.images.iter().map(|a| a.image.pixels.len()).sum();
        while self.images.len() >= 1024 || bytes + p.image.pixels.len() > 2 * LIMIT {
            bytes -= self.images.remove(0).image.pixels.len();
        }
        self.images.push(p);
    }
    pub fn shift_images(&mut self, top: usize, bottom: usize, delta: i32) {
        self.images.retain_mut(|p| {
            if p.y <= bottom as i32 && (top == 0 || p.y >= top as i32) {
                p.y += delta;
                return p.y <= bottom as i32 && p.y + p.h.div_ceil(CH) as i32 > top as i32;
            }
            true
        });
    }
}
