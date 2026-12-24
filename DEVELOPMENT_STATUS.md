# Development status

Version 0.1.0, not released. How to read the last column:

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
| Brush, pencil, mixer, eraser: tips, jitter, texture, smoothing, symmetry, pen pressure for size and opacity | test, brush in window; pressure is code |
| Clone, heal, spot removal, patch, red eye, smudge, warp, blur, sharpen, dodge, burn, sponge, fill from surroundings | test; clone, heal, spot removal, patch, smudge and warp in window |
| Selections: rectangle, ellipse, lassos, wand, quick selection, colour and brightness range, grow, shrink, border, soften, saved ones | test, partly window |
| Transform, perspective, crop, straighten, resize, canvas size | test, partly window |
| Text (also along a shape), shapes, paths, SVG in and out | test, partly window |
| Colour, histogram, navigator, info, channels, colour samples, guides, grid, rulers, soft proof | window or code |
| Export with sizes, profiles, presets and warnings | test, window |
| Develop: tone, colour, curves, mixer, grading, detail, optics, geometry, crop, local masks, presets, snapshots, copy and paste | test, partly window |
| RAW decoding | test with a generated DNG; no real camera file was tried |
| Library: import, ratings, flags, labels, keywords, search, albums, duplicates, similar photos, sidecars, missing files, backup | test, partly window |
| Converter: many files, presets, names, retry | window |
| HDR, panorama, focus stack, average | test; HDR and panorama in window |
| Plugins in a sandbox | test, window (the example plugin) |
| AI models as ONNX files | test with a tiny network; no real model was tried |
| Dropping files and folders on the window (not on Wayland) | code |
| Command search, own shortcuts, themes, text size, settings | window |
| Software drawing without a graphics card | test (same result as the card), window |
| Installer, uninstaller, packages, updater | run on Windows by hand; CI for the rest, see below |

## Limits you will meet

- **Pen pressure** is read on Windows only, and tilt nowhere. No pen was at hand to try it.
- The monitor's profile is not read from the system; choose it in Settings → Colour. HDR screens show normal range.
- Developing, filters and merging use the processor only.
- Warping is a brush (push, grow, shrink, twist), not a mesh. No combining of shapes, no artboards.
- No PSD, HEIF, AVIF, JPEG XL or PDF; see [FORMAT_SUPPORT.md](docs/FORMAT_SUPPORT.md).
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

Packages are not signed. The licence is not chosen; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
