mod grid;
mod pty;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod render;
mod terminal;

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use render::{Event, Renderer};
    use std::{
        sync::{Arc, mpsc},
        time::Duration,
    };
    let mut renderer = Renderer::new()?;
    let cols = (renderer.width / renderer.cell_w).max(1) as usize;
    let rows = (renderer.height / renderer.cell_h).max(1) as usize;
    let pty = Arc::new(pty::Pty::spawn(cols as u16, rows as u16)?);
    let (frames_tx, frames_rx) = mpsc::sync_channel::<(grid::Grid, bool, u16, bool)>(2);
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
        loop {
            while let Ok((cols, rows)) = resize_rx.try_recv() {
                terminal.resize(cols, rows);
                pending = true;
            }
            // SAFETY: buf is writable and master is a valid PTY descriptor.
            let n = unsafe { libc::read(reader.master, buf.as_mut_ptr().cast(), buf.len()) };
            if n > 0 {
                replies.clear();
                terminal.feed(&buf[..n as usize], &mut replies);
                if !replies.is_empty() {
                    let _ = reader.write_all(&replies);
                }
                pending = true;
            } else if n == 0 {
                break;
            } else {
                let error = std::io::Error::last_os_error();
                if error.kind() != std::io::ErrorKind::WouldBlock
                    && error.kind() != std::io::ErrorKind::Interrupted
                {
                    break;
                }
            }
            if pending
                && !terminal.synchronized
                && frames_tx
                    .try_send((
                        terminal.grid.visible_snapshot(),
                        terminal.app_cursor,
                        terminal.mouse_mode,
                        terminal.mouse_sgr,
                    ))
                    .is_ok()
            {
                pending = false;
            }
            if n <= 0 {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    });
    let mut app_cursor = false;
    let mut mouse_mode = 0;
    let mut mouse_sgr = false;
    loop {
        for event in renderer.poll() {
            match event {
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
                    pty.write_all(&bytes)?;
                }
                Event::Arrow(letter) => {
                    pty.write_all(&[0x1b, if app_cursor { b'O' } else { b'[' }, letter])?;
                }
                Event::Mouse { x, y, button, down } if mouse_mode != 0 => {
                    let code = match button {
                        1 => 0,
                        2 => 1,
                        3 => 2,
                        _ => continue,
                    };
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
                    pty.write_all(&bytes)?;
                }
                Event::Mouse { .. } => {}
            }
        }
        let mut latest = None;
        loop {
            match frames_rx.try_recv() {
                Ok(frame) => latest = Some(frame),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
            }
        }
        if let Some((grid, cursor, mouse, sgr)) = latest {
            app_cursor = cursor;
            mouse_mode = mouse;
            mouse_sgr = sgr;
            renderer.draw(&grid);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn main() {
    eprintln!("kitanitty: this operating system is not supported");
}
