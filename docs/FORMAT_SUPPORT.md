# Formats

| Format | Read | Write | Transparency | Profile | Camera data |
| --- | --- | --- | --- | --- | --- |
| PNG | yes | 8, 16 bit | yes | yes | yes |
| JPEG | yes | 8 bit | no | yes | yes |
| TIFF | yes | 8, 16, 32 bit | yes | yes | no |
| WebP | yes | 8 bit, lossless only | yes | yes | yes |
| OpenEXR | yes | 32 bit | yes | linear sRGB | no |
| Radiance HDR | yes | 32 bit | no | linear sRGB | no |
| BMP, TGA, QOI, ICO | yes | 8 bit | yes | no | no |
| GIF | first frame | 8 bit, one frame | on or off | no | no |
| PPM, PGM, PBM | yes | 8, 16 bit | no | no | no |
| DDS | yes | no | yes | no | no |
| SVG | editable objects, see [VECTOR.md](VECTOR.md) | objects and text | yes | sRGB | no |
| PDF | pages as editable shapes, see [VECTOR.md](VECTOR.md) | shapes and text | yes | sRGB | no |
| OpenRaster (ORA) | layers, see [EXCHANGE.md](EXCHANGE.md) | 8, 16 bit | yes | sRGB | no |
| Illustrator (`.ai`) | only the PDF part that most hold | no | yes | | |
| Camera RAW | see [RAW_SUPPORT.md](RAW_SUPPORT.md) | never | no | | |
| `.yphoto` | yes | yes | everything | yes | yes |

The export dialog warns before anything is lost. Pictures may be up to 65,536 pixels on an edge.

From the Painting Studio also: animations as GIF, lossless animated WebP, PNG sequence and sprite sheet, and as MP4 or WebM when FFmpeg is
installed; comics as PDF (8 bit, sRGB, with trim and bleed boxes) and CBZ. Animated files are read as numbered pictures only.

Brushes: its own bundles, and MyPaint presets for reading.

**Not supported:** PSD, PSB, XCF, HEIF/HEIC, AVIF, JPEG XL, JPEG 2000 and EPS (PostScript would have to be run). HEIF and AVIF need codecs with patent or large native
dependencies; that is a decision for the project's owner.
