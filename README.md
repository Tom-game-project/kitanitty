# kitanitty

Minimal terminal emulator in Rust. The current tree contains the **Phase 1 prototype**. Sixel, Kitty Graphics Protocol, configuration, clipboard, and font zoom are planned for later phases and are not implemented yet.

## Architecture

- `src/pty.rs`: POSIX PTY creation, shell launch, resize, and SIGWINCH.
- `src/terminal.rs`: byte oriented VT/ANSI state machine. Terminal state is owned by the I/O thread.
- `src/grid.rs`: fixed size visible cell rows, bounded `VecDeque` scrollback, alternate screen storage, and per row dirty flags.
- `src/render.rs`: SDL2 window, OpenGL drawing, and a FreeType glyph atlas. Image textures will be owned here in later phases and positioned in cell coordinates.
- `src/main.rs`: window events, PTY input, and a bounded channel for rendered snapshots.

The I/O thread parses PTY output. The window thread owns the OpenGL context. Synchronized output mode 2026 delays frame publication until the mode is disabled. The channel is bounded to keep the producer from creating an unbounded queue.

## Build and run

Install Rust, SDL2, OpenGL, and FreeType development libraries. On Debian or Ubuntu:

```sh
sudo apt install build-essential libsdl2-dev libgl-dev libfreetype-dev fonts-noto-core
cargo run --locked
```

On macOS, install SDL2 and FreeType with Homebrew, then run `cargo build` and `cargo run`. The default font is Noto Sans Mono on Linux and Menlo on macOS. Set `KITANITTY_FONT` to another font file if needed. A graphical session is required. `SHELL` selects the launched shell; the child receives `TERM=xterm-256color` and `COLORTERM=truecolor`.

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

After Sixel and Kitty support is added, use these commands to verify images:

```sh
img2sixel image.png
chafa --format sixel image.png
kitten icat image.png
```

## Current limits

This prototype uploads glyphs to a GPU atlas, but currently redraws the full visible grid after each PTY update. It does not yet use GPU instancing or dirty row uploads. Basic mouse button reporting and application cursor keys are wired to window input. Mouse motion reporting, bracketed paste input, selection, and clipboard are not wired yet. The parser recognizes bracketed paste, mouse, and synchronized output modes. OSC, DCS, and APC strings are skipped until their terminators; image decoding begins in Phases 3 and 4.
