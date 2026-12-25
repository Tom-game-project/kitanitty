//! Looks at every frame the window would show while a real program runs, and counts the ones a
//! viewer would notice: holes in the picture, torn pictures, and pixels that blink.
//!
//! `KT_FLICKER_CMD` is the command to run. See `scripts/flicker.sh`.
use crate::{
    config::Config,
    io::{self, ControlMsg, Mailbox, WakePipe},
    render::Renderer,
};
use std::{
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

/// Distance between sampled pixels.
const STEP: usize = 8;

fn far(a: [u8; 4], b: [u8; 4], limit: u8) -> bool {
    (0..3).any(|i| a[i].abs_diff(b[i]) > limit)
}

struct Shot {
    at: Duration,
    px: Vec<[u8; 4]>,
}

fn env<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[test]
#[ignore = "Requires SDL offscreen GL and KT_FLICKER_CMD; run scripts/flicker.sh"]
fn flicker() {
    let command = std::env::var("KT_FLICKER_CMD").expect("KT_FLICKER_CMD");
    // Pictures of one color only: two colors in one frame mean a torn update.
    let solid = env("KT_FLICKER_SOLID", 0) == 1;
    let warmup = Duration::from_secs(env("KT_FLICKER_WARMUP", 10));
    let length = Duration::from_secs(env("KT_FLICKER_SECS", 15));
    // Also present the frames, to record a real window from outside.
    let show = env("KT_FLICKER_SHOW", 0) == 1;
    let dump = std::env::var("KT_FLICKER_DUMP").ok();
    let cfg = Config {
        width: env("KT_FLICKER_W", 1600),
        height: env("KT_FLICKER_H", 1000),
        vsync: false,
        ..Config::default()
    };
    let mut renderer = Renderer::from_config(&cfg).unwrap();
    let (cols, rows) = renderer.grid_dims();
    let (cw, ch) = (renderer.cell_w as usize, renderer.cell_h as usize);
    let pty = crate::pty::Pty::spawn_with(
        cols as u16,
        rows as u16,
        cw as u16,
        ch as u16,
        None,
        &["/bin/sh".into(), "-c".into(), command],
        "xterm-256color",
    )
    .unwrap();
    let child = pty.child;
    let pipe = Arc::new(WakePipe::new().unwrap());
    let mailbox = Arc::new(Mailbox::default());
    let (tx, rx) = mpsc::channel();
    let (wake_tx, wake_rx) = mpsc::channel();
    let mut terminal = crate::terminal::Terminal::new(cols, rows, 0);
    terminal.set_cell_size(cw, ch);
    {
        let (pipe, mailbox) = (pipe.clone(), mailbox.clone());
        std::thread::spawn(move || {
            io::run(terminal, &pty, &pipe, rx, &mailbox, || {
                let _ = wake_tx.send(());
            })
        });
    }
    let input = |s: String| {
        let _ = tx.send(ControlMsg::Input(s.into_bytes()));
        pipe.notify();
    };

    let start = Instant::now();
    let (mut holes, mut failed, mut torn, mut frames) = (0, 0, 0, 0);
    let mut shots: Vec<Shot> = Vec::new();
    let mut gaps: Vec<Duration> = Vec::new();
    let mut last_frame = None;
    let mut last_grid = None;
    let mut step = 0;
    let mut next_input = warmup;
    let mut report = 0;
    // Close the welcome screens of zellij and of the page.
    let mut escapes = 0;
    let mut dumped = 0;
    while start.elapsed() < warmup + length {
        let now = start.elapsed();
        if now < warmup
            && escapes < env("KT_FLICKER_ESC", 1)
            && now >= Duration::from_secs(4) + warmup * escapes * 7 / 10
        {
            escapes += 1;
            input("\x1b".into());
        }
        if now >= next_input {
            // Drag the picture around, and turn the wheel now and then.
            next_input = now + Duration::from_millis(16);
            let (cx, cy) = (cols as i32 / 2, rows as i32 / 2);
            let phase = step % 120;
            let x = cx + ((phase as f32 / 120.0 * std::f32::consts::TAU).sin() * 25.0) as i32;
            let y = cy + ((phase as f32 / 60.0 * std::f32::consts::TAU).sin() * 8.0) as i32;
            input(match phase {
                0 => format!("\x1b[<0;{x};{y}M"),
                1..90 => format!("\x1b[<32;{x};{y}M"),
                90 => format!("\x1b[<0;{x};{y}m"),
                p if p % 6 == 0 => {
                    let code = 64 + step / 120 % 2;
                    format!("\x1b[<{code};{cx};{cy}M")
                }
                _ => format!("\x1b[<35;{x};{y}M"),
            });
            step += 1;
        }
        let _ = wake_rx.recv_timeout(Duration::from_millis(4));
        let Ok(latest) = mailbox.take() else {
            panic!("the terminal closed after {now:?}")
        };
        let Some(frame) = latest else { continue };
        let grid = frame.grid;
        // The window skips these as well.
        if last_grid
            .as_ref()
            .is_some_and(|g: &crate::grid::Grid| g.same_view(&grid))
        {
            continue;
        }
        let (w, h, all) = renderer.snapshot(&grid);
        if show {
            renderer.draw(&grid);
        }
        if now < warmup {
            mailbox.recycle(grid);
            continue;
        }
        frames += 1;
        if let Some(t) = last_frame.replace(now) {
            gaps.push(now - t);
        }
        if grid.images.iter().any(|p| p.image.failed()) {
            failed += 1;
        }
        // The pane fills everything between the tab bar and the status bar.
        let top = (renderer.padding as usize) + ch * env("KT_FLICKER_TOP", 1);
        let bottom = (renderer.padding as usize) + ch * (rows - env("KT_FLICKER_BOTTOM", 1));
        let covered = |x: usize, y: usize| {
            let (x, y) = (x as i32 - renderer.padding, y as i32 - renderer.padding);
            grid.images.iter().any(|p| {
                let (px, py) = (p.x * cw as i32, p.y * ch as i32);
                !p.image.failed()
                    && (px..px + p.w as i32).contains(&x)
                    && (py..py + p.h as i32).contains(&y)
            })
        };
        let left = renderer.padding as usize + 2;
        let mut px = Vec::new();
        let mut page = Vec::new();
        let page_top = top + ch * env("KT_FLICKER_PAGE", 0);
        let mut hole = false;
        for y in (top..bottom.min(h)).step_by(STEP) {
            for x in (left..left + cols * cw - 4).step_by(STEP) {
                hole |= !covered(x, y);
                px.push(all[(h - 1 - y) * w + x]);
                if y >= page_top && x < left + 180 {
                    page.push(all[(h - 1 - y) * w + x]);
                }
            }
        }
        holes += hole as usize;
        let tear = solid && page.iter().any(|&p| far(p, page[page.len() / 2], 3));
        torn += tear as usize;
        if (hole || tear) && report < 8 {
            report += 1;
            println!(
                "BAD at {now:?}: hole={hole} torn={tear} images={}",
                grid.images.len()
            );
        }
        if let Some(dir) = &dump
            && (hole || tear || now.as_secs() as usize >= warmup.as_secs() as usize + dumped)
            && dumped < 40
        {
            dumped += 1;
            let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
            for y in (0..h).rev() {
                ppm.extend(
                    all[y * w..(y + 1) * w]
                        .iter()
                        .flat_map(|p| [p[0], p[1], p[2]]),
                );
            }
            let kind = if hole || tear { "bad" } else { "ok" };
            let _ = std::fs::write(format!("{dir}/{dumped:02}-{kind}.ppm"), ppm);
        }
        shots.push(Shot { at: now, px });
        last_grid = Some(grid);
    }
    // SAFETY: the child is the session leader this test started.
    unsafe {
        libc::kill(-child, libc::SIGHUP);
    }
    // A pixel that changes a lot and is back to its old value within 100 ms.
    let mut blinks = 0;
    if !solid {
        for s in shots.windows(3) {
            let n = (0..s[0].px.len().min(s[1].px.len()).min(s[2].px.len()))
                .filter(|&i| far(s[0].px[i], s[1].px[i], 48) && !far(s[0].px[i], s[2].px[i], 8))
                .count();
            if s[2].at - s[0].at < Duration::from_millis(100) && n * 50 > s[0].px.len() {
                blinks += 1;
                println!("BLINK at {:?}: {n}/{} samples", s[1].at, s[0].px.len());
            }
        }
    }
    let changed = shots.windows(2).filter(|s| s[0].px != s[1].px).count();
    gaps.sort_unstable();
    let gap = |q: usize| gaps.get(gaps.len() * q / 100).copied().unwrap_or_default();
    println!(
        "RESULT frames={frames} changed={changed} holes={holes} failed={failed} torn={torn} \
         blinks={blinks} gap_p50={:?} gap_p99={:?} gap_max={:?}",
        gap(50),
        gap(99),
        gaps.last().copied().unwrap_or_default()
    );
    assert!(
        changed > 20,
        "the picture hardly moved, so nothing was tested"
    );
    assert_eq!((holes, failed, torn, blinks), (0, 0, 0, 0));
}
