# Yarumi Photo

A photo editor for the desktop: layers and painting, RAW development, a photo library and a batch converter. Written in Rust with a
[Slint](https://slint.dev) interface, for Windows, Linux and macOS. It works offline, has no account and sends nothing anywhere.

> **Pre-release (0.1).** Developed and tried on Windows 11. Linux and macOS are built and tested by CI only.
> [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md) says exactly what works, what is missing and how it was checked.

## Install

From a terminal, on Windows and on Linux:

```powershell
irm https://raw.githubusercontent.com/Yarumi-Creation/yarumi-photo-editor-desktop-rust/main/install.ps1 | iex
```

```sh
curl -fsSL https://raw.githubusercontent.com/Yarumi-Creation/yarumi-photo-editor-desktop-rust/main/install.sh | sh
```

They install for your user only, without administrator rights, after checking the download against `SHA256SUMS`. Setup programs, deb, rpm,
AppImage, Arch, Flatpak and dmg packages are on the [releases page](https://github.com/Yarumi-Creation/yarumi-photo-editor-desktop-rust/releases);
none are code-signed, so Windows and macOS warn about them. You can also [build it yourself](BUILDING.md).

To remove it: Settings → Apps on Windows, `~/.local/opt/yarumi-photo/bin/yarumi-photo-uninstall` on Linux.

## What it does

- **Image Studio**: layers, groups, masks, clipping, 19 blend modes, adjustment layers, live filters and layer styles, brushes, retouching,
  selections, transforms, text, shapes and paths. 8, 16 and 32 bits per channel.
- **Painting Studio**: over 60 brushes and your own, drawing guides and perspective, line-art fills, pixel art with tile maps, animation with
  a timeline and onion skins, comic pages with panels and bubbles, floating references, time-lapse recording.
- **Vector Studio** (new): shapes, paths and text that stay editable, gradients, live effects, brushes, tracing, SVG in and out.
- **Develop**: RAW files and ordinary pictures without touching the original: tone, colour, curves, detail, optics, geometry and local
  masks; presets.
- **Library**: import, ratings, labels, keywords, albums, search, duplicates, XMP sidecars.
- **Convert**: many files at once, with sizes, profiles, names and presets.
- **Merging**: HDR, panorama, focus stacking, averaging.
- **Colour**: ICC profiles, wide gamuts, soft proofing.
- **Plugins** as sandboxed WebAssembly: filters, shapes, objects and file formats, and **AI models** you add yourself, run on your computer.

Pictures are drawn by the graphics card when there is one and by the processor otherwise.

## Documents

[Building](BUILDING.md) · [Painting](docs/PAINTING.md) · [Vectors](docs/VECTOR.md) · [Architecture](docs/ARCHITECTURE.md) · [Status](DEVELOPMENT_STATUS.md) · [Roadmap](ROADMAP.md) ·
[Changes](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Formats](docs/FORMAT_SUPPORT.md) ·
[RAW](docs/RAW_SUPPORT.md) · [Colour](docs/COLOR_MANAGEMENT.md) · [Graphics cards](docs/GPU_SUPPORT.md) · [Speed](docs/PERFORMANCE.md) ·
[AI models](docs/AI_MODELS.md) · [Plugins](docs/PLUGIN_DEVELOPMENT.md) · [Project file](docs/PROJECT_FORMAT.md) · [Exchange](docs/EXCHANGE.md) ·
[Third-party software](THIRD_PARTY_NOTICES.md)

## Licence

[MIT](LICENSE). The libraries inside keep their own licences; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

<a href="https://slint.dev"><img src="https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png" width="128" alt="Made with Slint"></a>
