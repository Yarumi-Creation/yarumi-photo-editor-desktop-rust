# Architecture

```
app ── ui (Slint)                       the window, tools, commands, jobs
 ├── gpu                                canvas on wgpu, and its processor twin
 ├── develop ── formats                 photos: RAW decoding, developing
 ├── library ── formats                 catalog, import, sidecars
 ├── vector                             drawings, text, shapes, SVG
 ├── merge                              HDR, panorama, focus, average
 ├── extend                             WebAssembly filters, ONNX models
 ├── pen                                pressure, tilt and buttons of drawing tablets
 └── project                            .yphoto files
        all of them ── document         tiles, layers, blending, brushes, commands, history
installer                               setup, terminal installer, uninstaller
```

## Document

Pictures are maps of 256 × 256 tiles with straight alpha in `u8`, `u16` or `f32`. Tiles are shared through `Arc`, so copying a
document costs almost nothing. Each step of the history is a whole document, and memory is only used for tiles that changed.
Old steps are dropped by count and by memory use.

`Editor` owns the history. The interface sends it `Command`s. While something is being dragged, changes go through
`edit_live` and become one step when the drag ends.

Layers hold pixels, a colour, a gradient, an adjustment, a group, or something *derived*: a recipe (text, shape, developed
photo) with cached pixels. Derived pixels are recomputed off the window's thread and patched in without adding a step.
Effects work the same way.

## Drawings

`document::art` is the vector model: a tree of objects, each with a transform, its figure, path, text or group, and a list of fills and
strokes. A drawing is a derived layer whose recipe holds that tree, so history, blending, masks, saving and export needed nothing new.
`vector::scene` renders the tree to tiles, `vector::geometry` does the measuring and transforming, and `vector::svg` reads and writes.
`vector::combine` joins areas (with linesweeper), `vector::pathfinder` makes objects from that, and `vector::nodes` edits points.
`vector::live` bends outlines for live effects, `vector::ink` lays out widths, arrowheads and brushes, `vector::make` bends whole objects and makes blends and copies, `vector::chart` draws tables, `vector::net` paints gradient meshes, `vector::stock` has the patterns and
brushes that come along, and `vector::autotrace` turns pixels into shapes. `svg::source` ties each object to its part of the text and keeps
objects whose text did not change, `svg::words` colours and checks the text, `svg::tidy` makes it smaller, `svg::share` gives it as code. All of them run when a drawing is shown; the tree keeps the settings.
The tree is checked and repaired when a file is opened. The application side is in `art`, `looks` (effects, brushes, tracing), `shaping` (warps, meshes, charts), `print` (PDF), `nodes`, `sheets` (artboards, aligning,
snapping), `assets` and `letters`.

`formats::ora` reads and writes OpenRaster, and `app::exchange` turns documents into it and into folders of parts ([EXCHANGE.md](EXCHANGE.md)).
Object plugins get the chosen objects as SVG text and give SVG text back, so they never see the program's own structures.
Cutting curves into lines, for drawing and for strokes, is limited by `vector::fineness`, which keeps files with absurd sizes from filling the memory.
PDF goes through SVG both ways in `formats::vector_pdf`: krilla writes pages from it and hayro turns pages into it, so there is one reader and one
writer of drawings. Fonts are those of the system; none come with the program.

`document::kit` holds what the drawings of a document share. Objects keep a copy of the colours, looks or parts they refer to, so drawing
never looks anything up; `vector::kit` changes the copies when the original changes. A step that changed one copy of a symbol makes that
copy the symbol and updates the others before it is completed, so it is one step to undo. `vector::align` has the arithmetic of lining up
and snapping.

## Painting

`document::paint` turns pen reports into stamps and stamps into tiles; it knows nothing of windows. A stroke keeps its own coverage and
the pixels from before it, so overlapping stamps do not build up unless the brush asks for it. Only tiles a report touched are drawn
again and sent to the graphics card. Stamping runs on the processor, several tiles at once: undo, masks and mixing need the pixels in
main memory anyway, and reading them back from the card would cost more than it saves.

The rest builds on the same document: a track of an animation and a page of a comic are groups of layers, listed in `Document::anim` and
`Document::book`. `anim::at` makes the document of one frame by hiding layers, so frames share all their tiles. A tile map is a derived
layer whose recipe holds the tiles. Guides, palette and references are plain fields. The application side is in `brushes`, `paint`,
`guides`, `fills`, `pixels`, `film`, `comic`, `board` and `lapse`.

## From change to screen

Every callback runs in `state::with`. It changes the state; afterwards the application compares the document with the last one
shown and marks the canvas and panels as out of date. They are refreshed once, at most every 7 ms, whatever number of events
came in. Panels are lists of generic controls (`Param`) that Rust fills; only rows that differ are replaced, so a slider under
the pointer is never rebuilt.

The canvas uploads tiles it has not seen, composes visible tiles in passes, keeps reduced copies for zoomed-out views, and
applies the display transform as a 3D table. The window uses the same `wgpu` device, so the picture never leaves the card.

## Work in the background

`App::job` is visible, can be stopped and reports errors. `App::quiet` keeps something up to date: one run at a time per name,
repeated if things changed meanwhile. A panic in either becomes a message. Results are applied on the window's thread, and only
if what they were computed from is still current.

## Writing files

Exports and projects are written to a temporary file beside the target and renamed, so a failure never leaves half a file. The
library and the developer never write to original photos.

## Safety

`unsafe` is denied everywhere except in the Windows part of the installer, which calls the registry and the shell, and in the Windows
and macOS parts of `pen`, which listen to the window's messages.
