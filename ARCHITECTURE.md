# Architecture

## Data flow

The PTY I/O thread owns the VT parser and terminal state. It reads up to 64 KiB at a time, applies control sequences, writes query responses to the PTY, and publishes visible snapshots through a bounded channel. The main thread owns SDL2 events and the OpenGL context. Key and mouse input go directly to the PTY.

The reader waits for PTY readiness with poll. It stops parsing at each synchronized frame boundary so that adjacent frames in a single read can be published separately. Image fragments alone do not trigger snapshots. The window thread waits on the frame channel with a short timeout to service SDL input.

## Clipboard

The window thread tracks selection endpoints against the displayed grid and uses SDL for clipboard text. A wrap flag on the last cell distinguishes soft wraps from explicit line breaks. Each snapshot carries the application's bracketed paste mode. The window thread queues pasted text and keyboard input in order and retries partial PTY writes without blocking on a full PTY.

## Grid and scrollback

`Grid` owns fixed width rows of `Cell`. Each cell keeps up to 32 bytes of UTF-8 inline, its display width, and compact color/style fields. A bounded `VecDeque` stores lines removed from the primary screen. The alternate screen is a separate `Grid` without scrollback. Dirty flags identify changed rows; a later render pass can use them to upload only changed geometry. The current renderer still repaints the entire visible screen after each published snapshot.

## Rendering and image ownership

The renderer owns the OpenGL context, the FreeType face, and a 1024 by 1024 glyph atlas. It batches background quads and glyph quads separately. The I/O thread decodes Sixel DCS and Kitty APC strings. Each screen owns its Kitty transfer state and ID map. Cell placements share immutable RGB or RGBA buffers with visible snapshots through Arc. RGB tiles use three bytes per pixel until upload. The renderer expands small tiles in reusable staging storage and uploads larger RGB images directly. Each decoded image has a unique texture key so reused protocol IDs cannot alias stale GPU data. The renderer scans placements from front to back to skip offscreen images and images fully hidden by an RGB placement with identical bounds. It draws visible images in their original order. During one paint, textures leaving the visible set can be reassigned to incoming images of the same size with glTexSubImage2D. Unused textures are deleted before the paint ends. The renderer releases remaining textures before destroying the context. The per-screen placement list and Kitty ID map each have a 128 MiB pixel budget.

## Phase boundaries

1. PTY, grid, VT parsing, and text rendering.
2. Minimal file configuration and copy, paste, font zoom bindings.
3. Sixel DCS decoder, cell anchored placements, and tests.
4. Kitty APC decoder, chunk assembly, formats, placement/deletion, and tests.
5. Replace whole grid snapshots and full redraws with changed row transfers, add instanced drawing, then measure throughput, latency, and memory.
