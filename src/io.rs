//! The I/O thread: owns the terminal state and is the only reader and writer of the PTY.
use crate::{
    grid::Grid,
    pty::Pty,
    pump::{BUFFER, Next, Pump},
    terminal::{Terminal, Update},
};
use std::{
    collections::VecDeque,
    os::fd::RawFd,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

/// Shortest time between frames of ordinary output, for a little of it and for a flood. Output
/// after a pause is shown as soon as no more of it is waiting, so this never delays the echo of a
/// key.
const FRAME: Duration = Duration::from_millis(1);
const FLOOD_FRAME: Duration = Duration::from_millis(6);
const FLOOD: usize = 1 << 15;

/// Unsent answers to terminal queries are dropped beyond this. It takes a program that asks
/// without ever reading, and blocking on it would stop both sides for good.
const REPLY_LIMIT: usize = 1 << 20;

pub struct WakePipe {
    read_fd: RawFd,
    write_fd: RawFd,
}
impl WakePipe {
    pub fn new() -> std::io::Result<Self> {
        let mut fds = [-1; 2];
        // SAFETY: fds has room for two file descriptors.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        for fd in fds {
            // SAFETY: fd is a freshly created valid pipe descriptor.
            unsafe {
                libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK);
                libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
            }
        }
        Ok(Self {
            read_fd: fds[0],
            write_fd: fds[1],
        })
    }
    pub fn notify(&self) {
        // SAFETY: write_fd is a valid nonblocking pipe descriptor.
        unsafe {
            let _ = libc::write(self.write_fd, [1u8].as_ptr().cast(), 1);
        }
    }
    pub fn read_fd(&self) -> RawFd {
        self.read_fd
    }
    pub fn drain(&self) {
        let mut buf = [0u8; 64];
        // SAFETY: buf is writable and read_fd is nonblocking.
        while unsafe { libc::read(self.read_fd, buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
    }
}
impl Drop for WakePipe {
    fn drop(&mut self) {
        // SAFETY: owned pipe descriptors.
        unsafe {
            libc::close(self.read_fd);
            libc::close(self.write_fd);
        }
    }
}

pub enum ControlMsg {
    /// Keyboard, mouse or paste data. Never split by query replies.
    Input(Vec<u8>),
    Resize {
        cols: usize,
        rows: usize,
        cell_w: usize,
        cell_h: usize,
    },
    Scroll(isize),
    ScrollReset,
}

pub struct Frame {
    pub grid: Grid,
    pub app_cursor: bool,
    pub mouse_mode: u16,
    pub mouse_sgr: bool,
    pub bracketed_paste: bool,
    pub focus_events: bool,
    pub on_alt: bool,
    pub title: Option<String>,
    pub clipboard: Option<String>,
}

/// Holds the newest frame only. A slow window skips frames and never holds up the parser.
#[derive(Default)]
pub struct Mailbox {
    slot: Mutex<Slot>,
}
#[derive(Default)]
struct Slot {
    frame: Option<Frame>,
    spare: Vec<Grid>,
    closed: bool,
}
impl Mailbox {
    /// Returns whether the window has to be woken: it has already been if a frame was waiting.
    pub fn publish(&self, mut frame: Frame) -> bool {
        let mut slot = self.slot.lock().unwrap();
        let old = slot.frame.take();
        let wake = old.is_none();
        if let Some(old) = old {
            frame.title = frame.title.or(old.title);
            frame.clipboard = frame.clipboard.or(old.clipboard);
            slot.spare.push(old.grid);
        }
        slot.frame = Some(frame);
        wake
    }
    pub fn spare(&self) -> Option<Grid> {
        self.slot.lock().unwrap().spare.pop()
    }
    pub fn recycle(&self, mut grid: Grid) {
        // Do not keep image buffers alive in an idle grid.
        grid.images.clear();
        self.slot.lock().unwrap().spare.push(grid);
    }
    /// The newest frame, or Err once the terminal is gone and everything was shown.
    pub fn take(&self) -> Result<Option<Frame>, ()> {
        let mut slot = self.slot.lock().unwrap();
        match slot.frame.take() {
            None if slot.closed => Err(()),
            frame => Ok(frame),
        }
    }
}

/// Bytes on their way to the child. The PTY never blocks this thread.
#[derive(Default)]
struct Outgoing(VecDeque<u8>);
impl Outgoing {
    fn reply(&mut self, bytes: &[u8]) {
        if self.0.len() + bytes.len() <= REPLY_LIMIT {
            self.0.extend(bytes);
        }
    }
    fn flush(&mut self, pty: &Pty) {
        while !self.0.is_empty() {
            let bytes = self.0.as_slices().0;
            match pty.try_write(&bytes[..bytes.len().min(65536)]) {
                Ok(0) => return,
                Ok(n) => drop(self.0.drain(..n)),
                // The child is gone; reading reports it.
                Err(_) => self.0.clear(),
            }
        }
        if self.0.capacity() > 65536 {
            self.0 = VecDeque::new();
        }
    }
}

/// Runs until the PTY closes. `wake` tells the window thread to look at the mailbox.
pub fn run(
    mut terminal: Terminal,
    pty: &Pty,
    pipe: &WakePipe,
    control: mpsc::Receiver<ControlMsg>,
    mailbox: &Arc<Mailbox>,
    wake: impl Fn(),
) {
    /// Closes the mailbox on every way out, including a panic.
    struct Close<'a, F: Fn()>(&'a Mailbox, F);
    impl<F: Fn()> Drop for Close<'_, F> {
        fn drop(&mut self) {
            if let Ok(mut slot) = self.0.slot.lock() {
                slot.closed = true;
            }
            (self.1)();
        }
    }
    let _close = Close(mailbox, &wake);
    let mut buf = vec![0u8; BUFFER];
    let mut pump = Pump::new(pty.master);
    let mut replies = Vec::with_capacity(128);
    let mut outgoing = Outgoing::default();
    // SAFETY: the fd is owned by `pty`.
    unsafe {
        libc::fcntl(pty.master, libc::F_SETFL, libc::O_NONBLOCK);
    }
    let mut pending = false;
    let mut last_frame = Instant::now();
    let mut unshown = 0;
    let mut pending_since: Option<Instant> = None;
    let mut removed_at: Option<Instant> = None;
    loop {
        while let Ok(msg) = control.try_recv() {
            match msg {
                ControlMsg::Input(bytes) => outgoing.0.extend(bytes),
                ControlMsg::Resize {
                    cols,
                    rows,
                    cell_w,
                    cell_h,
                } => {
                    terminal.set_cell_size(cell_w, cell_h);
                    terminal.resize(cols, rows);
                    // The child must not redraw for the new size before the grid has it.
                    let _ = pty.resize(cols as u16, rows as u16, cell_w as u16, cell_h as u16);
                    pending = true;
                }
                ControlMsg::Scroll(delta) => pending |= terminal.scroll_view(delta),
                ControlMsg::ScrollReset => pending |= terminal.reset_scroll_view(),
            }
        }
        outgoing.flush(pty);
        let mut ahead = None;
        let n = if pump.active() {
            match pump.next() {
                Next::Data(data) => ahead.insert(data).len() as isize,
                Next::Wait => -1,
                Next::Stopped => continue,
            }
        } else {
            // SAFETY: buf is writable and master is a valid PTY descriptor.
            let n = unsafe { libc::read(pty.master, buf.as_mut_ptr().cast(), buf.len()) };
            if n == 0 {
                break;
            }
            if n < 0 {
                let error = std::io::Error::last_os_error();
                if error.kind() != std::io::ErrorKind::WouldBlock
                    && error.kind() != std::io::ErrorKind::Interrupted
                {
                    break;
                }
            } else {
                pump.count(n as usize, Instant::now());
            }
            n
        };
        let mut bytes = &ahead.as_deref().unwrap_or(&buf)[..n.max(0) as usize];
        unshown += bytes.len();
        let interval = if unshown > FLOOD { FLOOD_FRAME } else { FRAME };
        loop {
            let mut frame_end = false;
            if !bytes.is_empty() {
                replies.clear();
                let (used, changed) = terminal.feed_frame(bytes, &mut replies);
                bytes = &bytes[used..];
                pending |= changed != Update::Unchanged;
                frame_end = changed == Update::FrameEnd;
                if !replies.is_empty() {
                    outgoing.reply(&replies);
                    outgoing.flush(pty);
                }
            }
            // Multiplexers can send deletes before re-transmitting a tile.
            // Hold the previous complete frame briefly, never past a sync boundary.
            if std::mem::take(&mut terminal.removed_image) {
                removed_at.get_or_insert_with(Instant::now);
            }
            if frame_end {
                removed_at = None;
            }
            let now = Instant::now();
            pending |= terminal.grid.removal_due(now) == Some(Duration::ZERO);
            let since = pending.then(|| *pending_since.get_or_insert(now));
            let deferred = removed_at.is_some_and(|t| t.elapsed() < hold(&terminal));
            // Publish before parsing another synchronized frame. Coalesce
            // bursts of ordinary output: nobody sees more frames than the display shows, and a
            // program may write one picture in several pieces.
            if pending
                && !deferred
                && (!terminal.synchronized || terminal.expire_sync(Instant::now()).is_none())
                && (frame_end
                    || (n <= 0 && last_frame.elapsed() >= interval)
                    || since.is_some_and(|t| now.duration_since(t) >= interval))
            {
                removed_at = None;
                terminal.grid.settle_removed(now);
                publish(&mut terminal, mailbox, &wake);
                pending = false;
                pending_since = None;
                last_frame = Instant::now();
                unshown = 0;
            }
            if bytes.is_empty() {
                break;
            }
        }
        if let Some(data) = ahead {
            pump.recycle(data);
        }
        // The pump waits by itself, only briefly.
        if n > 0 || pump.active() {
            continue;
        }
        // Block indefinitely when completely idle; wake immediately on PTY
        // output or UI control messages via the wake pipe.
        let timeout = if let Some(left) = terminal.expire_sync(Instant::now()) {
            Some(left)
        } else if let Some(t) = removed_at.filter(|_| pending) {
            Some(hold(&terminal).saturating_sub(t.elapsed()))
        } else if pending {
            Some(interval.saturating_sub(last_frame.elapsed()))
        } else {
            terminal.grid.removal_due(Instant::now())
        };
        let timeout = timeout.map_or(-1, |t| t.as_micros().div_ceil(1000) as i32);
        let mut fds = [
            libc::pollfd {
                fd: pty.master,
                events: libc::POLLIN
                    | if outgoing.0.is_empty() {
                        0
                    } else {
                        libc::POLLOUT
                    },
                revents: 0,
            },
            libc::pollfd {
                fd: pipe.read_fd,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: both descriptors remain open for the lifetime of this function.
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) } < 0
            && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
        {
            break;
        }
        if fds[1].revents & libc::POLLIN != 0 {
            pipe.drain();
        }
    }
}

/// How long to keep showing the frame before an image removal.
fn hold(terminal: &Terminal) -> Duration {
    Duration::from_millis(if terminal.grid.kitty.receiving() {
        80
    } else {
        16
    })
}

fn publish(terminal: &mut Terminal, mailbox: &Mailbox, wake: &impl Fn()) {
    let mut grid = mailbox
        .spare()
        .unwrap_or_else(|| Grid::new(terminal.grid.cols, terminal.grid.rows, 0));
    terminal.grid.visible_snapshot_into(&mut grid);
    let frame = Frame {
        grid,
        app_cursor: terminal.app_cursor,
        mouse_mode: terminal.mouse_mode,
        mouse_sgr: terminal.mouse_sgr,
        bracketed_paste: terminal.bracketed_paste,
        focus_events: terminal.focus_events,
        on_alt: terminal.on_alt(),
        title: terminal.pending_title.take(),
        clipboard: terminal.pending_clipboard.take(),
    };
    if mailbox.publish(frame) {
        wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the I/O thread for a shell script and hands the newest frame to `check` until it
    /// accepts one.
    fn until(script: &str, input: &[u8], limit: Duration, check: impl Fn(&Frame) -> bool) -> bool {
        let command = ["/bin/sh", "-c", script].map(String::from);
        let pty = Pty::spawn_with(20, 4, 10, 20, None, &command, "xterm").unwrap();
        let (pipe, mailbox) = (WakePipe::new().unwrap(), Arc::new(Mailbox::default()));
        let (tx, rx) = mpsc::channel();
        tx.send(ControlMsg::Input(input.to_vec())).unwrap();
        let (pty, pipe, mailbox) = (&pty, &pipe, &mailbox);
        std::thread::scope(|s| {
            s.spawn(move || run(Terminal::new(20, 4, 10), pty, pipe, rx, mailbox, || {}));
            let start = Instant::now();
            let mut found = false;
            while !found && start.elapsed() < limit {
                match mailbox.take() {
                    Ok(Some(frame)) => found = check(&frame),
                    Ok(None) => std::thread::sleep(Duration::from_millis(1)),
                    Err(()) => break,
                }
            }
            // SAFETY: the child is the process group leader started above.
            unsafe { libc::kill(-pty.child, libc::SIGKILL) };
            found
        })
    }
    fn first_row(f: &Frame) -> String {
        f.grid.cells[0]
            .iter()
            .map(|c| c.text().to_string())
            .collect()
    }

    /// The child floods queries without reading. The terminal used to block on its answers.
    #[test]
    fn unread_replies_do_not_block_output() {
        let script = "stty raw -echo; yes \"$(printf '\\033[6n')\" | head -c 1000000; \
                      printf '\\033[2J\\033[HDONE'; sleep 9";
        assert!(until(script, b"", Duration::from_secs(8), |f| {
            first_row(f).starts_with("DONE")
        }));
    }
    /// A program that dies inside a synchronized update must not freeze the window.
    #[test]
    fn abandoned_synchronized_update_is_shown() {
        let start = Instant::now();
        assert!(until(
            "printf '\\033[?2026hLOST'; sleep 9",
            b"",
            Duration::from_secs(5),
            |f| { first_row(f).starts_with("LOST") }
        ));
        assert!(start.elapsed() >= crate::terminal::SYNC_TIMEOUT.mul_f32(0.9));
    }
    /// Input larger than the PTY buffer arrives complete and in order.
    /// zellij ends an update after deleting the old pictures when it cannot send the new ones yet.
    #[test]
    fn deleted_images_stay_until_replaced() {
        let image = |id: u32| format!("\x1b_Ga=t,q=2,f=24,s=1,v=1,i={id};AAAA\x1b\\");
        let place = |id: u32| format!("\x1b_Ga=p,q=2,i={id},p={id},c=4,r=2,C=1\x1b\\");
        let delete = |id: u32| format!("\x1b_Ga=d,q=2,d=I,i={id}\x1b\\");
        let mut t = Terminal::new(20, 5, 0);
        let mut update = |body: String| {
            t.feed(
                format!("\x1b[?2026h{body}\x1b[?2026l").as_bytes(),
                &mut vec![],
            );
            t.grid.settle_removed(Instant::now());
            (t.grid.images.iter())
                .map(|p| (p.id, p.removed.is_some()))
                .collect::<Vec<_>>()
        };
        assert_eq!(update(image(1) + &place(1)), [(1, false)]);
        assert_eq!(update(delete(1)), [(1, true)]);
        // Unrelated output does not end the wait, the replacement does.
        assert_eq!(update("\x1b[5;1Hstatus\x1b[H".into()), [(1, true)]);
        assert_eq!(update(image(2) + &place(2)), [(2, false)]);
        // Deleting what another image hides or replaces needs no wait.
        assert_eq!(update(image(3) + &place(3) + &delete(2)), [(3, false)]);
        // Text in place of the picture, or clearing the screen, shows at once.
        assert_eq!(update(delete(3)), [(3, true)]);
        assert_eq!(update("$ ".into()), []);
        update("\x1b[2J\x1b[H".to_owned() + &image(4) + &place(4));
        assert_eq!(update(delete(4) + "\x1b[2J"), []);
        // Nothing comes: the deadline ends it.
        update(image(5) + &place(5) + &delete(5));
        let now = Instant::now();
        assert!(t.grid.removal_due(now).unwrap() > Duration::ZERO);
        let later = now + crate::graphics::STREAM_HOLD;
        assert_eq!(t.grid.removal_due(later), Some(Duration::ZERO));
        t.grid.settle_removed(later);
        assert!(t.grid.images.is_empty() && t.grid.removal_due(later).is_none());
        // A picture that stood still for a while does not wait as long.
        t.grid.placed_at = None;
        t.feed(b"\x1b[?2026h", &mut vec![]);
        t.feed((image(7) + &place(7)).as_bytes(), &mut vec![]);
        t.grid.placed_at = None;
        t.feed((delete(7) + "\x1b[?2026l").as_bytes(), &mut vec![]);
        let due = t.grid.removal_due(Instant::now()).unwrap();
        assert!(due <= crate::graphics::REMOVAL_HOLD);
        t.grid.settle_removed(Instant::now() + due);
        assert!(t.grid.images.is_empty());
        // Outside synchronized updates a deletion is final.
        t.feed((image(6) + &place(6) + &delete(6)).as_bytes(), &mut vec![]);
        assert!(t.grid.images.is_empty());
    }
    #[test]
    fn large_input_is_delivered() {
        let input: Vec<u8> = (0..300_000u32).map(|i| b'a' + (i % 23) as u8).collect();
        let script = "stty raw -echo; printf R; sleep 0.2; head -c 300000 | cksum; sleep 9";
        // The child has to be in raw mode first, or the line discipline truncates the input.
        let script = format!("stty raw -echo; {script}");
        let sum = std::process::Command::new("/bin/sh")
            .args(["-c", "i=0; head -c 300000 | cksum"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut c| {
                std::io::Write::write_all(&mut c.stdin.take().unwrap(), &input)?;
                c.wait_with_output()
            })
            .unwrap();
        let sum = String::from_utf8(sum.stdout).unwrap();
        let sum = sum.split_whitespace().next().unwrap().to_owned();
        let command = ["/bin/sh", "-c", &script].map(String::from);
        let pty = Pty::spawn_with(40, 4, 10, 20, None, &command, "xterm").unwrap();
        let (pipe, mailbox) = (WakePipe::new().unwrap(), Arc::new(Mailbox::default()));
        let (tx, rx) = mpsc::channel();
        let (pty, pipe, mailbox) = (&pty, &pipe, &mailbox);
        let ok = std::thread::scope(|s| {
            s.spawn(move || run(Terminal::new(40, 4, 10), pty, pipe, rx, mailbox, || {}));
            let start = Instant::now();
            let (mut sent, mut ok) = (false, false);
            while !ok && start.elapsed() < Duration::from_secs(8) {
                if let Ok(Some(frame)) = mailbox.take() {
                    let row = first_row(&frame);
                    if !sent && row.starts_with('R') {
                        tx.send(ControlMsg::Input(input.clone())).unwrap();
                        pipe.notify();
                        sent = true;
                    }
                    ok = row.contains(&sum);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            // SAFETY: the child is the process group leader started above.
            unsafe { libc::kill(-pty.child, libc::SIGKILL) };
            ok
        });
        assert!(ok);
    }
    #[test]
    fn mailbox_keeps_newest_frame_and_one_shot_events() {
        let frame = |cols, title: Option<&str>| Frame {
            grid: Grid::new(cols, 1, 0),
            app_cursor: false,
            mouse_mode: 0,
            mouse_sgr: false,
            bracketed_paste: false,
            focus_events: false,
            on_alt: false,
            title: title.map(String::from),
            clipboard: None,
        };
        let m = Mailbox::default();
        assert!(m.publish(frame(1, Some("t"))));
        assert!(!m.publish(frame(2, None)));
        let got = m.take().unwrap().unwrap();
        assert_eq!((got.grid.cols, got.title.as_deref()), (2, Some("t")));
        assert_eq!(m.spare().unwrap().cols, 1);
        assert!(m.take().unwrap().is_none());
    }
}
