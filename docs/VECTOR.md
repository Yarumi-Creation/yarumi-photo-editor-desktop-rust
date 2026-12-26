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

## Points and lines

**Edit points** (A) shows the points of the chosen paths. Drag points, handles or the line itself; drag on empty ground to choose
several. Double-click a line to add a point, a point to round or sharpen it, and a rectangle or a letter to turn it into a path. Alt
moves one handle by itself. The round grips in a rectangle's corners set its corners, with Alt only one. The **Path** menu makes
points smooth, mirrored, automatic or sharp, adds, removes, cuts and joins them, and simplifies a path to within half a pixel.

**Pencil** (N) turns a free line into a path with few points. **Scissors** cut an outline where it is clicked, the **Knife** cuts shapes
along a line. **Gradient** (G) sets the colours' direction on the object: drag the ends, the side of a radial one, or a colour between
them; double-click the line to add a colour.

## Combining

**Path** unites, subtracts, intersects or excludes the chosen shapes, divides them into areas, removes what is hidden, or crops. The
result takes the look of the top object, when subtracting that of the lowest. **Combine and keep the parts** makes the same shape from
objects that stay editable: a double click goes to the parts, the panel changes the operation, Ungroup sets them free. **Shape builder**
(M) joins areas by dragging across them; with Alt it removes them.

The geometry comes from [linesweeper](https://github.com/jneem/linesweeper) and keeps curves as curves. Outlines are
compared with a tolerance of a billionth of the drawing's size; pieces thinner than a hundred-thousandth of it are dropped, as curves that
nearly coincide leave such slivers. Strokes that become shapes, and the pencil, are approximations: see the
tolerances in `vector::geometry` and `vector::nodes`.

## SVG

Opening an SVG makes a drawing of real objects. Whatever is left out or changed is listed when it opens, with the line in the file.

- **Read:** shapes, paths, groups, copies (`use`), style sheets inside the file, gradients, clips, masks, opacity, blending, text, and
  pictures inside the file.
- **Reported and left out:** patterns, filters, arrowheads (markers), animation, web content.
- **Never done:** scripts and event handlers are dropped, and nothing outside the file is loaded, neither from disk nor the network.
- **Written:** shapes, paths, text as text or outlines, gradients, clips and embedded pictures. SVG has no conic gradients, perspective or
  layer effects; the export says what it had to change.

**Convert** draws an SVG straight to pixels with resvg, so filters and patterns appear there.
