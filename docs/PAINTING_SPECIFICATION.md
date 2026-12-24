ADDITIONAL DEVELOPMENT REQUIREMENT — PROFESSIONAL DIGITAL PAINTING STUDIO
Extend the existing photo editing application with a comprehensive digital painting, drawing, and illustration workspace inspired by the capabilities of Krita, Clip Studio Paint, and professional illustration software.
Do not rewrite the existing application or introduce a separate executable. Integrate this functionality directly into the existing Rust + Slint architecture, reusing the GPU renderer, layer system, color management, project format, and undo/redo infrastructure.
Create an original interface rather than copying existing proprietary software.
1. Painting workspace
Introduce a dedicated Painting Studio workspace containing:

* Professional drawing canvas.
* Customizable painting toolbar.
* Brush preset browser.
* Advanced brush settings.
* Color wheel and color picker.
* Layer and mask management.
* Reference image panel.
* Canvas navigator.
* Quick-access radial menu.
* Customizable tool shortcuts.
* Distraction-free painting mode.
* Configurable workspace layouts.

Maintain the application's AMOLED black and purple visual identity.
2. Advanced brush engine
Develop a modular, GPU-accelerated brush engine suitable for professional artists.
Support multiple brush engine types:

* Standard pixel brushes.
* Pencil and graphite brushes.
* Ink and calligraphy brushes.
* Watercolor brushes.
* Oil painting brushes.
* Acrylic brushes.
* Airbrushes.
* Chalk and pastel brushes.
* Charcoal brushes.
* Smudge brushes.
* Color mixing brushes.
* Particle and spray brushes.
* Textured brushes.
* Pattern brushes.
* Dual-tip brushes.
* Pixel art brushes.

Implement actual brush behavior and material simulation where practical rather than simply changing brush-tip textures.
Brush parameters

* Size.
* Opacity.
* Flow.
* Hardness.
* Spacing.
* Scatter.
* Rotation.
* Tip shape.
* Texture.
* Wetness.
* Paint loading.
* Pigment mixing.
* Color variation.
* Pressure curves.
* Velocity sensitivity.
* Tilt sensitivity.
* Randomization.
* Stroke smoothing.
* Stabilization.
* Tapering.

Allow multiple brush parameters to respond independently to stylus pressure, tilt, rotation, drawing speed, and stroke direction.
3. Drawing tablet support
Implement comprehensive drawing tablet integration.
Support available devices from:

* Wacom.
* Huion.
* XP-Pen.
* Microsoft Surface.
* Other compatible pressure-sensitive devices.

Implement:

* Pen pressure.
* Pen tilt.
* Pen rotation where supported.
* Eraser detection.
* Pen proximity detection.
* Tablet button mapping.
* Custom pressure curves.
* Input calibration.
* Palm rejection where supported by the operating system.
* High-frequency stylus input.
* Low-latency input processing.

Investigate Windows Ink, WinTab, Wayland tablet protocols, Linux input APIs, and macOS tablet events.
If Slint does not expose required stylus events, implement a native platform input bridge without replacing Slint as the primary GUI framework.
Never falsely claim tablet support that has not been tested.
4. Stroke stabilization
Implement multiple stabilization algorithms:

* Basic smoothing.
* Weighted smoothing.
* Dynamic smoothing.
* Predictive smoothing.
* Lazy brush stabilization.
* Trailing stabilizer.
* Bezier-based stroke correction.

Provide adjustable strength and latency.
Preserve intended sharp corners and fine details.
Ensure fast strokes do not produce gaps, unexpected straight lines, or excessive input delay.
5. Drawing assistants
Implement professional drawing aids:

* Straight-line rulers.
* Parallel rulers.
* Perspective rulers.
* One-point perspective grids.
* Two-point perspective grids.
* Three-point perspective grids.
* Vanishing points.
* Ellipse guides.
* Isometric grids.
* Bezier guides.
* Horizon guides.
* Perspective snapping.
* Symmetry guides.
* Radial symmetry.
* Kaleidoscope symmetry.
* Horizontal and vertical mirroring.

Allow artists to freely configure, combine, move, rotate, and disable drawing assistants.
6. Artistic tools
Implement:

* Freehand drawing.
* Freehand paths.
* Straight lines.
* Curves.
* Shape drawing.
* Vector drawing.
* Flood fill.
* Contiguous fill.
* Enclosed area fill.
* Reference-layer fill.
* Gradient fill.
* Pattern fill.
* Color replacement.
* Smudging.
* Blending.
* Erasing.
* Liquify.
* Warp.
* Mesh deformation.
* Freehand selection.
* Transform selections.

Include line-art-specific tools with gap-closing, anti-aliasing, and fill expansion controls.
7. Color management for artists
Create an advanced artistic color selection system.
Include:

* HSV and HSL color wheels.
* RGB and CMYK controls where supported.
* Perceptual color selection.
* Custom color palettes.
* Color harmony suggestions.
* Complementary colors.
* Analogous colors.
* Triadic colors.
* Color history.
* Recently used colors.
* Foreground and background colors.
* Eyedropper.
* Reference-image color sampling.
* Palette extraction from images.
* Palette importing and exporting.
* Paint mixing palette.

Investigate realistic pigment mixing models, such as Kubelka–Munk-based approaches, for supported natural media brushes.
Provide color-accurate previews using the application's existing color management infrastructure.
8. Brush library and customization
Implement a complete brush resource manager.
Support:

* Brush creation.
* Brush duplication.
* Brush editing.
* Custom brush tips.
* Custom textures.
* Brush categories.
* Favorites.
* Search.
* Tags.
* Brush bundles.
* Import and export.
* Brush preview strokes.
* Preset versioning.
* Custom resource directories.

Ship a substantial collection of original, properly licensed brushes covering sketching, painting, inking, illustration, pixel art, and concept art.
Investigate compatibility with documented open brush formats, including MyPaint brushes.
Support proprietary brush formats only where reliable and lawful implementations exist.
9. Comic and manga workspace
Add specialized tools for comic and manga artists:

* Multi-page documents.
* Comic page management.
* Panel creation.
* Panel borders.
* Speech bubbles.
* Editable dialogue text.
* Screentones.
* Halftones.
* Speed lines.
* Concentration lines.
* Perspective guides.
* Character reference sheets.
* Page templates.
* Print margins.
* Bleed guides.
* Right-to-left page ordering.
* Multi-page PDF export.
* CBZ export.

Reuse existing text, vector, layer, and export systems.
10. Frame-by-frame animation
Introduce an optional 2D animation workspace.
Support:

* Frame-by-frame drawing.
* Animation layers.
* Exposure sheets.
* Animation timeline.
* Onion skinning.
* Previous and next frame overlays.
* Frame duplication.
* Frame insertion.
* Frame deletion.
* Adjustable frame exposure duration.
* Configurable frame rates.
* Looping playback.
* Real-time animation previews.
* Background layers.
* Camera movement.
* Keyframe-based transformations.
* Sprite sheet export.
* PNG sequence export.
* Animated GIF export.
* Animated WebP export.
* MP4 and WebM export through compatible FFmpeg backends.

Keep animation timing frame-accurate.
Use the existing project architecture rather than implementing an unrelated animation document system.
11. Pixel art workspace
Provide specialized functionality for pixel art creation.
Include:

* Pixel-perfect pencil.
* Pixel-perfect eraser.
* Indexed color palettes.
* Limited color palettes.
* Pixel grids.
* Nearest-neighbor scaling.
* Tilemap editing.
* Seamless tile previews.
* Wraparound painting.
* Sprite animation.
* Sprite sheet generation.
* Palette swapping.
* Dithering tools.
* Configurable grid sizes.
* Individual sprite export.

Ensure pixel art is not unintentionally blurred through interpolation or anti-aliasing.
12. Reference and concept art tools
Implement:

* Importable reference images.
* Floating reference boards.
* Multiple reference images.
* Reference image rotation and scaling.
* Reference opacity.
* Color sampling.
* Canvas overlay references.
* Mood boards.
* Thumbnail sketching layouts.
* Composition guides.
* Golden ratio guides.
* Rule-of-thirds guides.
* Grayscale preview.
* Horizontally mirrored canvas preview.

Reference assets must remain separate from the final exported artwork unless explicitly included.
13. Painting time-lapse recording
Implement an optional painting process recorder.
Support:

* Recording changes to the artwork.
* Configurable capture intervals.
* Stroke-based recording where feasible.
* Pause and resume.
* Automatic time-lapse generation.
* Adjustable playback speed.
* Resolution selection.
* Video export.
* GIF export.
* Optional exclusion of the application interface.

Prefer efficient document-state recording over continuous full-resolution desktop capture.
Ensure recording does not noticeably degrade painting performance.
14. GPU acceleration and performance
Use the existing WGPU and WGSL infrastructure to accelerate:

* Brush stamping.
* Stroke rendering.
* Brush blending.
* Layer compositing.
* Texture sampling.
* Paint mixing.
* Masks.
* Canvas transformations.
* Symmetry operations.
* Filters.
* Animation previews.

Implement tiled canvas processing, dirty-region rendering, incremental updates, texture pooling, and VRAM-aware caching.
Do not re-render the entire document after every brush input event.
Target:

* Responsive painting on high-refresh-rate displays.
* Low stylus-to-pixel latency.
* Smooth strokes during rapid drawing.
* Large canvases with hundreds of layers, subject to available hardware.
* Efficient editing of 4K, 8K, and larger canvases.
* Responsive painting while background exports are running.

Provide appropriate CPU fallbacks.
Measure actual performance and report tested workloads rather than fabricating results.
15. Non-destructive workflow integration
Painting must integrate seamlessly with the existing photo editing and RAW development workspaces.
Allow users to:

* Paint directly onto raster layers.
* Paint on transparent layers above photographs.
* Paint on masks.
* Create editable illustrations over RAW-developed photographs.
* Apply photographic adjustments to artwork.
* Combine vector graphics with raster paintings.
* Use existing filters and adjustment layers.
* Switch between Painting Studio and Image Studio without losing work.
* Save paintings using the existing native document format.
* Export artwork using existing export and converter infrastructure.

Preserve original photographs and editable layer information.
16. Testing requirements
Add meaningful tests covering:

* Brush interpolation.
* Pressure response curves.
* Stroke stabilization.
* Alpha compositing.
* Brush blending.
* Color mixing.
* Symmetry transformations.
* Fill algorithms.
* Undo and redo.
* Mask painting.
* Tablet input handling.
* GPU and CPU rendering consistency.
* Large canvas memory management.
* Animation frame timing.
* Sprite sheet generation.
* Painting project serialization.
* Time-lapse exporting.

Further validate the application through actual drawing sessions and document reopening.
Use clearly documented visual regression fixtures for brush behavior and rendered artwork.
17. Final instructions
Inspect the existing implementation before adding these features.
Reuse existing infrastructure wherever possible rather than duplicating rendering engines, document models, or resource managers.
Update the architecture documentation, development roadmap, feature status, and test coverage.
Implement the painting functionality incrementally while maintaining a working application.
Do not introduce placeholder tools, simulated brush behavior, fabricated tablet compatibility, or nonfunctional UI controls.
The goal is to create a genuinely professional all-in-one creative application combining advanced photo manipulation, RAW photography development, digital painting, illustration, comic creation, and 2D animation.
Begin implementation immediately.
