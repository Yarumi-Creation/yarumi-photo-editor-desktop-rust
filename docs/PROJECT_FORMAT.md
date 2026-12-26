# The `.yphoto` project file

A SQLite 3 database. `application_id` is `0x5950484F` ("YPHO") and `user_version` is the format version, now 2. A program must refuse a
higher version.

Version 2 added drawings (vector objects), the swatches, styles and symbols they share, artboards, and new settings of texts such as
letters set differently, columns and OpenType features, live effects, patterns, brushes and widths of strokes, what objects and artboards are exported as, warps, gradient meshes, blends, repeats and charts with their tables. Files of version 1 open as before, and a document that uses none of this is
still written as version 1, so older programs can open it. Objects refer to swatches, styles and symbols by number and also keep
what they look like, so a reader that ignores the shared list still shows them correctly.

- The manifest is one JSON text: the document (size, depth, profile, layers with their settings and recipes, guides, palette, animation, pages, references) and, for each
  layer, mask and selection, the list of its tiles as `[x, y, hash]`.
- Each tile is a row keyed by the BLAKE3 hash of its contents: the depth, then zstd-compressed little-endian samples. A tile is 256 × 256
  pixels; pixels are RGBA with straight alpha, masks one 16-bit channel.

Equal tiles are stored once. Saving again writes only new tiles and removes unused ones in a single transaction. The first save, and
"Save as", write a temporary file and rename it. Opening checks every hash.

Developed photos store the path of the original and the settings, plus the rendered pixels, so a project still opens when the
original is missing; it just cannot be developed further.

The tables and types are in [`crates/project/src/lib.rs`](../crates/project/src/lib.rs).
