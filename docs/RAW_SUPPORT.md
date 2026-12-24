# RAW support

Decoding uses [rawler](https://github.com/dnglab/dnglab) 0.8, which reads DNG and the files of most Canon, Nikon, Sony, Fujifilm,
Olympus/OM, Panasonic, Pentax, Leica, Hasselblad and Phase One cameras. The exact list is rawler's; a camera it does not know
gives an error message, not a wrong picture.

What happens to a file: black and white levels, white balance, demosaicing, camera matrix, linear sRGB primaries in 32-bit float.
Values above white are kept for highlight work. All settings are applied to that, never to the file.

Not done: lens profiles (distortion, vignetting and fringes are corrected by hand), camera-maker looks, Canon dual-pixel and
Sony pixel-shift merging, writing DNG.

Settings are stored in the photo library or in the `.yphoto` project. Ratings, labels, titles and keywords can also be written to
XMP sidecars. An existing sidecar made by another program is left as it is.

Tests develop synthetic pictures with known values. Real camera files are not in this repository, so results per camera model
have not been verified.
