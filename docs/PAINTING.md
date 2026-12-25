# Painting Studio

A workspace (F6) of the same program: it works on the same documents, layers, masks, filters and history as the Image Studio, and
switching between the two changes nothing in the picture. You can paint on pictures, on empty layers, on masks and on a layer over a
developed photo.

## Brushes

Each stroke is a row of stamps. A preset says what a stamp looks like and what drives it.

- **Tips**: round, square, imported pictures, several at once, a second tip as a mask. Paper texture. Bristles.
- **Paint**: opaque, building up, watercolour with darker edges, oil that picks up and mixes colour, smudging, erasing, sprays.
- **Dynamics**: size, opacity, flow, angle, scatter, colour and more, each driven by pressure, tilt, rotation, speed, direction or
  chance through a curve of its own.
- **Steadying**: none, averaging, a pulled string, catching up at the end, and straightening.
- **Library**: categories, favourites, search, tags, bundles, resource folders, older versions of a preset. MyPaint brushes can be
  imported; only the settings that have an equivalent here are taken over.

All brushes, tips and textures were made for this program.

## Guides and fills

Ruler, parallel lines, lines from a point, one, two and three-point perspective, isometric grid, ellipse, Bézier curve and mirror. They can
be combined, moved, turned and switched off. Mirrored, radial and kaleidoscope painting is in the options of the brush.

The bucket closes gaps in line art, grows under the lines, can look at another layer than the one it paints on, and fills with a colour,
a gradient or a pattern. *Enclose and fill* fills all closed areas inside a drawn loop. *Colour replacement* keeps light and shade.
*Bend with a net* bends a layer by the points of a net.

## Pixel art

A pencil without smoothing, palettes that limit what can be painted, exchange of colours, dithering, grids, painting across the edges for
seamless pictures, and enlarging without blur. On a *tile layer*, painting on one tile changes every place where that tile is used.
Sprites can be exported one by one, frames as a sheet.

## Animation

A track is a group of layers; the timeline says from which frame and for how long each drawing is shown. All other layers are the
background. Onion skins, playback in real time (frames are left out when the computer is too slow, never delayed), moving layers and a
camera with key frames. Export as GIF, animated WebP, PNG sequence or sprite sheet, and as MP4 or WebM when FFmpeg is installed.

GIF stores times in hundredths of a second, so frames there last a little more or less than asked while the whole length is right.

## Comics

A document with several pages, each a group of layers. Paper sizes with bleed and margins, panel layouts, a knife that divides panels, speech
bubbles with text that stays editable, screentones, focus and speed lines, reading from right to left. Export as PDF with trim and bleed
boxes, and as CBZ.

## References and time-lapse

References float over the canvas and beside it. They are saved with the document. They never appear in an export, except in *Export
picture and board*.

A time-lapse stores small pictures of the document while you work, never of the window. The size is the picture divided by 1, 2, 4, 8 and so
on, so that only tiles that changed have to be read; it can therefore be clearly smaller than the size you allow. The pictures are
in the program's data folder, not in the project file, and stay there until you delete them in the Studio panel.

## Drawing tablets

| System | How pens are read | Checked |
| --- | --- | --- |
| Windows | Windows Ink: pressure, tilt, rotation, eraser, side button, nearness | a pen simulated by Windows itself; **no real pen** |
| Linux, X11 | XInput 2 | compiled in CI, **never run with a pen** |
| Linux, Wayland | not supported: a pen acts as a mouse | – |
| macOS | AppKit tablet events | compiled in CI, **never run** |

WinTab is not implemented; tablets need "Windows Ink" switched on in their driver. No tablet of any maker has been tried, so none is
listed as supported. Touches are ignored while the pen is near.
