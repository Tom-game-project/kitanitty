# Architecture

## Data flow

The PTY I/O thread owns the VT parser and terminal state. It reads up to 64 KiB at a time, applies control sequences, writes query responses to the PTY, and publishes visible snapshots through a bounded channel. The main thread owns SDL2 events and the OpenGL context. Key and mouse input go directly to the PTY.

## Grid and scrollback

`Grid` owns fixed width rows of `Cell`. Each cell keeps up to 32 bytes of UTF-8 inline, its display width, and compact color/style fields. A bounded `VecDeque` stores lines removed from the primary screen. The alternate screen is a separate `Grid` without scrollback. Dirty flags identify changed rows; a later render pass can use them to upload only changed geometry. The current Phase 1 renderer still repaints the entire visible screen after each published snapshot.

## Rendering and image ownership

The renderer owns the OpenGL context, the FreeType face, and a 1024 by 1024 glyph atlas. It batches background quads and glyph quads separately. Image texture storage will be owned by the renderer, keyed by protocol image ID. Placements will reference textures and anchor to cell coordinates so they move with scrolling. Deletion or scrollback eviction will remove the final placement reference and release the corresponding GPU texture.

## Phase boundaries

1. PTY, grid, VT parsing, and text rendering.
2. Minimal file configuration and copy, paste, font zoom bindings.
3. Sixel DCS decoder, cell anchored placements, and tests.
4. Kitty APC decoder, chunk assembly, formats, placement/deletion, and tests.
5. Replace whole grid snapshots and full redraws with changed row transfers, add instanced drawing, then measure throughput, latency, and memory.
