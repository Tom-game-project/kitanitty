//! Quantitative performance suite. Prints one `METRIC <name> <microseconds>` line per case
//! (lower is better). `scripts/perf-gate.sh` runs it against a base revision and the working
//! tree on the same machine and fails on a regression. It is a child of `render`, and uses only
//! long-lived internal APIs so that it can be overlaid on older revisions.
use super::Renderer;
use crate::{grid::Grid, terminal::Terminal};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn glFinish();
}
const COLS: usize = 96;
const ROWS: usize = 30;

fn median(mut v: Vec<Duration>) -> f64 {
    v.sort_unstable();
    v[v.len() / 2].as_secs_f64() * 1e6
}
/// `KT_PERF=prefix` limits the suite to matching metrics.
fn skip(name: &str) -> bool {
    std::env::var("KT_PERF").is_ok_and(|only| !name.starts_with(&only))
}
fn report(name: &str, runs: Vec<Duration>) {
    println!("METRIC {name} {:.2}", median(runs));
}

/// Kitty transmit-and-display command split into 4096 byte chunks.
pub fn kitty_chunks(keys: &str, payload: &[u8]) -> Vec<u8> {
    let b64 = STANDARD.encode(payload);
    let count = b64.len().div_ceil(4096);
    let mut out = Vec::with_capacity(b64.len() + count * 16);
    for (i, chunk) in b64.as_bytes().chunks(4096).enumerate() {
        let more = u8::from(i + 1 < count);
        if i == 0 {
            out.extend(format!("\x1b_G{keys},m={more};").bytes());
        } else {
            out.extend(format!("\x1b_Gm={more};").bytes());
        }
        out.extend(chunk);
        out.extend(b"\x1b\\");
    }
    out
}
fn gradient(w: usize, h: usize, channels: usize, seed: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * channels);
    for y in 0..h {
        for x in 0..w {
            let px = [
                (x / 4 + seed * 11) as u8,
                (y / 3) as u8,
                ((x + y + seed * 17) / 2) as u8,
                255,
            ];
            out.extend_from_slice(&px[..channels]);
        }
    }
    out
}
fn png_rgb(w: usize, h: usize, rgb: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_compression(png::Compression::Fast);
    enc.write_header().unwrap().write_image_data(rgb).unwrap();
    out
}
/// Like a photo: smooth areas with fine noise, which neither compresses well nor repeats.
fn photo(w: usize, h: usize, channels: usize, seed: usize) -> Vec<u8> {
    let mut x = 0x9e37_79b9u32.wrapping_add(seed as u32);
    let mut out = gradient(w, h, channels, seed);
    for (i, v) in out.iter_mut().enumerate() {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        if i % channels < 3 {
            *v = v.wrapping_add((x >> 29) as u8);
        }
    }
    out
}
fn png_photo(w: usize, h: usize, seed: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_filter(png::Filter::Adaptive);
    let data = photo(w, h, 3, seed);
    enc.write_header().unwrap().write_image_data(&data).unwrap();
    out
}
fn zlib(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
    z.write_all(data).unwrap();
    z.finish().unwrap()
}
/// Dithered picture with 64 colors and single sixels instead of runs, as img2sixel writes it.
fn sixel_photo(w: usize, h: usize, seed: usize) -> Vec<u8> {
    let mut s = format!("\x1b[H\x1bP0;1;0q\"1;1;{w};{h}").into_bytes();
    for i in 0..64 {
        s.extend(format!("#{i};2;{};{};{}", i * 100 / 63, (i * 37) % 101, 100 - i).bytes());
    }
    let mut noise = 0x9e37_79b9u32.wrapping_add(seed as u32);
    let mut masks = vec![[0u8; 64]; w];
    for band in 0..h / 6 {
        masks.fill([0; 64]);
        for (x, column) in masks.iter_mut().enumerate() {
            for bit in 0..6 {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let c = (x * 40 / w + band / 12 + seed + (noise >> 29) as usize) % 64;
                column[c] |= 1 << bit;
            }
        }
        for c in 0..64 {
            if masks.iter().all(|m| m[c] == 0) {
                continue;
            }
            s.extend(format!("#{c}").bytes());
            let mut x = 0;
            while x < w {
                let n = masks[x..]
                    .iter()
                    .take_while(|m| m[c] == masks[x][c])
                    .count();
                let ch = 63 + masks[x][c];
                if n > 3 {
                    s.extend(format!("!{n}").bytes());
                    s.push(ch);
                } else {
                    s.extend(std::iter::repeat_n(ch, n));
                }
                x += n;
            }
            s.push(b'$');
        }
        s.push(b'-');
    }
    s.extend(b"\x1b\\");
    s
}

fn sixel(w: usize, h: usize, seed: usize) -> Vec<u8> {
    let mut s = format!("\x1b[H\x1bP0;1;0q\"1;1;{w};{h}");
    for i in 0..64 {
        s += &format!(
            "#{i};2;{};{};{}",
            i * 100 / 63,
            (i * 37 + seed) % 101,
            100 - i
        );
    }
    for band in 0..h.div_ceil(6) {
        for pass in 0..4 {
            s += &format!("#{}", (band + pass * 16 + seed) % 64);
            let mut x = 0;
            while x < w {
                let n = (4 + (x + band + pass) % 12).min(w - x);
                let ch = (63 + ((x + band + pass + seed) % 63) as u8) as char;
                s += &format!("!{n}{ch}");
                x += n;
            }
            s.push(if pass < 3 { '$' } else { '-' });
        }
    }
    s += "\x1b\\";
    s.into_bytes()
}

struct Bench {
    renderer: Renderer,
    snap: Grid,
}
impl Bench {
    /// Time feed + snapshot + paint + glFinish for each prepared step, skipping warm-up.
    fn frames(&mut self, name: &str, term: &mut Terminal, steps: &[Vec<u8>], count: usize) {
        if skip(name) {
            return;
        }
        let mut runs = Vec::with_capacity(count);
        let mut replies = Vec::new();
        for i in 0..count + 4 {
            let start = Instant::now();
            for chunk in steps[i % steps.len()].chunks(65536) {
                term.feed(chunk, &mut replies);
            }
            term.grid.visible_snapshot_into(&mut self.snap);
            self.renderer.paint(&self.snap);
            // SAFETY: the renderer owns the current GL context.
            unsafe { glFinish() }
            if i >= 4 {
                runs.push(start.elapsed());
            }
            replies.clear();
        }
        report(name, runs);
    }
}

#[test]
#[ignore = "Requires SDL offscreen GL; run through scripts/perf-gate.sh"]
fn perf_suite() {
    // Parser throughput: time per 4 MiB stream.
    for (name, line) in [
        (
            "vt_ascii_4mib",
            "The quick brown fox jumps over the lazy dog and runs away again\r\n",
        ),
        (
            "vt_sgr_4mib",
            "\x1b[38;2;255;128;64;48;2;20;24;32mINFO\x1b[0m rendering frame 12345 ok\r\n",
        ),
        (
            "vt_cjk_4mib",
            "吾輩は猫である名前はまだ無いどこで生れたか頓と見当がつかぬ\r\n",
        ),
        (
            "vt_mixed_4mib",
            "error: 型が一致しません --> src/main.rs:42 「期待値」 café naïve\r\n",
        ),
        (
            "vt_tui_4mib",
            "\x1b[12;5H\x1b[K\x1b[1mname\x1b[22m value\x1b[40G│\x1b[7;60H\x1b[36m42%\x1b[39m\x1b[3X",
        ),
        (
            "vt_placeholder_4mib",
            "\x1b[38;5;9m\u{10eeee}\u{305}\u{305}\u{10eeee}\u{305}\u{30d}\u{10eeee}\u{305}\u{30e}\u{10eeee}\u{30d}\u{310}\r\n",
        ),
        ("vt_box_4mib", "├──────┼──────┼──────┼──────┼──────┤\r\n"),
    ] {
        if skip(name) {
            continue;
        }
        let stream = line.repeat((4 << 20) / line.len());
        let mut runs = Vec::new();
        let mut replies = Vec::new();
        for i in 0..13 {
            let mut term = Terminal::new(COLS, ROWS, 1000);
            let start = Instant::now();
            for chunk in stream.as_bytes().chunks(65536) {
                term.feed(chunk, &mut replies);
            }
            if i > 1 {
                runs.push(start.elapsed());
            }
        }
        report(name, runs);
    }

    let mut b = Bench {
        renderer: Renderer::new().unwrap(),
        snap: Grid::new(COLS, ROWS, 0),
    };
    let term = || Terminal::new(COLS, ROWS, 1000);
    let fill = |unit: &str, n: usize| {
        (0..ROWS)
            .map(|y| format!("\x1b[{};1H\x1b[3{}m{}", y + 1, y % 7 + 1, unit.repeat(n)))
            .collect::<String>()
            .into_bytes()
    };

    // Text rendering. `full` changes every row, the others change little per frame.
    let mut t = term();
    b.frames("text_full", &mut t, &[fill("ab", 48), fill("cd", 48)], 200);
    let mut t = term();
    b.frames(
        "text_cjk_full",
        &mut t,
        &[fill("漢字", 24), fill("仮名", 24)],
        200,
    );
    let mut t = term();
    t.feed(&fill("ab", 48), &mut vec![]);
    b.frames(
        "text_typing",
        &mut t,
        &[b"\x1b[10;5Hx".to_vec(), b"\x1b[10;5Hy".to_vec()],
        300,
    );
    let mut t = term();
    t.feed(&fill("ab", 48), &mut vec![]);
    b.frames(
        "text_scroll",
        &mut t,
        &[b"\r\nline one two three four five".to_vec()],
        300,
    );
    let mut t = term();
    b.frames(
        "text_ideographic_space",
        &mut t,
        &[fill("\u{3000}", 48)],
        200,
    );

    // Images.
    let frames: Vec<_> = (0..4).map(|i| sixel(960, 580, i)).collect();
    b.frames("sixel_960x580", &mut term(), &frames, 60);
    let frames: Vec<_> = (0..4)
        .map(|i| {
            (0..8)
                .flat_map(|tile| {
                    let png = png_rgb(960, 72, &gradient(960, 72, 3, i + tile));
                    let mut s = format!("\x1b[{};1H", tile * 3 + 1).into_bytes();
                    s.extend(kitty_chunks(
                        &format!("a=T,f=100,i={},p=1,C=1,q=2", tile + 1),
                        &png,
                    ));
                    s
                })
                .collect()
        })
        .collect();
    b.frames("kitty_png_8tiles", &mut term(), &frames, 60);
    for (name, w, h, ch, keys, count) in [
        ("kitty_rgb_1080p", 1920, 1080, 3, "i=1,p=1,q=2,f=24", 40),
        ("kitty_rgb_1080p_ack", 1920, 1080, 3, "i=1,p=1,f=24", 40),
        ("kitty_rgba_1080p", 1920, 1080, 4, "i=1,p=1,q=2,f=32", 40),
        ("kitty_rgb_4k", 3840, 2160, 3, "i=1,p=1,q=2,f=24", 16),
        // No placement ID: old frames must not pile up.
        ("kitty_rgb_noid", 800, 450, 3, "q=2,f=24", 160),
    ] {
        let frames: Vec<_> = (0..2)
            .map(|i| {
                let mut s = b"\x1b[H".to_vec();
                s.extend(kitty_chunks(
                    &format!("a=T,C=1,s={w},v={h},{keys}"),
                    &gradient(w, h, ch, i),
                ));
                s
            })
            .collect();
        b.frames(name, &mut term(), &frames, count);
    }
    let (w, h) = (1920, 1080);
    let sixels: Vec<_> = (0..2).map(|i| sixel_photo(w, h, i)).collect();
    b.frames("sixel_photo_1080p", &mut term(), &sixels, 20);
    let home = |keys: &str, data: &[u8]| {
        let mut s = b"\x1b[H".to_vec();
        s.extend(kitty_chunks(&format!("a=T,C=1,i=1,p=1,{keys}"), data));
        s
    };
    let png: Vec<_> = (0..2).map(|i| png_photo(w, h, i)).collect();
    for (name, keys) in [
        ("kitty_png_1080p", "q=2,f=100"),
        ("kitty_png_1080p_ack", "f=100"),
    ] {
        let frames: Vec<_> = png.iter().map(|p| home(keys, p)).collect();
        b.frames(name, &mut term(), &frames, 16);
    }
    for (name, ch, keys) in [
        ("kitty_zlib_rgb_1080p", 3, "q=2,o=z,f=24,s=1920,v=1080"),
        ("kitty_zlib_rgba_1080p", 4, "q=2,o=z,f=32,s=1920,v=1080"),
    ] {
        let frames: Vec<_> = (0..2)
            .map(|i| home(keys, &zlib(&photo(w, h, ch, i))))
            .collect();
        b.frames(name, &mut term(), &frames, 16);
    }
    // Files stay, unlike shared memory, so that they can be sent again.
    for (name, ch, keys) in [
        ("kitty_file_rgb_1080p", 3, "q=2,t=f,f=24,s=1920,v=1080"),
        ("kitty_file_rgba_1080p", 4, "q=2,t=f,f=32,s=1920,v=1080"),
    ] {
        let path = |i| std::env::temp_dir().join(format!("kt-perf-{}-{i}", std::process::id()));
        let frames: Vec<_> = (0..2)
            .map(|i| {
                std::fs::write(path(i), photo(w, h, ch, i)).unwrap();
                home(keys, path(i).to_str().unwrap().as_bytes())
            })
            .collect();
        b.frames(name, &mut term(), &frames, 40);
        (0..2).for_each(|i| std::fs::remove_file(path(i)).unwrap());
    }
    drop(b);
    large();
}

/// Text on a window of 1920x1200, with 2.5 times the cells and 4 times the pixels of the rest.
fn large() {
    let renderer = Renderer::from_config(&crate::config::Config {
        width: 1920,
        height: 1200,
        font_size: 13,
        ..Default::default()
    })
    .unwrap();
    let (cols, rows) = renderer.grid_dims();
    let mut b = Bench {
        renderer,
        snap: Grid::new(cols, rows, 0),
    };
    let term = || Terminal::new(cols, rows, 1000);
    // Every cell is filled; `style` gets the row, the column in steps of 8, and the seed.
    let fill = |text: &str, style: &dyn Fn(usize, usize) -> String| {
        let mut s = String::new();
        for y in 0..rows {
            s += &format!("\x1b[{};1H", y + 1);
            for x in 0..cols / 8 {
                s += &style(y, x);
                s += text;
            }
        }
        s += "\x1b[0m";
        s.into_bytes()
    };
    let color = |y: usize, x: usize| format!("\x1b[3{}m", (x + y) % 7 + 1);
    b.frames(
        "large_full",
        &mut term(),
        &[fill("abcdefgh", &color), fill("ijklmnop", &color)],
        200,
    );
    let mut t = term();
    t.feed(&fill("abcdefgh", &color), &mut vec![]);
    b.frames(
        "large_typing",
        &mut t,
        &[b"\x1b[20;5Hx".to_vec(), b"\x1b[20;5Hy".to_vec()],
        300,
    );
    let mut t = term();
    t.feed(&fill("abcdefgh", &color), &mut vec![]);
    b.frames(
        "large_scroll",
        &mut t,
        &[format!("\r\n{}", "line one ".repeat(cols / 10)).into_bytes()],
        300,
    );
    // Editor and TUI like: backgrounds, underlines, bold, italics and box drawing.
    let rich = |seed: usize| {
        fill("ab│─cdef", &move |y, x| {
            let n = x + y + seed;
            format!(
                "\x1b[0;3{};4{}{}m",
                n % 7 + 1,
                (n + 3) % 7 + 1,
                [";1", ";3", ";4", ""][n % 4]
            )
        })
    };
    b.frames("large_rich_full", &mut term(), &[rich(0), rich(1)], 200);
}
