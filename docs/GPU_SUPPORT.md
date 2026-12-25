# Graphics cards

The canvas (compositing, zoom, rotation, display colours, transparency pattern, selection outline) runs on the graphics card
through [wgpu](https://wgpu.rs): Vulkan or Direct3D 12 on Windows, Vulkan on Linux, Metal on macOS. OpenGL is not used.

Brush strokes, developing, filters, merging, AI models and exports run on the processor, on all cores.

If no card can be used, or with `--software` or the switch in Settings → Performance, the processor draws the canvas too. A test
composes the same document both ways and compares every pixel.

If the card stops responding, the canvas goes on with the processor and a message asks to save and restart, because the window
itself uses the same card.

Settings → About shows the cards that were found and the one in use. Tested by hand on: NVIDIA GTX 1080 Ti, Windows 11, Vulkan. CI
uses Mesa's processor-only Vulkan driver on Linux. No other card has been tried.
