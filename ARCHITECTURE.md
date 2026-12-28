# Architecture

## Data flow

The PTY I/O thread owns the VT parser and terminal state. It reads up to 64 KiB at a time, applies control sequences, writes query responses to the PTY, and publishes visible snapshots through a mailbox that holds the newest frame. The main thread owns SDL2 events and the OpenGL context. Key, mouse and paste data go to the I/O thread, which is the only writer of the PTY. Query replies share its nonblocking output queue, so a child that never reads cannot block the terminal, and replies never split a paste. Unsent replies are dropped beyond 1 MiB.

The reader waits for PTY readiness with poll. It stops parsing at each synchronized frame boundary so that adjacent frames in a single read can be published separately. Image fragments alone do not trigger snapshots. The window thread sleeps in the SDL event queue and is woken by an SDL event for a new frame. A synchronized update that is not finished within one second is shown anyway.

## Clipboard

The window thread tracks selection endpoints against the displayed grid and uses SDL for clipboard text. A wrap flag on the last cell distinguishes soft wraps from explicit line breaks. Each snapshot carries the application's bracketed paste mode. Pasted text and keyboard input are queued in order.

## Grid and scrollback

`Grid` owns fixed width rows of `Cell`. Each cell keeps up to 24 bytes of UTF-8 inline, its display width, and compact color/style fields. A bounded `VecDeque` stores lines removed from the primary screen. The alternate screen is a separate `Grid` without scrollback. Every row has a stamp that changes with its content and moves with the row when it scrolls. Equal stamps mean equal content, in any grid. A snapshot copies only rows whose stamp differs from the recycled grid, and the renderer rebuilds only their geometry. `Grid::touch` has to follow every direct change to a cell.

## Rendering and image ownership

The renderer owns the OpenGL context, the FreeType face, and a 2048 by 2048 glyph atlas, which starts over when it is full. Backgrounds, glyphs and decorations are three batches of 16-byte quads (`src/quads.rs`). They live in GPU buffers, a shader expands each instance to its corners, and only ranges that changed are uploaded. Rows that stayed or scrolled are copied from the previous frame. Drivers without instancing get the same quads expanded on the CPU, with identical pixels.

## Partial repaint

On Linux the renderer queries [EGL buffer age](https://registry.khronos.org/EGL/extensions/EXT/EGL_EXT_buffer_age.txt) or [GLX buffer age](https://registry.khronos.org/OpenGL/extensions/EXT/GLX_EXT_buffer_age.txt) before painting. It compares the current grid with the row stamps and cursor of the frame that occupies the acquired back buffer. An unknown age, an age beyond four swaps, or invalid history forces a full paint. Images, selections, window exposure, resize and glyph resets invalidate the history. No extra framebuffer is allocated.

For text edits, the renderer extends the changed band by the glyph overhang, clips clearing and drawing with the OpenGL scissor test, and submits only the rows that might intersect the clip. This includes glyphs that start outside the clip. Both the fixed pipeline and instanced renderer use the same row spans.

## Image decoding and drawing

The I/O thread parses Sixel DCS and Kitty APC strings and spreads decoding over a worker pool with `parallel_for`, which returns only after every part finished, also after a panic. Sixel bands are decoded while the rest of the image is still arriving; unusual data falls back to decoding the complete string. Files and shared memory are read with `pread`, because a mapping would let a client that truncates the object crash the terminal. Images deleted within a synchronized update stay on screen until another image takes their place, text appears below them, the screen is cleared, or a deadline passes (5 seconds while images keep coming, otherwise 1 second): a busy zellij ends updates after the deletions and sends the new images later. Images without an ID are dropped once a newer opaque one covers them, and sending an ID again removes its old placements. Each screen owns its Kitty transfer state and ID map. Cell placements share immutable RGB or RGBA buffers with visible snapshots through Arc. Small RGB tiles use three bytes per pixel until upload. Larger images are expanded to RGBA while decoding, since drivers convert packed RGB slowly on the window thread. Decoded buffers are recycled through a pool of at most 128 MiB. Each decoded image has a unique texture key so reused protocol IDs cannot alias stale GPU data. On x86-64 with SSSE3, a byte shuffle expands 16 RGB pixels at a time. The scalar path handles short tails and other CPUs. Raw RGB transfers skip the alpha scan.

The renderer scans placements from front to back. It skips offscreen images and images fully covered by decoded opaque tiles. It merges adjacent or overlapping rectangles with equal horizontal or vertical spans, tracking up to 32 regions. Fragmentation beyond the limit can cost extra draws but cannot hide visible pixels. The renderer draws surviving images from back to front. During one paint, textures leaving the visible set can be reassigned to incoming images of the same size with glTexSubImage2D. Unused textures are deleted before the paint ends. The renderer releases remaining textures before destroying the context. The per-screen placement list and Kitty ID map each have a 128 MiB pixel budget.

## Phase boundaries

1. PTY, grid, VT parsing, and text rendering.
2. Minimal file configuration and copy, paste, font zoom bindings.
3. Sixel DCS decoder, cell anchored placements, and tests.
4. Kitty APC decoder, chunk assembly, formats, placement/deletion, and tests.
5. Changed row transfers and cached row geometry (done). Text is drawn with instancing and partial buffer uploads (done). Partial repaint is available for text on Linux with buffer age support.

Hot path changes are checked with `scripts/perf-gate.sh`.
