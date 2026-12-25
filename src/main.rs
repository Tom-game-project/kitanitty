mod clipboard;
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
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use render::{Event, Renderer};
    use std::{
        sync::{Arc, mpsc},
        time::{Duration, Instant},
    };
    use terminal::Update;
    let mut renderer = Renderer::new()?;
    let cols = (renderer.width / renderer.cell_w).max(1) as usize;
    let rows = (renderer.height / renderer.cell_h).max(1) as usize;
    let pty = Arc::new(pty::Pty::spawn(cols as u16, rows as u16)?);
    let (frames_tx, frames_rx) = mpsc::sync_channel::<(grid::Grid, bool, u16, bool, bool)>(2);
    let (recycle_tx, recycle_rx) = mpsc::channel::<grid::Grid>();
    let io_recycle_tx = recycle_tx.clone();
    let (resize_tx, resize_rx) = mpsc::channel::<(usize, usize)>();
    let reader = Arc::clone(&pty);
    std::thread::spawn(move || {
        let mut terminal = terminal::Terminal::new(cols, rows, 1000);
        let mut buf = [0u8; 65536];
        let mut replies = Vec::with_capacity(128);
        // SAFETY: the fd remains owned by Arc<Pty> for the lifetime of this thread.
        unsafe {
            libc::fcntl(reader.master, libc::F_SETFL, libc::O_NONBLOCK);
        }
        let mut pending = false;
        let mut last_frame = Instant::now();
        let mut removed_at = None;
        let mut input = libc::pollfd {
            fd: reader.master,
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            while let Ok((cols, rows)) = resize_rx.try_recv() {
                terminal.resize(cols, rows);
                pending = true;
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
                let deferred = removed_at.is_some_and(|t| {
                    t.elapsed()
                        < Duration::from_millis(if terminal.grid.kitty.receiving() {
                            80
                        } else {
                            16
                        })
                });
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
                    pending = match frames_tx.try_send((
                        snap,
                        terminal.app_cursor,
                        terminal.mouse_mode,
                        terminal.mouse_sgr,
                        terminal.bracketed_paste,
                    )) {
                        Ok(()) => false,
                        Err(mpsc::TrySendError::Full((returned, ..))) => {
                            let _ = io_recycle_tx.send(returned);
                            true
                        }
                        Err(mpsc::TrySendError::Disconnected(_)) => break,
                    };
                    last_frame = Instant::now();
                }
                if bytes.is_empty() {
                    break;
                }
            }
            if n <= 0 {
                // A video frame can span hundreds of PTY reads. Wake on data
                // instead of sleeping between fragments. Bound resize latency.
                let timeout = if pending && !terminal.synchronized {
                    1
                } else {
                    8
                };
                // SAFETY: the reader keeps the master open for this poll.
                if unsafe { libc::poll(&mut input, 1, timeout) } < 0
                    && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
                {
                    break;
                }
            }
        }
    });
    let mut app_cursor = false;
    let mut mouse_mode = 0;
    let mut mouse_sgr = false;
    let mut visible = grid::Grid::new(cols, rows, 0);
    let mut bracketed = false;
    let mut outgoing = std::collections::VecDeque::<u8>::new();
    loop {
        let mut redraw = false;
        // A new frame wakes the UI immediately. Poll SDL at least every 2 ms.
        let wait = if outgoing.is_empty() {
            Duration::from_millis(2)
        } else {
            Duration::from_millis(1)
        };
        let mut latest = match frames_rx.recv_timeout(wait) {
            Ok(frame) => Some(frame),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
        };
        loop {
            match frames_rx.try_recv() {
                Ok(frame) => {
                    if let Some((old, ..)) = latest.replace(frame) {
                        let _ = recycle_tx.send(old);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
            }
        }
        if let Some((grid, cursor, mouse, sgr, paste)) = latest {
            if grid.cols != visible.cols
                || grid.rows != visible.rows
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
            app_cursor = cursor;
            mouse_mode = mouse;
            mouse_sgr = sgr;
            bracketed = paste;
            redraw = true;
        }

        for event in renderer.poll(app_cursor, visible.keyboard_flags != 0) {
            if matches!(event, Event::Resize(..) | Event::Input(_) | Event::Paste) {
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
                        outgoing.extend(clipboard::paste(&text, bracketed));
                    }
                }
                Event::Quit => return Ok(()),
                Event::Resize(w, h) => {
                    renderer.width = w;
                    renderer.height = h;
                    let cols = (w / renderer.cell_w).max(1) as usize;
                    let rows = (h / renderer.cell_h).max(1) as usize;
                    pty.resize(cols as u16, rows as u16)?;
                    let _ = resize_tx.send((cols, rows));
                }
                Event::Input(bytes) => {
                    outgoing.extend(bytes);
                }
                Event::Mouse {
                    x,
                    y,
                    code,
                    down,
                    shift,
                } if (code == 0 && down && (mouse_mode == 0 || shift))
                    || (renderer.selection.dragging && matches!(code, 0 | 32)) =>
                {
                    let point = (
                        ((y / renderer.cell_h).max(0) as usize).min(visible.rows - 1),
                        ((x / renderer.cell_w).max(0) as usize).min(visible.cols - 1),
                    );
                    if code == 0 && down {
                        renderer.selection.start(point);
                        redraw = true;
                    } else {
                        redraw |= renderer.selection.update(point);
                        if !down {
                            renderer.selection.dragging = false;
                        }
                    }
                }
                Event::Mouse {
                    x, y, code, down, ..
                } if mouse_mode != 0 => {
                    if (32..64).contains(&code)
                        && (mouse_mode == 1000 || (mouse_mode == 1002 && code == 35))
                    {
                        continue;
                    }
                    let col = (x / renderer.cell_w).max(0) as usize + 1;
                    let row = (y / renderer.cell_h).max(0) as usize + 1;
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
