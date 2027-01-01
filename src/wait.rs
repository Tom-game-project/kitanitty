//! Sleeping until the window or the terminal has something new.
//!
//! SDL wakes a thread that waits for events by sending a message through the display server and
//! back. Waiting for the connection to the server and for a pipe at the same time needs no such
//! detour, so output is on the screen sooner.

use crate::io::WakePipe;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn SDL_GetVersion(version: *mut [u8; 3]);
    fn SDL_GetWindowWMInfo(window: *mut c_void, info: *mut WmInfo) -> c_int;
}

/// `SDL_SysWMinfo`: the union takes 64 bytes and starts with the display for X11 and Wayland.
#[repr(C)]
struct WmInfo {
    version: [u8; 3],
    subsystem: c_int,
    display: *mut c_void,
    rest: [u64; 15],
}
const X11: c_int = 2;
const WAYLAND: c_int = 6;

type Call = unsafe extern "C" fn(*mut c_void) -> c_int;

enum Server {
    X11 {
        /// Sends what is queued, and counts the events that were received already.
        pending: Call,
    },
    Wayland {
        prepare_read: Call,
        cancel_read: Call,
        flush: Call,
    },
}

/// What ended the wait.
#[derive(Debug, PartialEq)]
pub enum Woken {
    /// Only the terminal: there is no need to look for window events first.
    Terminal,
    Window,
}

pub struct Waiter {
    server: Server,
    display: *mut c_void,
    fd: c_int,
    /// Last sign of life from the window. Input methods answer to keys on a connection that only
    /// SDL knows, so look often for a while.
    active: Option<Instant>,
}

/// A function of a library that SDL has loaded.
fn function(library: &CStr, name: &CStr) -> Option<Call> {
    // SAFETY: both are C strings. The library stays loaded, because the handle is never closed.
    // All functions looked up here take the display and return an int, or nothing, which is
    // ignored.
    unsafe {
        let handle = libc::dlopen(library.as_ptr(), libc::RTLD_LAZY | libc::RTLD_NOLOAD);
        if handle.is_null() {
            return None;
        }
        let address = libc::dlsym(handle, name.as_ptr() as *const c_char);
        (!address.is_null()).then(|| std::mem::transmute::<*mut c_void, Call>(address))
    }
}

impl Waiter {
    /// None if the window belongs to another kind of display server. SDL has to wait then.
    ///
    /// # Safety
    /// `window` is a valid SDL window that outlives the result, which stays on its thread.
    pub unsafe fn new(window: *mut c_void) -> Option<Self> {
        let mut info = WmInfo {
            version: [0; 3],
            subsystem: 0,
            display: std::ptr::null_mut(),
            rest: [0; 15],
        };
        // SAFETY: `info` is larger than the structure SDL fills in, and names its version.
        unsafe {
            SDL_GetVersion(&mut info.version);
            if SDL_GetWindowWMInfo(window, &mut info) == 0 || info.display.is_null() {
                return None;
            }
        }
        let (server, get_fd) = match info.subsystem {
            X11 => {
                let get = |name| function(c"libX11.so.6", name);
                let pending = get(c"XPending")?;
                (Server::X11 { pending }, get(c"XConnectionNumber")?)
            }
            WAYLAND => {
                let get = |name| function(c"libwayland-client.so.0", name);
                let server = Server::Wayland {
                    prepare_read: get(c"wl_display_prepare_read")?,
                    cancel_read: get(c"wl_display_cancel_read")?,
                    flush: get(c"wl_display_flush")?,
                };
                (server, get(c"wl_display_get_fd")?)
            }
            _ => return None,
        };
        // SAFETY: the display is open as long as the window exists.
        let fd = unsafe { get_fd(info.display) };
        (fd >= 0).then_some(Self {
            server,
            display: info.display,
            fd,
            active: None,
        })
    }

    /// Call this only after SDL reported that it has no more events.
    pub fn wait(&mut self, pipe: &WakePipe, mut wait_ms: c_int) -> Woken {
        let recent = |t: Instant| t.elapsed() < Duration::from_millis(500);
        if self.active.is_some_and(recent) {
            wait_ms = wait_ms.min(8);
        }
        let mut fds = [self.fd, pipe.read_fd()].map(|fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
        // SAFETY: the display is open, `fds` holds two entries, and a prepared read is always
        // cancelled, on this thread. SDL reads the events itself afterwards.
        unsafe {
            match &self.server {
                Server::X11 { pending } => {
                    if pending(self.display) > 0 {
                        return Woken::Window;
                    }
                    libc::poll(fds.as_mut_ptr(), 2, wait_ms);
                }
                Server::Wayland {
                    prepare_read,
                    cancel_read,
                    flush,
                } => {
                    // Fails while events are queued that were not dispatched yet.
                    if prepare_read(self.display) != 0 {
                        return Woken::Window;
                    }
                    flush(self.display);
                    libc::poll(fds.as_mut_ptr(), 2, wait_ms);
                    cancel_read(self.display);
                }
            }
        }
        if fds[0].revents != 0 {
            self.active = Some(Instant::now());
        }
        if fds[1].revents != 0 {
            pipe.drain();
            if fds[0].revents == 0 {
                return Woken::Terminal;
            }
        }
        Woken::Window
    }
}
