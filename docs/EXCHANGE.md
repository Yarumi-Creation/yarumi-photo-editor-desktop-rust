# Handing work to other programs

Nothing here needs another program to be installed, and no project file of another program is read or written.

## Parts for video

**File → Export parts for video** makes a new folder. It never writes into one that exists.

| File | Content |
| --- | --- |
| `parts.json` | what is there, from bottom to top |
| `001-Name.png` | one part, as large as the whole canvas, transparent, sRGB, 8 or 16 bits as in the document |
| `001-Name.svg` | the same part as editable vectors, if it was a drawing, shape or text |

Laid over each other in this order at the same place, with their opacity and blending, the PNG files give the picture again; notes after exporting name what does not fit into that. A part is a layer of the document, or, if you choose so, an object of its
drawings. Hidden layers are not written. Adjustment layers have no pixels of their own and are left out, with a note.

[Yarumi Video](https://github.com/Yarumi-Creation/yarumi-video-editor-desktop-rust) and other editors take in the PNG files as pictures. Yarumi Video does not
read `parts.json` or SVG yet; the file is there for it and for scripts.

### `parts.json`, version 1

```json
{
  "format": "yarumi-parts",
  "version": 1,
  "name": "Title card",
  "width": 1920,
  "height": 1080,
  "dpi": 72.0,
  "color": "sRGB",
  "parts": [
    {
      "name": "Star",
      "file": "001-Star.png",
      "svg": "001-Star.svg",
      "box": [810, 440, 300, 200],
      "opacity": 1.0,
      "blend": "Normal"
    }
  ]
}
```

- `box` is where something can be seen: left, top, width and height in pixels of the canvas. Its centre is a good point to turn and scale around.
- `opacity`, from 0 to 1, and `blend` are **not** in the PNG or SVG; apply them. The names of `blend` are those in the program's menu.
- `svg` is missing for parts that are pixels.
- File names are relative to the folder, without folders of their own.

Fields may be added without a new version. `version` goes up when old readers would get something wrong, so refuse a higher one than you know.

## OpenRaster

`.ora` files carry layers between painting programs. **File → Export as OpenRaster** writes them, and they open like any picture.

- **Kept:** layers and groups with names, places, opacity, visibility and most blend modes, 8 and 16 bits, resolution.
- **Changed, with a list after exporting:** drawings, shapes and text become pixels; masks and effects become part of the pixels; colours become sRGB; adjustments and
  clipping to the layer below are lost; the modes Linear burn, Exclusion and Linear light become Normal.

Save a project as well if you want to go on editing. Files were checked by writing, reading and comparing, and with an independent ZIP and XML reader. Krita and GIMP were not at hand.

## Single files

| For | Use |
| --- | --- |
| A logo or illustration that stays editable | Export as SVG; Export small SVG for the web |
| Print | Export as PDF, see [Vectors](VECTOR.md#pdf-and-printing) |
| Icons and pictures in several sizes | Export assets |
| A path for code | Object → Copy as path data |
| Moving pictures | Animation → export (GIF, WebP, PNG files, MP4, WebM) |
