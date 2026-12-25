//! End-to-end checks through the real binary: PTY transport, I/O thread and window loop.
//! The terminal runs this test executable again as its client (`e2e_client`).
#![cfg(any(target_os = "linux", target_os = "macos"))]
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    io::Write,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};

/// Run `mode` inside a real kitanitty and return what the client reported.
fn run(mode: &str, limit: Duration) -> String {
    let out = std::env::temp_dir().join(format!("kitanitty-e2e-{}-{mode}", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let mut term = Command::new(env!("CARGO_BIN_EXE_kitanitty"))
        .env("SDL_VIDEODRIVER", "offscreen")
        .env("KITANITTY_CONFIG", "/dev/null")
        .env("KT_E2E_MODE", mode)
        .env("KT_E2E_OUT", &out)
        .arg("-e")
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "e2e_client", "--ignored", "--nocapture"])
        .spawn()
        .unwrap();
    let start = Instant::now();
    let finished = loop {
        if term.try_wait().unwrap().is_some() {
            break true;
        }
        if start.elapsed() > limit {
            let _ = term.kill();
            let _ = term.wait();
            break false;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let text = std::fs::read_to_string(&out).unwrap_or_default();
    let _ = std::fs::remove_file(&out);
    assert!(
        finished,
        "{mode}: timed out after {limit:?}, client reported {text:?}"
    );
    text
}

fn send(bytes: &[u8]) {
    let mut out = std::io::stdout().lock();
    out.write_all(bytes).unwrap();
    out.flush().unwrap();
}
/// Read terminal replies until `end`, or give up after `ms`.
fn reply(end: &[u8], ms: i32) -> Vec<u8> {
    let mut got = Vec::new();
    let mut buf = [0u8; 4096];
    let deadline = Instant::now() + Duration::from_millis(ms as u64);
    while !got.windows(end.len()).any(|w| w == end) && Instant::now() < deadline {
        let mut p = libc::pollfd {
            fd: 0,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: stdin is the PTY slave and buf is writable.
        unsafe {
            if libc::poll(&mut p, 1, 50) > 0 {
                let n = libc::read(0, buf.as_mut_ptr().cast(), buf.len());
                if n <= 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n as usize]);
            }
        }
    }
    got
}
/// Send bytes, then wait until the terminal has parsed all of them.
fn round_trip(bytes: &[u8]) {
    send(bytes);
    send(b"\x1b[5n");
    assert!(!reply(b"\x1b[0n", 10_000).is_empty());
}
fn kitty(keys: &str, payload: &[u8]) -> Vec<u8> {
    let b64 = STANDARD.encode(payload);
    let count = b64.len().div_ceil(4096);
    let mut out = Vec::new();
    for (i, chunk) in b64.as_bytes().chunks(4096).enumerate() {
        let more = u8::from(i + 1 < count);
        let head = if i == 0 { keys } else { "q=2" };
        out.extend(format!("\x1b_G{head},m={more};").bytes());
        out.extend(chunk);
        out.extend(b"\x1b\\");
    }
    out
}

#[test]
#[ignore = "Client process started by the other tests"]
fn e2e_client() {
    let Some(out) = std::env::var_os("KT_E2E_OUT").map(PathBuf::from) else {
        return;
    };
    let mode = std::env::var("KT_E2E_MODE").unwrap();
    // SAFETY: plain termios calls on the controlling PTY.
    unsafe {
        let mut tio: libc::termios = std::mem::zeroed();
        assert_eq!(libc::tcgetattr(0, &mut tio), 0);
        libc::cfmakeraw(&mut tio);
        libc::tcsetattr(0, libc::TCSANOW, &tio);
    }
    let mut lines = String::new();
    let mut time = |name: &str, count: usize, mut f: Box<dyn FnMut(usize)>| {
        let mut runs: Vec<_> = (0..count + 2)
            .map(|i| {
                let start = Instant::now();
                f(i);
                start.elapsed()
            })
            .skip(2)
            .collect();
        runs.sort_unstable();
        let us = runs[runs.len() / 2].as_secs_f64() * 1e6;
        lines += &format!("METRIC {name} {us:.2}\n");
    };
    match mode.as_str() {
        "perf" => {
            for (name, line) in [
                (
                    "pty_ascii_16mib",
                    "The quick brown fox jumps over the lazy dog\r\n",
                ),
                (
                    "pty_cjk_16mib",
                    "吾輩は猫である名前はまだ無いどこで生れたか\r\n",
                ),
            ] {
                let s = line.repeat((16 << 20) / line.len());
                time(name, 9, Box::new(move |_| round_trip(s.as_bytes())));
            }
            time("pty_key_reply", 400, Box::new(|_| round_trip(b"")));
            let (w, h) = (1920usize, 1080usize);
            let rgb: Vec<u8> = (0..w * h * 3).map(|i| (i / 97) as u8).collect();
            let frame = kitty(&format!("a=T,C=1,i=1,p=1,q=2,f=24,s={w},v={h}"), &rgb);
            time(
                "pty_kitty_rgb_1080p",
                30,
                Box::new(move |_| round_trip(&frame)),
            );
            let mut s = String::from("\x1b[H\x1bP0;1q\"1;1;960;576#0;2;100;0;0#1;2;0;100;0");
            for band in 0..96 {
                for x in 0..960 * 3 {
                    if x % 960 == 0 {
                        s += &format!(
                            "${}",
                            if (x / 960 + band) % 2 == 0 {
                                "#0"
                            } else {
                                "#1"
                            }
                        );
                    }
                    s.push((63 + ((x + band) % 64) as u8) as char);
                }
                s.push('-');
            }
            s += "\x1b\\";
            time(
                "pty_sixel_960x576",
                40,
                Box::new(move |_| round_trip(s.as_bytes())),
            );
            #[cfg(target_os = "linux")]
            {
                // Shared memory transfer. Skipped on revisions that do not support it.
                let probe = shm_frame(&[0; 3], "a=q,i=9,s=1,v=1", 0);
                send(&probe);
                send(b"\x1b[5n");
                let answer = reply(b"\x1b[0n", 2000);
                // A terminal without support leaves the object behind.
                let _ = std::fs::remove_file(format!("/dev/shm/kt-e2e-{}-0", std::process::id()));
                if answer.windows(3).any(|w| w == b";OK") {
                    let keys = format!("a=T,C=1,i=1,p=1,q=2,s={w},v={h}");
                    time(
                        "pty_kitty_shm_1080p",
                        60,
                        Box::new(move |i| round_trip(&shm_frame(&rgb, &keys, i + 1))),
                    );
                }
            }
        }
        // Ask a lot without reading a single answer, then prove the terminal still parses.
        "flood" => {
            send(&b"\x1b[6n".repeat(300_000));
            // Discard what was queued, then ask once more.
            while !reply(b"\0", 300).is_empty() {}
            send(b"\x1b[5n");
            let ok = !reply(b"\x1b[0n", 10_000).is_empty();
            lines += if ok { "alive\n" } else { "no reply\n" };
        }
        other => panic!("unknown mode {other}"),
    }
    std::fs::write(out, lines).unwrap();
}

#[cfg(target_os = "linux")]
fn shm_frame(rgb: &[u8], keys: &str, n: usize) -> Vec<u8> {
    let name = format!("/kt-e2e-{}-{n}", std::process::id());
    std::fs::write(format!("/dev/shm{name}"), rgb).unwrap();
    format!("\x1b_G{keys},f=24,t=s;{}\x1b\\", STANDARD.encode(name)).into_bytes()
}

#[test]
#[ignore = "Requires SDL offscreen GL"]
fn unread_replies_do_not_deadlock() {
    assert_eq!(run("flood", Duration::from_secs(15)), "alive\n");
}

#[test]
#[ignore = "Requires SDL offscreen GL; run through scripts/perf-gate.sh"]
fn perf_e2e() {
    let text = run("perf", Duration::from_secs(60));
    assert!(text.contains("METRIC"), "{text:?}");
    print!("{text}");
}
