# Colour management

- Every document has a colour profile: sRGB, Display P3, Adobe RGB, ProPhoto, Rec. 2020, linear sRGB or any RGB ICC profile found in a file.
- 32-bit documents are linear and keep values above 1. Changing to 8 or 16 bits is a visible command and clips them.
- Conversions use Little CMS 2 in floating point. The canvas uses a 3D table made by it.
- **The screen**: choose sRGB, Display P3 or an ICC file in Settings → Colour. The profile set in the operating system is not read.
  The window itself is drawn in 8 bits; HDR screens are not driven as HDR.
- **Soft proof** (View menu) shows how the picture looks in another profile, CMYK ones included, with rendering intent and an
  out-of-range warning. Documents themselves are always RGB.
- **Export** converts to the chosen profile and embeds it where the format can hold one. Formats that cannot are listed in
  [FORMAT_SUPPORT.md](FORMAT_SUPPORT.md); the export dialog says so too.
- Blending happens in the document's own numbers, as other editors do: gamma-encoded in 8 and 16 bits, linear in 32.
- Brushes and swatches are chosen in sRGB and converted into the document.
