# Vector Studio

A workspace for shapes, paths and text that stay editable. It works on the same documents as the other studios: a *drawing* is a layer
like any other, so photos, paint and vectors share one file, one history and one export. Going to another studio never turns objects
into pixels. The full plan is [VECTOR_SPECIFICATION.md](VECTOR_SPECIFICATION.md); [DEVELOPMENT_STATUS.md](../DEVELOPMENT_STATUS.md)
says what is done. Open the studio with its tab or F9.

## Objects

- Rectangles (rounded, scooped or cut corners, each by itself), ellipses, polygons, stars, lines, arcs, spirals and grids keep their
  numbers until **Object → Convert to paths**.
- An object can have several fills and strokes: one colour, linear, radial or conic gradients; width, position, ends, joins, dashes.
- Groups can be nested, clipped, hidden and locked. Text keeps its letters, font and spacing.
- Text and shape layers made in the other studios become objects with **Object → Turn layers into objects**.

## Selecting

Click chooses, Shift adds, Ctrl reaches into groups, a double click enters a group and Escape leaves it. Drag on empty ground to
choose an area. Drag the frame's handles to scale and just outside a corner to turn; Shift keeps proportions or steps, Alt works from
the middle, and Alt while moving makes a copy. The usual keys for copy, paste, group, duplicate, delete and order work on objects here.

## SVG

Opening an SVG makes a drawing of real objects. Whatever is left out or changed is listed when it opens, with the line in the file.

- **Read:** shapes, paths, groups, copies (`use`), style sheets inside the file, gradients, clips, masks, opacity, blending, text, and
  pictures inside the file.
- **Reported and left out:** patterns, filters, arrowheads (markers), animation, web content.
- **Never done:** scripts and event handlers are dropped, and nothing outside the file is loaded, neither from disk nor the network.
- **Written:** shapes, paths, text as text or outlines, gradients, clips and embedded pictures. SVG has no conic gradients, perspective or
  layer effects; the export says what it had to change.

**Convert** draws an SVG straight to pixels with resvg, so filters and patterns appear there.
