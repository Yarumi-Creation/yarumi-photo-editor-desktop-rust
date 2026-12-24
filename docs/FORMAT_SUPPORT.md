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
| SVG | layers of shapes and text | shapes and text | yes | sRGB | no |
| Camera RAW | see [RAW_SUPPORT.md](RAW_SUPPORT.md) | never | no | | |
| `.yphoto` | yes | yes | everything | yes | yes |

The export dialog warns before anything is lost. Pictures may be up to 65,536 pixels on an edge.

**Not supported:** PSD, PSB, XCF, HEIF/HEIC, AVIF, JPEG XL, JPEG 2000 and PDF. HEIF and AVIF need codecs with patent or large native
dependencies; that is a decision for the project's owner.
