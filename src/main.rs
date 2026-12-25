mod clipboard;
mod config;
mod graphics;
mod grid;
mod keys;
mod kitty;
mod pty;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod render;
mod sixel;
mod terminal;

#[cfg(any(target_os = "linux", target_os = "macos"))]
struct WakePipe {
    read_fd: std::os::fd::RawFd,
    write_fd: std::os::fd::RawFd,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl WakePipe {
    fn new() -> std::io::Result<Self> {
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
    fn notify(&self) {
        let b = [1u8];
        // SAFETY: write_fd is a valid nonblocking pipe descriptor.
        unsafe {
            let _ = libc::write(self.write_fd, b.as_ptr().cast(), 1);
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl Drop for WakePipe {
    fn drop(&mut self) {
        // SAFETY: owned pipe descriptors.
        unsafe {
            libc::close(self.read_fd);
            libc::close(self.write_fd);
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
enum ControlMsg {
    Resize {
        cols: usize,
        rows: usize,
        cell_w: usize,
        cell_h: usize,
    },
    Scroll(isize),
    ScrollReset,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
struct Frame {
    grid: grid::Grid,
    app_cursor: bool,
    mouse_mode: u16,
    mouse_sgr: bool,
    bracketed_paste: bool,
    focus_events: bool,
    on_alt: bool,
    title: Option<String>,
    clipboard: Option<String>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use config::CliAction;
    use render::{Event, Renderer};
    use std::{
        sync::{Arc, mpsc},
        time::{Duration, Instant},
    };
    use terminal::Update;

    let cfg = match config::load_from_env_and_args() {
        Ok(CliAction::Run(cfg)) => cfg,
        Ok(CliAction::Help) => {
            println!("{}", config::USAGE);
            return Ok(());
        }
        Ok(CliAction::Version) => {
            println!("kitanitty {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Err(msg) => {
            eprintln!("kitanitty: {msg}");
            std::process::exit(2);
        }
    };

    let mut renderer = Renderer::from_config(&cfg)?;
    let (cols, rows) = renderer.grid_dims();
    let cell_w = renderer.cell_w as usize;
    let cell_h = renderer.cell_h as usize;
    let wake_event = renderer.wake_event();
    let pty = Arc::new(pty::Pty::spawn_with(
        cols as u16,
        rows as u16,
        cell_w as u16,
        cell_h as u16,
        cfg.shell.as_deref(),
        &cfg.command,
        &cfg.term,
    )?);
    let wake_pipe = Arc::new(WakePipe::new()?);
    let io_wake_read = wake_pipe.read_fd;
    let io_wake_keepalive = Arc::clone(&wake_pipe);
    let (frames_tx, frames_rx) = mpsc::sync_channel::<Frame>(2);
    let (recycle_tx, recycle_rx) = mpsc::channel::<grid::Grid>();
    let io_recycle_tx = recycle_tx.clone();
    let (ctrl_tx, ctrl_rx) = mpsc::channel::<ControlMsg>();
    let reader = Arc::clone(&pty);
    let io_palette = cfg.palette;
    let io_osc52 = cfg.osc52;
    let io_scrollback = cfg.scrollback;

    std::thread::spawn(move || {
        let _keepalive = io_wake_keepalive;
        let mut terminal = terminal::Terminal::new(cols, rows, io_scrollback);
        terminal.set_cell_size(cell_w, cell_h);
        terminal.palette = io_palette;
        terminal.osc52 = io_osc52;
        let mut buf = [0u8; 65536];
        let mut drain_buf = [0u8; 64];
        let mut replies = Vec::with_capacity(128);
        // SAFETY: the fd remains owned by Arc<Pty> for the lifetime of this thread.
        unsafe {
            libc::fcntl(reader.master, libc::F_SETFL, libc::O_NONBLOCK);
        }
        let mut pending = false;
        let mut last_frame = Instant::now();
        let mut removed_at: Option<Instant> = None;
        let mut pollfds = [
            libc::pollfd {
                fd: reader.master,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: io_wake_read,
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        loop {
            while let Ok(msg) = ctrl_rx.try_recv() {
                match msg {
                    ControlMsg::Resize {
                        cols,
                        rows,
                        cell_w,
                        cell_h,
                    } => {
                        terminal.set_cell_size(cell_w, cell_h);
                        terminal.resize(cols, rows);
                        pending = true;
                    }
                    ControlMsg::Scroll(delta) => {
                        if terminal.scroll_view(delta) {
                            pending = true;
                        }
                    }
                    ControlMsg::ScrollReset => {
                        if terminal.reset_scroll_view() {
                            pending = true;
                        }
                    }
                }
            }
            // SAFETY: buf is writable and master is a valid PTY descriptor.
            let n = unsafe { libc::read(reader.master, buf.as_mut_ptr().cast(), buf.len()) };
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
            }
            let mut bytes = &buf[..n.max(0) as usize];
            let mut disconnected = false;
            loop {
                let mut frame_end = false;
                if !bytes.is_empty() {
                    replies.clear();
                    let (used, changed) = terminal.feed_frame(bytes, &mut replies);
                    bytes = &bytes[used..];
                    pending |= changed != Update::Unchanged;
                    frame_end = changed == Update::FrameEnd;
                    if !replies.is_empty() {
                        let _ = reader.write_all(&replies);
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
                let defer_limit = Duration::from_millis(if terminal.grid.kitty.receiving() {
                    80
                } else {
                    16
                });
                let deferred = removed_at.is_some_and(|t| t.elapsed() < defer_limit);
                // Publish before parsing another synchronized frame. Coalesce
                // bursts of ordinary output while always flushing on idle.
                if pending
                    && !deferred
                    && !terminal.synchronized
                    && (n <= 0 || frame_end || last_frame.elapsed() >= Duration::from_millis(2))
                {
                    removed_at = None;
                    let mut snap = recycle_rx.try_recv().unwrap_or_else(|_| {
                        grid::Grid::new(terminal.grid.cols, terminal.grid.rows, 0)
                    });
                    terminal.grid.visible_snapshot_into(&mut snap);
                    let frame = Frame {
                        grid: snap,
                        app_cursor: terminal.app_cursor,
                        mouse_mode: terminal.mouse_mode,
                        mouse_sgr: terminal.mouse_sgr,
                        bracketed_paste: terminal.bracketed_paste,
                        focus_events: terminal.focus_events,
                        on_alt: terminal.on_alt(),
                        title: terminal.pending_title.take(),
                        clipboard: terminal.pending_clipboard.take(),
                    };
                    pending = match frames_tx.try_send(frame) {
                        Ok(()) => {
                            render::push_wake_event(wake_event);
                            false
                        }
                        Err(mpsc::TrySendError::Full(returned)) => {
                            if let Some(t) = returned.title {
                                terminal.pending_title.get_or_insert(t);
                            }
                            if let Some(c) = returned.clipboard {
                                terminal.pending_clipboard.get_or_insert(c);
                            }
                            let _ = io_recycle_tx.send(returned.grid);
                            true
                        }
                        Err(mpsc::TrySendError::Disconnected(_)) => {
                            disconnected = true;
                            break;
                        }
                    };
                    last_frame = Instant::now();
                }
                if bytes.is_empty() {
                    break;
                }
            }
            if disconnected {
                break;
            }
            if n <= 0 {
                // Block indefinitely when completely idle; wake immediately on PTY
                // output or UI control messages via the wake pipe.
                let timeout = if let Some(t) = removed_at {
                    let limit = Duration::from_millis(if terminal.grid.kitty.receiving() {
                        80
                    } else {
                        16
                    });
                    limit.saturating_sub(t.elapsed()).as_millis().clamp(1, 80) as i32
                } else if pending && !terminal.synchronized {
                    1
                } else {
                    -1
                };
                // SAFETY: master and io_wake_read remain alive for the lifetime of this thread.
                if unsafe {
                    libc::poll(pollfds.as_mut_ptr(), pollfds.len() as libc::nfds_t, timeout)
                } < 0
                    && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
                {
                    break;
                }
                if pollfds[1].revents & libc::POLLIN != 0 {
                    // Drain wake pipe bytes so poll will block again once idle.
                    loop {
                        // SAFETY: drain_buf is writable and io_wake_read is nonblocking.
                        let r = unsafe {
                            libc::read(io_wake_read, drain_buf.as_mut_ptr().cast(), drain_buf.len())
                        };
                        if r <= 0 {
                            break;
                        }
                    }
                }
            }
        }
        render::push_wake_event(wake_event);
    });

    let mut app_cursor = false;
    let mut mouse_mode = 0;
    let mut mouse_sgr = false;
    let mut bracketed = false;
    let mut focus_events = false;
    let mut on_alt = false;
    let mut visible = grid::Grid::new(cols, rows, 0);
    visible.set_cell_size(cell_w, cell_h);
    let mut outgoing = std::collections::VecDeque::<u8>::new();
    renderer.update_ime_rect(&visible);
    renderer.draw(&visible);

    let send_ctrl = |msg: ControlMsg| {
        let _ = ctrl_tx.send(msg);
        wake_pipe.notify();
    };

    loop {
        let mut latest: Option<Frame> = None;
        let mut latest_title: Option<String> = None;
        let mut latest_clip: Option<String> = None;
        loop {
            match frames_rx.try_recv() {
                Ok(mut frame) => {
                    if let Some(t) = frame.title.take() {
                        latest_title = Some(t);
                    }
                    if let Some(c) = frame.clipboard.take() {
                        latest_clip = Some(c);
                    }
                    if let Some(old) = latest.replace(frame) {
                        let _ = recycle_tx.send(old.grid);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
            }
        }

        let mut wait_ms = if !outgoing.is_empty() { 1 } else { 250 };
        if let Some(frame) = latest {
            let grid = frame.grid;
            if grid.cols != visible.cols
                || grid.rows != visible.rows
                || grid.scroll_offset != visible.scroll_offset
                || (0..grid.rows).any(|y| {
                    renderer
                        .selection
                        .range(&visible, y)
                        .is_some_and(|r| visible.cells[y][r.clone()] != grid.cells[y][r])
                })
            {
                renderer.selection.clear();
            }
            let prev = std::mem::replace(&mut visible, grid);
            let _ = recycle_tx.send(prev);
            app_cursor = frame.app_cursor;
            mouse_mode = frame.mouse_mode;
            mouse_sgr = frame.mouse_sgr;
            bracketed = frame.bracketed_paste;
            focus_events = frame.focus_events;
            on_alt = frame.on_alt;
            if let Some(title) = latest_title {
                renderer.set_title(&title);
            }
            if let Some(clip) = latest_clip {
                let _ = clipboard::set(&clip);
            }
            renderer.update_ime_rect(&visible);
            renderer.draw(&visible);
            // Always drain pending SDL input even during continuous output bursts.
            wait_ms = 0;
        }

        let mut redraw = false;
        for event in renderer.poll_wait(app_cursor, visible.keyboard_flags != 0, !on_alt, wait_ms) {
            if matches!(
                event,
                Event::Resize | Event::Input(_) | Event::Paste | Event::ScrollPage(_)
            ) {
                redraw |= renderer.selection.clear();
            }
            match event {
                Event::Copy => {
                    let text = renderer.selection.text(&visible);
                    if !text.is_empty() && !clipboard::set(&text) {
                        eprintln!("Could not set clipboard")
                    }
                }
                Event::Paste => {
                    if let Some(text) = clipboard::get() {
                        if visible.scroll_offset > 0 {
                            send_ctrl(ControlMsg::ScrollReset);
                        }
                        outgoing.extend(clipboard::paste(&text, bracketed));
                    }
                }
                Event::Quit => return Ok(()),
                Event::Expose => redraw = true,
                Event::Resize => {
                    if renderer.refresh_drawable_size() {
                        let (cols, rows) = renderer.grid_dims();
                        let cw = renderer.cell_w as usize;
                        let ch = renderer.cell_h as usize;
                        pty.resize(cols as u16, rows as u16, cw as u16, ch as u16)?;
                        send_ctrl(ControlMsg::Resize {
                            cols,
                            rows,
                            cell_w: cw,
                            cell_h: ch,
                        });
                        redraw = true;
                    }
                }
                Event::ScrollPage(dir) => {
                    let lines = (visible.rows / 2).max(1) as isize;
                    send_ctrl(ControlMsg::Scroll(dir * lines));
                }
                Event::Focus(gained) => {
                    if focus_events {
                        outgoing.extend(if gained { b"\x1b[I" } else { b"\x1b[O" });
                    }
                }
                Event::Input(bytes) => {
                    if visible.scroll_offset > 0 {
                        send_ctrl(ControlMsg::ScrollReset);
                    }
                    outgoing.extend(bytes);
                }
                Event::Mouse {
                    x,
                    y,
                    code,
                    down,
                    shift,
                    clicks,
                } if (code == 0 && down && (mouse_mode == 0 || shift))
                    || (renderer.selection.dragging && matches!(code, 0 | 32)) =>
                {
                    let point = renderer.cell_at(x, y, visible.cols, visible.rows);
                    if code == 0 && down {
                        if clicks >= 3 {
                            renderer.selection.start_line(&visible, point);
                        } else if clicks == 2 {
                            renderer.selection.start_word(&visible, point);
                        } else {
                            renderer.selection.start(point);
                        }
                        redraw = true;
                    } else {
                        redraw |= renderer.selection.update(point);
                        if !down {
                            renderer.selection.dragging = false;
                        }
                    }
                }
                Event::Mouse { code, .. }
                    if mouse_mode == 0 && !on_alt && matches!(code, 64 | 65) =>
                {
                    let delta = if code == 64 { 3 } else { -3 };
                    send_ctrl(ControlMsg::Scroll(delta));
                }
                Event::Mouse {
                    x, y, code, down, ..
                } if mouse_mode != 0 => {
                    if (32..64).contains(&code)
                        && (mouse_mode == 1000 || (mouse_mode == 1002 && code == 35))
                    {
                        continue;
                    }
                    let (row0, col0) = renderer.cell_at(x, y, visible.cols, visible.rows);
                    let col = col0 + 1;
                    let row = row0 + 1;
                    let bytes = if mouse_sgr {
                        format!(
                            "\x1b[<{};{};{}{}",
                            code,
                            col,
                            row,
                            if down { 'M' } else { 'm' }
                        )
                        .into_bytes()
                    } else {
                        vec![
                            0x1b,
                            b'[',
                            b'M',
                            32 + if down { code } else { 3 },
                            (col.min(223) + 32) as u8,
                            (row.min(223) + 32) as u8,
                        ]
                    };
                    outgoing.extend(bytes);
                }
                Event::Mouse { .. } => {}
            }
        }

        if !outgoing.is_empty() {
            let bytes = outgoing.as_slices().0;
            // Nonblocking writes leave the window responsive if the child stops reading.
            let n = pty.try_write(&bytes[..bytes.len().min(65536)])?;
            outgoing.drain(..n);
            if outgoing.is_empty() && outgoing.capacity() > 65536 {
                outgoing.shrink_to_fit();
            }
        }
        if redraw {
            renderer.draw(&visible);
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn main() {
    eprintln!("kitanitty: this operating system is not supported");
}
