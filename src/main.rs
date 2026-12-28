mod clipboard;
mod config;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod damage;
#[cfg(all(test, target_os = "linux"))]
mod flicker;
mod graphics;
mod grid;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod io;
mod keys;
mod kitty;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod pty;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod quads;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod render;
mod sixel;
mod terminal;
mod transfer;

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use config::CliAction;
    use io::{ControlMsg, Mailbox, WakePipe};
    use render::{Event, Renderer};
    use std::sync::{Arc, mpsc};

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
    let pty = pty::Pty::spawn_with(
        cols as u16,
        rows as u16,
        cell_w as u16,
        cell_h as u16,
        cfg.shell.as_deref(),
        &cfg.command,
        &cfg.term,
    )?;
    let wake_pipe = Arc::new(WakePipe::new()?);
    let mailbox = Arc::new(Mailbox::default());
    let (ctrl_tx, ctrl_rx) = mpsc::channel::<ControlMsg>();
    let mut terminal = terminal::Terminal::new(cols, rows, cfg.scrollback);
    terminal.set_cell_size(cell_w, cell_h);
    terminal.palette = cfg.palette;
    terminal.osc52 = cfg.osc52;
    {
        let (pipe, mailbox) = (Arc::clone(&wake_pipe), Arc::clone(&mailbox));
        std::thread::spawn(move || {
            io::run(terminal, &pty, &pipe, ctrl_rx, &mailbox, || {
                render::push_wake_event(wake_event)
            });
        });
    }

    let mut app_cursor = false;
    let mut mouse_mode = 0;
    let mut mouse_sgr = false;
    let mut bracketed = false;
    let mut focus_events = false;
    let mut on_alt = false;
    let mut visible = grid::Grid::new(cols, rows, 0);
    visible.set_cell_size(cell_w, cell_h);
    renderer.update_ime_rect(&visible);
    renderer.draw(&visible);

    let send_ctrl = |msg: ControlMsg| {
        let _ = ctrl_tx.send(msg);
        wake_pipe.notify();
    };

    loop {
        let Ok(latest) = mailbox.take() else {
            return Ok(());
        };
        let mut wait_ms = 250;
        if let Some(frame) = latest {
            let grid = frame.grid;
            let changed = !visible.same_view(&grid);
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
            mailbox.recycle(prev);
            app_cursor = frame.app_cursor;
            mouse_mode = frame.mouse_mode;
            mouse_sgr = frame.mouse_sgr;
            bracketed = frame.bracketed_paste;
            focus_events = frame.focus_events;
            on_alt = frame.on_alt;
            if let Some(title) = frame.title {
                renderer.set_title(&title);
            }
            if let Some(clip) = frame.clipboard {
                let _ = clipboard::set(&clip);
            }
            if changed {
                renderer.update_ime_rect(&visible);
                renderer.draw(&visible);
            }
            // Always drain pending SDL input even during continuous output bursts.
            wait_ms = 0;
        }

        let mut redraw = false;
        let mut outgoing = Vec::new();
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
            send_ctrl(ControlMsg::Input(outgoing));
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
