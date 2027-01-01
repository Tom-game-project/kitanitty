//! Reads ahead during heavy output, so that the kernel copies while the I/O thread parses.
//! Otherwise the I/O thread reads by itself: handing data between threads would delay the echo of
//! a key.
use std::{
    collections::VecDeque,
    os::fd::RawFd,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub const BUFFER: usize = 1 << 16;
const BUFFERS: usize = 6;
/// This much within `WINDOW` is heavy output.
const HEAVY: usize = 1 << 17;
const WINDOW: Duration = Duration::from_millis(10);
/// Without output for this long, the I/O thread takes over again.
const PAUSE_MS: i32 = 2;

#[derive(Default)]
struct State {
    full: VecDeque<Vec<u8>>,
    empty: Vec<Vec<u8>>,
    running: bool,
    quit: bool,
}
#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    /// Counts changes, to notice them without the lock.
    changes: AtomicUsize,
}
impl Shared {
    fn announce(&self) {
        self.changes.fetch_add(1, Ordering::Release);
        self.changed.notify_all();
    }
}

pub enum Next {
    Data(Vec<u8>),
    /// Nothing yet.
    Wait,
    /// The caller has to read again, also to learn about the end of the file.
    Stopped,
}
pub struct Pump {
    fd: RawFd,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    active: bool,
    since: Instant,
    bytes: usize,
}
impl Pump {
    /// `fd` must be nonblocking and stay open until the pump is dropped.
    pub fn new(fd: RawFd) -> Self {
        Self {
            fd,
            shared: Arc::default(),
            thread: None,
            active: false,
            since: Instant::now(),
            bytes: 0,
        }
    }
    pub fn active(&self) -> bool {
        self.active
    }
    /// Report output that the I/O thread read. Starts reading ahead when it is a lot.
    pub fn count(&mut self, bytes: usize, now: Instant) {
        if now.duration_since(self.since) > WINDOW {
            (self.since, self.bytes) = (now, 0);
        }
        self.bytes += bytes;
        if self.bytes < HEAVY {
            return;
        }
        self.bytes = 0;
        if self.thread.is_none() {
            let (fd, shared) = (self.fd, Arc::clone(&self.shared));
            shared.state.lock().unwrap().empty = vec![Vec::new(); BUFFERS];
            let thread = std::thread::Builder::new().name("pump".into());
            // Without another thread, everything just stays as it is.
            self.thread = thread.spawn(move || pump(fd, &shared)).ok();
            if self.thread.is_none() {
                return;
            }
        }
        self.active = true;
        self.shared.state.lock().unwrap().running = true;
        self.shared.announce();
    }
    /// Next piece of output, waiting for it up to a millisecond.
    pub fn next(&mut self) -> Next {
        let deadline = Instant::now() + Duration::from_millis(1);
        let mut spins = 0;
        loop {
            let seen = self.shared.changes.load(Ordering::Acquire);
            {
                let mut state = self.shared.state.lock().unwrap();
                if let Some(data) = state.full.pop_front() {
                    return Next::Data(data);
                }
                if !state.running {
                    self.active = false;
                    return Next::Stopped;
                }
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Next::Wait;
                }
                // The next piece takes microseconds, as long as it takes to fall asleep.
                if spins >= 4000 {
                    drop(self.shared.changed.wait_timeout(state, left).unwrap());
                    continue;
                }
            }
            while self.shared.changes.load(Ordering::Acquire) == seen && spins < 4000 {
                std::hint::spin_loop();
                spins += 1;
            }
        }
    }
    pub fn recycle(&self, buffer: Vec<u8>) {
        self.shared.state.lock().unwrap().empty.push(buffer);
        self.shared.announce();
    }
}
impl Drop for Pump {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.quit = true;
        }
        self.shared.announce();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn pump(fd: RawFd, shared: &Shared) {
    loop {
        let mut buffer = {
            let ready = |s: &mut State| !s.quit && !(s.running && !s.empty.is_empty());
            let state = shared.state.lock().unwrap();
            let mut state = shared.changed.wait_while(state, ready).unwrap();
            if state.quit {
                return;
            }
            state.empty.pop().unwrap()
        };
        buffer.resize(BUFFER, 0);
        let n = loop {
            // SAFETY: the buffer is writable, and the owner of the pump keeps the fd open.
            let n = unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) };
            if n >= 0 {
                break n as usize;
            }
            let error = std::io::Error::last_os_error().kind();
            if error == std::io::ErrorKind::Interrupted {
                continue;
            }
            let mut p = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one valid descriptor.
            let more = error == std::io::ErrorKind::WouldBlock
                && unsafe { libc::poll(&mut p, 1, PAUSE_MS) } > 0
                && p.revents & libc::POLLIN != 0;
            if !more {
                break 0;
            }
        };
        buffer.truncate(n);
        let mut state = shared.state.lock().unwrap();
        if n > 0 {
            state.full.push_back(buffer);
        } else {
            state.empty.push(buffer);
            state.running = false;
        }
        drop(state);
        shared.announce();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything arrives in order, whichever thread reads it, across pauses and to the end.
    #[test]
    fn hands_over_without_losing_a_byte() {
        let mut fds = [0; 2];
        // SAFETY: plain pipe calls on descriptors that this test owns.
        unsafe {
            assert_eq!(libc::pipe(fds.as_mut_ptr()), 0);
            libc::fcntl(fds[0], libc::F_SETFL, libc::O_NONBLOCK);
        }
        let expected: Vec<u8> = (0..3_000_000u32).map(|i| (i / 7) as u8).collect();
        let source = expected.clone();
        let writer = std::thread::spawn(move || {
            for part in source.chunks(600_000) {
                // SAFETY: part is readable; the pipe blocks when it is full.
                let mut left = part;
                while !left.is_empty() {
                    let n = unsafe { libc::write(fds[1], left.as_ptr().cast(), left.len()) };
                    left = &left[n as usize..];
                }
                std::thread::sleep(Duration::from_millis(6));
            }
            unsafe { libc::close(fds[1]) };
        });
        let (mut got, mut handovers) = (Vec::new(), 0);
        let mut pump = Pump::new(fds[0]);
        let mut buf = vec![0; BUFFER];
        loop {
            if pump.active() {
                match pump.next() {
                    Next::Data(data) => {
                        got.extend_from_slice(&data);
                        pump.recycle(data);
                    }
                    Next::Wait => {}
                    Next::Stopped => handovers += 1,
                }
                continue;
            }
            // SAFETY: the buffer is writable.
            let n = unsafe { libc::read(fds[0], buf.as_mut_ptr().cast(), buf.len()) };
            match n {
                0 => break,
                1.. => {
                    got.extend_from_slice(&buf[..n as usize]);
                    pump.count(n as usize, Instant::now());
                }
                _ => std::thread::yield_now(),
            }
        }
        writer.join().unwrap();
        drop(pump);
        unsafe { libc::close(fds[0]) };
        assert!(got == expected);
        assert!(handovers >= 2, "{handovers}");
    }
}
