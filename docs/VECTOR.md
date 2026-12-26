# Vector Studio

A workspace for shapes, paths and text that stay editable. It works on the same documents as the other studios: a *drawing* is a layer
like any other, so photos, paint and vectors share one file, one history and one export. Going to another studio never turns objects
into pixels. The full plan is [VECTOR_SPECIFICATION.md](VECTOR_SPECIFICATION.md); [DEVELOPMENT_STATUS.md](../DEVELOPMENT_STATUS.md)
says what is done. Open the studio with its tab or F9.

## Objects

- Rectangles (rounded, scooped or cut corners, each by itself), ellipses, polygons, stars, lines, arcs, spirals and grids keep their
  numbers until **Object → Convert to paths**.
- An object can have several fills and strokes: one colour, linear, radial or conic gradients, or a pattern; width, position, ends, joins, dashes.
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

## Effects, patterns and brushes

**Effects** in the panel change how an object looks and never the object: offset, round corners, roughen, zigzag, twist, wave, bulge,
transform and repeat, and the layer effects of the other studios (shadows, glows, bevel and so on). They can be hidden, repeated and
removed at any time. **Path → Expand appearance** turns what is seen into plain shapes; effects made of pixels, such as a shadow, stay
effects, and the program says which.

A **pattern** repeats a small drawing inside a shape. Some come with the program; **New pattern** makes one from the chosen objects,
where an empty rectangle below the others sets what repeats. Its parts can be put back on the canvas from the Assets panel.

Strokes can have changing widths, a flat pen, arrowheads (**Arrowhead from the top object** makes your own) and a **brush**: a drawing
stretched along the line, repeated along it, or scattered around it. The line stays an editable path. **Vector brush** (B) draws
with pen pressure; no real tablet was tried. **Width** (Shift+W) pulls a line wider or thinner at a point. **Vector eraser** (E) rubs
parts away, and what it touches becomes plain shapes.

## Warps and perspective

**Object → Warp** lays a net of handles over the chosen objects, with presets such as arc, flag and bulge; **Perspective** gives them four corners.
**Warp and mesh** (Shift+M) drags the points. Both are effects like the others: the shape, text or group under them stays as it was and can
be edited or freed at any time. Curves stay curves: a bent line is off by at most a five-thousandth of the size of the whole. Pictures inside a warped group are not bent; the program says so.

**Arrange** has grids for one, two and three vanishing points and an isometric one, which lines and pen points follow, and lays flat drawings on the three
isometric planes.

## Gradient meshes

Choose **Gradient mesh** as a paint: a net of points over the shape, each with its colour. With **Warp and mesh** drag points and
their handles, choose a point to colour it in the panel, double-click a line to add another across, and Delete to remove one. No other format here has such
meshes. SVG and PDF get them as pictures cut to the shape, or as many small flat shapes: the export asks which.

## Blends and repeats

**Blend** (Ctrl+Alt+B) puts shapes between the chosen ones, changing outline, colours and strokes step by step, straight or along a line.
**Repeat** makes rows and columns, rings, mirrored copies or copies along a line. The originals stay in the group and the rest follows them.
**Expand blends, copies and warps** turns the result into ordinary objects.

## Charts and diagrams

**Object → New chart or diagram…** draws bars, stacked and horizontal bars, lines, areas, pies, donuts, scatter plots, flow charts and
organisation charts from a table: typed, pasted, or read from CSV, tab-separated text or JSON. The chart stays tied to its table: a double click opens it again. Lengths and
angles follow the numbers exactly; axes of bars start at zero unless you set their ends, and what cannot be drawn (words where a number belongs, negative parts of a
pie) is named instead of guessed. Expand it to change single parts.

## Tracing a picture

**Object → Trace a picture…** makes shapes from the pixels that are visible: colours, greys, black and white, a silhouette or centre
lines. The picture is not changed, and the shapes hold no pixels. Photographs give many shapes; soft gradients become bands. JPEG files
of soft colours have invisible 8-pixel blocks that make jagged borders: raise **Smooth noise** to 3 or 4 for them. The tracing is the program's own, in
`vector::autotrace`.

## Text

**Text** (T) places a line with a click, or an area that text flows in when dragged; the handles then change the area, not the letters. The
text itself is typed in the panel. Letters selected there can have their own font, weight, size and height, so H₂O or a bold word need
no second object. Closed sections hold OpenType features, spacing and indents of paragraphs, and columns. **Browse fonts** shows every
font in its own letters. **Text along a path** takes a text and a shape chosen together.

Texts are shaped with [cosmic-text](https://github.com/pop-os/cosmic-text): ligatures, right-to-left and complex scripts, and letters from
other fonts where the chosen one has none. The panel names missing fonts, fonts that stepped in, and says how many lines or letters do not
fit; those are not drawn. Of variable fonts only the weight can be set. Text does not flow around other objects, and
letters cannot have a colour of their own yet.

## Lining up

The buttons above the panel align the chosen objects with each other, with the artboard they lie on, or with the one chosen last, and
make the gaps between them equal; **Arrange → Space out…** has more ways and a gap of a given size.

While drawing, moving and scaling, things snap to guides, artboards and their safe margins, edges, middles and points of objects, equal gaps
and the grid (when shown). The nearest wins; at the same distance guides come first, then artboards, objects, gaps and the grid. Ctrl held
while dragging turns it off. Settings → Canvas turns it off altogether and sets the distance. Crossings of paths are not among the targets.

## Artboards

The **Artboard** tool draws them, moves them with what lies on them, and sizes them; name, size, bleed and safe margin are in the panel, along with
sizes for icons, screens, cards and paper. An artboard is a named part of the canvas: it holds nothing itself. An object belongs to the
first artboard its middle lies on when artboards are moved or duplicated. **Export artboards** writes one file for each, as SVG or with any
export preset, with everything visible in it; where artboards overlap, both show what lies there. Objects may lie outside of every
artboard; they are simply in no exported file. Nothing outside the canvas is shown, so new artboards enlarge it where needed.

## Exporting many things at once

Objects and artboards can each hold a list of formats: open **Export** in their panel and add formats, sizes (`1x 2x`, `64` for the longer edge,
`200w`, `100h`) and a file name with `{name}`, `{doc}`, `{scale}`, `{w}` and `{h}`, where a slash makes a folder. Presets cover web, icon
libraries, app icons, favicons and screen densities; your own can be kept. **File → Export assets** then writes all of them. Every size is
drawn from the objects, not enlarged, except when a layer has effects such as a shadow; then the finished picture is resized and a note says so.
ICO files hold all sizes given. SVGZ is a packed SVG.

Files that this session wrote and nobody has changed since are replaced. All others are kept, and the new file gets a number. The folder, and
exporting again after each saving, hold until the document is closed: they are not in the project file, so a project from somebody else never
writes files by itself.

## Icons and logos

**File → New icon or logo** starts with artboards, clear edges, a grid and exports already set up. **Icon guides** draw a circle, a square, a wide and
a tall box that look equally heavy, with the middle and the diagonals. **Small sizes** in the panel shows the icon at 16 to 64 real pixels on
white, on black and in one colour. **Align to whole pixels** moves edges onto the grid, with the middle of odd lines on half pixels; it only
acts when asked to. Guides are for the eye: objects snap to the grid and the clear edge, not to the circle and boxes.

Zoomed in, drawings are drawn again at the size they are looked at. Documents with masks, layer effects or a selection show their pixels instead.

## Assets

- **Swatches** are colours and gradients that objects follow: change the swatch and they all change. A click fills the chosen objects, a
  right click colours their strokes. Without the link they only take the colour. Palettes can be read (GIMP, JASC, Adobe) and
  written (GIMP). There are no spot colours: the program works in RGB and shows CMYK as a proof only.
- **Styles** hold all fills, strokes, opacity and blending; **text styles** the letters or the paragraphs of a text.
- **Symbols** are groups with copies. Double-click any copy to change its parts, and all copies follow. Place, size, turn, opacity and
  blending belong to each copy; **Detach** makes it an ordinary group. A variant is a duplicate of the symbol. Symbols can be nested.
- **Take assets from a project** adds what another project has. Copying objects to another document brings their assets along.

With two objects chosen the panel shows the contrast of their colours after WCAG 2.

## Pictures and photographs

**Object → Put a picture into the drawing** embeds a picture as an object in sRGB with 8 bits. Put a shape above it, choose both, and **Clip with the top object** shows the picture inside the
shape. To keep a photograph's full depth and its development, leave it as a layer above the drawing and use **Clip to the layer below** instead.

**Object → Select the area of the objects** makes a selection from shapes; **Layer → Add mask** then makes a layer mask of it. The mask is pixels and does not follow later changes of the shape.

## PDF and printing

**File → Export as PDF** writes the canvas or artboards, one page each, as shapes and text. Pages carry their trim and bleed size, and can have
crop and registration marks. The size on paper comes from the pixels per inch. Text keeps its font, of which only the letters used go into the file; where a
font's maker forbids that, or if you ask for it, letters become outlines. Shadows and blurs become pictures at 300 per inch.

The dialog lists what a print shop would complain about: missing fonts, no bleed or objects that stop short of it, coarse pictures, hairlines, artboards over the edge,
transparency and converted colours. It is a help, not a certificate.

**Not supported:** CMYK, spot colours, overprint and the PDF/X standards. Colours are RGB with the sRGB profile. The black of the marks is RGB black too, so it is no
true registration colour.

PDF files open as drawings, each page on its own artboard, up to 60 pages. Letters come as shapes. Illustrator files open when they were saved with
"PDF compatible", and show what that part holds, not Illustrator's own layers and effects. EPS is a program that would have to be run, and is refused with that
explanation. Files with a password are not opened.

## SVG

Opening an SVG makes a drawing of real objects. Whatever is left out or changed is listed when it opens, with the line in the file.

- **Read:** shapes, paths, groups, copies (`use`), style sheets inside the file, gradients, clips, masks, opacity, blending, text, and
  pictures inside the file, patterns, and filters that are only a blur or a drop shadow.
- **Reported and left out:** other filters, arrowheads (markers), animation, web content.
- **Never done:** scripts and event handlers are dropped, and nothing outside the file is loaded, neither from disk nor the network.
- **Written:** shapes, paths, text as text (also with styled letters) or outlines, gradients, clips and embedded pictures. SVG has no conic gradients, perspective or
  most layer effects; the export says what it had to change.
- **Kept editable:** effects, brushes and changing widths are written as plain shapes that any program shows, with this program's own settings beside
  them. Opening the file here brings the settings back, unless another program changed those shapes; then the shapes count and a
  note says so.

### The source

**Object → SVG source** (Ctrl+Shift+U) opens the text of the drawing beside the canvas. Both are the same drawing: a click in the text
chooses the object, choosing an object shows its line, and typing changes the drawing after a short pause as one step to undo. Objects whose
text was not touched keep everything SVG cannot say, such as live effects and swatches. While the text has a mistake, the line is marked and
the drawing stays as it was. Below the text are the path to the element, ways to the ones around it, and its attributes. Find, replace and
**Format** work on the whole text. Sources above 1 MB are not shown. There is no completion of names while typing.

### Small files

**File → Export small SVG** and **Make an SVG file smaller** show the sizes, and the picture before and after with their difference, for
every choice; steps that cost something say so. Presets cover websites, icons, Slint, icon sets, favicons, logos and fine drawings. A file
that was opened is never written over by itself.

**Object → Copy as** gives the chosen objects as SVG, path data, an address for style sheets, Base64, a React component, or a Slint component.
Path data and Slint hold plain colours only and say what they left out.

**Convert** draws an SVG straight to pixels with resvg, so all its filters appear there.
