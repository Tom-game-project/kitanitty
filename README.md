# kitanitty

Minimal terminal emulator in Rust. Supports Sixel, Kitty image transfers over the PTY, files and shared memory (including source cropping and Unicode placeholders), Kitty keyboard protocol (flag 1), scrollback viewing, OSC 0/2/52, focus events, HiDPI scaling, and a zero-dependency Ghostty-style configuration file.

## Copy, paste and scrollback

Drag with the left mouse button to select visible terminal text (double-click for word selection, triple-click for line selection). Hold Shift while dragging when an application captures the mouse. Copy preserves explicit line breaks and joins automatically wrapped lines. Scroll through primary-screen scrollback with the mouse wheel or `Shift+PageUp` / `Shift+PageDown`.

| Action | Linux | macOS |
|---|---|---|
| Copy selection | Ctrl+Shift+C | Command+C |
| Paste clipboard | Ctrl+Shift+V | Command+V |
| Scroll history | Mouse wheel / Shift+PageUp/Down | Mouse wheel / Shift+PageUp/Down |

Ctrl+C still goes to the terminal application. Paste uses bracketed paste when enabled by the application. In normal mode each pasted line break acts like Enter. Applications can also write to the system clipboard via OSC 52 (write-only by default; configurable with `osc52 = off`).

## Configuration and CLI

Configuration is optional and uses a flat Ghostty-style `key = value` format (`#` starts a comment). Resolution order: CLI flags > environment variables (`KITANITTY_FONT`, `KITANITTY_CONFIG`) > `$XDG_CONFIG_HOME/kitanitty/config` (fallback `~/.config/kitanitty/config`) > built-in defaults.

```ini
# ~/.config/kitanitty/config
font = JetBrainsMono Nerd Font
font-fallback = Noto Sans CJK JP
# In logical pixels, 6 to 96.
font-size = 16

window-width = 960
window-height = 600
window-padding = 0
scrollback = 5000
osc52 = write
# Frames with changed images always wait for the display, text only with vsync = true.
vsync = false

background = #101217
foreground = #dcdcdc
cursor-color = #b4c3eb
selection-background = #5397eb
palette = 0=#000000
palette = 1=#cd3131
```

### Fonts

`font` and `font-fallback` take the family name of an installed font, optionally with a style (`JetBrainsMono Nerd Font:style=Medium`), or the path of a font file. `kitanitty --list-fonts` prints the installed monospace families. Try one without editing the configuration:

```sh
kitanitty --font "JetBrainsMono Nerd Font" --font-size 18
```

If the font is not installed, a message names the one used instead. Characters missing from `font` come from the `font-fallback` fonts in the given order, then from any other installed font. Icons are taken from an installed Nerd Font, so `Symbols Nerd Font` next to an ordinary font is enough. Icons shrink to one cell, or use up to two when a blank follows. Powerline separators fill their cell exactly. Ligatures and color emoji are not supported, and bold and italic are derived from the regular font.

Supported CLI options:

```sh
kitanitty [--config PATH] [--font NAME] [--font-size SIZE] [-e COMMAND [ARGS...]] [-- COMMAND [ARGS...]]
kitanitty --list-fonts | --help | --version
```

## Architecture

- `src/config.rs`: zero-dependency `key = value` config parser, CLI flags, and color palette.
- `src/pty.rs`: POSIX PTY creation, shell/command launch, resize, and SIGWINCH.
- `src/io.rs`: the I/O thread. Sole reader and writer of the PTY, and publisher of the newest frame.
- `src/wait.rs`: waits for the display server and for new frames at once.
- `src/payload.rs`, `src/inflate.rs`, `src/unfilter.rs`: base64 while it arrives, parallel inflate, and PNG filters.
- `src/pump.rs`: reads ahead on a second thread while output is heavy.
- `src/damage.rs` tracks the row stamps and cursor of the four most recent frames for partial repaint.
- `src/quads.rs`: instanced drawing of backgrounds, glyphs and decorations.
- `src/graphics.rs`: worker pool, bounded buffer pool, images and placements.
- `src/sixel.rs`, `src/kitty.rs`, `src/transfer.rs`: image decoders, and file/shared memory transfers.
- `src/terminal.rs`: byte oriented VT/ANSI state machine (including OSC 0/2/4/10/11/12/52 and focus mode 1004). Terminal state is owned by the I/O thread.
- `src/cell.rs`: 16-byte cells, colors, combining marks, and the packed scrollback.
- `src/grid.rs`: fixed size visible cell rows, anchored scrollback view, alternate screen storage, and per row content stamps.
- `src/keys.rs`: SDL keycode encoding for xterm modifiers and Kitty keyboard protocol flag 1.
- `src/fonts.rs`: font lookup with fontconfig, fallback fonts, cell metrics, and FreeType rasterization.
- `src/render.rs`: SDL2 window, HiDPI-aware OpenGL drawing, glyph atlas, and IME cursor rect updates.
- `src/main.rs`: event-driven window loop, wake pipe + SDL wake events for zero-polling idle, and drawing of the newest published frame.

The I/O thread parses PTY output. The window thread owns the OpenGL context. Synchronized output mode 2026 delays frame publication until the mode is disabled, for at most one second. Only the newest frame is kept, so a slow window never holds up the parser.

## Build and run

Install Rust (1.88+), SDL2, OpenGL, FreeType, and fontconfig development libraries. Linux also needs EGL. On Debian or Ubuntu:

```sh
sudo apt install build-essential libsdl2-dev libgl-dev libegl-dev libfreetype-dev libfontconfig-dev fonts-noto-core
cargo run --locked
```

On macOS, install SDL2, FreeType and fontconfig with Homebrew, then run `cargo build` and `cargo run`. The default font is Noto Sans Mono on Linux, or the monospace font of the system if that is missing, and Menlo on macOS. A graphical session is required. `SHELL` selects the launched shell; the child receives `TERM=xterm-256color` and `COLORTERM=truecolor`.

Run checks with:

```sh
cargo test --offline
cargo clippy --offline --all-targets -- -D warnings
```

## Manual checks

Run these commands in the new window. The first should print orange text. Resize the window and repeat `stty size` to check that the row and column counts change. Exit Vim with `:q` and Enter. The previous shell output should reappear.

```sh
printf '\033[38;2;255;128;0mtruecolor\033[0m\n'
stty size
vim -Nu NONE
```

Try any of these image viewers with a local PNG.

```sh
img2sixel image.png
chafa --format sixel image.png
kitten icat --transfer-mode=stream image.png
```

## Full-screen terminal applications

Try `vim -Nu NONE -c vsplit` or `nvim --clean -c vsplit`. Check the divider and status lines, then use `:qa!` to return to the shell. In tmux or Zellij, resize the window with multiple panes open and check that scrolling in a pane leaves the status bar intact.

On Linux with SDL offscreen OpenGL, the following tests drive the installed editors via a PTY and check a simulated pane layout by reading pixels from OpenGL. The pane test does not start a multiplexer server.

```sh
SHELL=/bin/sh SDL_VIDEODRIVER=offscreen cargo test editor_smoke -- --ignored
SDL_VIDEODRIVER=offscreen cargo test pane_pixels -- --ignored
SDL_VIDEODRIVER=offscreen cargo test row_cache_is_minimal_and_exact -- --ignored
SDL_VIDEODRIVER=offscreen cargo test crop_and_placeholder_pixels -- --ignored
SHELL=/bin/sh SDL_VIDEODRIVER=offscreen cargo test sdl_key_events_to_pty -- --ignored
```

## tmux, Sixel and docview.nvim

kitanitty advertises Sixel support via DA1 (`ESC [ ? 1 ; 2 ; 4 c`) and supports Kitty graphics source cropping (`x`, `y`, `w`, `h`), virtual placements (`U=1`), and Unicode placeholders (`U+10EEEE` with combining row/column/MSB diacritics and SGR 58/59 underline color placement IDs).

To use both Sixel and Kitty graphics inside tmux (3.4+ built with Sixel support), enable passthrough, truecolor (`RGB`), underline colors (`usstyle`), Sixel (`sixel`), and synchronized output (`sync`) as shown in [patches/tmux.conf.example](patches/tmux.conf.example):

```sh
tmux show-options -Apv allow-passthrough
tmux show-options -s terminal-features
```

Inside a tmux pane running in kitanitty, verify Sixel and Kitty graphics with:

```sh
img2sixel image.png
chafa --format sixel image.png
kitten icat --transfer-mode=stream --unicode-placeholder=yes image.png
```

## tuiland

Run `cargo run --release --locked` from this repository in a graphical session. In the new terminal window, use an existing tuiland release build and its Wayland test client.

```sh
cd /path/to/tuiland
cargo build --release --all-targets
./target/release/tuiland --no-gpu -p kitty-direct ./target/release/examples/simple_shm
```

Expect a moving gradient. Move the pointer, resize the window and press Ctrl+Backslash to exit. Replace `kitty-direct` with `sixel` for the other decoder. Select the protocol explicitly because automatic detection may choose text blocks. On Linux, `-p kitty` transfers frames through shared memory and is the fastest mode.

To display tuiland inside tmux with Kitty Unicode placeholders (wrapping each APC chunk, virtual placement, and delete in `DCS tmux;` with doubled ESC bytes), apply [patches/tuiland-tmux-kitty.patch](patches/tuiland-tmux-kitty.patch) to your tuiland checkout, enable `allow-passthrough on` in tmux, and run `-p kitty-direct`:

```sh
git -C /path/to/tuiland apply /path/to/kitanitty/patches/tuiland-tmux-kitty.patch
cargo build --release --manifest-path /path/to/tuiland/Cargo.toml
./target/release/tuiland --no-gpu -p kitty-direct ./target/release/examples/simple_shm
```

For an optional Linux integration test, run this in the kitanitty repository with a writable XDG_RUNTIME_DIR, Unix socket support and SDL offscreen OpenGL.

```sh
SHELL=/bin/sh SDL_VIDEODRIVER=offscreen TUILAND_BIN_DIR="/path/to/tuiland/target/release" cargo test tuiland_smoke -- --ignored
```

## Performance gate

`scripts/perf-gate.sh [BASE]` compares the working tree with a base revision (default `HEAD`) on the same machine. It builds both, runs the same suites alternately, prints every metric and exits with an error when one is more than 10 percent slower. Run it before committing a change to a hot path.

```sh
scripts/perf-gate.sh            # against HEAD
ROUNDS=9 LIMIT=5 scripts/perf-gate.sh 81c82bd
```

`src/perf.rs` measures parsing, text and image frames up to the finished GPU work. `tests/e2e.rs` starts the real binary and measures complete round trips through the PTY. The in-process text benchmark reuses the same offscreen buffer (age 1). It excludes swaps and cannot predict whether a window system will preserve buffers. Timing depends on the machine, so `cargo test` checks amounts of work instead: rows copied per snapshot, geometry rows rebuilt and glyphs loaded per frame, images kept, and buffer memory.

## Flicker check

`scripts/flicker.sh solid|busy|earth|URL` runs Firefox in tuiland in zellij in kitanitty, offscreen and with a temporary profile and session. It drags the page around, reads back every frame, and fails on holes, torn frames or blinking. `earth` needs network access. `KT_FLICKER_W`, `KT_FLICKER_H` and `KT_FLICKER_SECS` change the window size and duration.

## Image performance checks

For video in a Zellij floating pane, compare the same client and window size inside and outside Zellij. Use `TUILAND_STATS=1 tuiland -p kitty-direct -s 800x450 --fps 30 <client>` in each case and compare the send times printed on exit. Zellij can spend substantial time decoding and re-encoding images. Keep the protocol and client workload identical for this comparison.

The in-process replay below cannot detect slowdowns from PTY scheduling. For end-to-end checks, also measure a PTY producer writing frames and waiting for a reply after the terminal swaps buffers.

To replay captures, put raw Kitty and Sixel terminal output in `kitty.frames` and `sixel.frames` under one directory. Each frame must end with the synchronized output marker `ESC [ ? 2026 l`. Set `KT_FRAMES` to the directory. The benchmark expects a 96 by 30 character grid and reports per-frame parsing, snapshot and OpenGL completion times. It excludes PTY transport, disk reads and window presentation.

```sh
SDL_VIDEODRIVER=offscreen cargo test --release image_replay -- --ignored --nocapture
SDL_VIDEODRIVER=offscreen cargo test --release perf_bottlenecks -- --ignored --nocapture
SDL_VIDEODRIVER=offscreen cargo test image_replacement_pixels -- --ignored
```

## Current limits

Kitty supports RGB, RGBA and PNG with optional zlib compression, sent directly (`t=d`), in regular files (`t=f`, `t=t`) or, on Linux, in shared memory (`t=s`), source rectangle cropping (`x`, `y`, `w`, `h`), z-index layering, placement by ID, virtual placements (`U=1`) with Unicode placeholders (`U+10EEEE`), and deletion by ID or all. Files below `/proc`, `/sys` and `/dev` are refused, except for `/dev/shm`. Kitty keyboard protocol supports disambiguate mode (flag 1) and per-screen stack push/pop. Sixel supports RGB and HLS palette definitions, repeats and transparent backgrounds. Images are limited to 8192 pixels per axis and 64 MiB decoded. Images scroll off the visible grid without being retained in scrollback. Linux text rendering repaints the changed rows and nearby glyphs when EGL or GLX reports a usable buffer age. Images, active selections, macOS and unknown buffer contents use full redraws.

## License

Licensed under the [Mozilla Public License 2.0](LICENSE) (`MPL-2.0`).
