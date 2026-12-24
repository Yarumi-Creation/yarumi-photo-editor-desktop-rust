# Implementation plan

The full requirements are in [SPECIFICATION.md](SPECIFICATION.md). This is the order of work and what each part has to prove
before the next one builds on it. What is really finished is listed in [DEVELOPMENT_STATUS.md](DEVELOPMENT_STATUS.md).

| Phase | Contents | Proof |
| --- | --- | --- |
| 1. Core | Tiled document in 8, 16 and 32 bits, layers, masks, blending, commands, undo, project file | Unit tests; saving and opening gives back the same pixels |
| 2. Canvas | GPU canvas with a processor fallback, colour-managed display | The GPU picture equals the processor's within one 8-bit step |
| 3. Studio | Window, tools, selections, brushes, adjustments, filters, export | The real window driven by script |
| 4. RAW | Decoding, developing, local masks, presets | Known pictures give known results; originals are never written |
| 5. Library | Catalog, import, search, albums, sidecars, converter | Tests on temporary folders |
| 6. Vector | Text, shapes, paths, SVG in and out | Round trips |
| 7. Merging | HDR, panorama, focus stacks, averages | Synthetic pictures with a known answer |
| 8. Extensions | Sandboxed plugins, local AI models | Endless, wild and wrong modules are stopped |
| 9. Release | Installer, packages, updater, documents | Every package is installed and started in CI |

## Rules that shaped the design

- One document model in `yarumi-document`, with no knowledge of files, windows or graphics cards. Everything else depends on it.
- Undo is a list of document snapshots that share unchanged tiles. A command cannot forget how to undo itself.
- The processor's result is the reference. The GPU only shows it faster, and a test compares the two.
- Nothing that can be recomputed is the only copy: text, shapes, developed photos and effects keep their recipe.
- A feature that cannot run is absent or says why. There are no placeholders.
