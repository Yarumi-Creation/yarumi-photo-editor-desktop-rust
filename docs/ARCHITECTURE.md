# Architecture

```
app ── ui (Slint)                       the window, tools, commands, jobs
 ├── gpu                                canvas on wgpu, and its processor twin
 ├── develop ── formats                 photos: RAW decoding, developing
 ├── library ── formats                 catalog, import, sidecars
 ├── vector                             text, shapes, SVG
 ├── merge                              HDR, panorama, focus, average
 ├── extend                             WebAssembly filters, ONNX models
 └── project                            .yphoto files
        all of them ── document         tiles, layers, blending, commands, history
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

`unsafe` is denied everywhere except in the Windows part of the installer, which calls the registry and the shell.
