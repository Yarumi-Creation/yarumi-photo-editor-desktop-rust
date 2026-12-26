# Development status

Version 0.1.0 and what was added since. How to read the last column:

- **window**: done in the real program on Windows 11 (GTX 1080 Ti), driven by script with screenshots looked at
- **test**: automated tests check the result; they run in CI on Windows, Linux and macOS
- **code**: written and compiled, nothing more

Nobody has used the program for daily work yet.

## Works

| Area | Checked |
| --- | --- |
| New, open, save, save as, several documents, close with unsaved changes, recent files | window |
| Project file: only changed tiles written, damage found, newer versions refused | test, window |
| Autosave every few minutes, and an offer to restore after a crash | window |
| 8, 16 and 32 bit documents, converting between them | test |
| Undo and redo of everything, history panel, snapshots | test, window |
| Layers, groups, masks, clipping, 19 blend modes, opacity, locking, alignment | test, partly window |
| 15 adjustment layers, `.cube` tables included | test, partly window |
| 21 live filters, 8 layer styles | test, partly window |
| Brushes: tips, dynamics, textures, watercolour, oil, bristles, sprays, steadying, symmetry | test; a sheet with every brush is compared in CI; some in window |
| Brush library: presets, categories, favourites, search, tags, versions, bundles, MyPaint import | test; browsing, previews and settings in window |
| Pens on Windows: pressure, tilt, rotation, eraser, button, pressure curve, palms | a pen simulated by Windows; **no real pen** |
| Pens on X11 and macOS | code |
| Drawing guides (perspective in window), mirror, composition guides | test, partly window |
| Quick menu, layouts, own tool choice, canvas only | quick menu in window, the rest code |
| Colour wheel, sliders, harmonies, palettes, mixing, palette from picture | test, wheel in window |
| Bucket with gaps, growing, patterns and reference layer; enclose and fill; colour replacement; bending net | test; bucket and net in window |
| Pixel art: palettes, tile layers, seamless painting, dithering, sizes without blur, sprites | test; tile layers in window |
| Animation: tracks, timeline, onion skin, playback, moving layers and camera, import | test; tracks, onion skin and playback in window |
| Animation export: GIF, WebP, PNG sequence, sprite sheet, MP4, WebM | test (videos where FFmpeg is found); GIF in window |
| Comics: pages, paper, panels, knife, bubbles, tones, lines | test, window |
| Comic export: PDF, CBZ | test; PDF in window |
| References: move, scale, turn, sample colours, lay out, export the board | test; adding in window |
| Time-lapse: recording, continuing with the project, export | test; recording and MP4 in window |
| Clone, heal, spot removal, patch, red eye, smudge, warp, blur, sharpen, dodge, burn, sponge, fill from surroundings | test; clone, heal, spot removal, patch, smudge and warp in window |
| Selections: rectangle, ellipse, lassos, wand, quick selection, colour and brightness range, grow, shrink, border, soften, saved ones | test, partly window |
| Transform, perspective, crop, straighten, resize, canvas size | test, partly window |
| Text (also along a shape), shapes, paths | test, partly window |
| Vector Studio: drawing shapes, paths and text; choosing, moving, scaling, turning, copying, grouping; objects panel | test, window |
| Vector Studio: several fills and strokes, gradients, corners, clipping, order, locking, converting to paths | test, partly window |
| Vector Studio: editing points and lines, pencil, knife, scissors, joining, gradient ends on the canvas | test, window |
| Vector Studio: subtracting, live combined shapes, shape builder, outlining strokes | test, window |
| Vector Studio: uniting, intersecting, excluding, dividing, trimming, merging, cropping, joining as one path | test, window |
| Vector Studio: artboards (drawing, duplicating with objects, exporting), aligning, equal gaps, snapping to objects and artboards | test, window |
| Vector Studio: symbols with copies that follow, paints to swatches, area text, text on a path, font browser | test, window |
| Vector Studio: styles, text styles, letters set differently, columns, OpenType features, taking assets from a project, arranging artboards | test, not tried in the window |
| Vector Studio: adding effects, filling with a pattern, brushes on lines, vector brush by mouse, width tool, eraser, expanding, tracing in colours | test, window |
| Vector Studio: the other tracing modes, new patterns, brushes and arrowheads from objects, drawing patterns and effects from SVG | test or code, not tried in the window |
| Vector Studio: pen pressure in the vector brush | code only, no tablet |
| Vector Studio: choosing objects with the same fill | window |
| Vector Studio: choosing alike in other ways, simplifying a path from the menu, adding a gradient colour by double click | not tried yet |
| Vector Studio: SVG source beside the canvas: choosing both ways, typing, mistakes, undo, replacing everywhere (2,500 objects) | test, window |
| Vector Studio: making SVG smaller with a comparison | test; the dialog in window, saving not tried |
| Vector Studio: attributes below the source, formatting, going to elements; copying as SVG, path data, CSS, Base64, React and Slint | test or code, not tried in the window |
| Vector Studio: icon templates, guides, small sizes, whole pixels, sharp zooming, exporting an artboard in several formats | test, window |
| Vector Studio: exporting single objects, own export presets, exporting again after saving, ICO and SVGZ | test or code, not tried in the window |
| Vector Studio: warp and perspective handles, gradient mesh (points, colours, new lines), blends, repeats in rows, rings and mirrored, isometric planes, perspective grid | test, window |
| Vector Studio: charts from typed and CSV tables, saving and opening them | test, window; all ten kinds looked at as pictures, bars in the window |
| Vector Studio: repeating along a line, mesh handles, meshes as flat shapes in SVG, lines following the grids, tables from JSON | test or code, not tried in the window |
| PDF out: shapes, text with its font, marks, check before printing | test, window; read back by this program only, **no print shop and no other reader was tried** |
| PDF in: one file of another program and its own | test, window |
| PDF: artboards with bleed as pages, several pages in, Illustrator files | pages by test; **no real Illustrator file was tried** |
| Vector Studio: a picture as an object, the area of objects as a selection and mask | test, window |
| Vector Studio: drawings with up to 100,000 objects, odd and huge coordinates | test and [measured](docs/PERFORMANCE.md); window with 20,000 |
| OpenRaster in and out | test, window; not tried with Krita or GIMP |
| Parts for video | test, window; not tried in a video editor |
| SVG in, with a list of what was left out or changed; SVG out | test (pictures compared with resvg, written and read again), window |
| Colour, histogram, navigator, info, channels, colour samples, guides, grid, rulers, soft proof | window or code |
| Export with sizes, profiles, presets and warnings | test, window |
| Develop: tone, colour, curves, mixer, grading, detail, optics, geometry, crop, local masks, presets, snapshots, copy and paste | test, partly window |
| RAW decoding | test with a generated DNG; no real camera file was tried |
| Library: import, ratings, flags, labels, keywords, search, albums, duplicates, similar photos, sidecars, missing files, backup | test, partly window |
| Converter: many files, presets, names, retry | window |
| HDR, panorama, focus stack, average | test; HDR and panorama in window |
| Plugins in a sandbox: filters and objects | test, window |
| Plugins that make shapes, import and export | test (the interface), not tried in the window |
| AI models as ONNX files | test with a tiny network; no real model was tried |
| Dropping files and folders on the window (not on Wayland) | code |
| Command search, own shortcuts, themes, text size, settings | window |
| Software drawing without a graphics card | test (same result as the card), window |
| Installer, uninstaller, packages, updater | run on Windows by hand; CI for the rest, see below |

## Limits you will meet

- **No real drawing tablet was tried.** Under Wayland a pen acts as a mouse; WinTab is not implemented. See [PAINTING.md](docs/PAINTING.md).
- Brush strokes are computed by the processor. Very large or wet brushes on big pictures lag; see [PERFORMANCE.md](docs/PERFORMANCE.md).
- Animations have no sound. Lettering in bubbles runs horizontally only.
- The monitor's profile is not read from the system; choose it in Settings → Colour. HDR screens show normal range.
- Developing, filters and merging use the processor only.
- Drawings are computed by the processor and kept as pixels until they change.
- PDF has RGB colours only: no CMYK, spot colours, overprint or PDF/X. Text of opened PDF files comes as shapes. No EPS.
- No PSD, HEIF, AVIF or JPEG XL; see [FORMAT_SUPPORT.md](docs/FORMAT_SUPPORT.md).
- No lens profiles; corrections are by hand.
- Selecting a subject, removing a background, denoising or enlarging with AI needs a model you add. None is included.
- Documents are RGB; CMYK only as a soft proof.
- The strip under Develop shows up to 60 photos.
- No tethering, map view, face recognition, scripting or cloud features.
- English only.

## Platforms

| | Built and tested in CI | Window opened | Used by hand |
| --- | --- | --- | --- |
| Windows x64 | yes | yes | by script |
| Linux x86_64 | yes | in CI on a virtual X11 screen; Wayland never | no |
| macOS, Apple and Intel | yes | no | no |

Packages are not signed.
